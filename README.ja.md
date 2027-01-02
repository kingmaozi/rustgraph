<p align="center">
  <img src="assets/logo.svg" alt="RustGraph MCP Logo" width="112" height="112" />
</p>

# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.10.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.10.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

[English](README.md) | [简体中文](README.zh-CN.md) | **日本語** | [한국어](README.ko.md) | [Español](README.es.md)

単一バイナリ・100% Safe Rust 製コードグラフエンジン＆MCP サーバー。高速なシンボル検索、呼び出し追跡、影響範囲分析、精密テスト選択、有界エージェントコンテキストパックを提供し、ネットワーク通信ゼロ・テレメトリゼロ・厳格な Git worktree オーバーレイ隔離を実現します。

## 主な特長

- **v0.10.0: L1 遅延再束縛、CSR/PageRank 高速化、P4 ゼロ再読込ハンドオフ、L2a 遅延解決インデックスと公開エンジニアリング憲章**：`hook-mixed` は `59.48 -> 7.68 ms`（`-87.1%` / `7.75×` 対 `v0.9.0`）、`impact(depth=3)` Store RO P95 は `-17.7% / -18.9%`、単一ファイル増分は `-34.0% / -33.6% / -27.8% / -9.3%`、P4 常駐 MCP コメント行 `edit → search` は `427.6 -> 258.3 ms`（`-39.6%`）、4 語バッチ検索は `-17.6%`（`Large-RustTS`）に短縮しました。公開 `.t3/` 憲章・スキルと G2 全サフィックス検査を追加し、`.t3/goals.json` の長期目標 3 項目の残余（`277.0 / 212.6 / 258.3 ms` 対 `220 / 180 / 250 ms`）と `hook-bare` の macOS プロセス起動終了下限（`~4.3–4.8 ms`）を率直に開示します。詳細は第 5 節を参照してください。

- **v0.9.0: プレーン INSERT 優先のシンボル書込み、JS/TS の到達不能な宣言走査回避、前面読み込み解析スケジューリング**：`cg_symbols` はまず通常の `INSERT` を試行し、一意性競合時のみ `INSERT OR REPLACE` にフォールバックします（インデックスと外部キーは保持。制御実験のシンボル書込みループは `825.1 -> 119.8 ms`）。3 リポジトリのコールド構築 P50（対 v0.8.1）：Large-RustTS `-25.44%`（`4746.014 -> 3538.747 ms`、P95 `-34.43%`）、Large-Polyglot `-16.18%`（`1622.075 -> 1359.704 ms`）、Small-Rust `-9.04%`（`350.873 -> 319.167 ms`）。linked worktree のベア Hook は `25.056 -> 5.267 ms`（`4.76×`、`-78.98%`）まで改善しましたが依然 `5 ms` 超です。Large-RustTS の単一ファイル増分は `+0.716 ms`（`+0.16%`）の後退を開示します。詳細は [CHANGELOG.md](CHANGELOG.md)（v0.9.0 節）を参照してください。

- **v0.8.1: 緊い予算のエビデンス連鎖を復旧、単一 ASCII ミス時の全走査を回避**: 複数識別子の正確アンカーは識別子の順序でラウンドロビンに配分され、`fit()` はコンパクトな予算下でもエビデンス参照を保持するため、`context_pack_v3 -> read_evidence` 連鎖が `8,000 B` で復旧しました。単一 ASCII 識別子は正確 SQL・FTS5・分割トークン FTS5 で解決した後に全走査を省略するため、中置・コメントのみ・フィールド横断の部分一致でしか当たらない結果は失われる可能性があります（非 ASCII・複数語・パスのクエリはハイブリッド検索を維持）。実測トレードオフは [CHANGELOG.md](CHANGELOG.md) の v0.8.1 節で開示します。

- **v0.8.0（R21–R29）：コールドインデックス高速化、バイナリ CSR スナップショットキャッシュ、リテラル／本文エビデンスとバッチ検索**：79 ファイル Rust リポジトリでコールド `index` P50 `-43.8%`（`602.38 -> 338.24 ms`）、455 ファイル多言語リポジトリで `-41.3%`（`3036.1 -> 1783.0 ms`）。645 ファイル Rust+TS linked worktree は P50 耗時 `+3.3%`／P95 `-14.8%` として正直に開示し、単一変更への厳密な帰属は主張しません。8 クエリまで共有スナップショットでバッチ検索でき、4 回のプロセス起動を 1 回に置換します：大規模リポジトリの 4 語検索 P50 `1690.7 -> 307.77 ms`（`5.49×`、平均 `1671.90 -> 306.48 ms`）。`context-pack`／`review-brief` は既定で最大 4 本文をインライン化し（`--no-snippets`／`"inline_snippets": false` で無効化；`review-brief` の既定予算は `12 KiB`、`--budget 4096` で `<= 4 KB` に戻せます）、`read-evidence` の既定はスニペット毎 `16 KiB`・合計 `32 KiB`、`search --context 0..10` は ±N 行ウィンドウを追加し（低ファンアウト時は自動 ±5 行、`--context 0` で無効化）、Markdown エビデンスは行毎に `{n}|` 番号付きです。常駐スナップショットには世代束縛付きの使い捨てバイナリ CSR サイドカー（`graph.csr.bin`、純粋安全な検査付きデコード。SQLite が正であり不一致時は SQLite にフォールバック——ゼロコピーはスナップショット内の文字列プール／`u32` レコード参照のみで、ファイルデコード自体は含まれません）を追加しました。`RUSTGRAPH_RESIDENT_BUDGET_MB` で管理常駐プールを調整できます（既定 `64 MiB`、`16..=512 MiB` にクランプ。プロセス RSS のハードリミットではありません）。

