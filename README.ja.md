# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.2.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.2.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

[English](README.md) | [简体中文](README.zh-CN.md) | **日本語** | [한국어](README.ko.md) | [Español](README.es.md)

単一バイナリ・100% Safe Rust 製コードグラフエンジン＆MCP サーバー。高速なシンボル検索、呼び出し追跡、影響範囲分析、精密テスト選択、有界エージェントコンテキストパックを提供し、ネットワーク通信ゼロ・テレメトリゼロ・厳格な Git worktree オーバーレイ隔離を実現します。

## 主な特長

- **大幅なトークン削減（`-78%` ～ `-99.7%`）と AI クォータ保護**：ファイル全体や巨大 Diff の盲目的な読み込みを、グラフ順位付けされた有界コンテキストパック（`context_pack`、`blast_siblings`、`impact_diff`、`review_brief <= 4 KB`）と 12 個中 11 個の MCP ツール対応のコンパクト `format: "markdown"`（`rustgraph_read_evidence` `-82.0%` / `5.6×`、グラフ 8 ツール合計 `-57.43%` / `2.35×`）へ置き換えます。単一の Diff 認識 `context_pack(include_diff=true)` は 3 ツール連鎖と比べてバイト数をさらに `-63.7%`、P50 レイテンシを `-52.4%` 削減し、トークンスパイクとツール呼び出し急増を抑制します。
- **極小のバイナリ・ディスク・メモリ占有量**：全 15 言語対応の単一 Rust バイナリがわずか `~30 MiB`（`t3-rustgraph` の feature 絞り込みで主要 6 言語なら `~10 MiB`）で、Node/Python/常駐デーモン型ツールより `7×–11×` 軽量。Node.js・Python・Docker・ローカル LLM/埋め込みランタイムは一切不要です。436–598 ファイル規模のリポジトリで SQLite インデックスは `31–50 MiB`（`3.5×–7.3×` 省容量）、常駐 CSR スナップショットは `11.0–12.6 MiB`、コールドインデックス時ピーク RSS は `74–114 MiB`（永続 MCP 定常 `~143–149 MiB`、`14×–27×` 省メモリ）、複数リポジトリ共通のハード `90 MiB` LRU プール上限を備えます。
- **高速インデックス、サブミリ秒のホット検索、`< 5 ms` のゼロ書き込み Hook**：598 ファイルのマルチ言語モノレポを `0.93 s` でコールドインデックス（`colbymchenry/codegraph` 比 `16.5×` 高速、`CodeGraphContext` 比 `284×` 高速）、単一ファイル増分同期 `31–66 ms`、変更なし（No-op）同期 `5–13 ms`。プロセス内 CSR 検索 `4.63–36.2 µs`（永続 MCP P50 `0.26–0.30 ms`、MCP コールドスタート P50 `3.47 ms`）、ゼロ書き込み読み取り専用 Hook オープン P50 `0.20–0.24 ms`。
- **15 言語高精度解析と Diff 認識バグ検出**：15 言語の Tree-sitter 抽出（Rust、TypeScript/TSX、JavaScript、Python、Go、SQL、Shell、Swift、C、C++、PowerShell、Java、Kotlin、Objective-C、Zig）＋決定的 SQL DDL（8 通りのオプション feature 組み合わせ、デフォルト `lang-all`）。6 言語 35 問ゴールドベンチマークで F1 `0.8837`（`--lang` 指定時 `0.9548`、再現率 `97.94%`）、Wave 2 の 4 言語 44 ケース・クロスファイル呼び出しフィクスチャで再現率 `100.0%`・誤検知 `0`。単一プロセス `git cat-file --batch` によるメモリ内ベースライン比較で `public_api_guard`（`0% -> 100%` 再現率）、`git mv` ファイル全体リネーム網羅（`0% -> 100%`）、コメントのみ変更の誤検知 `0`、および義務認識 3 ホップ `select_minimal_tests`（`0% -> 100%` 再現率）を実現します。
- **100% Safe Rust と厳格な Git Worktree 隔離**：`rustgraph-mcp` と `t3-core` で `#![forbid(unsafe_code)]` を強制。`STRICT` SQLite（`schema_version = 3`、12 の補助テーブルに `WITHOUT ROWID`、`DELETE` ジャーナルで `-wal`/`-shm` 残留ゼロ、`auto_vacuum = INCREMENTAL`）、ゼロ書き込み読み取り専用 VFS（`t3_strict_ro`）と fail-closed WAL ヘッダ保護により、linked worktree はベーススコープ上に厳格にオーバーレイされ相互汚染を防ぎます。

