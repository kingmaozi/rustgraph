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

[English](README.md) | **简体中文** | [日本語](README.ja.md) | [한국어](README.ko.md) | [Español](README.es.md)

单二进制、100% 纯安全 Rust 代码图谱引擎与 MCP Server：符号搜索、调用追踪、影响面分析、精准测试选择与有界 Agent 上下文包，零网络、零遥测，严格的 Git worktree 叠加隔离。

## 核心亮点

- **v0.10.0：L1 惰性重绑定、CSR/PageRank 提速、P4 零重读交接、L2a 惰性解析索引与公开工程宪章**：`hook-mixed` 降至 `59.48 -> 7.68 ms`（`-87.1%` / `7.75×` vs `v0.9.0`），`impact(depth=3)` Store RO P95 降 `-17.7% / -18.9%`，单文件增量降 `-34.0% / -33.6% / -27.8% / -9.3%`，P4 常驻 MCP 注释行 `edit → search` 降至 `427.6 -> 258.3 ms`（`-39.6%`），四词批量搜索降 `-17.6%`（`Large-RustTS`）。合入公开 `.t3/` 工程宪章、技能与 G2 全后缀扫描；如实披露 3 项 `.t3/goals.json` 长期目标余量（`277.0 / 212.6 / 258.3 ms` vs `220 / 180 / 250 ms`）与 `hook-bare` 的 macOS 启停底噪（`~4.3–4.8 ms`）。完整表格见第 5 节。

- **v0.9.0：普通 INSERT 优先的符号写入、JS/TS 跳过不可能命中的声明扫描与前置解析调度**：`cg_symbols` 行先行普通 `INSERT`，仅唯一键冲突时回退 `INSERT OR REPLACE`（索引与外键保留；受控符号写入循环 `825.1 -> 119.8 ms`）。三仓冷建库 P50 对 v0.8.1：Large-RustTS `-25.44%`（`4746.014 -> 3538.747 ms`，P95 `-34.43%`）、Large-Polyglot `-16.18%`（`1622.075 -> 1359.704 ms`）、Small-Rust `-9.04%`（`350.873 -> 319.167 ms`）。链接工作树裸 Hook `25.056 -> 5.267 ms`（`4.76×`，`-78.98%`），但仍高于 `5 ms`；Large-RustTS 单文件增量如实披露回退 `+0.716 ms`（`+0.16%`）。完整表格见 [CHANGELOG.md](CHANGELOG.md)（v0.9.0 节）。

- **v0.8.1：紧预算证据链恢复、单个 ASCII 未命中跳过全扫**：多标识符精确锚点按标识符顺序轮流选入，`fit()` 在紧凑预算下保留证据引用，使 `context_pack_v3 -> read_evidence` 链路在 `8,000 B` 下恢复。单个 ASCII 标识符经精确 SQL、FTS5 与拆词 FTS5 解析后跳过全扫，仅靠中缀、纯注释或跨字段子串命中的结果可能丢失（非 ASCII、多词与路径查询保留混合召回）。实测权衡见 [CHANGELOG.md](CHANGELOG.md) 的 v0.8.1 节。

- **v0.8.0（R21–R29）：冷建库提速、二进制 CSR 快照缓存、字面量/正文证据与批量搜索**：79 文件 Rust 仓冷 `index` P50 `-43.8%`（`602.38 -> 338.24 ms`），455 文件多语言仓 `-41.3%`（`3036.1 -> 1783.0 ms`）；645 文件 Rust+TS 链接工作树如实在表内披露为 P50 `+3.3%` 耗时 / P95 `-14.8%` 耗时，不作严格单项归因。一次批量搜索（最多 8 词、共享一个快照）替代四次进程启动：大仓四词 P50 `1690.7 -> 307.77 ms`（`5.49×`，均值 `1671.90 -> 306.48 ms`）。`context-pack`/`review-brief` 默认内联至多四段正文（`--no-snippets` / `"inline_snippets": false` 关闭；`review-brief` 默认预算 `12 KiB`，`--budget 4096` 恢复 `<= 4 KB`），`read-evidence` 默认每段 `16 KiB`、总计 `32 KiB`，`search --context 0..10` 增加 ±N 行窗口（低扇出自动 ±5 行，`--context 0` 关闭），Markdown 证据逐行带 `{n}|` 编号。常驻快照新增一次性、代际绑定的二进制 CSR 侧文件（`graph.csr.bin`，纯安全检查解码；SQLite 仍是权威源，任何不一致都回退 SQLite——仅快照内字符串池/`u32` 记录查找是零拷贝，不包括文件解码本身）。`RUSTGRAPH_RESIDENT_BUDGET_MB` 调节托管常驻池（默认 `64 MiB`，钳制 `16..=512 MiB`；是托管字节，不是进程 RSS 硬限）。