- **高速インデックス＆厳格な 3 階層レイテンシ表記（完全同一条件 apples-to-apples）**：同一の 598 ファイル・マルチ言語モノレポでコールドインデックス `0.93 s` vs `15.31 s`（`colbymchenry/codegraph`）／`3.29 s`（`codebase-memory-mcp`）／`263.8 s`（`CodeGraphContext`）、単一ファイル増分同期 `31–66 ms` vs `726–3,532 ms`（`CodeGraphContext` は `242.4 s`）、変更なし（No-op）同期 `5–13 ms`。クエリ遅延は 3 階層を厳格に分離表記：**プロセス内常駐 CSR テーブル参照 `4.63–36.2 µs`（コールドプロセス CLI ではない）**、永続 stdio MCP P50 `0.26–0.30 ms`、新規 CLI サブプロセス P50 `9.5–22.0 ms`（外部 CLI と完全同条件）、MCP コールド起動 P50 `3.47 ms`、ゼロ書き込み読み取り専用 Hook オープン P50 `0.20–0.24 ms`。
- **極小のバイナリ・ディスク・メモリ占有量（完全同一条件 apples-to-apples）**：全 15 言語対応の単一 Rust バイナリが `~30 MiB`（`t3-rustgraph` の feature 絞り込みで主要 6 言語なら `~10 MiB`）vs `209–336 MB`（Node/Python/常駐デーモン型ツールより `7×–11×` 軽量、Node.js・Python・Docker・ローカル LLM/埋め込みランタイム不要）。同一 598 ファイルリポジトリで SQLite インデックスは `35.4 MB`（436–598 ファイル規模で `31–50 MiB`）vs `124.5–256.9 MB`（`3.5×–7.3×` 省容量）、コールドインデックス時ピーク RSS は `112.3 MB`（`74–114 MiB` 帯、常駐 CSR スナップショット `11.0–12.6 MiB`、さらに R13 `PackedIndex` により `build_resident_snapshot` を `-25.3% ~ -41.8%` 短縮・管理常駐メモリを `-11.55% ~ -15.08%` 削減、永続 MCP 定常 `~143–149 MiB`）vs `2,099–3,061 MB`（`14×–27×` 省メモリ）、さらに複数リポジトリ共通のハード `64 MiB` LRU プール上限（`RUSTGRAPH_RESIDENT_BUDGET_MB` で `16..=512 MiB` 設定可）を備えます。
- **有界エージェントコンテキストとフォーマット圧縮（ファイル全体／全量 Diff の盲目読み込み比較）**：ファイル全体や全量 Diff の盲目的な読み込みを `-78%` ～ `-99.7%` 削減（例：`-99.71%` は**エージェントが 42 個の完全なソースファイルを盲目的に読み込む場合との比較**であり、手動 `ripgrep` との比較ではありません）。グラフ順位付けされた有界パック（`context_pack`、`blast_siblings`、`impact_diff`、`review_brief`（既定 `12 KiB`））に加え、**v0.6.0（R19 `345a38f`）では全 12 MCP ツールのデフォルト出力をコンパクト Markdown へ移行**（`v0.5.0` との 2 リポジトリ直接 Release A/B で全 11 クエリツールの合計ペイロード＆推定トークンを **`-55.07%`** 削減：自リポジトリ `-56.2%`／400 ファイル `poly400` `-48.7%`、意味保持率 `99.86%`；JSON が必要な場合は `"format": "json"` を明示指定、CLI の `status`/`index`/`hook` はスクリプト互換のためデフォルト JSON を維持）、`fileSha` 省略・`"path:start-end"` 短縮記法対応のゼロ摩擦ライブ `read_evidence`＆新規 `rustgraph read-evidence` CLI、寛容な MCP パラメータエイリアス（`0/10 -> 10/10` 受理しつつワークスペース外 `projectRoot` は `100%` 厳格拒否）、および `review_brief`（既定 `12 KiB`） のゼロ劣化優先切り詰め＋重複 `ContractConsumerUpdate` 集約（`×13 refs`、`2 KB` でも P0 破壊的 API と未変更直接呼び出し元を `100%` 保持）を提供。単一の Diff 認識 `context_pack(include_diff=true)` は 3 ツール連鎖と比べてバイト数をさらに `-63.7%`、P50 レイテンシを `-52.4%` 削減し、トークンスパイクとツール呼び出し急増を抑制します。
- **15 言語静的解析、実リポジトリの率直な解決率、再現可能な回帰フィクスチャ**：15 言語の Tree-sitter 抽出（Rust、TypeScript/TSX、JavaScript、Python、Go、SQL、Shell、Swift、C、C++、PowerShell、Java、Kotlin、Objective-C、Zig）＋決定的 SQL DDL（8 通りのオプション feature 組み合わせ、デフォルト `lang-all`）。`RustGraph` 自身の 3-crate Rust リポジトリ（v0.4.0、R17 `5d72341`、direct Release A/B 実測）における `calls` エッジの静的解決率は **`55.18%`**（74 インデックスファイル、direct Release A/B `54.94% -> 55.18%`、`4,716 / 8,547`）で、安全な Rust/JS/TS/Python/Go 標準ライブラリ枝刈りを備えます。6 言語 35 問ゴールドベンチマークは F1 `0.8837`（`--lang` 指定時 `0.9548`、再現率 `97.94%`）。リポジトリ内の公開統制回帰フィクスチャでは、Wave 2 の 4 言語 44 ケース・クロスファイル呼び出しで再現率 `100.0%`・誤検知 `0`（[r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)）、`git cat-file --batch` メモリ内ベースラインによる `public_api_guard`（`0% -> 100%`）・`git mv` ファイル全体リネーム（`0% -> 100%`）・コメントのみ変更の誤検知 `0`（[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)）、R12 の Node/Python 標準ライブラリ安全な枝刈り＆Rust workspace エイリアス／列挙バリアント精度（[r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)）、および義務認識 3 ホップ `select_minimal_tests`（フィクスチャ再現率 `0% -> 100%`）を検証しています。 v0.4.0 の直接 Release A/B（実リポジトリ、固定 `5d72341` スナップショット、74 インデックスファイル）では `type_ref` が `87.69%`（`62.30% -> 87.69%`）、`sql_table` が `89.70%`（インライン `CREATE TABLE/VIEW` DDL、偽シンボル `0`）、全体解決率が `64.54%`（`52.80% -> 64.54%`）に達します。別途、統制済み言語横断回帰フィクスチャ（[r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)）では、2～3 セグメントの `rpc_dispatch` アクションが `7/7`（`100%`、自己ループ `0`、誤検知 `0`）でバインドされます。
  - R14 カスタム `Result`/`Option` ラッパーエイリアス＆分割 `impl` レシーバー精度フィクスチャ：[r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs)
  - R15 crate 横断シグネチャ＆`.rmeta`/`build.rs` 静的監査フィクスチャ：[r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs)
  - R16 複数 worktree 重複排除＆`cg_edges` スリミング・フィクスチャ：[r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)
  - R17 `type_ref`/`rpc_dispatch`/インライン SQL 精度フィクスチャ：[r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)
  - R18 遅延ヘルスキャッシュ・linked-worktree 増分高速化＆crate 横断エイリアス／本番優先 callers フィクスチャ：[r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)
  - R19 コアのコンパクト Markdown フォーマッタ、ライブ `read_evidence`、寛容な MCP 引数＆ゼロ劣化 `review_brief` フィクスチャ：[r19_core_markdown_and_ergonomics.rs](crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs)
  - R20 4 言語 struct/interface/enum フィールド索引、ガードフィールド追跡、Rust/JS/ESM 値参照＆複数行呼び出し地点、強化 `select_tests`＆`1/N` `cochange_peers` 減衰フィクスチャ：[r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)
- **100% Safe Rust と厳格な Git Worktree 隔離**：`rustgraph-mcp` と `t3-core` で `#![forbid(unsafe_code)]` を強制。`STRICT` SQLite（`schema_version = 3`、12 の補助テーブルに `WITHOUT ROWID`、`DELETE` ジャーナルで `-wal`/`-shm` 残留ゼロ、`auto_vacuum = INCREMENTAL`）、ゼロ書き込み読み取り専用 VFS（`t3_strict_ro`）と fail-closed WAL ヘッダ保護により、linked worktree はベーススコープ上に厳格にオーバーレイされ相互汚染を防ぎます。 v0.4.0 の複数 worktree 重複排除（R16 `e474aba`）は `cg_wt_shares`＋不変の `s<N>` スロットで 4-worktree DB を `-51.1% ～ -53.0%` 縮小し（`cg_edges` `-58.3% ～ -78.9%`、freelist `0` ページ、`wt4` Resident スナップショット `-37.5%`）、`Store == Resident` は完全一致します。R14（`0d7a18c`）はカスタム `Result`/`Option` ラッパーエイリアスと分割 `impl` レシーバーを解決し、R15（`1c5b159`）は crate 横断の単一行被呼び出しシグネチャ（`context_pack_v3` と `review_brief`（既定 `12 KiB`） で `0% -> 100%`）と `.rmeta` ファンアウト／`build.rs` 静的監査を追加します。 直接 Release A/B 実測（400 ファイル多言語 4-worktree オーバーレイ、N=20 交替、`v0.3.0` vs `v0.4.0`）：`graph.sqlite` は `-21.54%` 縮小（`10.14 -> 7.95 MiB`、`cg_symbols -43.68%`、`cg_files -44.20%`、カバレッジ低下なし・視点あたり `+133` エッジ）、ホットクエリはノイズ内拮抗（Mean の絶対変化 `<= 2.02%`／トレードオフ：`wt3` 単一ファイル増分インデックス P50 `+41.6%`）。 その重複排除レイアウトの上で、**v0.5.0（R18 `029958d`、`v0.4.0` との直接 Release A/B）**は `s1` 共有スロット稼働時（`cg_wt_shares = 1,080`、視点あたり 417 ファイル）の `wt3` 単一ファイル増分 P50 を全シナリオで **`-22.72% ～ -34.97%`** 短縮し（`AS1 124.04 -> 80.66 ms` / `1.54×`、`AS2 -25.63%`、`AS3a -28.15%`、`AS3b -22.72%`、`freelist_count = 0`、カバレッジ低下ゼロ）、`large_1200`（1,200 ファイル／997 `module_deps`）の同一世代ヘルス熱クエリを **`268.10×`**（`bloat_signals` `1,083.7 -> 4.042 µs`）・**`136.30×`**（`detect_cycles` `522.6 -> 3.834 µs`、Resident ホット `0.542 / 0.125 µs`、`Store == Resident`、厳格なゼロ書き込み；正直なトレードオフ：初回コールド `430 / 385 µs`、`managed_bytes +0.29%–0.36%`、4 エッジ小規模下限 `1.90×`）高速化し、`callers("review_brief", 1, 15)` の本番呼び出し元再現率を **`0% -> 100%`**（`tools.rs:557` 厳格 Rank #1、自リポジトリ `calls +4` / `ALL +8` で `64.56%`、コールドインデックス P50 `-3.21%`・P95 外れ値 1 回 `519.96 ms`、RO Hook `60/60` 厳格ゼロ書き込み）へ引き上げました。