## 開発ライフサイクル全体の実測効果

実務の AI コーディングは単発の検索ではなく、リポジトリ探索から抽出、実装、テスト・ビルド、レビュー出荷まで続く 5 段階の反復ループです。RustGraph はネットワーク通信ゼロの単一ローカルバイナリとして全工程を一貫支援します：

```mermaid
flowchart LR
    RG["ローカル rustgraph バイナリ (ゼロ通信 · ゼロテレメトリ)"]
    S1["1. 探索 · skeleton & context_pack (-99.71%)"]
    S2["2. 抽出 · context_pack_v3 & read_evidence (-82.0%)"]
    S3["3. 実装 · blast_siblings & クロスファイル呼び出し (100%)"]
    S4["4. テスト＆ビルド · select_minimal_tests (0% → 100%)"]
    S5["5. レビュー＆出荷 · review_brief ≤ 4 KB & API ガード"]
    RG --> S1
    S1 --> S2
    S2 --> S3
    S3 --> S4
    S4 --> S5
    S5 -.-> S1
```

### AI コーディングのクォータ保護とレート制限・アカウント制限リスクの低減

中大規模リポジトリでは、コードグラフを持たない AI コーディングエージェントは盲目的な全文読み込みに陥りがちです。1 ターンで **15–42 ファイル全体**や数 MB 級の全量 Diff（**`500K–5.4M` 文字**）を吸い込み、`grep` や `read_file` を短時間に連打するため、5 時間枠・日次クォータを急速に消費し、プロバイダの **TPM / RPM レート制限**を頻発させます。さらに、異常な高頻度・大容量リクエストのスパイクは、サブスクリプション側の不正利用検知によるフラグ立てや利用制限リスクを高める要因にもなります。

RustGraph はこの**エンジニアリング上の根本原因**をローカル環境内で直接解消します（**100% ローカル動作・ネットワークゼロ・テレメトリゼロ**）：

- ファイル全体・全量 Diff の盲目読み込みを **`-78%` ～ `-99.7%`** 圧縮し、各ターンをグラフ順位付けされた厳格なバイト予算内に収めます。
- 3 回以上の連鎖的なグラフ／Diff ツール呼び出しを、単一の Diff 認識 `context_pack(include_diff=true)` へ集約（3 ツール連鎖比でバイト数 **`-63.7%`**、P50 レイテンシ **`-52.4%`** 削減）。
- トークンスパイクとツール呼び出しのバーストを発生源から平準化し、ヘビーな AI 開発ワークフローを健全・低消費・低リスクなクォータ帯域で安定稼働させます。

### 5 段階開発ライフサイクル実測比較

