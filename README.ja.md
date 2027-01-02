<p align="center">
  <img src="assets/logo.svg" alt="RustGraph MCP Logo" width="108" height="108" />
</p>

# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.11.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.11.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

[English](README.md) | [简体中文](README.zh-CN.md) | **日本語** | [한국어](README.ko.md) | [Español](README.es.md)

大規模リポジトリで AI コーディングエージェントが闇雲な `grep` とファイル丸読みでトークン枠を溶かす問題を止めます。RustGraph は 100% safe Rust 製の単一バイナリなローカルコードグラフエンジン＆ MCP サーバーです（15 言語対応・通信ゼロ・テレメトリゼロ・厳格な Git worktree 分離）。

<p align="center"><img src="assets/benchmark-overview-en.png" alt="RustGraph v0.11.0 ベンチマーク概要：総トークン -49.2%、修正時間 -24.0%、深層レビュー適合率 88.9%、初回通過 24/24、シンボル検索 20.3倍高速化" width="100%" /></p>

## なぜ RustGraph なのか？

| 比較項目 | グラフなし（闇雲な `grep` / 全文読み込み） | RustGraph v0.11.0 導入後 |
|---|---|---|
| **バグ修正のトークン消費とレート制限** | ファイルを丸読み（総計 `12.80M` トークン、ネイティブ読み/検索 `228` 回）し、枠を消費して制限に抵触しやすい | 総トークン **`-49.2%`**（`6.51M`）、非キャッシュ入力 **`-36.1%`**（`0.73M`）、盲目的読み/検索 **`-82.5%`**（`40` 回）、48 実行調査でも **`-43.4%`** |
| **修正スピードと初回通過率** | ファイルを行き来する遅い反復（累計 `1,035 s`）で間接呼び出しを見落としやすい | **`-24.0%` 高速化**（`787 s`、初回インデックス込みでも **`-19.0%`**）＋ **`24/24` 初回通過**（オフライン回帰テスト `140/140` 緑）＋ 調査 P95 尾遅延 **`-43.2%`**（`260.9 s → 148.3 s`） |
| **クロスファイル呼び出し・影響範囲・差分レビュー** | 生 `grep` では再エクスポートや呼び出し連鎖、worktree 分離を取りこぼす | シンボル検索 **`26.4 ms`**、worktree 読み取り専用 Hook **`6.6 ms`**（`< 10 ms`、書き込み `0`；プロセス内 `0.20–0.24 ms`）、深層レビュー適合率 **`88.9%`**（ハイブリッド検証で素のレビュー比 **`+18.9pp`**、`1 FP` vs `3 FP`） |
| **フットプリント・言語・プライバシー** | Node/Python/Docker/ローカル LLM の重い常駐プロセス（配布 `209–336 MB`、RAM `2–3 GB`） | 単一 **`~30 MiB`** safe Rust バイナリ（主要 6 言語 `~10 MiB`）、常駐 MCP ピーク RAM **`46.6 MiB`**、コールド MCP 初回 **`25.2 ms`**、15 言語、通信・テレメトリ完全ゼロ |

## クイックインストール＆ 1 行 MCP 設定

### インストール