- **冷建快、增量快、延迟三档分口径透明标注（完全同口径 apples-to-apples）**：同一 598 文件多语言仓冷索引 `0.93 s` vs `15.31 s`（`colbymchenry/codegraph`）/ `3.29 s`（`codebase-memory-mcp`）/ `263.8 s`（`CodeGraphContext`）；单文件增量 `31–66 ms` vs `726–3,532 ms`（`CodeGraphContext` 为 `242.4 s`）；No-op 同步 `5–13 ms`。查询延迟严格分档呈现：**进程内常驻 CSR 查表 `4.63–36.2 µs`（非冷进程 CLI）**、持久 stdio MCP P50 `0.26–0.30 ms`、冷启 CLI 子进程 P50 `9.5–22.0 ms`（与外部 CLI 完全同口径）、MCP 冷启首包 `3.47 ms` P50、Hook 零写入只读打开 `0.20–0.24 ms` P50。
- **极低二进制、磁盘与内存占用（完全同口径 apples-to-apples）**：全 15 语言单二进制 `~30 MiB`（`t3-rustgraph` feature 裁剪核心 6 语言 `~10 MiB`）vs `209–336 MB`（较 Node/Python/守护进程方案小 `7×–11×`，零 Node.js/Python/Docker/本地向量模型依赖）；同一 598 文件仓磁盘索引 `35.4 MB`（436–598 文件仓区间 `31–50 MiB`）vs `124.5–256.9 MB`（小 `3.5×–7.3×`）；冷索引峰值 RSS `112.3 MB`（冷索引区间 `74–114 MiB`，常驻 CSR `11.0–12.6 MiB` 且 R13 `PackedIndex` 再将 `build_resident_snapshot` 缩短 `-25.3% ~ -41.8%`、受管常驻内存再降 `-11.55% ~ -15.08%`，持久 MCP 稳态 `~143–149 MiB`）vs `2,099–3,061 MB`（省 `14×–27×` 内存），并内置默认 `64 MiB`（可经 `RUSTGRAPH_RESIDENT_BUDGET_MB` 在 `16..=512 MiB` 间配置）多仓硬 LRU 内存护栏。
- **有界 Agent 上下文与格式压缩（相对盲读整文件 / 全量 Diff）**：相对盲读整文件与全量 Diff 压缩 `-78%` ~ `-99.7%`（其中 `-99.71%` 明确为**相对 Agent 盲读 42 个完整源文件**，而非相对人工 `ripgrep`），通过图谱排序的有界包（`context_pack`、`blast_siblings`、`impact_diff`、`review_brief`（默认 `12 KiB`））与 **v0.6.0（R19 `345a38f`）全 12 个 MCP 工具默认紧凑 Markdown**（双仓直接 Release A/B 对比 `v0.5.0` 全 11 查询工具合计载荷与估算 Token 降 **`-55.07%`**：自仓 `-56.2%` / 400 文件 `poly400` `-48.7%`，语义留存 `99.86%`；需 JSON 可显式传 `"format": "json"`，CLI `status`/`index`/`hook` 维持默认 JSON 以兼容脚本）、零门槛实时 `read_evidence`（省略 `fileSha`、支持 `"path:start-end"` 简写及新增 `rustgraph read-evidence` CLI）、宽容 MCP 参数别名（`0/10 -> 10/10` 接受，同时 `100%` 严格拒绝越界 `projectRoot`）与 `review_brief`（默认 `12 KiB`） 零降智优先截断 + 重复 `ContractConsumerUpdate` 聚合（`×13 refs`，`2 KB` 下亦 `100%` 保留 P0 破坏性 API 与本仓未改直接调用方）实现；单次 Diff 感知 `context_pack(include_diff=true)` 较 3 工具链式组合字节再降 `-63.7%`、P50 延迟再降 `-52.4%`，从源头削平 Token 尖峰与高频调用风暴。
- **15 语言静态解析、真实自仓解析率与可复现回归夹具**：覆盖 15 门语言 Tree-sitter 抽取（Rust、TypeScript/TSX、JavaScript、Python、Go、SQL、Shell、Swift、C、C++、PowerShell、Java、Kotlin、Objective-C、Zig）+ 确定性 SQL DDL（8 种可选 feature 组合，默认 `lang-all`）。在 `RustGraph` 自身 3-crate Rust 仓库（v0.4.0，R17 `5d72341`，direct Release A/B 实测）上，`calls` 边静态解析率为 **`55.18%`**（74 索引文件，direct Release A/B `54.94% -> 55.18%`，`4,716 / 8,547`），并配合安全的 Rust/JS/TS/Python/Go 标准库噪声剪枝；35 题 6 语言金标准 F1 为 `0.8837`（`--lang` 为 `0.9548`，召回 `97.94%`）；在仓内公开受控回归夹具上：Wave 2 四语言 44 例跨文件调用 `100.0%` 召回 / `0` 误报（[r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)）、`git cat-file --batch` 内存基线 + `public_api_guard`（`0% -> 100%`）与 `git mv` 全文件重命名（`0% -> 100%`）及纯注释零误报（[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)）、R12 Node/Python 标准库安全剪枝与 Rust workspace 别名/枚举变体精度（[r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)）及 3 跳义务感知 `select_minimal_tests`（夹具召回 `0% -> 100%`）。 v0.4.0 直接 Release A/B（真实自仓，固定 `5d72341` 快照，74 索引文件）测得 `type_ref` 达 `87.69%`（`62.30% -> 87.69%`）、`sql_table` 达 `89.70%`（内联 `CREATE TABLE/VIEW` DDL，`0` 假符号）、全图解析率达 `64.54%`（`52.80% -> 64.54%`）。另行在受控跨语言回归夹具（[r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)）上，2–3 段 `rpc_dispatch` 动作绑定 `7/7`（`100%`，`0` 自环、`0` 误报）。
  - R14 自定义 `Result`/`Option` 包装别名与拆分 `impl` 接收者精度夹具：[r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs)
  - R15 跨 crate 签名与 `.rmeta`/`build.rs` 静态审计夹具：[r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs)
  - R16 多 worktree 去重与 `cg_edges` 瘦身夹具：[r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)
  - R17 `type_ref`/`rpc_dispatch`/内联 SQL 精度夹具：[r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)
  - R18 惰性健康度缓存、linked-worktree 增量提速与跨 crate 别名/生产优先调用方夹具：[r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)
  - R19 核心紧凑 Markdown 格式化器、实时 `read_evidence`、宽容 MCP 参数与零降智 `review_brief` 夹具：[r19_core_markdown_and_ergonomics.rs](crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs)
  - R20 四语言 struct/interface/enum 字段索引、守卫字段追踪、Rust/JS/ESM 值引用与多行调用点、升级版 `select_tests` 与 `1/N` `cochange_peers` 衰减夹具：[r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)
- **100% 纯安全 Rust 与严格 Git Worktree 隔离**：`rustgraph-mcp` 与 `t3-core` 均采用 `#![forbid(unsafe_code)]`；`STRICT` SQLite 存储（`schema_version = 3`、12 张辅助表 `WITHOUT ROWID` 主键聚集、`DELETE` journal 零 `-wal`/`-shm` 残留、`auto_vacuum = INCREMENTAL`）+ 零写只读 VFS（`t3_strict_ro`）与 fail-closed WAL 文件头守卫；linked worktree 叠加 base scope，墓碑严格隔离、互不串扰。 v0.4.0 多 worktree 去重（R16 `e474aba`）经 `cg_wt_shares` + 不可变 `s<N>` 共享槽将 4-worktree DB 缩小 `-51.1% ~ -53.0%`（`cg_edges` `-58.3% ~ -78.9%`、freelist `0` 页、`wt4` Resident 快照 `-37.5%`），且 `Store == Resident` 完全一致；R14（`0d7a18c`）解析自定义 `Result`/`Option` 包装别名与拆分 `impl` 接收者，R15（`1c5b159`）新增跨 crate 单行被调签名（`context_pack_v3` 与 `review_brief`（默认 `12 KiB`） 中 `0% -> 100%`）及 `.rmeta` 扇出 / `build.rs` 静态审计。 直接 Release A/B 实测（400 文件多语言 4-worktree 叠加，N=20 交替，`v0.3.0` vs `v0.4.0`）：`graph.sqlite` 缩小 `-21.54%`（`10.14 -> 7.95 MiB`、`cg_symbols -43.68%`、`cg_files -44.20%`、覆盖零下降且每视角 `+133` 边），热查询噪声内持平（Mean 绝对变化 `<= 2.02%`；取舍：`wt3` 单文件增量索引 P50 `+41.6%`）。 在该去重布局基础上，**v0.5.0（R18 `029958d`，与 `v0.4.0` 直接 Release A/B）**将激活 `s1` 共享槽（`cg_wt_shares = 1,080`，每视角 417 文件）全场景下的 `wt3` 单文件增量 P50 缩短 **`-22.72% ~ -34.97%`**（`AS1 124.04 -> 80.66 ms` / `1.54×`、`AS2 -25.63%`、`AS3a -28.15%`、`AS3b -22.72%`，`freelist_count = 0`、覆盖零下降）；在 `large_1200`（1,200 文件 / 997 `module_deps`）上将同代健康度热查提速 **`268.10×`**（`bloat_signals` `1,083.7 -> 4.042 µs`）与 **`136.30×`**（`detect_cycles` `522.6 -> 3.834 µs`；Resident 热查 `0.542 / 0.125 µs`、`Store == Resident`、严格零写入；如实披露取舍：首次冷调 `430 / 385 µs`、`managed_bytes +0.29%–0.36%`、4 边小图地板 `1.90×`）；并将 `callers("review_brief", 1, 15)` 生产调用方召回率由 **`0% -> 100%`**（`tools.rs:557` 严格 Rank #1；自仓 `calls +4` / `ALL +8` 达 `64.56%`，冷索引 P50 `-3.21%` 含 1 次 `519.96 ms` P95 离群，RO Hook `60/60` 严格零写入）。

## 工程边界：Tree-sitter vs LSP（能解什么 / 刻意不猜什么）

**RustGraph 是静态 Tree-sitter AST + 导入/接收者/类型事实启发式解析引擎，不是完整编译器或 LSP（`rust-analyzer` / `tsc` / `gopls`）。** 我们把能力边界直接放在首页：