| 開発フェーズ | RustGraph プリミティブ | 実プロジェクトにおける実測効果 |
|---|---|---|
| **1. 探索（Explore）** | `skeleton` + `context_pack` | 553 ファイルのリポジトリでコア機能の特定が **`2,051K → 6.0K` 文字**へ激減（**`-99.71%`**、1 回あたり `~511k–584k` トークン節約）。アーキテクチャ把握は **`-96.80%`** 削減。6 言語 35 問ゴールドベンチマーク F1 **`0.9548`**（`--lang`、再現率 **`97.94%`**、素の実行 **`0.8837`**）。バンドル／ミニファイ由来ノイズを **`100%`** 除去。 |
| **2. 精密抽出（Extract）** | `context_pack_v3` + `read_evidence` | `context_pack_v3` は v2 / JSON 比でさらに **`-78.2%` ～ `-83.1%`** 削減。`read_evidence` のコンパクト Markdown は **`-82.0%`（`5.6×`）** 圧縮し、`read_evidence_fair` の複数ファイル公平スライスでカバレッジが **`9×`** 向上。グラフ 8 ツール合計の Markdown 圧縮率は **`-57.43%`（`2.35×`）**。単一 Diff 認識 `context_pack(include_diff=true)` は 3 ツール連鎖比でバイト数 **`-63.7%`**・P50 レイテンシ **`-52.4%`** 削減。 |
| **3. 実装・漏れ防止（Code）** | `blast_siblings` + クロスファイル呼び出し＆リネームグラフ | 変更前の影響範囲・類似兄弟関数の洗い出しで **`-98.36%`** 文字削減。Wave 2 の 4 言語 44 ケース・クロスファイル呼び出し再現率が **`54.5% → 100.0%`**（誤検知 **`6 → 0`**）。複数行モジュールの `git mv` リネーム（単純移動＋先頭行編集付き移動）でファイル全体再現率 **`0% → 100%`** を達成し、編集前に呼び出し元と兄弟関数を漏れなく把握。 |
| **4. 精密テスト＆ビルド（Test & Build）** | `select_minimal_tests` + R11 Diff 義務解析 | 3 ホップ逆呼び出し追跡＋テストのインポート親和性＋R11 の実 Diff `impact_between` 義務（削除呼び出し元、リネーム後の旧インポート元、言語横断 `routes.ts -> client.ts -> client.test.ts` 契約コンシューマ）を統合し、義務カバレッジと精密テスト再現率を **`0% → 100%`** へ引き上げ。編集サイクル中に該当テストのみ先行実行してリンク切れ・ビルド失敗を早期遮断し、最終確認で全量ビルドを実行。RustGraph 自身のゼロトラスト CI でも **`456/456`** nextest、**`461/461`** 3 回連続 `0` flake、`clippy -D warnings`、`cargo deny`、および GitHub Actions 3 ジョブ（`ubuntu-latest`、`macos-latest`、`cargo-deny`）全通過を継続検証。 |
| **5. レビュー＆出荷（Review & Ship）** | `review_brief` + `public_api_guard` + 読み取り専用 Hook | `review_brief` を **`<= 4 KB`** に厳格上限化（**`-82.4%` / `5.7×`** 削減）。単一プロセス `git cat-file --batch` のメモリ内ベースラインにより、頻出見逃しバグ 3 類型で **`100%`** 再現率＋`base_files` モードの `public_api_guard` 公開 API 破壊検出 **`0% → 100%`**（内部呼び出し元が `0` 件でも検知）＋既存ノイズ漏洩 **`0%`**＋コメントのみ変更の誤検知 **`0`**。厳格な Git linked-worktree オーバーレイ隔離＋**`0.20–0.24 ms`** ゼロ書き込み読み取り専用 Hook。 |

## インストールとビルド

`rust-toolchain.toml` で固定された Rust `1.100.1` ツールチェーンが必要です。

```bash
cargo install --git https://github.com/kingmaozi/rustgraph rustgraph-mcp
```

ソースからビルドする場合：

```bash
git clone https://github.com/kingmaozi/rustgraph.git
cd rustgraph
cargo build --release -p rustgraph-mcp
./target/release/rustgraph --version
```

## クイックスタート

リポジトリをインデックスしてから CLI でクエリします：

```bash
rustgraph --root /path/to/repo index
rustgraph --root /path/to/repo status
rustgraph --root /path/to/repo search handle_request --limit 10 --format markdown
```

データディレクトリの解決優先順：`--data-dir` フラグ、`RUSTGRAPH_DATA_DIR` 環境変数、`$XDG_CACHE_HOME/rustgraph`、`$HOME/.cache/rustgraph`。MCP サーバーは `rustgraph mcp --root /path/to/repo` で起動します（`--readonly` を付けると同期を行わず読み取り専用で応答します）。

## MCP クライアント設定

### Claude Code

```bash
claude mcp add rustgraph -- rustgraph mcp --root /path/to/repo
```

プロジェクト単位の `.mcp.json`：

```json
{
  "mcpServers": {
    "rustgraph": {
      "command": "rustgraph",
      "args": ["mcp", "--root", "/path/to/repo"]
    }
  }
}
```

### Codex CLI

`~/.codex/config.toml` に追記：

```toml
[mcp_servers.rustgraph]
command = "rustgraph"
args = ["mcp", "--root", "/path/to/repo"]
```

### Google Antigravity (AGY)

グローバル設定ファイル `~/.gemini/config/mcp_config.json` に追記します（または Antigravity App で **Plugins → Installed → MCP Servers → Copy Config File Path** を開いて実際の設定ファイルパスを確認してください。プラグイン配布時は `plugins/<plugin-name>/mcp_config.json` を使用します）：

```json
{
  "mcpServers": {
    "rustgraph": {
      "command": "rustgraph",
      "args": ["mcp", "--root", "/path/to/repo"]
    }
  }
}
```