[GitHub Releases](https://github.com/kingmaozi/rustgraph/releases) から `macOS arm64` / `Linux x86_64` のビルド済みバイナリを取得し、`SHA256SUMS.txt` でチェックサムを確認します。

または Cargo でインストール（`rust-toolchain.toml` 固定の Rust `1.100.1` が必要）：

```bash
cargo install --git https://github.com/kingmaozi/rustgraph rustgraph-mcp
```

ソースから直接ビルドする場合：

```bash
git clone https://github.com/kingmaozi/rustgraph.git
cd rustgraph
cargo build --release -p rustgraph-mcp
./target/release/rustgraph --version
```

### 1 行 MCP クライアント設定

#### Claude Code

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

#### Codex CLI

`~/.codex/config.toml` に追加：

```toml
[mcp_servers.rustgraph]
command = "rustgraph"
args = ["mcp", "--root", "/path/to/repo"]
```

#### Cursor

プロジェクト単位の `.cursor/mcp.json` に追加：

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

#### Google Antigravity (AGY)

`~/.gemini/config/mcp_config.json` に追加（Antigravity App の **Plugins → Installed → MCP Servers → Copy Config File Path** からも確認できます）：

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

Antigravity CLI で `/mcp` を実行してサーバーの登録状態を確認・再読み込みできます。

#### Muse Code

1 コマンドで登録（既定は `~/.config/muse/settings.json`、`--project` で `<repo>/.mcp.json` に出力）：

```bash
# ユーザー全体 (~/.config/muse/settings.json)
muse mcp add rustgraph -- rustgraph mcp --root /path/to/repo

# プロジェクト単位 (<repo>/.mcp.json)
muse mcp add rustgraph --project -- rustgraph mcp --root /path/to/repo
```

#### 汎用 Stdio MCP クライアント

標準入出力対応の任意クライアントで共通形式を使用できます。保存先は `env.RUSTGRAPH_DATA_DIR` で固定可能です：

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

### 手元のリポジトリで 10 秒お試し

ベンチマーク数値はぜひご自身のリポジトリで確かめてください。次の 3 コマンドで実測時間・DB サイズ・差分レビュー出力を確認できます：

```bash
time rustgraph --root /path/to/your-repo index
rustgraph --root /path/to/your-repo status
rustgraph --root /path/to/your-repo review-brief --base HEAD --format markdown
```

データディレクトリの解決順：`--data-dir` → `RUSTGRAPH_DATA_DIR` → `$XDG_CACHE_HOME/rustgraph` → `$HOME/.cache/rustgraph`。`--readonly` を付けると同期書き込みを一切行わずにクエリのみ提供します。

## アーキテクチャ概要

```mermaid
flowchart LR
    S["15 言語（Tree-sitter + SQL DDL）"]
    DB["STRICT SQLite（schema_version=3）+ graph.csr.bin"]
    RO["ゼロ書き込み VFS（t3_strict_ro）＆ Git worktree 分離"]
    OUT["12 MCP ツール＆ CLI（既定は軽量 Markdown）"]
    S --> DB
    DB --> RO
    RO --> OUT
```

シンプルな 3-crate 構成の Cargo ワークスペースです：

- `crates/t3-core` — 100% safe な基盤プリミティブ（`#![forbid(unsafe_code)]`）：`SafePathGuard`、`FlockGuard`、`VerifiedProjectIdentity`、`WorktreeContext`、`ro_vfs`、`sha256_hex`、`T3Error` / `T3Result`。
- `crates/t3-rustgraph` — 15 言語コードグラフエンジン：Tree-sitter 抽出（Rust, TypeScript/TSX, JavaScript, Python, Go, SQL, Shell, Swift, C, C++, PowerShell, Java, Kotlin, Objective-C, Zig）、SQL DDL 解析、`STRICT` SQLite ストア、バイナリ CSR キャッシュ、有界コンテキスト生成。
- `crates/rustgraph-mcp` — 単一 `rustgraph` バイナリ（`#![forbid(unsafe_code)]`）：CLI および stdio JSON-RPC MCP サーバー。

ストレージは `STRICT` SQLite（`schema_version = 3`、`WITHOUT ROWID` 補助テーブル 12 個、`-wal`/`-shm` を残さない `DELETE` ジャーナル、`auto_vacuum = INCREMENTAL`）と、破棄可能な世代紐付けバイナリ CSR サイドカー（`graph.csr.bin`、安全な検証付きデコード・SQLite が常に正）を採用しています。常駐メモリ予算は `RUSTGRAPH_RESIDENT_BUDGET_MB`（既定 `64 MiB`、`16..=512 MiB`、管理プールバイト数であり RSS 上限ではありません）で調整できます。

## 12 個の MCP ツール＆ CLI リファレンス

### MCP ツール

stdio JSON-RPC（`initialize`、`tools/list`、`tools/call`）で 12 個の `rustgraph_*` ツールを提供します：

| ツール | 必須 | 任意 | 目的 |
|---|---|---|---|
| `rustgraph_status` | — | `sync`, `format` | インデックス統計 |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | モジュールとハブの要約 |
| `rustgraph_search` | `query` または `queries`（最大 8） | `lang`, `kind`, `limit`, `context_lines`（`0..10`）, `with_body`, `format` | シンボル/リテラル検索（1 スナップショットで最大 8 クエリ一括、低ファンアウト時は自動 ±5 行） |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | 呼び出し元を追跡 |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | 呼び出し先を追跡 |
| `rustgraph_impact` | `symbol` | `depth`, `format` | 影響を受けるシンボルとファイル |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | 影響範囲・兄弟要素・関連テスト |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `inline_snippets`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | 有界エビデンスパック（差分対応。既定で本文最大 4 件＋呼び出し元 1 件をインライン化、`inline_snippets:false` で無効化） |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes`（既定 `32768`）, `max_bytes_per_snippet`（既定 `16384`）, `format` | エビデンス抜粋の読み取り（複数一括可） |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes`（既定 `12288`、`<= 4 KB` は `4096`）, `inline_snippets`, `max_depth`, `max_tests`, `format` | 差分・行範囲向けブリーフ（`-old/+new` と前後 6 行の主要呼び出し元/ガード付き） |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | よく同時変更されるファイル |
| `rustgraph_select_tests` | 次のいずれか：`changed_files`, `changes`, `base_ref`, `include_diff=true` | `max_tests`, `format`（および追加の差分/ファイル指定） | 最小テスト計画（差分義務カバレッジ含む） |

12 ツールすべて既定で**軽量 Markdown** を返します（JSON 比で合計 **`-55.07%`** 削減。構造化 JSON が必要な場合は `"format": "json"` を指定。CLI の `status`/`index`/`hook` はスクリプト互換のため既定 JSON）。柔軟な引数エイリアス（`relPath`/`path`、`files`/`paths`、`target`、短縮 `changes[]`）と `fileSha` 不要の `"path:42"` / `"path:L10-L40"` リアルタイム読み取りに対応し、ワークスペース外の `projectRoot` は **100% 拒否**します。

### CLI リファレンス

```text
rustgraph [--readonly] [--root DIR] [--data-dir DIR] COMMAND
  mcp [--readonly]
  index | status [--format json|markdown] | hook [--prompt TEXT]
  skeleton [--max-modules N] [--max-hubs N] [--format markdown|json]
  search QUERY... [--context N] [--with-body] [--lang LANG] [--kind KIND] [--limit N] [--format markdown|json]
  callers SYMBOL | callees SYMBOL [--depth N] [--limit N] [--format markdown|json]
  impact SYMBOL [--depth N] [--format markdown|json]
  blast-siblings --target T... [--depth N] [--max-siblings N] [--max-tests N] [--format markdown|json]
  cochange-peers --path P... [--limit N] [--format markdown|json]
  context-pack [--snippets | --no-snippets] [--diff] [--base REF] [--changes-json JSON] [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--snippets | --no-snippets] [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--diff] [--base REF] [--changes-json JSON] [--file F]... [--max-tests N] [--format markdown|json]
  read-evidence <REF>... [--ref REF]... [--max-bytes N] [--max-per-snippet N] [--format markdown|json]
  --version, -V | --help, -h
```

よく使う例：

```bash
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
rustgraph context-pack --diff --budget 4096 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --diff --max-tests 10 --format markdown
rustgraph read-evidence src/lib.rs:10-40 src/main.rs:1-20 --format markdown
RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly
```

## 実測ベンチマーク＆ 12 リリースの進化

すべての数値は **Apple Silicon (macOS) Release ビルド**で外れ値除外なしに計測しています。**プロセス内 CSR**（`µs`）、**常駐 stdio MCP**（`ms`）、**コールド起動 CLI**（`ms`）の 3 階層は混在させず明確に分離して報告します。

### 1. 実リポジトリ AI バグ修正＆調査ペアベンチマーク（v0.11.0 vs. グラフなし）

**4 種類のコーディングエージェントによる 72 ペア実行**（バグ修正 `24` 回：実バグ `6` 件 × `4` エージェント ＋ バグ調査/監査 `48` 回、深層複数ファイルレビュー `12` 回を含む）：

| 指標 | グラフなしベースライン | RustGraph v0.11.0 あり | 効果 |
|---|---:|---:|---|
| **バグ修正の初回通過率（24 ペア）** | ベースライン（グラフなし） | **`24/24`**（オフライン回帰テスト `140/140` 通過） | 初回で安定通過 |
| **バグ修正 総トークン（24 回厳格）** | `12.80M` | **`6.51M`** | **`-49.2%`**（7 世代最良、`v0.10.0` 比 **`-5.4%`**、完全課金 18 実行サブセット **`-48.7%`**、`v0.10.0` 比 **`-15.1%`**） |
| **バグ修正 非キャッシュ入力トークン（24 回厳格）** | `1.14M` | **`0.73M`** | **`-36.1%`** |
| **バグ修正 累計所要時間（24 回厳格）** | `1,035 s` | **`787 s`** | **`-24.0%`**（初回インデックス込でも **`-19.0%`**） |
| **盲目的ネイティブ読込 / grep 回数（24 回厳格）** | `228` | **`40`** | **`-82.5%`** |
| **バグ調査＆監査（48 回厳格）** | `57.56M` / P95 `260.9 s` | **`32.56M`** / P95 **`148.3 s`** | トークン **`-43.4%`**（`v0.10.0` 比 **`-19.0%`**）、非キャッシュ入力 **`-21.1%`**、累計時間 **`-11.1%`** / P95 尾遅延 **`-43.2%`** |
| **深層複数ファイルレビュー（12 回ハイブリッド）** | `70.0%`（`7 TP / 3 FP`）、厳密行 `21/56`、`32.81M` トークン | **`88.9%`**（`8 TP / 1 FP`）、厳密行 **`23/56`**、**`30.90M`** トークン | 適合率 **`+18.9pp`**、FP **`-67%`**、加重再現率 **`30.0%`**（**`+4.6pp`**）、トークン **`-5.8%`** |
| **タスク別ルーティング（72 回）** | 48 回監査適合率 `91.4%`（`74 TP / 7 FP`） | 48 回監査適合率 **`93.5%`**（`72 TP / 5 FP`） | 48 回適合率 **`+2.2pp`**、72 回合算総トークン **`-18.6%`**（厳格のみ **`-44.5%`**） |

> **トレードオフの明示：** ネイティブ読み戻しなしの厳格モードでは、上流の早期リターンガードや `HEAD~1` ベースライン文脈が欠落するため深層複数ファイルレビュー適合率は `50.0%`（`6 TP / 6 FP`）となりますが、推奨ハイブリッド検証（グラフ座標＋ネイティブソースのガード/ベースライン確認）により **`88.9%`（`8 TP / 1 FP`）** へ向上します。厳格 48 実行の全サンプル通過数は `31/48`（完全課金 36 実行サブセット `25/36` でベースラインと同等）、外れ値除外なしです。

### 2. 12 リリース同一ホスト進化（v0.1.0 → v0.11.0）

同一ホスト（**771 ファイルの Rust+TS 実リポジトリ**、外れ値除外なし）：

| ワークロード（771 ファイル Rust+TS） | v0.1.0 | v0.11.0 | 改善幅 |
|---|---:|---:|---|
| **単一語シンボル検索** | `536.2 ms` | **`26.4 ms`** | **`20.3×`** |
| **コールド MCP 初回クエリ** | `415.9 ms` | **`25.2 ms`** | **`16.5×`**（**`15.3×+`**） |
| **4 語バッチ検索** | `1,890 ms` | **`170.6 ms`** | **`11.1×`** |
| **リンク worktree 混合 Hook** | `38.6 ms` | **`6.6 ms`** | **`5.8×`**（`v0.9.0` `62.3 ms` 比 **`9.4×`**、`< 10 ms · 0 書込`） |
| **常駐 MCP ピークメモリ（RSS）** | `106.5 MiB` | **`46.6 MiB`** | **`-56%`**（**`2.3×`**） |
| **抽出シンボル数** | `18,897` | **`29,043`** | **`+53.7%`** |
| **厳格読み取り専用ゼロ書き込み安全** | — / 検証済み | **`100%`（`0` 書込）** | **`0` サイドカー** |

> **トレードオフの明示：** バイナリ CSR サイドカーを持たず抽出次元が少なかった `v0.1.0` と比べると、コールドインデックスや単一ファイル増分には容量・構築時間の明確なトレードオフがあります。一方で `v0.11.0` のコールド構築は `v0.7.0` より高速で、単一ファイル増分は `v0.10.0` 比 **`-3.0%`**（`299.0 → 290.1 ms`）短縮されています。

### 3. 主流コードグラフツールとの同条件比較

同一の **598 ファイル多言語モノレポ**（インデックス対象 521 ファイル / 約 12.5k シンボル / 約 78.7k エッジ）および **35 問 6 言語ゴールドベンチマーク**：

| 指標 | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **コールドインデックス時間** | **`0.93 s`**（`16.5×` / `3.5×` / `284×` 高速） | `15.31 s` | `3.29 s` | `263.8 s` |
| **単一ファイル増分更新** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **No-op 同期** | **`5–13 ms`**（報告 / 実時間） | `371 ms` | `701 ms` | `235.1 s` |
| **ディスク上インデックスサイズ** | **`35.4 MB`** | `124.5 MB`（`3.5×`） | `208.5 MB`（`5.9×`） | `256.9 MB`（`7.3×`） |
| **ピーク OS RSS** | **`112.3 MB`**（CSR `11.0 MiB`、常駐 MCP `~143–149 MiB`） | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **配布サイズ** | **`~30 MiB`**（15 言語）/ **`~10 MiB`**（6 言語） | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **`search` P50**（CSR / MCP / コールド CLI）² | **`4.63 µs`** / **`0.30 ms`** / **`9.5 ms`** | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50**（CSR / MCP / コールド CLI）² | **`23.7 µs`** / **`0.26 ms`** / **`18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50**（CSR / MCP / コールド CLI）² | **`36.2 µs`** / **`0.27 ms`** / **`22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **RO Hook / MCP コールド起動** | **`0.20–0.24 ms`** RO（ゼロ書込）/ **`3.47 ms`** MCP P50 | — | — | — |
| **35 問 6 言語ゴールド F1** | **`0.8837`** raw / **`0.9548`**（`--lang`, `97.94%` R） | `0.5281` | `0.4904` | `0.2987` |

1. 局所関数本体の編集は `31.1 ms`、15 言語検証では報告 `58 ms` / 実時間 `66.0 ms`（新規孤立関数追加は `69.9 ms`）。
2. 3 階層は厳密に分離：**プロセス内 CSR** = ロード済みプロセス内の参照 P50（コールド CLI ではない）、**MCP** = 常駐 stdio MCP E2E P50、**コールド CLI** = 新規サブプロセス実時間 P50（外部 CLI ツールと同条件）。
3. `codebase-memory-mcp` はバックグラウンドデーモンを使用するため、`/usr/bin/time -l` は CLI ランチャーのみを計測しデーモンの RSS を含みません。

### 4. v0.11.0 vs. v0.10.0 同一ホスト エンジン非退行 A/B

匿名コーパス（`Small-Rust`、`Large-RustTS`、`Corpus503`、すべて `schema_version = 3`、外れ値除外なし）での直列交互 A/B（`v0.10.0` vs. `v0.11.0`）：

| ワークロード | v0.10.0 | v0.11.0 | 改善結果 |
|---|---:|---:|---|
| `Corpus503` `8000 B` `context_pack_v3 → read_evidence`（10q） | `10/10`（`4/4 [ok]`） | `10/10`（`4/4 [ok]`） | `>=4 refs`、`4/4 [ok]` |
| `Large-RustTS` `hook-mixed`（n=20） | P50 `6.78` / P95 `8.00 ms` | P50 `6.49` / P95 `7.45 ms`（最終 `6.63 / 7.23 ms`） | P50 `-4.3%` / P95 `-6.9%`、誤認 `0/20` |
| `Corpus503` `hook` miss（n=20） | P50 `5.70 ms` | P50 `5.86 ms`（最終検証） | `+20 ms` 退行ゼロ |
| 複合識別子のクロスフィールド再現 | `0` 件 | `1` 件 | `0 → 1`、誤認ガード `0/20` |
| `Large-RustTS` 単一ファイル増分 `index`（n=7） | P50 `299.0 ms` | P50 `290.1 ms` | `-3.0%`（`indexedFiles == 1`） |
| コールド RO MCP 初回クエリ（n=7） | P50 `25.3 ms`（RAM `46.6 MiB`） | P50 `25.2 ms`（RAM `46.6 MiB`） | `-0.4%`、RAM 退行ゼロ |
| `review-brief` 差分ペイロード | `10,381 B` / `8,839 B` | `8,165 B` / `6,150 B` | `-21.4%`〜`-30.4%` ＋ チェックリスト＆`|>` ガード |
| `search` 既定自動窓ペイロード | `1,447 B` | `854 B` | `-41.0%` ＋ 省略注意書き |
| `--readonly` 全ツリー SHA-256 ゼロ書込検証 | `100%` PASS（`0` 書込） | `100%` PASS（`0` 書込） | `100%` PASS（`0` サイドカー） |

開示事項：(1) ネイティブ読み戻しなしの厳格モードでは深層複数ファイルレビュー適合率は `50.0%`（`6 TP / 6 FP`）、推奨ハイブリッド検証（グラフ座標＋ガード/ベースライン確認）では **`88.9%`（`8 TP / 1 FP`）** です。(2) 厳格 48 実行の全サンプル通過数は `31/48`（完全課金 36 実行 `25/36` でベースラインと同等）、外れ値除外なしです。(3) `schema_version = 3`、`t3-rustgraph` `0.1.0` ABI、12 MCP ツール、`unsafe` 追加 `0`、ゼロ書き込み読み取り専用保証は維持されています。

<details>
<summary>リポジトリ内の再現可能な回帰テストフィクスチャ（14 スイート）</summary>

- [crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs) — Wave 2 4 言語 44 ケースのクロスファイル呼び出し＆ worktree Hook
- [crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs) — `git mv` ファイル丸ごとリネーム・`public_api_guard`・差分義務
- [crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs) — Node/Python 標準ライブラリの安全枝刈りと Rust ワークスペース別名/バリアント精度
- [crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs) — 独自 `Result`/`Option` エイリアスと分割 `impl` レシーバ
- [crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs) — クレート間シグネチャと `.rmeta`/`build.rs` 静的監査
- [crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs) — マルチ worktree 重複排除（`cg_wt_shares`）と `cg_edges` 軽量化
- [crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs) — `type_ref`・`rpc_dispatch`・インライン SQL DDL 精度
- [crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs) — 同一世代ヘルスキャッシュ・増分高速化・本番コード優先呼び出し元
- [crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs](crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs) — 軽量 Markdown フォーマッタ・リアルタイム `read_evidence`・柔軟エイリアス・`review_brief`
- [crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs) — 4 言語フィールド索引・値参照・複数行呼び出し・`select_tests`・`1/N` 同時変更減衰
- [crates/t3-rustgraph/tests/v011_pack_budget.rs](crates/t3-rustgraph/tests/v011_pack_budget.rs) — コンパクト予算での `context_pack_v3 → read_evidence` 可読 `evidence_refs` 保持
- [crates/t3-rustgraph/tests/v011_review_brief.rs](crates/t3-rustgraph/tests/v011_review_brief.rs) — 差分凡例・3 ステップ検証チェックリスト・`review-brief` 軽量化
- [crates/t3-rustgraph/tests/v011_compound_recall.rs](crates/t3-rustgraph/tests/v011_compound_recall.rs) — 索引サブトークン交差による複合語クロスフィールド再現と誤認ガード
- [crates/rustgraph-mcp/tests/v011_search_and_callers.rs](crates/rustgraph-mcp/tests/v011_search_and_callers.rs) — `search` 既定自動窓の省略注意書きと `callers(<=8)` 1-hop `|>` ガード窓

</details>

## 設計上の境界：Tree-sitter と LSP

RustGraph は **静的な Tree-sitter AST ＋ import/レシーバ/型事実のヒューリスティック解析器であり、完全なコンパイラや LSP ではありません**。自身の 3-crate Rust リポジトリ（74 ファイル）における静的 `calls` 解決率は **`55.18%`**（`4,716 / 8,547`、グラフ全体では **`64.54%` → `67.89%`**）です。外部クレート・動的ディスパッチ・マクロ展開を末尾名で推測して偽の呼び出し元を作るより、未解決のまま残す設計を徹底しています。

| RustGraph が解決すること | RustGraph があえて推測しないこと（コンパイラ / LSP に委譲） |
|---|---|
| ビルドやウォームアップ不要で 15 言語をミリ秒単位でクロス言語インデックス化 | 外部クレート・サードパーティパッケージ・複雑なジェネリクス/トレイト境界の完全な型推論 |
| 厳格な Git リンク worktree 重ね合わせ分離と `< 10 ms`（`6.6 ms`）ゼロ書き込み読み取り専用 Hook | 手続き/宣言マクロ展開およびコンパイル時コード生成 |
| import・再エクスポート・別名・レシーバに基づく呼び出し/影響グラフ、有界コンテキストパック、差分対応 `review_brief`（既定 `12 KiB`）、最小テスト提案 | 動的ディスパッチ/リフレクション先、無関係なモジュール間の末尾名推測、`cargo check` / `tsc` / `go vet` / LSP の代替 |

## ドキュメント＆ライセンス

- [CHANGELOG.md](CHANGELOG.md) — リリースノート・バージョン別実測比較・スキーマ情報
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — リリースゲートとバージョン契約
- [LICENSE](LICENSE) — MIT ライセンス