## エンジニアリング上の境界：Tree-sitter vs LSP（解くこと／意図的に推測しないこと）

**RustGraph は静的な Tree-sitter AST ＋インポート／レシーバ／型ファクトのヒューリスティック解決エンジンであり、完全なコンパイラや LSP（`rust-analyzer` / `tsc` / `gopls`）ではありません。** 私たちはこの境界を先頭に明示します：

- **まず実リポジトリの静的解決率を提示（`55.18%`）**：`RustGraph` 自身の 3-crate Rust リポジトリ（v0.4.0、R17 `5d72341` 実測、direct Release A/B）における `calls` エッジの静的解決率は **`55.18%`**（74 インデックスファイル、`4,716 / 8,547`、R12 `91772e6` の歴史実測は `54.86%` = `4,082 / 7,441`）です。残りの約 `45%` は外部サードパーティ crate、動的ディスパッチ／trait オブジェクト、マクロ展開、または型注釈のないクロージャに由来します。**RustGraph の設計原則は「末尾名の当て推量で偽の呼び出し元を作るより、未解決のまま残す」ことです。** R12（`91772e6`）でも、Node（`node:*`／組み込みモジュール）および Python 標準ライブラリの安全なノイズ枝刈りはローカル束縛のシャドーイング・相対インポート・ワイルドカード名前空間を厳密に保持し、Rust workspace の型エイリアスや列挙タプルバリアントは型／インポート証拠が欠ける場合に語彙フォールバックを拒否します。 v0.4.0（R17 `5d72341`）では全体解決率が `64.54%`（`52.80% -> 64.54%`、`+11.74 pp`）へ上昇し、CLI 読み取り専用 `hook` は拮抗（N=30 P50 `3.66 ms -> 3.77 ms`、厳格なゼロ書き込み／インプロセス RO Hook P50 `58.9 µs` / P95 `68.7 µs`）、コールドインデックスには正直なトレードオフがあります（N=10 P50 `296.15 ms -> 363.54 ms`、`+22.8%`、追加の複合エッジ展開分）。
- **「統制された回帰フィクスチャ」と「任意の実本番コードベース」の明確な区別**：本 README に記載された `100.0%` 再現率や誤検知 `0` の数値は、すべて**リポジトリ内で公開・再現可能な統制回帰フィクスチャ上の結果**であり、任意の本番コード全体に対する一律 `100%` 再現率や絶対 `0` 誤検知を保証するものではありません：
  - Wave 2・4 言語 44 ケース・クロスファイル呼び出しフィクスチャ：[r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)
  - R11 `git mv` ファイル全体リネーム＆`public_api_guard` フィクスチャ：[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)
  - R12 Node/Python 標準ライブラリ安全な枝刈り＆Rust workspace エイリアス／バリアント精度フィクスチャ：[r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)
- **コンパイラ／LSP との補完関係**：

| RustGraph が解決すること | RustGraph が意図的に推測しないこと（コンパイラ／LSP に委ねる） |
|---|---|
| ビルド不要・ウォームアップ不要の 15 言語ミリ秒級クロス言語インデックス | サードパーティ crate や外部パッケージを跨ぐ完全な型推論・複雑なジェネリクス／trait 制約解決 |
| 厳格な Git linked-worktree オーバーレイ隔離と `< 5 ms` ゼロ書き込み読み取り専用 Hook | 手続きマクロ／宣言マクロ展開やコンパイル時コード生成 |
| インポート／再エクスポート／エイリアス／レシーバに基づく呼び出し・影響グラフ、有界コンテキストパック、Diff 認識 `review_brief`（既定 `12 KiB`）、最小テスト候補 | 動的ディスパッチ／実行時リフレクション先、無関係モジュール間の裸の末尾名推測、あるいは `cargo check` / `tsc` / `go vet` / LSP の代替としてのコンパイル時正当性検証 |

ミリ秒級のクロス言語／Worktree グラフ、依存影響範囲、有界エージェントコンテキストには RustGraph を使い、完全なコンパイル時型検査・マクロ展開・厳密な意味リファクタリングは常に `cargo check` / `tsc` / `go vet` / LSP を正としてください。

## 開発ライフサイクル全体の実測効果

実務の AI コーディングは単発の検索ではなく、リポジトリ探索から抽出、実装、テスト・ビルド、レビュー出荷まで続く 5 段階の反復ループです。RustGraph はネットワーク通信ゼロの単一ローカルバイナリとして全工程を一貫支援します：