確認と管理：Antigravity CLI で `/mcp` を実行してサーバーの状態確認や再読み込みを行えます。Antigravity App/IDE では **Software Engineering** レイアウトの **Plugins → Installed → MCP Servers**（またはエディタサイドバーの **... → MCP Servers**）から状態を確認できます。

### Muse Code

CLI から 1 行で登録できます（ユーザーグローバルは `~/.config/muse/settings.json` に保存、`--project` を付けるとリポジトリ直下の `.mcp.json` に保存）：

```bash
# User-global (~/.config/muse/settings.json)
muse mcp add rustgraph -- rustgraph mcp --root /path/to/repo

# Project-scoped (<repo>/.mcp.json)
muse mcp add rustgraph --project -- rustgraph mcp --root /path/to/repo
```

または `~/.config/muse/settings.json`（もしくは `<repo>/.mcp.json`）の `mcpServers` に手動で追記します：

```json
{
  "mcpServers": {
    "rustgraph": {
      "command": "rustgraph",
      "args": ["mcp", "--root", "/path/to/repo"]
    }
  }
}
```

`muse mcp list` を実行して登録・接続状態を確認します。

### Cursor

プロジェクト単位の `.cursor/mcp.json`：

```json
{
  "mcpServers": {
    "rustgraph": {
      "command": "rustgraph",
      "args": ["mcp", "--root", "/path/to/repo"]
    }
  }
}
```

### 汎用 MCP クライアント

任意の stdio MCP クライアントで同じ形式を利用できます。データ保存先を固定したい場合は `env` に `RUSTGRAPH_DATA_DIR` を指定してください：

```json
{
  "mcpServers": {
    "rustgraph": {
      "command": "rustgraph",
      "args": ["mcp", "--root", "/path/to/repo"],
      "env": { "RUSTGRAPH_DATA_DIR": "/path/to/rustgraph-data" }
    }
  }
}
```

## MCP ツール一覧

サーバーは stdio JSON-RPC（`initialize`、`tools/list`、`tools/call`）経由で 12 個の `rustgraph_*` ツールを公開します：

| ツール | 必須パラメータ | オプションパラメータ | 用途 |
|---|---|---|---|
| `rustgraph_status` | — | `sync` | インデックス統計 |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | モジュールとハブ概要 |
| `rustgraph_search` | `query` | `lang`, `kind`, `limit`, `format` | 名前によるシンボル検索 |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | 呼び出し元の追跡 |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | 呼び出し先の追跡 |
| `rustgraph_impact` | `symbol` | `depth`, `format` | 影響を受けるシンボルとファイル |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | 影響範囲・兄弟関数・関連テスト |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | 有界エビデンスパック（Diff 認識モード対応） |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes`, `max_bytes_per_snippet`, `format` | エビデンス抜粋の取得 |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes`, `max_depth`, `max_tests`, `format` | Diff または指定範囲のレビュー要約 |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | 頻繁に同時変更されるファイル |
| `rustgraph_select_tests` | `changed_files` / `changes` / `base_ref` / `include_diff=true` のいずれか 1 つ以上 | `max_tests`, `format`（上記 4 入力の併用可） | 最小テスト計画（Diff 入力時は義務カバレッジ付き） |

12 個中 11 個のツールが `format`（`markdown` または `json`）を受け付けます。`rustgraph_context_pack` と `rustgraph_review_brief` はデフォルトで `markdown`、残り 9 個（`rustgraph_skeleton`、`rustgraph_search`、`rustgraph_callers`、`rustgraph_callees`、`rustgraph_impact`、`rustgraph_blast_siblings`、`rustgraph_read_evidence`、`rustgraph_cochange_peers`、`rustgraph_select_tests`）は後方互換性のためデフォルト `json` です。配列パラメータ（`targets`、`symbols`、`files`、`paths`、`changed_files`）は文字列配列、`refs` は `rustgraph_context_pack` が返す参照配列、`changes` は `ChangedRange` オブジェクト配列を取ります。`rustgraph_context_pack` および `rustgraph_select_tests` に `include_diff=true` または `base_ref` を指定すると、作業ツリーまたは基準 ref との Diff を自動抽出し、単一プロセス `git cat-file --batch` でメモリ内ベースラインを読み込みます。

## CLI リファレンス