- **先报真实仓库静态解析率（`55.18%`）**：以 `RustGraph` 自身 3-crate Rust 仓库为例（v0.4.0，R17 `5d72341` 实测；direct Release A/B），`calls` 边静态解析率为 **`55.18%`**（74 索引文件，`4,716 / 8,547`；R12 `91772e6` 历史实测为 `54.86%` = `4,082 / 7,441`）；剩余约 `45%` 为外部第三方 crate、动态派发/trait 对象、宏展开或未标注闭包。**RustGraph 的设计原则是“宁可保持未解析，也不靠尾名乱猜制造假调用者”。** 在 R12（`91772e6`）中，Node（`node:*` / 内置模块）与 Python 标准库安全剪枝同样严格保留局部遮蔽（shadowing）、相对导入与通配符命名空间；Rust workspace 类型别名与枚举元组变体在缺乏明确导入/类型证据时拒绝做词法尾名兜底。 v0.4.0 中（R17 `5d72341`），全图解析率升至 `64.54%`（`52.80% -> 64.54%`，`+11.74 pp`），CLI 只读 `hook` 持平（N=30 P50 `3.66 ms -> 3.77 ms`，严格零写入；进程内 RO Hook P50 `58.9 µs` / P95 `68.7 µs`），冷索引如实有取舍（N=10 P50 `296.15 ms -> 363.54 ms`，`+22.8%`，为额外复合边解包付出）。
- **明确区分「受控回归夹具」与「任意真实代码库」**：本 README 中所有 `100.0%` 召回或 `0` 误报均指**仓内公开可复现的受控回归夹具**，绝不暗示“对任意生产代码全局 100% 召回或绝对 0 误报”：
  - Wave 2 四语言 44 例跨文件调用夹具：[r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)
  - R11 `git mv` 全文件重命名与 `public_api_guard` 夹具：[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)
  - R12 Node/Python 标准库安全剪枝与 Rust workspace 别名/变体精度夹具：[r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)
- **与编译器 / LSP 互补的分工边界**：

| RustGraph 解决什么 | RustGraph 刻意不猜什么（交给编译器 / LSP） |
|---|---|
| 15 语言毫秒级跨语言索引，零构建步骤、零项目预热 | 跨第三方 crate / 外部包的完整类型推导与复杂泛型/trait 求解 |
| 严格 Git linked-worktree 叠加隔离与 `< 5 ms` 零写只读 Hook | 过程宏/声明宏展开与编译期代码生成 |
| 基于导入/重导出/别名/接收者的调用与影响面图谱、有界上下文包、Diff 感知 `review_brief`（默认 `12 KiB`） 与最小测试提示 | 动态派发/运行时反射目标、跨无关模块的裸尾名猜测，或替代 `cargo check` / `tsc` / `go vet` / LSP 做编译期正确性检查 |

需要毫秒级跨语言/Worktree 图谱、依赖影响面与有界 Agent 上下文时用 RustGraph；需要完整编译期类型检查、宏展开与全语义重构时，始终以 `cargo check` / `tsc` / `go vet` / LSP 为准。

## 做项目全过程实测提升

真实 AI 编程不是一次孤立搜索，而是从扫仓理解、精准提取、动手改码、跑测构建到审查上线的 5 步闭环。RustGraph 以本地单二进制、零网络引擎贯通全程：

```mermaid
flowchart LR
    RG["本地 rustgraph 引擎 (零网络 · 零遥测)"]
    S1["1. 扫仓 · skeleton & context_pack (-99.71% vs 盲读42文件)"]
    S2["2. 提取 · context_pack_v3 & read_evidence (-82.0% vs JSON)"]
    S3["3. 写码 · blast_siblings & 跨文件调用 (44例夹具 100%)"]
    S4["4. 选测构建 · select_minimal_tests (R11夹具 0% → 100%)"]
    S5["5. 审查上线 · review_brief ≤ 12 KiB 默认 & API 守卫"]
    RG --> S1
    S1 --> S2
    S2 --> S3
    S3 --> S4
    S4 --> S5
    S5 -.-> S1
```

### 保护 AI 编程额度 & 降低高频触发限流/风控风险

在大中型仓库中，AI 编程 Agent 若缺乏代码图谱，通常会退化为盲读模式：单轮动辄拉取 **15–42 个整文件**与数 MB 全量 Diff（**`500K–5.4M` 字符**），并伴随密集的 `grep` / `read_file` 工具调用。这种请求形态极易在短时间内打爆 5 小时或日额度上限、频繁触发服务商 **TPM / RPM 限流**，甚至因异常高频大流量的自动化尖峰请求引发订阅账号风控或限制风险。

RustGraph 从**工程根因**出发，全程在本地解决上下文膨胀与高频调用问题——**100% 本地运行、零网络、零遥测**：

- 将大段整文件与全量 Diff 盲读压缩 **`-78%` ~ `-99.7%`**（其中 `-99.71%` 为相对 Agent 盲读 42 个完整源文件，而非相对人工 `ripgrep`），每轮严格落在图谱排序的有界字节预算内。
- 将 3 次以上链式图谱/Diff 查询收敛为单次 Diff 感知 `context_pack(include_diff=true)`（相对 3 工具组合字节再降 **`-63.7%`**、P50 延迟再降 **`-52.4%`**）。
- 从源头削平 Token 尖峰与高频调用风暴，让重度 AI 编程长期稳定运行在健康、低消耗、低风控的配额区间。

### 5 阶段做项目全过程对照表（仓内实测与公开夹具）