```mermaid
flowchart LR
    RG["ローカル rustgraph バイナリ (ゼロ通信 · ゼロテレメトリ)"]
    S1["1. 探索 · skeleton & context_pack (-99.71% vs 42ファイル盲目読込)"]
    S2["2. 抽出 · context_pack_v3 & read_evidence (-82.0% vs JSON)"]
    S3["3. 実装 · blast_siblings & クロスファイル呼び出し (44ケース検証 100%)"]
    S4["4. テスト＆ビルド · select_minimal_tests (R11検証 0% → 100%)"]
    S5["5. レビュー＆出荷 · review_brief ≤ 12 KiB デフォルト & API ガード"]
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

- ファイル全体・全量 Diff の盲目読み込みを **`-78%` ～ `-99.7%`** 圧縮し（例：`-99.71%` はエージェントが 42 個の完全なソースファイルを盲目的に読み込む場合との比較であり、手動 `ripgrep` 比ではありません）、各ターンをグラフ順位付けされた厳格なバイト予算内に収めます。
- 3 回以上の連鎖的なグラフ／Diff ツール呼び出しを、単一の Diff 認識 `context_pack(include_diff=true)` へ集約（3 ツール連鎖比でバイト数 **`-63.7%`**、P50 レイテンシ **`-52.4%`** 削減）。
- トークンスパイクとツール呼び出しのバーストを発生源から平準化し、ヘビーな AI 開発ワークフローを健全・低消費・低リスクなクォータ帯域で安定稼働させます。

### 5 段階開発ライフサイクル実測比較（実測＋公開フィクスチャ）

| 開発フェーズ | RustGraph プリミティブ | 実ワークフローおよび公開統制フィクスチャの実測 |
|---|---|---|
| **1. 探索（Explore）** | `skeleton` + `context_pack` | 553 ファイルのリポジトリでコア機能の特定が **`2,051K → 6.0K` 文字**へ削減（**`-99.71%`**、エージェントによる 42 ファイル全文の盲目的読み込みとの比較であり手動 `ripgrep` 比ではない；1 回あたり `~511k–584k` トークン節約）。アーキテクチャ把握は **`-96.80%`** 削減。6 言語 35 問ゴールドベンチマーク F1 **`0.9548`**（`--lang`、再現率 **`97.94%`**、素の実行 **`0.8837`**）。バンドル／ミニファイ由来ノイズを **`100%`** 除去。 |
| **2. 精密抽出（Extract）** | `context_pack_v3` + `read_evidence` | `context_pack_v3` は v2 / JSON 比でさらに **`-78.2%` ～ `-83.1%`** 削減。v0.6.0（R19 `345a38f`）で全 12 MCP ツールのデフォルトをコンパクト Markdown 化し、2 リポジトリ直接 Release A/B の全 11 クエリツール合計で **`-55.07%`** 削減（意味保持 **`99.86%`**、`read_evidence` は JSON 比 `-82.0%` / `5.6×`・`fileSha` 不要の `"path:start-end"` ライブ読取対応、`read_evidence_fair` で複数ファイル公平スライスカバレッジ **`9×`**）。単一 Diff 認識 `context_pack(include_diff=true)` は 3 ツール連鎖比でバイト数 **`-63.7%`**・P50 レイテンシ **`-52.4%`** 削減。 v0.8.0：バッチ `search`（最大 8 クエリ・単一スナップショット）、`read_evidence` 既定 `16 KiB`／`32 KiB`、行毎 `{n}\|` 番号付きエビデンス。 v0.8.1: 緊い予算下で正確アンカー／エビデンス参照を復旧（有効ラウンド `0/40 -> 40/40`、読み戻し `160/160`）。単一 ASCII ミスは正確 SQL／FTS5／分割トークン FTS5 で全走査を省略します（中置・コメントのみ・フィールド横断でのみ当たる結果は失われる可能性）。 v0.9.0: プレーン INSERT のシンボル書込み（制御実験 `825.1 -> 119.8 ms`）、JS/TS の到達不能スキャン省略、前面解析スケジューリングにより Large-RustTS のコールド構築 P50 を `-25.44%` 削減（linked ベア Hook `25.056 -> 5.267 ms`、依然 `5 ms` 超）。 v0.10.0: L1 遅延再束縛、L2 CSR/PageRank と P4 ゼロ再読込ハンドオフ、L2a 遅延解決インデックスにより `hook-mixed` `-87.1%`（`7.75×`）、単一ファイル増分 `-34.0% / -33.6% / -27.8% / -9.3%`、P4 コメント行 `edit → search` `-39.6%`。 |
| **3. 実装・漏れ防止（Code）** | `blast_siblings` + クロスファイル呼び出し＆リネームグラフ | 変更前の影響範囲・類似兄弟関数の洗い出しで **`-98.36%`** 文字削減（15 ファイル全文の盲目読み込み比）。`RustGraph` 実リポジトリ自身の `calls` 静的解決率は **`55.18%`**（74 インデックスファイル、v0.4.0 R17 `5d72341` direct Release A/B `54.94% -> 55.18%`、`4,716 / 8,547`、外部 crate／動的ディスパッチ／マクロは推測しない）。公開統制回帰フィクスチャでは、Wave 2 の 4 言語 44 ケース・クロスファイル呼び出し再現率 **`54.5% → 100.0%`**（誤検知 **`6 → 0`**、[r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)）、複数行モジュール `git mv` リネーム全体再現率 **`0% → 100%`**（[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)）、および R12 の Node/Python 標準ライブラリ安全な枝刈り＆Rust エイリアス／バリアント精度（[r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)）を検証。 R17 の直接 Release A/B（実リポジトリ、74 インデックスファイル）はさらに `type_ref` を `87.69%`、`sql_table` を `89.70%`（インライン `CREATE TABLE/VIEW` DDL、偽シンボル `0`）、全体解決率を `64.54%` へ引き上げます。別途、統制済み言語横断フィクスチャ（[r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)）では `rpc_dispatch` セグメントアクションが `7/7`（`100%`、自己ループ `0`、誤検知 `0`）でバインドされます。 v0.5.0（R18 `029958d`、[r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)）はさらに Rust の crate 横断 `{self as alias}` / 先頭 `::` 再エクスポート（`calls +4` / `ALL +8`、`64.51% -> 64.56%`）を解決し、深さごとの切り詰め前に `callers()` を本番優先整列します（`callers("review_brief", 1, 15)` 本番再現率 `0% -> 100%`、`tools.rs:557` Rank #1）。 v0.7.0（R20 `c5b69c0`、[r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)）は 4 言語 struct/interface/enum フィールド索引（`0/6 -> 6/6`、crate 横断ガードフィールド `0 -> 1`、汎用短名 `0 FP`）、Rust/JS/ESM 非呼び出し値参照＆静的 `await import('./x')`（`1/13 -> 13/13`、`0 FP`）、および同一関数内の複数行 `callers` 完全保持（`1/3 -> 3/3`、コンパクト `:14,15,16`）を追加し、自リポジトリの全体解決率を `64.36% -> 67.89%`（`+1,700` 解決済みエッジ；正直なトレードオフ：コールドインデックス P50 `+41.42%`、DB `+13.47%`）へ引き上げました。 v0.8.0：リテラルを AST 経由で本文内ヒットにも解決、本番優先順序、ファイル横断の多様性。 |
| **4. 精密テスト＆ビルド（Test & Build）** | `select_minimal_tests` + R11 Diff 義務解析 | 3 ホップ逆呼び出し追跡＋テストのインポート親和性＋R11 の実 Diff `impact_between` 義務（削除呼び出し元、リネーム後の旧インポート元、言語横断 `routes.ts -> client.ts -> client.test.ts` 契約コンシューマ）を統合し、R11 統制 Diff 義務フィクスチャ上の義務カバレッジと精密テスト再現率を **`0% → 100%`** へ引き上げ。 v0.7.0（R20 `c5b69c0`、[r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)）はさらに `select_tests` を同一ファイル `#[cfg(test)]`・crate 横断統合テスト・JS/TS・共変契約テストへ拡張（Rust `1/4 -> 4/4` かつ未注釈ヘルパー誤選 `0`；JS/TS `1/6 -> 6/6` かつ `0 FP`）。編集サイクル中に該当テストのみ先行実行してリンク切れ・ビルド失敗を早期遮断し、最終確認で全量ビルドを実行。RustGraph 自身のゼロトラスト CI でも **`706/706`** nextest＋3 回連続ワークスペース soak `0` flake、`clippy -D warnings`、`cargo deny`、および GitHub Actions 3 ジョブ（`ubuntu-latest`、`macos-latest`、`cargo-deny`）全通過を継続検証。 |
| **5. レビュー＆出荷（Review & Ship）** | `review_brief` + `public_api_guard` + 読み取り専用 Hook | `review_brief` を **`12 KiB` デフォルト**（`--budget 4096` で `<= 4 KB`）に上限化（**`-82.4%` / `5.7×`** 削減。旧 `<= 4 KB` 上限での実測であり、v0.8.0 の既定は 12 KiB）、v0.6.0（R19 `345a38f`）でゼロ劣化優先切り詰め＆重複 `ContractConsumerUpdate` 集約（`×N refs`、`2 KB`・`4 KB` 双方で P0 破壊的 API と未変更直接呼び出し元を **`100%`** 保持）、v0.7.0（R20 `c5b69c0`）でフィールドシグネチャ変更のリスク昇格（`medium -> high`＋`public_api_guard`）および `cochange_peers` の最大 `150` ファイル滑らかな `1/N` 減衰（50 ファイル実機能コミットを的確に再現、160 ファイル一括移行は `0` ノイズ）を追加。単一プロセス `git cat-file --batch` のメモリ内ベースラインにより、公開回帰フィクスチャ上の頻出見逃しバグ 3 類型で **`100%`** 再現率＋`base_files` モードの `public_api_guard` 公開 API 破壊フィクスチャ検出 **`0% → 100%`**（内部呼び出し元が `0` 件でも検知）＋既存ノイズ漏洩 **`0%`**＋コメントのみ変更の誤検知 **`0`**（[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)）。厳格な Git linked-worktree オーバーレイ隔離＋**`0.20–0.24 ms`** ゼロ書き込み読み取り専用 Hook。 v0.8.0：`-old/+new` Diff ハンク、Top-K 呼び出し元／ガード ±6 行、既定予算 `12 KiB`（`--budget 4096` で `<= 4 KB`）。 |

## インストールとビルド