```text
rustgraph [--root DIR] [--data-dir DIR] COMMAND
  mcp [--readonly]
  index | status | hook [--prompt TEXT]
  skeleton [--max-modules N] [--max-hubs N] [--format markdown|json]
  search QUERY [--lang LANG] [--kind KIND] [--limit N] [--format markdown|json]
  callers SYMBOL | callees SYMBOL [--depth N] [--limit N] [--format markdown|json]
  impact SYMBOL [--depth N] [--format markdown|json]
  blast-siblings --target T... [--depth N] [--max-siblings N] [--max-tests N] [--format markdown|json]
  cochange-peers --path P... [--limit N] [--format markdown|json]
  context-pack [--diff] [--base REF] [--changes-json JSON] [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--diff] [--base REF] [--changes-json JSON] [--file F]... [--max-tests N] [--format markdown|json]
  --version, -V | --help, -h
```

実行例：

```bash
rustgraph --root /path/to/repo hook --prompt "fix login timeout"
rustgraph skeleton --max-modules 12 --format markdown
rustgraph search parse_config --lang rust --limit 10 --format markdown
rustgraph callers handle_request --depth 2 --format markdown
rustgraph callees handle_request --depth 2 --format markdown
rustgraph impact handle_request --depth 2 --format markdown
rustgraph blast-siblings --target handle_request --depth 2 --format markdown
rustgraph cochange-peers --path src/lib.rs --limit 10 --format markdown
rustgraph context-pack --symbol handle_request --budget 4096 --format markdown
rustgraph context-pack --diff --budget 4096 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --diff --max-tests 10 --format markdown
rustgraph select-tests --base main --max-tests 10 --format markdown
rustgraph --root /path/to/repo mcp --readonly
```

## 実測効果・ベンチマーク・リソース占有量

以下の数値はすべて Apple Silicon（macOS）の隔離一時ディレクトリ上で Release ビルドにより実測したものです。手順と生データは [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md) および [CHANGELOG.md](CHANGELOG.md) に記録されています。公平な比較のため、レイテンシは 3 階層（プロセス内常駐 CSR／永続 stdio MCP／新規 CLI サブプロセス）に分けて記載しています。

### 1. トークン削減とコンテキスト圧縮（ファイル全体・全量 Diff の盲目読み込み比較）

実運用の **553 ファイル・マルチ言語モノレポ**（約 13.9k シンボル／約 89.9k エッジ）において、ディスク上の正確な文字数でファイル全体・全量 Diff 読み込みと RustGraph の有界出力を比較した結果です（トークン換算は `3.5–4.0` 文字/トークン）：

| ワークフローシナリオ | 従来の全文／全量 Diff ベースライン | RustGraph 有界出力 | 削減率 | 1 回あたりの推定節約トークン |
|---|---:|---:|---:|---:|
| コア機能の特定（`context_pack` vs 42 ファイル） | 2,051,520 文字 | **6,046 文字** | **-99.71%** | **~511k–584k** |
| 編集前の影響範囲＆兄弟調査（`blast_siblings` vs 15 ファイル） | 477,208 文字 | **7,829 文字** | **-98.36%** | **~117k–134k** |
| 47 ファイル大規模 PR の影響分析（`impact_diff` vs Diff + 47 ファイル） | 5,418,714 文字 | **41,798 文字** | **-99.23%** | **~1.34M–1.54M** |
| リポジトリ構成オンボーディング（`architecture_slice`） | 184,256 文字 | **5,900 文字** | **-96.80%** | **~45k–51k** |

より小規模な **29 ファイルの Rust リポジトリ**（約 890 シンボル／約 6.5k エッジ）でも、同一プリミティブによりコンテキストを **`-99.42%`**（`context_pack`）、**`-99.18%`**（`blast_siblings`）、**`-91.53%`**（`impact_diff`）、**`-42.98%`**（`architecture_slice`）削減します。

**プロトコル＆フォーマット圧縮（JSON／複数呼び出しベースライン比）：**

- `review_brief`：**`<= 4 KB`** の厳格上限によりプロンプトトークンを **`-82.4%`（`5.7×`）** 削減。単一 Git diff 実行によりホット処理も `-54.2%`（`2.19×`）高速化。
- `context_pack_v3`：シグナル順位付け＋ゼロアロケーション `ByteCounter` 予算適合により、非圧縮 v2 / JSON 比でプロンプトトークンを **`-78.2%` ～ `-83.1%`** 削減し、P50 レイテンシも `-20.9%` 短縮。
- 単一 Diff 認識 `context_pack(include_diff=true)`：3 つのグラフ／Diff ツールを連鎖実行する場合と比べ、バイト数を **`-63.7%`**、P50 レイテンシを **`-52.4%`** 削減。
- **11/12 の MCP ＆ CLI ツール**でコンパクト `format: "markdown"` をサポート：`rustgraph_read_evidence` は **`-82.0%`（`5.6×`）**、グラフ 8 ツール合計は **`-57.43%`（`2.35×`）** バイト削減。
- `read_evidence_fair`：複数ファイル公平スライスにより、同一バイト予算内でスライスカバレッジを **`9×`** に拡大。