| 项目阶段 | 核心原语 | 真实工作流与仓内受控夹具实测 |
|---|---|---|
| **① 扫仓理解（Explore）** | `skeleton` + `context_pack` | 553 文件仓定位核心逻辑由 **`2,051K → 6.0K` 字符**（**`-99.71%`**，相对 Agent 盲读 42 个完整源文件而非人工 `ripgrep`，单次省 `~51.1万–58.4万` tokens）；架构摸底降 **`-96.80%`**；6 语 35 题金标准 F1 达 **`0.9548`**（`--lang`，召回 **`97.94%`**，原版 **`0.8837`**）；打包/压缩产物噪音 **`100%`** 清除。 |
| **② 精准提取（Extract）** | `context_pack_v3` + `read_evidence` | `context_pack_v3` 相对 v2 / JSON 再降 **`-78.2%` ~ `-83.1%`**；v0.6.0（R19 `345a38f`）将全部 12 个 MCP 工具切换为默认紧凑 Markdown（双仓直接 Release A/B 全 11 查询工具合计再省 **`-55.07%`**，语义留存 **`99.86%`**；`read_evidence` 较 JSON 省 `-82.0%` / `5.6×`，支持免 `fileSha` 的 `"path:start-end"` 实时速读，`read_evidence_fair` 多文件公平切片覆盖提升 **`9×`**）；单次 Diff 感知 `context_pack(include_diff=true)` 对比 3 工具组合再省 **`-63.7%`** 字节 / **`-52.4%`** P50 延迟。 v0.8.0：批量 `search`（最多 8 词、单快照）、`read_evidence` 默认 `16 KiB`/`32 KiB`、逐行 `{n}\|` 编号证据。 v0.8.1：紧预算精确锚点/引用恢复（`0/40 -> 40/40` 有效轮、`160/160` 回读）；单个 ASCII 未命中经精确 SQL/FTS5/拆词 FTS5 跳过全扫（仅靠中缀/注释/跨字段命中的结果可能丢失）。 v0.9.0：普通 INSERT 符号写入（受控实验 `825.1 -> 119.8 ms`）、JS/TS 跳过不可能命中扫描与前置解析调度使 Large-RustTS 冷建库 P50 降低 `-25.44%`（链接工作树裸 Hook `25.056 -> 5.267 ms`，仍高于 `5 ms`）。 v0.10.0：L1 惰性重绑定、L2 CSR/PageRank 与 P4 零重读交接及 L2a 惰性解析索引将 `hook-mixed` 降 `-87.1%`（`7.75×`）、单文件增量降 `-34.0% / -33.6% / -27.8% / -9.3%`、P4 注释行 `edit → search` 降 `-39.6%`。 |
| **③ 写码防漏（Code）** | `blast_siblings` + 跨文件调用与重命名图谱 | 改前影响面与同构兄弟排查省 **`-98.36%`** 字符（相对盲读 15 个整文件）；真实自仓 `calls` 静态解析率为 **`55.18%`**（74 索引文件，v0.4.0 R17 `5d72341` direct Release A/B `54.94% -> 55.18%`，`4,716 / 8,547`，外部 crate/动态派发/宏刻意不猜）。在仓内公开受控夹具上：Wave 2 四语言 44 例跨文件调用召回 **`54.5% → 100.0%`**（误报 **`6 → 0`**，[r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)）、`git mv` 多行模块重命名全文件召回 **`0% → 100%`**（[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)），R12 验证 Node/Python 标准库安全剪枝与 Rust 别名/变体精度（[r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)）。 R17 直接 Release A/B（真实自仓，74 索引文件）进一步将 `type_ref` 提升至 `87.69%`、`sql_table` 提升至 `89.70%`（内联 `CREATE TABLE/VIEW` DDL，`0` 假符号）、全图解析率提升至 `64.54%`。另行在受控跨语言夹具（[r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)）上，2–3 段 `rpc_dispatch` 动作绑定 `7/7`（`100%`，`0` 自环、`0` 误报）。 v0.5.0（R18 `029958d`，[r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)）进一步解析 Rust 跨 crate `{self as alias}` 与前导 `::` 重导出（`calls +4` / `ALL +8`，`64.51% -> 64.56%`），并在各深度截断前按生产优先排序 `callers()`（`callers("review_brief", 1, 15)` 生产召回 `0% -> 100%`，`tools.rs:557` Rank #1）。 v0.7.0（R20 `c5b69c0`，[r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)）新增四语言 struct/interface/enum 字段索引（`0/6 -> 6/6`、跨 crate 守卫字段 `0 -> 1`、泛化短名 `0 FP`）、Rust/JS/ESM 非调用值引用与静态 `await import('./x')`（`1/13 -> 13/13`，`0 FP`）及同函数多行 `callers` 完整保留（`1/3 -> 3/3`、紧凑 `:14,15,16`），自仓全图已解析边率由 `64.36% -> 67.89%`（`+1,700` 已解析边；如实披露取舍：冷索引 P50 `+41.42%`，DB `+13.47%`）。 v0.8.0：字面量经 AST 反查正文命中、生产优先排序、跨文件多样性。 |
| **④ 精准测试与 Build 通过率（Test & Build）** | `select_minimal_tests` + R11 Diff 义务 | 融合 3 跳反向调用链 + 测试导入亲和度 + R11 Diff 真实 `impact_between` 义务（删除调用方、重命名导入方、跨语言 `routes.ts -> client.ts -> client.test.ts` 契约消费方），在 R11 受控 Diff 义务夹具上将义务覆盖与精准测试召回由 **`0% → 100%`**。 v0.7.0（R20 `c5b69c0`，[r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)）进一步扩展 `select_tests` 覆盖同文件 `#[cfg(test)]`、跨 crate 集成测试、JS/TS 与共变契约测试（Rust `1/4 -> 4/4` 且过滤非标注 helper `0` 误选；JS/TS `1/6 -> 6/6` 且 `0 FP`）。改码迭代期先跑命中单测提前拦住断链与编译/回归失败，收口再过全量构建——在 RustGraph 自身零信任 CI 上持续验证 **`706/706`** nextest + 连续 3 轮全工作区 soak `0` flake、`clippy -D warnings`、`cargo deny` 与 GitHub Actions 3 项 CI 作业（`ubuntu-latest`、`macos-latest`、`cargo-deny`）全绿。 |
| **⑤ 审查与上线（Review & Ship）** | `review_brief` + `public_api_guard` + 只读 Hook | `review_brief` 默认预算 **`12 KiB`**（`--budget 4096` 为 `<= 4 KB`）（省 **`-82.4%` / `5.7×`**，按旧版 `<= 4 KB` 封顶实测；v0.8.0 默认 12 KiB），v0.6.0（R19 `345a38f`）新增零降智优先截断与重复 `ContractConsumerUpdate` 聚合（`×N refs`，`2 KB` 与 `4 KB` 下均 **`100%`** 保留 P0 破坏性 API 与本仓未改直接调用方），v0.7.0（R20 `c5b69c0`）新增字段签名变更风险抬升（`medium -> high` + `public_api_guard`）及 `cochange_peers` 平滑 `1/N` 衰减至 `150` 文件（50 文件真实功能提交精准召回，160 文件批量迁移 `0` 噪声）；单进程 `git cat-file --batch` 内存基线在公开回归夹具上实现 3 类高频漏网 Bug **`100%`** 召回 + `base_files` 模式 `public_api_guard` 公共 API 破坏夹具召回 **`0% → 100%`**（即使 `0` 内部调用方也能拦住）+ **`0%`** 存量噪音泄露 + 纯注释改动 **`0`** 误报（[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)）；严格 Git linked-worktree 叠加隔离 + **`0.20–0.24 ms`** 零写只读 Hook。 v0.8.0：`-old/+new` Diff 片段、Top-K 调用方/守卫 ±6 行、默认预算 `12 KiB`（`--budget 4096` 为 `<= 4 KB`）。 |

## 安装与构建