[GitHub Releases](https://github.com/kingmaozi/rustgraph/releases) からビルド済み `macOS arm64` / `Linux x86_64` バイナリを直接ダウンロードし、`SHA256SUMS.txt` でチェックサムを検証できます。

またはソースからインストール（`rust-toolchain.toml` で固定された Rust `1.100.1` ツールチェーンが必要）：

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
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
```

データディレクトリの解決優先順：`--data-dir` フラグ、`RUSTGRAPH_DATA_DIR` 環境変数、`$XDG_CACHE_HOME/rustgraph`、`$HOME/.cache/rustgraph`。MCP サーバーは `rustgraph mcp --root /path/to/repo` で起動します（`--readonly` を付けると同期を行わず読み取り専用で応答します）。

バッチ検索と有界コンテキスト（v0.8.0）：1 回の `search` で複数語を渡すと 1 スナップショットを共有します——`rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown`——`--context` を省略すると低ファンアウトのヒットに自動で ±5 行ウィンドウが付き（`--context 0` で無効化）、`RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly` で管理常駐プールを調整できます（既定 `64 MiB`、`16..=512 MiB` クランプ。プロセス RSS のハードリミットではありません）。

## 自分のリポジトリで 10 秒実測する

README の数値だけを鵜呑みにする必要はありません。ご自身のリポジトリで以下の 3 コマンドをそのまま実行すれば、10 秒以内に実測インデックス時間、ディスク上の SQLite サイズ、シンボル／エッジ数、および Diff 認識レビュー要約を直接確認できます：

```bash
time rustgraph --root /path/to/your-repo index
rustgraph --root /path/to/your-repo status
rustgraph --root /path/to/your-repo review-brief --base HEAD --format markdown
```

- **`index`**：ご自身のコードベースに対する実測コールドインデックス所要時間を確認します。
- **`status`**：正確な `fileCount`・`symbolCount`・`edgeCount`・言語内訳・`dbPath` を出力します（`dbPath` に対して `ls -lh` を実行すれば `graph.sqlite` の実ディスク容量を即座に確認できます）。
- **`review-brief --base HEAD`**：現在の作業ツリー変更に対する `12 KiB` デフォルト（`--budget 4096` で `<= 4 KB`） の Diff 認識レビュー要約を生成します（ブランチ比較は `--base main` へ変更）。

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
| `rustgraph_status` | — | `sync`, `format` | インデックス統計 |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | モジュールとハブ概要 |
| `rustgraph_search` | `query` または `queries`（最大 8） | `lang`、`kind`、`limit`、`context_lines`（`0..10`）、`with_body`、`format` | 名前／リテラル検索。単一スナップショットで最大 8 クエリをバッチ実行し、低ファンアウトヒットには自動 ±5 行ウィンドウ |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | 呼び出し元の追跡 |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | 呼び出し先の追跡 |
| `rustgraph_impact` | `symbol` | `depth`, `format` | 影響を受けるシンボルとファイル |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | 影響範囲・兄弟関数・関連テスト |
| `rustgraph_context_pack` | — | `query`、`symbols`、`files`、`changes`、`base_ref`、`include_diff`、`inline_snippets`、`lang`、`budget_bytes`、`max_anchors`、`max_evidence`、`max_tests`、`format` | 有界エビデンスパック（Diff 認識。既定で最大 4 本文＋1 呼び出し元をインライン化、`inline_snippets:false` で無効化） |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`、`max_total_bytes`（既定 `32768`）、`max_bytes_per_snippet`（既定 `16384`）、`format` | エビデンス抜粋の取得。複数 ref を 1 回の呼び出しでバッチ |
| `rustgraph_review_brief` | — | `changes`、`base_ref`、`budget_bytes`（既定 `12288`。`4096` で `<= 4 KB`）、`inline_snippets`、`max_depth`、`max_tests`、`format` | Diff または範囲のレビュー要約。`-old/+new` ハンクと Top-K 呼び出し元／ガード ±6 行を含む |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | 頻繁に同時変更されるファイル |
| `rustgraph_select_tests` | `changed_files` / `changes` / `base_ref` / `include_diff=true` のいずれか 1 つ以上 | `max_tests`, `format`（上記 4 入力の併用可） | 最小テスト計画（Diff 入力時は義務カバレッジ付き） |

全 12 個の MCP ツールが `format`（`markdown` または `json`）を受け付け、**v0.6.0 よりデフォルトでコンパクト `markdown` を返します**（`v0.5.0` 比で合計ペイロード `-55.07%` 削減；構造化 JSON が必要な場合は `"format": "json"` を明示指定してください。CLI の `rustgraph status`/`index`/`hook` はスクリプト互換のため引き続きデフォルト `json` です）。配列パラメータ（`targets`、`symbols`、`files`、`paths`、`changed_files`）は文字列配列または単一文字列を受け付け、`relPath`/`path`、`files`/`paths`、`target`、短縮形 `changes[]`、ワークスペース一致時の `projectRoot`（範囲外 `projectRoot` は厳格拒否）といった寛容なエイリアスに対応します。`refs` は `"path:42"` / `"path:L10-L40"` 短縮記法、`fileSha` 省略のライブ範囲オブジェクト、または `rustgraph_context_pack` が返す完全な `EvidenceRef` を受け付け、`changes` は短縮文字列／オブジェクトまたは `ChangedRange` を取ります。`rustgraph_context_pack` および `rustgraph_select_tests` に `include_diff=true` または `base_ref` を指定すると、作業ツリーまたは基準 ref との Diff を自動抽出し、単一プロセス `git cat-file --batch` でメモリ内ベースラインを読み込みます。

## CLI リファレンス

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
    REF: path:42 or path:L10-L40. Please batch multiple refs in one call.
    Up to four context bodies and a caller are on by default. Disable with --no-snippets or enable with --snippets (alias --with-evidence).
  --version, -V | --help, -h
```

実行例：

```bash
rustgraph --root /path/to/repo hook --prompt "fix login timeout"
rustgraph skeleton --max-modules 12 --format markdown
rustgraph search parse_config --lang rust --limit 10 --format markdown
rustgraph search parse_config handle_request --context 5 --format markdown
rustgraph search parse_config --format markdown
rustgraph search parse_config --context 0 --format markdown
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
rustgraph read-evidence src/lib.rs:10-40 --format markdown
rustgraph read-evidence src/lib.rs:10-40 src/main.rs:1-20 --format markdown
RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly
```

## 実測効果・ベンチマーク・リソース占有量

以下の数値はすべて Apple Silicon（macOS）の隔離一時ディレクトリ上で Release ビルドにより実測したものです。記録は [CHANGELOG.md](CHANGELOG.md) と本リポジトリの再現可能なテストスイート（`crates/t3-rustgraph/tests/`）にあります。まず完全同一条件（apples-to-apples）の同リポジトリ比較を先頭に置き、レイテンシは 3 階層（プロセス内常駐 CSR 参照／永続 stdio MCP／新規 CLI サブプロセス）に分けて記載しています。

### 1. 主流オープンソース CodeGraph ツールとの同一リポジトリ比較（完全同一条件 apples-to-apples）

Apple Silicon（macOS）の独立隔離ディレクトリで、同一の **598 ファイル・マルチ言語モノレポ**スナップショット（インデックス対象 521 ソースファイル／約 12.5k シンボル／約 78.7k エッジ）および **6 言語 35 問ゴールドベンチマーク**を計測した結果です。完全同一条件のインデックス時間・ディスク容量・RSS・配布サイズを最上段に配置しています：

| 指標 | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **コールドインデックス時間** | **`0.93 s`**（`16.5×` / `3.5×` / `284×` 高速） | `15.31 s` | `3.29 s` | `263.8 s` |
| **単一ファイル増分同期** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **No-op 同期** | **`5–13 ms`**（report / wall） | `371 ms` | `701 ms` | `235.1 s` |
| **ディスクインデックス容量** | **`35.4 MB`** | `124.5 MB`（`3.5×`） | `208.5 MB`（`5.9×`） | `256.9 MB`（`7.3×`） |
| **ピーク OS RSS** | **`112.3 MB`**（常駐 CSR `11.0 MiB`、永続 MCP `~143–149 MiB`） | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **配布サイズ** | **`~30 MiB`**（15 言語） / **`~10 MiB`**（6 言語） | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **`search` P50**（プロセス内 CSR / MCP / コールド CLI）² | **`4.63 µs`**（プロセス内常駐 CSR、コールド CLI ではない） / `0.30 ms` / **`9.5 ms`**（コールド CLI） | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50**（プロセス内 CSR / MCP / コールド CLI）² | **`23.7 µs` / `0.26 ms` / `18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50**（プロセス内 CSR / MCP / コールド CLI）² | **`36.2 µs` / `0.27 ms` / `22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **Hook RO オープン / MCP コールド起動** | **`0.20–0.24 ms`** RO（ゼロ書き込み） / **`3.47 ms`** MCP P50 | — | — | — |
| **6 言語 35 問ゴールド F1** | **`0.8837`** 素 / **`0.9548`**（`--lang`、再現率 `97.94%`） | `0.5281` | `0.4904` | `0.2987` |

1. 関数本体の局所編集は `31.1 ms`。15 言語 Phase 1.6 実測は `58 ms` report / `66.0 ms` wall（孤立関数の新規追加は `69.9 ms`）。R9（400 ファイルでコールドインデックス `-11.0%`・CSR 構築 `-12.2%`）に続き、R13（`b9c29b3`、[r13_packed_csr_and_snapshot_speed.rs](crates/t3-rustgraph/tests/r13_packed_csr_and_snapshot_speed.rs)）は `build_resident_snapshot` P50 をさらに `-25.3% ~ -41.8%`（自リポジトリ／400 ファイル `synth_400`）、管理常駐メモリを `-11.55% ~ -15.08%`、自リポジトリのコールドインデックス P50 を `-8.8%`（P95 `-13.4%`）、単一ファイル増分 P50 を `-5.7%`、`synth_400` 常駐 `search` P50 を `-11.5%`（P95 `-27.3%`）削減しました。
2. 3 つのレイテンシ階層を混同せず併記しています：**プロセス内 CSR** = 598 ファイルスナップショット上のロード済みプロセス内常駐 CSR テーブル参照 P50（**コールドプロセス CLI 起動ではない**；`callees` depth 2 は `0.79 µs`、単体 `rustgraph-mcp` のホット CSR クエリは `0.07–0.23 ms`、フラットアリーナ＋`u32` CSR で `7.1%–21.1%` 高速化）、**MCP** = 553 ファイル・マルチ言語モノレポ上の永続 stdio MCP エンドツーエンド P50、**コールド CLI** = 598 ファイルスナップショット上の新規 OS サブプロセス起動ウォールタイム P50（外部 CLI ツールと完全同一条件）。
3. `codebase-memory-mcp` はバックグラウンドデーモン構成を採用しており、`/usr/bin/time -l` は CLI ランチャープロセスのみを計測しデーモン本体の RSS は含みません。

### 2. ディスク容量・メモリ・バイナリ占有量

| リソース項目 | RustGraph（実測値） | 競合比較／ガードレール |
|---|---|---|
| **バイナリサイズ（全 15 言語 `lang-all`）** | **`~30 MiB`**（`29.97–30.13 MiB`） | `CodeGraphContext`（`209.3 MB`）、`colbymchenry/codegraph`（`297.9 MB`）、`codebase-memory-mcp`（`336.3 MB`）より **`7×–11×` 軽量**。Node/Python/Docker/LLM ランタイム不要 |
| **バイナリサイズ（主要 6 言語）** | **`~10 MiB`**（`10.16 MiB`） | `t3-rustgraph` に `--no-default-features` を適用（Rust、TS/TSX、JS、Python、Go、SQL。8 通りの feature 組み合わせに対応） |
| **ディスクインデックス（`graph.sqlite`、約 30 ファイル）** | **`1.5–3.5 MiB`**（`1.47–3.47 MiB`） | 29–33 ファイルのリポジトリで実測（423–892 シンボル／3.5k–6.5k エッジ） |
| **ディスクインデックス（`graph.sqlite`、436–598 ファイル）** | **`31–50 MiB`**（約 `63 KB/ファイル`、`2.95 KB/シンボル`） | 598 ファイル同一リポジトリ：**`35.4 MB`** vs `colbym` `124.5 MB`（**`3.5×`**）、`codebase-memory-mcp` `208.5 MB`（**`5.9×`**）、`CodeGraphContext` `256.9 MB`（**`7.3×`**）。`DELETE` ジャーナルで **`-wal`/`-shm` 残留ゼロ** |
| **常駐 CSR メモリ（`managed_bytes`）** | **`11.0–12.6 MiB`**（550–598 ファイル規模） | Safe なフラット文字列アリーナ（`Intern`）＋`u32` インデックス（R9 `-5.0%`）＋R13 `PackedIndex` フラット転置リスト（管理常駐メモリさらに **`-11.55% ~ -15.08%`** 削減・`build_resident_snapshot` P50 **`-25.3% ~ -41.8%`** 短縮）。`64 MiB` 予算の `17%–20%` |
| **バイナリ CSR スナップショットキャッシュ（v0.8.0）** | サイドカー `graph.csr.bin`、P50 `2,532,883 B`（79 ファイル）～`19,898,464 B`（645 ファイル） | 使い捨てアクセラレータ：世代束縛ヘッダー＋SHA-256 トレーラー、純粋安全な検査付きデコード、SQLite が正で不一致時はフォールバック。削除しても安全 |
| **複数リポジトリ LRU メモリガードレール** | **旧 `90 MB`（実 90000000 バイト）での `77.9 MiB` 履歴結果・現デフォルト `64 MiB` プール LRU 退避** | 履歴結果（`64 MiB` では再計測なし）：1,000 ファイル × 3 リポジトリ（計 3,000 ファイル／180,000 シンボル、合計 `77.9 MiB`）で旧 `90 MB`（90000000 バイト）プール時にプロセス内常駐 CSR `search` P95 `1.46 µs` を計測；現デフォルト `64 MiB` プール（`RUSTGRAPH_RESIDENT_BUDGET_MB` `16..=512 MiB`）では予算を超過したスナップショットを LRU 退避する |
| **プロセス全体ピーク OS RSS** | コールドインデックス **`74–114 MiB`**（598 ファイル `112.3 MB`） · 永続 MCP **`~143–149 MiB`** | `colbym`（`2,099 MB`）比 **`14×–19×` 省メモリ**、`CodeGraphContext`（`3,061 MB`）比 **`21×–27×` 省メモリ** |

**ディスクストレージ軽量化機構（`schema_version = 3`）：**

- 二重のバンドル／生成物フィルタ＋`.rustgraphignore` により、インデックス前にバンドル由来ノイズを **`100%`** 除去。
- `PRAGMA auto_vacuum = INCREMENTAL`＋`prune` により、クリーンアップ後の DB 容量を **`-34.7%`** 回収。
- コンパクトな worktree スロット（`cg_worktrees`: `w1`, `w2`, …）＋外部コンテンツ FTS5（`content='cg_symbols'`）＋コンテンツレス削除対応 FTS5（`content='', contentless_delete=1`）でスコープ間の文字列重複を回避。
- 12 の補助 `STRICT` テーブルへの `WITHOUT ROWID` クラスタ化＋部分インデックス `idx_cg_symbols_body_hash`（`WHERE body_hash <> ''`）で DB 容量をさらに **`-6.9%` ～ `-8.0%`** 削減（`Impact` P95 も `-20%` 短縮）。
- 安全な多言語標準ライブラリノイズ枝刈り：R8（Rust / Python / Go）が多言語フィクスチャの総エッジ数を **`-59.21%`**、DB 容量を **`-13.76%`** 削減して自リポジトリの `calls` 解決率を `47.51% -> 54.67%` へ向上。R12（`91772e6`）は証拠ベースの枝刈りを JS/TS Node（`node:*`／組み込みモジュール）と Python 標準ライブラリへ拡張し、Rust workspace の型エイリアス／列挙バリアント解決を加えて `RustGraph` 自リポジトリの `calls` 解決率を **`54.86%`**（`4,082 / 7,441`、解決済みエッジのリグレッション `0`）へ引き上げました（[r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)）。v0.4.0（R17 `5d72341`、74 インデックスファイル、direct Release A/B）はさらに **`55.18%`**（`4,716 / 8,547`、v0.3.0 比 `54.94% -> 55.18%`）に達します。 R16（`e474aba`）は `cg_wt_shares`＋不変の `s<N>` スロットで linked worktree 共有をさらに重複排除します：4-worktree DB は `-51.1% ～ -53.0%`、`cg_edges` は `-58.3% ～ -78.9%` 縮小し、freelist は `0` ページです（[r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)）。

### 3. トークン削減とコンテキスト圧縮（エージェントによる全文・全量 Diff の盲目読み込み比較）

実運用の **553 ファイル・マルチ言語モノレポ**（約 13.9k シンボル／約 89.9k エッジ）において、エージェントがファイル全体や全量 Diff を盲目的に読み込む場合と RustGraph の有界出力をディスク上の正確な文字数で比較した結果です（トークン換算は `3.5–4.0` 文字/トークン）。**ベースライン注記**：`-99.71%` などの削減率は**エージェントが 42 個の完全なソースファイルを盲目的に読み込む場合との比較**であり、手動 `ripgrep` との比較ではありません。

| ワークフローシナリオ | エージェント盲目読込ベースライン（全文／全量 Diff） | RustGraph 有界出力 | 削減率（盲目読込比） | 1 回あたりの推定節約トークン |
|---|---:|---:|---:|---:|
| コア機能の特定（`context_pack` vs 42 ファイル全文の盲目読込） | 2,051,520 文字 | **6,046 文字** | **-99.71%** | **~511k–584k** |
| 編集前の影響範囲＆兄弟調査（`blast_siblings` vs 15 ファイル全文の盲目読込） | 477,208 文字 | **7,829 文字** | **-98.36%** | **~117k–134k** |
| 47 ファイル大規模 PR の影響分析（`impact_diff` vs 全量 Diff + 47 ファイル全文） | 5,418,714 文字 | **41,798 文字** | **-99.23%** | **~1.34M–1.54M** |
| リポジトリ構成オンボーディング（`architecture_slice` vs モジュール全文） | 184,256 文字 | **5,900 文字** | **-96.80%** | **~45k–51k** |

より小規模な **29 ファイルの Rust リポジトリ**（約 890 シンボル／約 6.5k エッジ）でも、同一プリミティブにより全文・全量 Diff の盲目読み込みを **`-99.42%`**（`context_pack`）、**`-99.18%`**（`blast_siblings`）、**`-91.53%`**（`impact_diff`）、**`-42.98%`**（`architecture_slice`）削減します。

**プロトコル＆フォーマット圧縮（JSON／複数呼び出しベースライン比）：**

- `review_brief`：**`12 KiB` デフォルト**（`--budget 4096` で `<= 4 KB`）の上限によりプロンプトトークンを **`-82.4%`（`5.7×`）** 削減（旧 `<= 4 KB` 上限実測、v0.8.0 既定 12 KiB）。単一 Git diff 実行によりホット処理も `-54.2%`（`2.19×`）高速化。v0.6.0 ではゼロ劣化優先切り詰め＆重複 `ContractConsumerUpdate` 集約（`poly400` で `×13 refs`、`2 KB` でも P0 破壊的 API と未変更直接呼び出し元を `100%` 保持）を追加。
- `context_pack_v3`：シグナル順位付け＋ゼロアロケーション `ByteCounter` 予算適合により、非圧縮 v2 / JSON 比でプロンプトトークンを **`-78.2%` ～ `-83.1%`** 削減し、P50 レイテンシも `-20.9%` 短縮。
- 単一 Diff 認識 `context_pack(include_diff=true)`：3 つのグラフ／Diff ツールを連鎖実行する場合と比べ、バイト数を **`-63.7%`**、P50 レイテンシを **`-52.4%`** 削減。
- **全 12 の MCP ＆ CLI ツール**でコンパクト `format: "markdown"` をサポート（v0.6.0 より MCP はデフォルト Markdown、JSON は `"format": "json"`）：2 リポジトリ直接 Release A/B の全 11 クエリツール合計で **`-55.07%`** 削減（意味保持率 `99.86%`、自リポジトリ `-56.2%`／`poly400` `-48.7%`、`rustgraph_read_evidence` `-82.0%` / `5.6×`）。
- `read_evidence_fair`：複数ファイル公平スライスにより、同一バイト予算内でスライスカバレッジを **`9×`** に拡大。

### 4. 解析精度・統制回帰フィクスチャ・Worktree 安全性

- **実リポジトリ静的 `calls` 解決率と R12 安全な標準ライブラリ枝刈り**：`RustGraph` 自身の 3-crate Rust リポジトリ（v0.4.0、R17 `5d72341`、R12 `91772e6` は安全な標準ライブラリ枝刈りと Rust workspace エイリアス／バリアント精度に貢献）における `calls` エッジの静的解決率は **`55.18%`**（74 インデックスファイル、direct Release A/B `54.94% -> 55.18%`、`4,716 / 8,547`）であり、残りの約 `45%`（外部 crate、trait オブジェクト／動的ディスパッチ、マクロ展開、型注釈なしクロージャ）は末尾名推測をせず意図的に未解決のまま残します。R12 の公開再現フィクスチャ（[r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)）は、インポート証拠に基づく Node（`node:*`／組み込みモジュール）と Python 標準ライブラリの安全な枝刈り（ローカルシャドーイング・相対インポート・ワイルドカード名前空間を保持）および Rust workspace 型エイリアス／列挙タプルバリアント解決（証拠欠如時は語彙フォールバックなし）を検証しています。 R14（[r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs)）はカスタム `Result`/`Option` ラッパーエイリアスと分割 `impl` レシーバーを解決します（統制再現率 `12/12`、誤検知 `0`）。R15（[r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs)）は crate 横断シグネチャ（`0% -> 100%`、同一 crate `+0 B`）と `.rmeta`/`build.rs` 監査をカバーし、R17（[r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)）は上記の `type_ref`/`rpc_dispatch`/インライン DDL 精度をカバーします。
- **6 言語 35 問ゴールドベンチマーク（Go / TS / SQL / JS / Rust / Python）**：素の実行で **`F1 = 0.8837`**（`29/35` 満点）、`--lang` 指定で **`F1 = 0.9548`**（再現率 **`97.94%`**、**`30/35` 満点**、SQL を除く共通 32 問で **`0.9655`**）。`colbymchenry/codegraph`（`0.5281`）、`codebase-memory-mcp`（`0.4904`）、`CodeGraphContext`（`0.2987`）を **`+35.6` ～ `+58.5` ポイント**上回ります。
- **統制回帰フィクスチャ — Wave 2・4 言語クロスファイル呼び出し＆`git mv` リネーム**：公開 44 ケース高難度 Rust / TypeScript / Python / Go 回帰フィクスチャ（[r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)：任意ワークスペース構成、`pub use` 再エクスポート、`#[path]`、`await`/`Promise<T>`、`tsconfig` paths、Python 型／ユニオン注釈、Go 多値 `:=` および同一パッケージ内クロスファイル呼び出し＋異パッケージ隔離）において、再現率が **`54.5% -> 100.0%`**、誤検知が **`6 -> 0`** に改善。公開 R11 リネームフィクスチャ（[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)）では、複数行モジュールの `git mv` リネーム（単純移動・先頭行編集付き移動）でファイル全体のシンボル・旧インポート元再現率 **`0% -> 100%`** を達成。
- **統制回帰フィクスチャ — Diff 認識 `review_brief` と `public_api_guard`**：単一プロセス `git cat-file --batch` でメモリ内ベースラインを自動取得（最大 64 ファイル、非 Git／初回コミット前でも安全にフォールバック）し、`SignatureChanged` / `Deleted` / `Renamed` 検出、残存呼び出し元・契約コンシューマ抽出、および `base_files` モードの `public_api_guard` を提供——公開回帰スイート（[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)）上で、内部呼び出し元 `0` 件でも公開エクスポート削除・シグネチャ破壊を **`0% -> 100%`** 検知、頻出見逃しバグ 3 類型で **`100%`** 再現率、コメント／空白のみの変更で誤検知 **`0`**、既存ノイズ漏洩 **`0%`**。
- **統制回帰フィクスチャ — 義務認識最小テスト選択（`select_minimal_tests`）**：3 ホップ逆呼び出し追跡（`direct_call > transitive_call > profile_coverage > test_import > module_or_stem`）、テストファイルのインポート親和性、R11 の実 Diff `impact_between` 義務（削除呼び出し元、リネーム後の旧インポート元、言語横断 `routes.ts -> client.ts -> client.test.ts` 契約コンシューマ）を統合し、統制 Diff 義務フィクスチャ上の義務カバレッジと精密テスト再現率を **`0% -> 100%`** へ向上。
- **厳格な Git worktree 隔離とゼロ書き込み保証**：linked worktree は `cg_worktrees` のコンパクトスロットでベーススコープ上にオーバーレイされ、削除トゥームストーンは当該 worktree のみに閉じ、別 worktree や別プロジェクトへ一切漏れません。読み取り専用 Hook は `t3_strict_ro`（本物の SQLite `SHARED` ロック、`immutable=1` 不使用）、macOS 単一システムコール `O_NOFOLLOW_ANY`、fail-closed 20 バイト WAL ヘッダガードを備え、`open_readonly_offline + project_skeleton` は `0.205 ms` P50 / `0.389 ms` P95 と `< 5 ms` 予算を大きく下回ります。 R16（`e474aba`）の共有は 4-worktree フィクスチャで `Store == Resident` の完全一致を保ちながら DB を `-51.1% ～ -53.0%` 縮小します（[r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)）。さらに v0.5.0（R18 `029958d`、[r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)）は `cg_wt_shares = 1,080` 稼働時の AS1–AS3b で linked-worktree 増分 P50 を `-22.72% ～ -34.97%` 短縮し（`freelist_count = 0`）、同一世代ヘルス指標をゼロ書き込みキャッシュします（`large_1200` で `bloat_signals` `268.10×`、`detect_cycles` `136.30×`、`Store == Resident`、厳格ゼロ書き込み）。
- **明確な適用境界（構造検索 vs 概念的セマンティック検索）**：語彙・構造ベースの FTS5 はシンボル／識別子検索でファイル単位 Hit@5 **`100%`** に達する一方、純粋な概念的・言語横断クエリは設計上 FTS5 の範囲外です。RustGraph はデフォルトで純粋な語彙／構造検索を堅持し、埋め込みモデル重みも外部推論依存も一切持ちません。

バージョンごとの実測比較表とスキーマ説明は [CHANGELOG.md](CHANGELOG.md) に、リリースゲートとバージョン契約は [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) に記載されています。

### 5. v0.10.0 vs v0.9.0 実測改善（同一マシン3バージョン A/B）

同一マシン直列交互 3 バージョン A/B（`v0.7.0` / `v0.9.0` / R31 `712185d`、`4a010a4` で確定）。匿名化コーパス：`Small-Rust`、`Large-RustTS`（linked worktree `P1a-wt` 付き）、`Large-Polyglot`、`Corpus503`（いずれも `schema_version = 3`）。全生サンプルを保持し遅延値フィルタなし、P50/P95 は最近傍ランク。

| ワークロード | v0.9.0 | v0.10.0 | 純改善 |
|---|---:|---:|---|
| `hook-mixed`（`Large-RustTS` linked wt, n=25） | P50 `59.475` / P95 `61.215 ms` | P50 `7.678` / P95 `8.294 ms` | `-87.1%` / `7.75×`（対 `v0.7.0` `5.97×`）。バイト同一 |
| `impact(depth=3)` Store RO（CSR 削除, n=10） | `hot_sym_1` `293.258 / 300.908`、`hot_sym_2` `296.123 / 310.531 ms` | `238.711 / 247.721`、`239.475 / 251.941 ms` | P95 `-17.68%` / `-18.87%`（P50 `-18.60%` / `-19.13%`）。バイト同一 |
| 単一ファイル増分 `index` P50（n=10） | RustTS `419.909`、Polyglot `320.135`、`P1a-wt` `627.568`、Small `153.188 ms` | `276.969`、`212.560`、`453.425`、`139.002 ms` | `-34.0%` / `-33.6%` / `-27.8%` / `-9.3%` |
| P4 常駐 MCP `edit → search`（n=12） | コメント行 `427.558`（P95 `440.965`）、`pub fn` `1,370.574 ms` | `258.347`（P95 `264.692`）、`1,297.670 ms` | コメント行 `-39.6%`。追加 `pub fn` `-5.3%` |
| 4 語バッチ検索 P50（n=10） | RustTS `220.658`、Small `37.547`、Polyglot `140.308 ms` | `181.807`、`34.917`、`132.558 ms` | `-17.6%`（対 `v0.7.0` `9.49×`）/ `-7.0%` / `-5.5%`。4 語全ヒット |
| コールド構築 P50（n=3） | RustTS `3,628.271`、Polyglot `1,389.292`、Small `370.552 ms` | `3,514.593`、`1,378.895`、`373.920 ms` | `-3.1%`（対 `v0.7.0` `-30.7%`）/ `-0.75%` / `+0.91%`（開示） |
| コールド RO MCP 初回クエリ＋RSS（n=10） | `Large-RustTS` `25.333 ms`（RSS `46.375 MiB`） | `24.962 ms`（RSS `46.516 MiB` / max `48.578 MiB`） | `-1.46%`（`<= 35 ms`、後退なし） |
| `hook-bare` 実測時間（n=25） | Small `5.669`、RustTS `5.969 ms` | Small `5.464`（P95 `6.085`）、RustTS `5.843 ms`（P95 `6.604 ms`） | `P95(bare)-P95(ver)` = `0.737 ms` / `1.346 ms` |
| ガードレールと等価性検証 | `Corpus503` 8 KB 連鎖 `40/40` | `706/706` テスト、`13/13` 契約、L2a エッジ差分 `0`、`Store == Resident` `0`、`40/40`、RO `34/34` | 4 グループで意味差分 `0`。書き込み `0` |

機構：L1 遅延再束縛（`store/scope.rs`、`query.rs`、`context.rs`）、L2 刀 1/3 CSR・PageRank 高速化（`resident/csr.rs`、`store/rank.rs`）、刀 2 `RustGraph::open_or_sync_with_pool` による P4 ゼロ再読込ハンドオフ、および L2a 遅延解決インデックス（`store/resolve.rs`）に加え、公開 `.t3/` 憲章・`.agents/skills/`・G2 全サフィックス検査（`253973b`）を追加しました。開示：（1）`.t3/goals.json` の長期目標 3 項目（`220 / 180 / 250 ms`）は現在 `277.0 / 212.6 / 258.3 ms`（対 `v0.9.0` `-33.6%～-39.6%`、残差は単一ビルダー `csr::load` と原子永続化）；（2）CLI `hook-bare` 実測時間 `5.46–5.84 ms` は macOS プロセス起動終了の下限 `~4.3–4.8 ms` を含みます（Rust `main` `~1.02 ms`、OS 定数は未減算）；（3）linked worktree `P1a-wt` の `cg_pagerank` に 1-ULP IEEE-754 f64 加算順序微差 `1.355e-20`（対 `v0.9.0`、`1.735e-18` 対 cold）がありますが、`fan_in` と `community_id` の差分は `0` です。`t3-rustgraph` は `0.1.0` ABI、`schema_version = 3`、MCP ツール 12 件、新規 `unsafe` `0` 件のままで、既存 DB は移行なし・ゼロ書き込みで読み取り専用オープンできます。完全な表は [CHANGELOG.md](CHANGELOG.md) を参照してください。

## ワークスペース構成とストレージ

- `crates/t3-core` — 100% Safe な基盤プリミティブ（`SafePathGuard`、`FlockGuard`、`VerifiedProjectIdentity`、`WorktreeContext`、`ro_vfs`、`sha256_hex`、`T3Error` / `T3Result`）。`unsafe` ゼロ。
- `crates/t3-rustgraph` — コードグラフエンジン本体：Tree-sitter 抽出、SQLite ストレージ、クエリおよびコンテキスト API。
- `crates/rustgraph-mcp` — `rustgraph` バイナリ：CLI および stdio MCP サーバー。

ストレージには `STRICT` SQLite テーブル（補助 12 テーブルは `WITHOUT ROWID`）、`DELETE` ジャーナル、インクリメンタル vacuum、`cg_worktrees` コンパクトスロット、FTS5 全文検索を採用しています。SQLite を直接読み取る外部ツールは [CHANGELOG.md](CHANGELOG.md) に記載されたスロット解決・`WITHOUT ROWID`・`rowid` 結合ガイドラインに従ってください。

## ドキュメント

- [CHANGELOG.md](CHANGELOG.md) — リリースノート、バージョンごとの実測比較およびスキーマ説明。
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — リリースゲートとバージョン契約。

## ライセンス

MIT License のもとで公開されています。詳細は [LICENSE](LICENSE) を参照してください。