### 2. ディスク容量・メモリ・バイナリ占有量

| リソース項目 | RustGraph（実測値） | 競合比較／ガードレール |
|---|---|---|
| **バイナリサイズ（全 15 言語 `lang-all`）** | **`~30 MiB`**（`29.97–30.13 MiB`） | `CodeGraphContext`（`209.3 MB`）、`colbymchenry/codegraph`（`297.9 MB`）、`codebase-memory-mcp`（`336.3 MB`）より **`7×–11×` 軽量**。Node/Python/Docker/LLM ランタイム不要 |
| **バイナリサイズ（主要 6 言語）** | **`~10 MiB`**（`10.16 MiB`） | `t3-rustgraph` に `--no-default-features` を適用（Rust、TS/TSX、JS、Python、Go、SQL。8 通りの feature 組み合わせに対応） |
| **ディスクインデックス（`graph.sqlite`、約 30 ファイル）** | **`1.5–3.5 MiB`**（`1.47–3.47 MiB`） | 29–33 ファイルのリポジトリで実測（423–892 シンボル／3.5k–6.5k エッジ） |
| **ディスクインデックス（`graph.sqlite`、436–598 ファイル）** | **`31–50 MiB`**（約 `63 KB/ファイル`、`2.95 KB/シンボル`） | 598 ファイル同一リポジトリ：**`35.4 MB`** vs `colbym` `124.5 MB`（**`3.5×`**）、`codebase-memory-mcp` `208.5 MB`（**`5.9×`**）、`CodeGraphContext` `256.9 MB`（**`7.3×`**）。`DELETE` ジャーナルで **`-wal`/`-shm` 残留ゼロ** |
| **常駐 CSR メモリ（`managed_bytes`）** | **`11.0–12.6 MiB`**（550–598 ファイル規模） | Safe なフラット文字列アリーナ（`Intern`）＋`u32` インデックス（ヒープ文字列比 `-5.0%`）。`90 MiB` 予算の `12%–14%` |
| **複数リポジトリ LRU メモリガードレール** | **`77.9 MiB <= 90 MiB`** 上限 | 1,000 ファイル × 3 リポジトリ（計 3,000 ファイル／180,000 シンボル）をデフォルト `90 MiB` プールで自動 LRU 退避し、常駐 `search` P95 は `1.46 µs` を維持 |
| **プロセス全体ピーク OS RSS** | コールドインデックス **`74–114 MiB`** · 永続 MCP **`~143–149 MiB`** | `colbym`（`2,099 MB`）比 **`14×–19×` 省メモリ**、`CodeGraphContext`（`3,061 MB`）比 **`21×–27×` 省メモリ** |

**ディスクストレージ軽量化機構（`schema_version = 3`）：**

- 二重のバンドル／生成物フィルタ＋`.rustgraphignore` により、インデックス前にバンドル由来ノイズを **`100%`** 除去。
- `PRAGMA auto_vacuum = INCREMENTAL`＋`prune` により、クリーンアップ後の DB 容量を **`-34.7%`** 回収。
- コンパクトな worktree スロット（`cg_worktrees`: `w1`, `w2`, …）＋外部コンテンツ FTS5（`content='cg_symbols'`）＋コンテンツレス削除対応 FTS5（`content='', contentless_delete=1`）でスコープ間の文字列重複を回避。
- 12 の補助 `STRICT` テーブルへの `WITHOUT ROWID` クラスタ化＋部分インデックス `idx_cg_symbols_body_hash`（`WHERE body_hash <> ''`）で DB 容量をさらに **`-6.9%` ～ `-8.0%`** 削減（`Impact` P95 も `-20%` 短縮）。
- 安全な多言語標準ライブラリノイズ枝刈りにより、多言語フィクスチャの総エッジ数を **`-59.21%`**、DB 容量を **`-13.76%`** 削減しつつ、自リポジトリの `calls` 解決率を `47.51% -> 54.67%` へ向上（既存解決エッジのリグレッション `0`）。