可直接从 [GitHub Releases](https://github.com/kingmaozi/rustgraph/releases) 下载预编译 `macOS arm64` / `Linux x86_64` 二进制并核对 `SHA256SUMS.txt` 校验和。

或从源码安装（需要 `rust-toolchain.toml` 固定的 Rust `1.100.1` 工具链）：

```bash
cargo install --git https://github.com/kingmaozi/rustgraph rustgraph-mcp
```

或从源码构建：

```bash
git clone https://github.com/kingmaozi/rustgraph.git
cd rustgraph
cargo build --release -p rustgraph-mcp
./target/release/rustgraph --version
```

## 快速开始

先为仓库建索引，再用 CLI 查询：

```bash
rustgraph --root /path/to/repo index
rustgraph --root /path/to/repo status
rustgraph --root /path/to/repo search handle_request --limit 10 --format markdown
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
```

数据目录解析顺序：`--data-dir` 参数、`RUSTGRAPH_DATA_DIR` 环境变量、`$XDG_CACHE_HOME/rustgraph`、`$HOME/.cache/rustgraph`。以 `rustgraph mcp --root /path/to/repo` 启动 MCP Server（加 `--readonly` 时只读查询、不触发同步）。

批量搜索与有界上下文（v0.8.0）：一次 `search` 传多个词即可共享一个快照——`rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown`——省略 `--context` 时低扇出命中自动带 ±5 行窗口（`--context 0` 关闭）。用 `RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly` 调节托管常驻池（默认 `64 MiB`，钳制 `16..=512 MiB`；是托管字节，不是进程 RSS 硬限）。

## 10 秒在你自己的仓库里亲自实测

无需轻信 README 中的任何跑分——在任意你自己的代码库上直接复制以下 3 条命令，10 秒内亲测真实冷索引耗时、SQLite 实际磁盘体积、符号/边统计与实时 Diff 简报：

```bash
time rustgraph --root /path/to/your-repo index
rustgraph --root /path/to/your-repo status
rustgraph --root /path/to/your-repo review-brief --base HEAD --format markdown
```

- **`index`**：直接测得你当前仓库的真实冷索引墙钟耗时。
- **`status`**：打印精确的 `fileCount`、`symbolCount`、`edgeCount`、语言分布与 `dbPath`（直接对 `dbPath` 运行 `ls -lh` 即可核验 `graph.sqlite` 真实磁盘体积）。
- **`review-brief --base HEAD`**：基于你当前工作区改动生成实时 `12 KiB` 默认（`--budget 4096` 为 `<= 4 KB`） 审查简报（对比分支改动可将 `--base HEAD` 换为 `--base main`）。

## MCP 客户端配置

### Claude Code

```bash
claude mcp add rustgraph -- rustgraph mcp --root /path/to/repo
```

项目级 `.mcp.json`：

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

写入 `~/.codex/config.toml`：

```toml
[mcp_servers.rustgraph]
command = "rustgraph"
args = ["mcp", "--root", "/path/to/repo"]
```

### Google Antigravity (AGY)

全局配置写入 `~/.gemini/config/mcp_config.json`（或在 Antigravity App 中打开 **Plugins → Installed → MCP Servers → Copy Config File Path** 获取实际配置文件路径；插件分发使用 `plugins/<plugin-name>/mcp_config.json`）：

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

校验与管理：在 Antigravity CLI 中执行 `/mcp` 查看或重载服务；在 Antigravity App/IDE 中于 **Software Engineering** 布局下通过 **Plugins → Installed → MCP Servers**（或编辑器侧栏 **... → MCP Servers**）查看状态。

### Muse Code

支持一行 CLI 注册（用户全局写入 `~/.config/muse/settings.json`，加 `--project` 写入仓库根目录 `.mcp.json`）：

```bash
# User-global (~/.config/muse/settings.json)
muse mcp add rustgraph -- rustgraph mcp --root /path/to/repo

# Project-scoped (<repo>/.mcp.json)
muse mcp add rustgraph --project -- rustgraph mcp --root /path/to/repo
```

或手动在 `~/.config/muse/settings.json`（或 `<repo>/.mcp.json`）的 `mcpServers` 下添加：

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

运行 `muse mcp list` 验证挂载状态。

### Cursor

项目级 `.cursor/mcp.json`：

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

### 通用 MCP 客户端

任意 stdio MCP 客户端均可使用相同形态；在 `env` 中设置 `RUSTGRAPH_DATA_DIR` 可固定落盘数据目录：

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

## MCP 工具

服务端经 stdio JSON-RPC（`initialize`、`tools/list`、`tools/call`）暴露 12 个 `rustgraph_*` 工具：

| 工具 | 必选参数 | 可选参数 | 用途 |
|---|---|---|---|
| `rustgraph_status` | — | `sync`, `format` | 索引统计 |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | 模块与枢纽摘要 |
| `rustgraph_search` | `query` 或 `queries`（最多 8） | `lang`、`kind`、`limit`、`context_lines`（`0..10`）、`with_body`、`format` | 按名/字面量查找；最多 8 词在单快照批量查询，低扇出命中自动 ±5 行窗口 |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | 追踪入边调用者 |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | 追踪出边被调者 |
| `rustgraph_impact` | `symbol` | `depth`, `format` | 受影响符号与文件 |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | 影响面、同构兄弟与测试 |
| `rustgraph_context_pack` | — | `query`、`symbols`、`files`、`changes`、`base_ref`、`include_diff`、`inline_snippets`、`lang`、`budget_bytes`、`max_anchors`、`max_evidence`、`max_tests`、`format` | 有界证据包（Diff 感知；默认内联至多 4 段正文 + 1 个调用方，`inline_snippets:false` 关闭） |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`、`max_total_bytes`（默认 `32768`）、`max_bytes_per_snippet`（默认 `16384`）、`format` | 读取证据片段；一次调用批量传入多个 ref |
| `rustgraph_review_brief` | — | `changes`、`base_ref`、`budget_bytes`（默认 `12288`；`4096` 为 `<= 4 KB`）、`inline_snippets`、`max_depth`、`max_tests`、`format` | Diff 或范围审查简报，含 `-old/+new` 片段与 Top-K 调用方/守卫 ±6 行 |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | 经常共同变更的文件 |
| `rustgraph_select_tests` | `changed_files` / `changes` / `base_ref` / `include_diff=true`（四选一至少提供其一） | `max_tests`, `format`（可叠加其余 Diff/文件入参） | 最小测试计划（Diff 入参含义务覆盖） |

全部 12 个 MCP 工具均支持可选参数 `format`（取 `markdown` 或 `json`），且**自 v0.6.0 起默认返回紧凑 `markdown`**（相对 `v0.5.0` 合并载荷降 `-55.07%`；需结构化 JSON 可显式传 `"format": "json"`，CLI `rustgraph status`/`index`/`hook` 继续默认 `json` 以兼容脚本）。列表参数（`targets`、`symbols`、`files`、`paths`、`changed_files`）支持字符串数组或单字符串，并提供宽容别名兼容（`relPath`/`path`、`files`/`paths`、`target`、短形 `changes[]`，匹配当前工作区的 `projectRoot` 放行、越界 `projectRoot` 严格拒绝）；`refs` 支持 `"path:42"` / `"path:L10-L40"` 简写、免 `fileSha` 实时范围对象或 `rustgraph_context_pack` 返回的完整 `EvidenceRef`；`changes` 支持简写字符串/对象或完整 `ChangedRange`；向 `rustgraph_context_pack` 或 `rustgraph_select_tests` 传入 `include_diff=true` 或 `base_ref` 时会自动解析工作区或基线 Diff 并经单进程 `git cat-file --batch` 加载内存基线。

## CLI 参考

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

常用示例：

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

## 实测提升效果与资源占用

以下数据均来自 Apple Silicon（macOS）隔离临时目录中的 Release 构建实测，记录见 [CHANGELOG.md](CHANGELOG.md) 与本仓可复现测试套件（`crates/t3-rustgraph/tests/`）。下文优先展示**完全同口径（apples-to-apples）**的同仓对比，并将查询延迟严格按三档口径（进程内常驻 CSR 查表 / 持久 MCP 端到端 / 冷启 CLI 子进程）分别标注，不混比进程内微秒与冷进程墙钟。

### 1. 与主流开源 CodeGraph 工具同仓对比（完全同口径 apples-to-apples）

Apple Silicon（macOS）独立隔离目录实测：同一份 **598 文件真实多语言仓**（521 源文件入库 / 约 12.5k 符号 / 约 78.7k 边）与 **35 题 6 语言金标准语料**。表头优先展示完全同口径的索引耗时、磁盘体积、内存与分发体量硬指标：

| 指标 | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **冷索引耗时** | **`0.93 s`**（快 `16.5×` / `3.5×` / `284×`） | `15.31 s` | `3.29 s` | `263.8 s` |
| **单文件增量** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **No-op 同步** | **`5–13 ms`**（report / wall） | `371 ms` | `701 ms` | `235.1 s` |
| **磁盘索引体积** | **`35.4 MB`** | `124.5 MB`（`3.5×`） | `208.5 MB`（`5.9×`） | `256.9 MB`（`7.3×`） |
| **峰值 OS RSS** | **`112.3 MB`**（常驻 CSR `11.0 MiB`；持久 MCP `~143–149 MiB`） | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **分发体积** | **`~30 MiB`**（15 语）/ **`~10 MiB`**（6 语） | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **`search` P50**（进程内 CSR / MCP / 冷启 CLI）² | **`4.63 µs`**（进程内常驻 CSR，非冷进程 CLI） / `0.30 ms` / **`9.5 ms`**（冷启 CLI） | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50**（进程内 CSR / MCP / 冷启 CLI）² | **`23.7 µs` / `0.26 ms` / `18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50**（进程内 CSR / MCP / 冷启 CLI）² | **`36.2 µs` / `0.27 ms` / `22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **Hook 只读打开 / MCP 冷启首包** | **`0.20–0.24 ms`** RO（零写入） / **`3.47 ms`** MCP P50 | — | — | — |
| **35 题 6 语言金标准 F1** | **`0.8837`** 原版 / **`0.9548`**（`--lang`，召回 `97.94%`） | `0.5281` | `0.4904` | `0.2987` |

1. 局部函数体修改为 `31.1 ms`；15 语言 Phase 1.6 实测为 `58 ms` report / `66.0 ms` wall（新增孤立函数 `69.9 ms`）。在 R9（400 文件夹具冷索引 `-11.0%`、CSR 构建 `-12.2%`）基础上，R13（`b9c29b3`，[r13_packed_csr_and_snapshot_speed.rs](crates/t3-rustgraph/tests/r13_packed_csr_and_snapshot_speed.rs)）将 `build_resident_snapshot` P50 再降 `-25.3% ~ -41.8%`（自仓 / 400 文件 `synth_400`）、受管常驻内存再降 `-11.55% ~ -15.08%`、自仓冷索引 P50 降 `-8.8%`（P95 `-13.4%`）、单文件增量 P50 降 `-5.7%`、`synth_400` 常驻 `search` P50 降 `-11.5%`（P95 `-27.3%`）。
2. 三档口径严格分开呈现、绝不混比：**进程内 CSR** = 598 文件快照上的进程内常驻 CSR 查表 P50（**非冷进程 CLI 启动**；`callees` depth 2 为 `0.79 µs`；独立 `rustgraph-mcp` 常驻 CSR 热查为 `0.07–0.23 ms`，扁平 Arena + `u32` CSR 提速 `7.1%–21.1%`）；**MCP** = 553 文件多语言仓上的持久 stdio MCP 端到端 P50；**冷启 CLI** = 598 文件快照上的全新 OS 子进程冷启墙钟 P50（与外部 CLI 工具完全同口径）。
3. `codebase-memory-mcp` 采用后台常驻 daemon 架构，`/usr/bin/time -l` 仅测得 CLI 发起进程本身，不含后台 daemon 内存。

### 2. 磁盘、内存与二进制占用空间

| 资源维度 | RustGraph 实测 | 对比与护栏 |
|---|---|---|
| **单二进制体积（全 15 语言 `lang-all`）** | **`~30 MiB`**（`29.97–30.13 MiB`） | 较 `CodeGraphContext`（`209.3 MB`）、`colbymchenry/codegraph`（`297.9 MB`）、`codebase-memory-mcp`（`336.3 MB`）**小 `7×–11×`**；零 Node/Python/Docker/向量模型依赖 |
| **单二进制体积（核心 6 语言）** | **`~10 MiB`**（`10.16 MiB`） | `t3-rustgraph` 关闭默认 feature 仅留 Rust/TS/JS/Py/Go/SQL（8 种可选语言 feature 组合） |
| **磁盘索引（`graph.sqlite`，约 30 文件仓）** | **`1.5–3.5 MiB`**（`1.47–3.47 MiB`） | 实测 29–33 文件仓（423–892 符号 / 3.5k–6.5k 边） |
| **磁盘索引（`graph.sqlite`，436–598 文件仓）** | **`31–50 MiB`**（约 `63 KB/文件`、`2.95 KB/符号`） | 598 文件同仓 **`35.4 MB`** vs `colbym` `124.5 MB`（**`3.5×`**）、`codebase-memory-mcp` `208.5 MB`（**`5.9×`**）、`CodeGraphContext` `256.9 MB`（**`7.3×`**）；常态 `DELETE` journal **零 `-wal`/`-shm` 残留** |
| **常驻 CSR 内存（`managed_bytes`）** | **`11.0–12.6 MiB`**（550–598 文件仓） | 纯安全扁平字符串 Arena（`Intern`）+ `u32` 索引（R9 `-5.0%`）+ R13 `PackedIndex` 扁平倒排表（受管常驻内存再降 **`-11.55% ~ -15.08%`**、`build_resident_snapshot` P50 缩短 **`-25.3% ~ -41.8%`**），仅占默认 `64 MiB` 预算的 `17%–20%` |
| **二进制 CSR 快照缓存（v0.8.0）** | 侧文件 `graph.csr.bin`，P50 `2,532,883 B`（79 文件仓）至 `19,898,464 B`（645 文件仓） | 一次性加速器：代际绑定头 + SHA-256 尾、纯安全检查解码，SQLite 为权威源且不一致时回退；删除侧文件安全无损 |
| **多仓库硬 LRU 内存护栏** | **旧 `90 MB`（实际 90000000 字节）下 `77.9 MiB` 历史结果 · 现默认池 `64 MiB` LRU 淘汰** | 历史结果（未在 `64 MiB` 下重测）：3 个 1,000 文件仓（共 3,000 文件 / 180,000 符号，合计 `77.9 MiB`）在旧 `90 MB`（90000000 字节）池下测得进程内常驻 CSR `search` P95 `1.46 µs`；现默认 `64 MiB` 池（`RUSTGRAPH_RESIDENT_BUDGET_MB` `16..=512 MiB`）下，超出预算的快照按 LRU 淘汰 |
| **整进程峰值 OS RSS** | 冷索引 **`74–114 MiB`**（598 文件仓 `112.3 MB`）· 持久 MCP **`~143–149 MiB`** | 较 `colbym`（`2,099 MB`）省 **`14×–19×`**、较 `CodeGraphContext`（`3,061 MB`）省 **`21×–27×`** |

**磁盘存储多轮瘦身机制（`schema_version = 3`）：**

- 构建/压缩产物双层过滤 + `.rustgraphignore`：**`100%`** 清除 bundle 噪音，不入索引。
- `PRAGMA auto_vacuum = INCREMENTAL` + `prune` 回收空闲页：清理后磁盘体积再降 **`-34.7%`**。
- 多 worktree 紧凑槽位（`cg_worktrees`：`w1`、`w2`…）+ 外部内容 FTS5（`content='cg_symbols'`）+ 无内容可删 FTS5（`content='', contentless_delete=1`）：避免跨作用域重复存文本。
- 12 张 `STRICT` 辅助表采用 `WITHOUT ROWID` 主键聚集 + 部分索引 `idx_cg_symbols_body_hash`（`WHERE body_hash <> ''`）：磁盘体积再降 **`-6.9%` ~ `-8.0%`**（`Impact` P95 同步降 `-20%`）。
- 安全多语言标准库噪声边剪枝：R8（Rust / Python / Go）将多语言夹具总边数降 **`-59.21%`**、库体积降 **`-13.76%`**，自仓 `calls` 解析率由 `47.51% -> 54.67%`；R12（`91772e6`）进一步扩展至 JS/TS Node（`node:*` / 内置模块）与 Python 标准库安全剪枝及 Rust workspace 类型别名/枚举变体解析，将 `RustGraph` 自仓 `calls` 解析率提升至 **`54.86%`**（`4,082 / 7,441`），已解析边 `0` 回归（[r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)）；v0.4.0（R17 `5d72341`，74 索引文件，direct Release A/B）进一步达 **`55.18%`**（`4,716 / 8,547`；对比 v0.3.0 的 `54.94% -> 55.18%`）。 R16（`e474aba`）进一步经 `cg_wt_shares` + 不可变 `s<N>` 槽去重 linked-worktree 共享：4-worktree DB 缩小 `-51.1% ~ -53.0%`、`cg_edges` `-58.3% ~ -78.9%`、freelist `0` 页（[r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)）。

### 3. Token 节省与上下文压缩（相对 Agent 盲读整文件 / 全量 Diff）

在真实 **553 文件多语言仓**（约 13.9k 符号 / 89.9k 边）上，按磁盘精确字符数对比 Agent 盲读整文件/全量 Diff 与 RustGraph 有界返回（按每 Token `3.5–4.0` 字符折算）。**基线说明**：诸如 `-99.71%` 等降幅均以**相对 Agent 盲读 42 个完整源文件**为对照基线，而非相对人工 `ripgrep`。

| 真实工作流场景 | Agent 盲读整文件 / 全量 Diff 基线 | RustGraph 有界返回 | 实测降幅（相对盲读） | 单次约省 Token |
|---|---:|---:|---:|---:|
| 定位理解核心功能（`context_pack` vs 盲读 42 个完整源文件） | 2,051,520 字符 | **6,046 字符** | **-99.71%** | **~51.1万–58.4万** |
| 改前影响面与同构兄弟排查（`blast_siblings` vs 盲读 15 个完整源文件） | 477,208 字符 | **7,829 字符** | **-98.36%** | **~11.7万–13.4万** |
| 大范围 47 文件 PR 影响评估（`impact_diff` vs 全量 diff + 47 改动文件） | 5,418,714 字符 | **41,798 字符** | **-99.23%** | **~134.4万–153.6万** |
| 全仓架构摸底（`architecture_slice` vs 完整模块源码） | 184,256 字符 | **5,900 字符** | **-96.80%** | **~4.5万–5.1万** |

在较小的 **29 文件 Rust 仓**（约 890 符号 / 6.5k 边）上，同样原语也可将盲读整文件/全量 Diff 上下文分别压降 **`-99.42%`**（`context_pack`）、**`-99.18%`**（`blast_siblings`）、**`-91.53%`**（`impact_diff`）与 **`-42.98%`**（`architecture_slice`）。

**协议与格式级压缩（相对 JSON / 多工具链式基线）：**

- `review_brief`：默认预算 **`12 KiB`**（`--budget 4096` 为 `<= 4 KB`），提示 Token 在旧版 `<= 4 KB` 封顶下降低 **`-82.4%`（`5.7×`）**（v0.8.0 默认预算已提高到 12 KiB）；单次 Git diff 调用同时将热态 `review_brief` 提速 `-54.2%`（`2.19×`）；v0.6.0 新增零降智优先截断与重复 `ContractConsumerUpdate` 聚合（`poly400` 聚合为 `×13 refs`，`2 KB` 下亦 `100%` 保留 P0 破坏性 API 与未改直接调用方）。
- `context_pack_v3`：信号排序 + 零分配 `ByteCounter` 紧预算裁剪，相对未压缩 v2 / JSON 再降提示 Token **`-78.2%` ~ `-83.1%`**，同时 P50 延迟下降 `-20.9%`。
- 单次 Diff 感知 `context_pack(include_diff=true)`：相对 3 工具链式组合字节再省 **`-63.7%`**、P50 延迟再降 **`-52.4%`**。
- **全部 12 个 MCP & CLI 工具**支持紧凑 `format: "markdown"`（自 v0.6.0 起 MCP 默认返回 Markdown，需 JSON 传 `"format": "json"`）：双仓直接 Release A/B 全 11 查询工具合计降 **`-55.07%`**（语义留存 `99.86%`；自仓 `-56.2%` / `poly400` `-48.7%`；`rustgraph_read_evidence` `-82.0%` / `5.6×`）。
- `read_evidence_fair`：多文件公平证据切片在同字节预算下将切片覆盖率提升 **`9×`**。

### 4. 代码理解精度、受控回归夹具与 Worktree 隔离

- **真实自仓静态解析率与 R12 标准库安全剪枝**：在 `RustGraph` 自身 3-crate Rust 仓库（v0.4.0，R17 `5d72341`；R12 `91772e6` 贡献了安全标准库剪枝与 Rust workspace 别名/变体精度）上，`calls` 边静态解析率为 **`55.18%`**（74 索引文件，direct Release A/B `54.94% -> 55.18%`，`4,716 / 8,547`），剩余约 `45%`（外部 crate、trait 对象/动态派发、宏展开、未标注闭包）刻意保持未解析而不靠尾名乱猜。R12 公开夹具（[r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)）验证了基于导入证据的 Node（`node:*` / 内置模块）与 Python 标准库安全剪枝（保留局部遮蔽、相对导入与通配符命名空间），以及 Rust workspace 类型别名与枚举元组变体解析（无证据时零词法尾名兜底）。 R14（[r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs)）解析自定义 `Result`/`Option` 包装别名与拆分 `impl` 接收者（受控召回 `12/12`、`0` 误报）；R15（[r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs)）覆盖跨 crate 签名（`0% -> 100%`、同 crate `+0 B`）与 `.rmeta`/`build.rs` 审计；R17（[r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)）覆盖上述 `type_ref`/`rpc_dispatch`/内联 DDL 精度。
- **35 题 6 语言金标准（Go / TS / SQL / JS / Rust / Python）**：原版口径 **`F1 = 0.8837`**（29/35 满分），加 `--lang` 过滤达 **`F1 = 0.9548`**（召回 **`97.94%`**、**`30/35` 满分**，共同 32 题不含 SQL 达 **`0.9655`**），领先 `colbymchenry/codegraph`（`0.5281`）、`codebase-memory-mcp`（`0.4904`）与 `CodeGraphContext`（`0.2987`）**35.6–58.5 个百分点**。
- **受控回归夹具 — Wave 2 四语言跨文件调用与 `git mv` 重命名**：在公开 44 例高难 Rust / TypeScript / Python / Go 回归夹具（[r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)：任意 workspace 布局、`pub use` 重导出、`#[path]`、`await`/`Promise<T>`、`tsconfig` 路径、Python 类型/联合注解、Go 多值 `:=` 与同包跨文件调用及跨包隔离）上，召回率由 **`54.5% -> 100.0%`**，误报由 **`6 -> 0`**；在公开 R11 重命名夹具（[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)）上，多行模块 `git mv` 重命名（纯移动及首行编辑移动）全文件符号与旧导入方召回由 **`0% -> 100%`**。
- **受控回归夹具 — Diff 感知 `review_brief` 与 `public_api_guard`**：自动通过单进程 `git cat-file --batch` 加载内存基线（上限 64 文件，非 Git / 未提交仓库优雅降级），实现 `SignatureChanged` / `Deleted` / `Renamed` 识别、残余调用方/契约消费方召回以及 `base_files` 模式 `public_api_guard`——在公开回归夹具上实现公共导出删除/签名破坏召回 **`0% -> 100%`**（即使 `0` 内部调用方也能拦住）、3 类高频漏网 Bug **`100%` 召回**、纯注释/空白改动 **`0` 误报**、存量噪音 **`0%` 泄露**（[r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)）。
- **受控回归夹具 — 义务感知最小测试选择（`select_minimal_tests`）**：融合 3 跳反向调用链（`direct_call > transitive_call > profile_coverage > test_import > module_or_stem`）、测试文件导入亲和度与 R11 Diff 真实 `impact_between` 义务（删除调用方、重命名导入方、跨语言 `routes.ts -> client.ts -> client.test.ts` 契约消费方），在受控 Diff 义务夹具上将义务覆盖与精准测试召回由 **`0% -> 100%`**。
- **Worktree 严格隔离与零写入安全**：linked worktree 经 `cg_worktrees` 紧凑槽位叠加 base scope，删除墓碑仅在本 worktree 生效、绝不跨 worktree 或跨项目污染；只读路径采用 `t3_strict_ro` 零写只读 VFS（真实 SQLite `SHARED` 锁、永不 `immutable=1`）、macOS 单系统调用 `O_NOFOLLOW_ANY` 及 fail-closed 20 字节 WAL 文件头守卫（`open_readonly_offline + project_skeleton` 实测 `0.205 ms` P50 / `0.389 ms` P95，远低于 `< 5 ms` 预算）。 R16（`e474aba`）共享在 4-worktree 夹具上保持 `Store == Resident` 完全一致，同时将 DB 缩小 `-51.1% ~ -53.0%`（[r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)）；v0.5.0（R18 `029958d`，[r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)）在激活 `cg_wt_shares = 1,080` 的 AS1–AS3b 场景下将 linked-worktree 增量 P50 缩短 `-22.72% ~ -34.97%`（`freelist_count = 0`），并为同代健康度查询提供零写缓存（`large_1200` 上 `bloat_signals` `268.10×`、`detect_cycles` `136.30×`，`Store == Resident`、严格零写入）。
- **透明的能力边界（结构检索 vs 语义概念检索）**：纯 FTS5 在精确/结构类符号检索上已达 `100%` 文件级 Hit@5，纯概念/跨语种语义提问则天然超出词法检索范围。RustGraph 默认坚持纯词法/结构检索，零内嵌模型权重或外部推理依赖。

每版实测对比表与 Schema 说明见 [CHANGELOG.md](CHANGELOG.md)，发版门禁与版本契约见 [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md)。

### 5. v0.10.0 对比 v0.9.0 实测提升（同机三版 A/B）

同机串行交替三版 A/B（`v0.7.0` / `v0.9.0` / R31 `712185d`，定稿于 `4a010a4`），脱敏语料：`Small-Rust`、`Large-RustTS`（含链接工作树 `P1a-wt`）、`Large-Polyglot`、`Corpus503`（均为 `schema_version = 3`）。全部原始样本保留、不做慢值过滤；P50/P95 采用最近秩。

| 场景 | v0.9.0 | v0.10.0 | 净提升 |
|---|---:|---:|---|
| `hook-mixed`（`Large-RustTS` linked wt，n=25） | P50 `59.475` / P95 `61.215 ms` | P50 `7.678` / P95 `8.294 ms` | `-87.1%` / `7.75×`（较 `v0.7.0` `5.97×`）；字节全等 |
| `impact(depth=3)` Store RO（删除 CSR，n=10） | `hot_sym_1` `293.258 / 300.908`；`hot_sym_2` `296.123 / 310.531 ms` | `238.711 / 247.721`；`239.475 / 251.941 ms` | P95 `-17.68%` / `-18.87%`（P50 `-18.60%` / `-19.13%`）；字节全等 |
| 单文件增量 `index` P50（n=10） | RustTS `419.909`；Polyglot `320.135`；`P1a-wt` `627.568`；Small `153.188 ms` | `276.969`；`212.560`；`453.425`；`139.002 ms` | `-34.0%` / `-33.6%` / `-27.8%` / `-9.3%` |
| P4 常驻 MCP `edit → search`（n=12） | 注释行 `427.558`（P95 `440.965`）；`pub fn` `1,370.574 ms` | `258.347`（P95 `264.692`）；`1,297.670 ms` | 注释行 `-39.6%`；新增 `pub fn` `-5.3%` |
| 四词批量搜索 P50（n=10） | RustTS `220.658`；Small `37.547`；Polyglot `140.308 ms` | `181.807`；`34.917`；`132.558 ms` | `-17.6%`（较 `v0.7.0` `9.49×`）/ `-7.0%` / `-5.5%`；4 词全命中 |
| 冷建库 P50（n=3） | RustTS `3,628.271`；Polyglot `1,389.292`；Small `370.552 ms` | `3,514.593`；`1,378.895`；`373.920 ms` | `-3.1%`（较 `v0.7.0` `-30.7%`）/ `-0.75%` / `+0.91%`（如实披露） |
| 冷启只读 MCP 首查 + RSS（n=10） | `Large-RustTS` `25.333 ms`（RSS `46.375 MiB`） | `24.962 ms`（RSS `46.516 MiB` / max `48.578 MiB`） | `-1.46%`（`<= 35 ms`，零挪账） |
| `hook-bare` 墙钟（n=25） | Small `5.669`；RustTS `5.969 ms` | Small `5.464`（P95 `6.085`）；RustTS `5.843 ms`（P95 `6.604 ms`） | `P95(bare)-P95(ver)` = `0.737 ms` / `1.346 ms` |
| 红线与等价校验 | `Corpus503` 8 KB 证据链 `40/40` | `706/706` 测试；`13/13` 契约；L2a `0` 边差异；`Store == Resident` `0`；`40/40`；RO `34/34` | 4 组 `0` 语义边差异；`34/34` 零写入 |

机制：L1 惰性重绑定（`store/scope.rs`、`query.rs`、`context.rs`）、L2 刀 1/3 CSR 与 PageRank 提速（`resident/csr.rs`、`store/rank.rs`）、刀 2 经 `RustGraph::open_or_sync_with_pool` 实现 P4 零重读交接及 L2a 惰性解析索引（`store/resolve.rs`），并合入公开 `.t3/` 工程宪章、`.agents/skills/` 与 G2 全后缀扫描（`253973b`）。披露：（1）3 项 `.t3/goals.json` 长期目标（`220 / 180 / 250 ms`）当前实测 `277.0 / 212.6 / 258.3 ms`（较 `v0.9.0` 降 `33.6%–39.6%`，余量来自单构建器 `csr::load` 与原子落盘）；（2）CLI `hook-bare` 墙钟 `5.46–5.84 ms` 含 `~4.3–4.8 ms` macOS 进程启停底噪（Rust `main` `~1.02 ms`，不扣 OS 常数）；（3）`P1a-wt` 链接工作树 `cg_pagerank` 存在 1-ULP IEEE-754 f64 累加序微差 `1.355e-20` vs `v0.9.0`（`1.735e-18` vs cold），`fan_in` 与 `community_id` 差异均为 `0`。`t3-rustgraph` 仍为 `0.1.0` ABI、`schema_version = 3`、12 个 MCP 工具、`0` 新增 `unsafe`；存量库零写原位只读打开、免迁移。完整表格见 [CHANGELOG.md](CHANGELOG.md)。

## 工作区与存储

- `crates/t3-core` — 纯安全原语（`SafePathGuard`、`FlockGuard`、`VerifiedProjectIdentity`、`WorktreeContext`、`ro_vfs`、`sha256_hex`、`T3Error` / `T3Result`），零 `unsafe`。
- `crates/t3-rustgraph` — 代码图谱引擎：Tree-sitter 抽取、SQLite 存储、查询与上下文 API。
- `crates/rustgraph-mcp` — `rustgraph` 二进制：CLI + stdio MCP Server。

存储采用 `STRICT` SQLite 表（12 张辅助表 `WITHOUT ROWID`）+ `DELETE` journal + 增量 vacuum + `cg_worktrees` 紧凑槽位 + FTS5 全文搜索。直接读取 SQLite 的下游工具应遵循 [CHANGELOG.md](CHANGELOG.md) 中的槽位解析、`WITHOUT ROWID` 与按 `rowid` 回联指引。

## 文档导航

- [CHANGELOG.md](CHANGELOG.md) — 发版记录、每版实测对比与 Schema 说明。
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — 发版门禁与版本契约。

## 协议

MIT License，见 [LICENSE](LICENSE)。