### 3. 主流オープンソース CodeGraph ツールとの同一リポジトリ比較

Apple Silicon（macOS）の独立隔離ディレクトリで、同一の **598 ファイル・マルチ言語モノレポ**スナップショット（インデックス対象 521 ソースファイル／約 12.5k シンボル／約 78.7k エッジ）および **6 言語 35 問ゴールドベンチマーク**を計測した結果です：

| 指標 | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **コールドインデックス時間** | **`0.93 s`**（`16.5×` / `3.5×` / `284×` 高速） | `15.31 s` | `3.29 s` | `263.8 s` |
| **単一ファイル増分同期** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **No-op 同期** | **`5–13 ms`**（report / wall） | `371 ms` | `701 ms` | `235.1 s` |
| **`search` P50**（CSR / MCP / CLI）² | **`4.63 µs` / `0.30 ms` / `9.5 ms`** | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50**（CSR / MCP / CLI）² | **`23.7 µs` / `0.26 ms` / `18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50**（CSR / MCP / CLI）² | **`36.2 µs` / `0.27 ms` / `22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **Hook RO オープン / MCP コールド起動** | **`0.20–0.24 ms`** RO（ゼロ書き込み） / **`3.47 ms`** MCP P50 | — | — | — |
| **ディスクインデックス容量** | **`35.4 MB`** | `124.5 MB`（`3.5×`） | `208.5 MB`（`5.9×`） | `256.9 MB`（`7.3×`） |
| **ピーク OS RSS** | **`112.3 MB`**（CSR `11.0 MiB`、永続 MCP `~143–149 MiB`） | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **配布サイズ** | **`~30 MiB`**（15 言語） / **`~10 MiB`**（6 言語） | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **6 言語 35 問ゴールド F1** | **`0.8837`** 素 / **`0.9548`**（`--lang`、再現率 `97.94%`） | `0.5281` | `0.4904` | `0.2987` |

1. 関数本体の局所編集は `31.1 ms`。15 言語 Phase 1.6 実測は `58 ms` report / `66.0 ms` wall（孤立関数の新規追加は `69.9 ms`）。400 ファイルフィクスチャでは R9 によりコールドインデックス `-11.0%`、CSR 構築 `-12.2%` も達成しています。
2. 3 つのレイテンシ階層を混同せず併記しています：**CSR** = 598 ファイルスナップショット上のプロセス内常駐 CSR P50（`callees` depth 2 は `0.79 µs`。単体 `rustgraph-mcp` のホット CSR クエリは `0.07–0.23 ms`、フラットアリーナ＋`u32` CSR で `7.1%–21.1%` 高速化）、**MCP** = 553 ファイル・マルチ言語モノレポ上の永続 stdio MCP エンドツーエンド P50、**CLI** = 598 ファイルスナップショット上の新規 OS サブプロセス起動ウォールタイム P50（外部 CLI ツールと同一条件）。
3. `codebase-memory-mcp` はバックグラウンドデーモン構成を採用しており、`/usr/bin/time -l` は CLI ランチャープロセスのみを計測しデーモン本体の RSS は含みません。

### 4. 解析精度・バグ検出・Worktree 安全性

- **6 言語 35 問ゴールドベンチマーク（Go / TS / SQL / JS / Rust / Python）**：素の実行で **`F1 = 0.8837`**（`29/35` 満点）、`--lang` 指定で **`F1 = 0.9548`**（再現率 **`97.94%`**、**`30/35` 満点**、SQL を除く共通 32 問で **`0.9655`**）。`colbymchenry/codegraph`（`0.5281`）、`codebase-memory-mcp`（`0.4904`）、`CodeGraphContext`（`0.2987`）を **`+35.6` ～ `+58.5` ポイント**上回ります。
- **Wave 2・4 言語クロスファイル呼び出し解決と `git mv` リネーム網羅**：Rust / TypeScript / Python / Go の高難度 44 ケース（任意ワークスペース構成、`pub use` 再エクスポート、`#[path]`、`await`/`Promise<T>`、`tsconfig` paths、Python 型／ユニオン注釈、Go 多値 `:=` および同一パッケージ内クロスファイル呼び出し＋異パッケージ隔離）において、再現率が **`54.5% -> 100.0%`**、誤検知が **`6 -> 0`** に改善。複数行モジュールの `git mv` リネーム（単純移動・先頭行編集付き移動）でもファイル全体のシンボル・旧インポート元再現率 **`0% -> 100%`** を達成。
- **Diff 認識 `review_brief` と `public_api_guard`**：単一プロセス `git cat-file --batch` でメモリ内ベースラインを自動取得（最大 64 ファイル、非 Git／初回コミット前でも安全にフォールバック）し、正確な `SignatureChanged` / `Deleted` / `Renamed` 検出、残存呼び出し元・契約コンシューマ抽出、および `base_files` モードの `public_api_guard`（内部呼び出し元 `0` 件でも公開エクスポート削除・シグネチャ破壊を **`0% -> 100%`** 検知）を提供。頻出見逃しバグ 3 類型で **`100%` 再現率**、コメント／空白のみの変更で誤検知 **`0`**、既存ノイズ漏洩 **`0%`**。
- **義務認識最小テスト選択（`select_minimal_tests`）**：3 ホップ逆呼び出し追跡（`direct_call > transitive_call > profile_coverage > test_import > module_or_stem`）、テストファイルのインポート親和性、R11 の実 Diff `impact_between` 義務（削除呼び出し元、リネーム後の旧インポート元、言語横断 `routes.ts -> client.ts -> client.test.ts` 契約コンシューマ）を統合し、義務カバレッジと精密テスト再現率を **`0% -> 100%`** へ向上。
- **厳格な Git worktree 隔離とゼロ書き込み保証**：linked worktree は `cg_worktrees` のコンパクトスロットでベーススコープ上にオーバーレイされ、削除トゥームストーンは当該 worktree のみに閉じ、別 worktree や別プロジェクトへ一切漏れません。読み取り専用 Hook は `t3_strict_ro`（本物の SQLite `SHARED` ロック、`immutable=1` 不使用）、macOS 単一システムコール `O_NOFOLLOW_ANY`、fail-closed 20 バイト WAL ヘッダガードを備え、`open_readonly_offline + project_skeleton` は `0.205 ms` P50 / `0.389 ms` P95 と `< 5 ms` 予算を大きく下回ります。
- **明確な適用境界（構造検索 vs 概念的セマンティック検索）**：語彙・構造ベースの FTS5 はシンボル／識別子検索でファイル単位 Hit@5 **`100%`** に達する一方、純粋な概念的・言語横断クエリは設計上 FTS5 の範囲外です。オプションのセマンティックベクトル構成はデフォルト無効のオプトイン設計としています（詳細は [docs/VECTOR_HYBRID_ANALYSIS.md](docs/VECTOR_HYBRID_ANALYSIS.md) を参照）。

詳細な計測手法・フェーズ別推移・生データ表は [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md) を参照してください。

## ワークスペース構成とストレージ

- `crates/t3-core` — 100% Safe な基盤プリミティブ（`SafePathGuard`、`FlockGuard`、`VerifiedProjectIdentity`、`WorktreeContext`、`ro_vfs`、`sha256_hex`、`T3Error` / `T3Result`）。`unsafe` ゼロ。
- `crates/t3-rustgraph` — コードグラフエンジン本体：Tree-sitter 抽出、SQLite ストレージ、クエリおよびコンテキスト API。
- `crates/rustgraph-mcp` — `rustgraph` バイナリ：CLI および stdio MCP サーバー。

ストレージには `STRICT` SQLite テーブル（補助 12 テーブルは `WITHOUT ROWID`）、`DELETE` ジャーナル、インクリメンタル vacuum、`cg_worktrees` コンパクトスロット、FTS5 全文検索を採用しています。SQLite を直接読み取る外部ツールは [CHANGELOG.md](CHANGELOG.md) に記載されたスロット解決・`WITHOUT ROWID`・`rowid` 結合ガイドラインに従ってください。

## ドキュメント

- [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md) — ベンチマーク手法と実測結果。
- [docs/VECTOR_HYBRID_ANALYSIS.md](docs/VECTOR_HYBRID_ANALYSIS.md) — オプションのセマンティックベクトル分析（デフォルト無効）。
- [docs/T3_HUB_INTEGRATION.md](docs/T3_HUB_INTEGRATION.md) — ホスト組み込み契約とストレージパス仕様。
- [CHANGELOG.md](CHANGELOG.md) — リリースノートおよびスキーマ変更履歴。

## ライセンス

MIT License のもとで公開されています。詳細は [LICENSE](LICENSE) を参照してください。
