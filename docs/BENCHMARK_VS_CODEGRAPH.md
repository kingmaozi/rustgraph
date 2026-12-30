# 对标评测体系：RustGraph (t3-codegraph) vs 外部 CodeGraph

## 1. 对照组与固定夹具

| 代号 | 对象 | 说明 |
|---|---|---|
| `rg-v0.1.0` | 本仓基线 `t3-codegraph v0.1.0`（`t3-hub@27216c1`） | 逐字基线，Phase 1 每次改动与它对比 |
| `rg-dev` | 本仓开发分支 | 被测对象 |
| `cgc` | CodeGraphContext | 外部工具（以其官方安装与默认配置为准，记录版本/commit） |
| `cm-mcp` | codebase-memory-mcp | 外部工具，同上 |
| `gitnexus` | GitNexus | 外部工具，同上 |

夹具要求（可复现、固定 commit）：

- **F1 微型多语言**：Rust+TS+Python+Go+SQL 各 1–2 文件，含跨文件调用、接口实现、SQL 表引用（同契约测试夹具的放大版）；人工标注「真实调用边集合」作为精确率/召回率金标准。
- **F2 中型真实仓**：固定 commit 的开源仓快照（如本机 `t3-hub@27216c1` 的只读副本），文件数百级，含真实模块环与大文件。
- **F3 Worktree 夹具**：base + linked worktree（改 1 文件、删 1 文件、增 1 文件），验证 overlay 隔离。
- 每个夹具记录：repo 路径（脱敏别名）、commit SHA、文件数/行数、生成脚本、测试机（芯片/内存/OS）、工具版本。产物落 `bench-results/<date>-<fixture>-<tool>/`（gitignore，不入仓）。

## 2. 指标体系

| 类 | 指标 | 定义 | 采集方式 |
|---|---|---|---|
| 索引 | 冷索引耗时 | 空 hub 目录 → 首次 `open_or_sync` 完成总时长（含 tree-sitter 抽取+落库） | `SyncReport.elapsedMs` + 外层计时交叉验证 |
| 索引 | 增量单文件耗时 | 改 1 文件后再次 `open_or_sync` 的 `elapsedMs`（应只重索引该文件，`indexedFiles=1, unchangedFiles=n-1`） | 同上重复 5 次取中位 |
| 延迟 | 查询 P50/P95 | `search`/`callers`/`impact`/`project_skeleton` 各 100 次抽样（固定 query 集） | 进程内 `Instant` 计时，报分位 |
| SLA | Hook 只读路径 | `open_readonly_offline` + `project_skeleton(6,5)` 耗时与零写入 | 必须 `<5ms`；前后 `graph.sqlite` mtime/size 不变、无新 sidecar |
| 体积 | DB 体积 | `graph.sqlite` 字节数（及/文件、/符号单价） | `stat` |
| 内存 | 峰值 RSS | 冷索引与查询期峰值常驻集 | `/usr/bin/time -l`（macOS `maximum resident set size`）或等价工具 |
| 质量 | 调用边精确率/召回率 | 对 F1 金标准边集合的 P/R（按 `src→dst` 符号对计，跨语言边单列） | 导出边集与金标准求交 |
| 质量 | 误报环 | 无环夹具上报告的模块环数（应为 0） | `detect_cycles()` |
| 隔离 | Worktree 隔离 | F3 下三类断言：worktree 独有符号 base 不可见、base 已删符号 worktree 不可见、改动互不串扰 | 契约式断言脚本 |
| 规模 | 符号/边覆盖 | `status.fileCount/symbolCount/edgeCount` 与人工计数偏差 | `status()` |

## 3. 本机基线参考数（既有实测快照，非本轮新测）

- `<reference-monorepo>` 当前 `graph.sqlite` 约 **39.34 MB**，涵盖 **623 文件 / 13,335 符号 / 59,233 边**（任务下发时的 `<hub-dir>/codegraph/` 实测快照；本机复核见 `<hub-dir>/codegraph/<reference-monorepo>-*/graph.sqlite` 约 39M 量级）。
- 由此得量级单价（仅作数量级参照，正式评测以固定夹具实测为准）：约 63 KB/文件、2.95 KB/符号、边/符号比约 4.4。
- Phase 1 的目标不是「比外部工具快多少倍」，而是：同等金标准 P/R 下冷索引与增量耗时不劣化于 `rg-v0.1.0`，Hook 只读路径持续 `<5ms`，DB 体积/符号不出现数量级膨胀。

## 4. 实测模板（复制填写）

```text
日期 / 夹具(F1|F2|F3, commit) / 工具与版本 / 测试机(OS, 芯片, 内存) / hub 目录(隔离临时目录)
冷索引:        elapsedMs=___ 外层s=___ indexedFiles=___ DB=___MB RSS峰值=___MB
增量(改1文件):  elapsedMs中位(5次)=___ indexedFiles=___ unchangedFiles=___
查询P50/P95:   search=___/___ms callers=___/___ms impact=___/___ms skeleton=___/___ms
Hook只读:      open_readonly+skeleton=___ms (<5ms?)  零写(mtime/size/无sidecar)=PASS|FAIL
质量(F1):      边P=___ R=___ (跨语言边P/R=___/___) 误报环=___
隔离(F3):      PASS|FAIL (逐项断言结果)
结论:          相对 rg-v0.1.0 变化___；相对外部工具差距___；下一步___
```

## 5. 纪律

- 一切对比在隔离临时 hub 目录进行（`TMPDIR` 下新建），**禁止**对 `<hub-dir>/codegraph/` 真实索引做写操作；只读统计真实库时用 `open_readonly_offline`。
- 每组数据至少重复 3 次报中位；冷索引首跑含编译/缓存效应时单列并说明。
- 不达 SLA（Hook ≥5ms、零写被破坏、隔离失败、金标准 P/R 显著回退）即 BLOCK，不以「平均更快」抵消。

## 6. 2026-12-26 Phase 1（`f04f54b` / R4 盲审 PASS）真实实测战报

测试机：Apple Silicon macOS；全部工具均在独立隔离目录执行、零全局安装、零污染宿主配置。

### 6.1 598 文件真实仓快照性能（20 轮热查询 P50/P95）

| 工具 / 版本 | 冷索引 | 峰值 RSS | 单文件增量 | No-op | Search P50/P95 | Callers P50/P95 | Impact P50/P95 | Hook RO P50/P95 | 索引体积 | 分发体积 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **RustGraph Phase 1 (`f04f54b`)** | **3.07 s** | **74.4 MB** | **219 ms** | **84 ms** | **11.4 / 12.2 ms** | **19.8 / 21.4 ms** | **24.9 / 25.8 ms** | **0.113 / 0.143 ms** | **31.1 MB** | **9.7 MB** |
| RustGraph v0.1.0 (`d8fc6b1`) | 2.43 s | 70.5 MB | 271 ms | 95 ms | 12.4 / 13.0 ms | 33.8 / 34.9 ms | 308.0 / 311.9 ms | 0.111 / 0.133 ms | 23.1 MB | 9.5 MB |
| colbymchenry/codegraph 1.6.7 | 15.31 s | 2,099 MB | 726 ms | 371 ms | 141.0 / 146.7 ms | 147.2 / 149.8 ms | 154.6 / 163.0 ms | — | 124.5 MB | 297.9 MB |
| codebase-memory-mcp 0.13.0 | 3.29 s | 5.8 MB* | 3,532 ms | 701 ms | 709.8 / 1,757 ms | 1,415 / 2,454 ms | 702.9 / 716.4 ms | — | 208.5 MB | 336.3 MB |
| CodeGraphContext 0.6.16 | 263.8 s | 3,061 MB | 242.4 s | 235.1 s | 615.1 / 656.0 ms | 614.2 / 631.9 ms | 1,843 / 1,913 ms | — | 256.9 MB | 209.3 MB |
| ripgrep 16.0 / ast-grep 0.51 | — | — | — | — | 29.6 / 119.1 ms | 不支持 | 不支持 | — | 0 | 系统版 |

*\* `codebase-memory-mcp` 为常驻 daemon 架构，`/usr/bin/time -l` 仅测得 CLI 发起进程本身（不含后台 daemon RSS）。*

- 真实仓边解析变化：已解析真实 `calls` 边 **16,982 → 21,223（+25%）**；`rpc_dispatch` 尾名巧合误解析 **421 → 0（100% 清零）**；SQLite 查询计划修复 `+e.dst_symbol_id IS NULL` 后 `impact` P50 从 **308.0 ms → 24.9 ms（提速 12.4×）**。

### 6.2 35 题 6 语言金标准精度（Micro 汇总）

| 工具 | 全 35 题 P / R / F1（TP/返回/期望） | 共同 32 题（不含 SQL）P / R / F1 | 禁选误报 | 分语言 F1（Go / TS / SQL / JS / Rust / Py） |
|---|---|---|---:|---|
| colbym 1.6.7 (81k★) | 0.455 / 0.629 / 0.528 (61/134/97) | 0.455 / 0.718 / 0.557 | 2 | 0.476 / 0.500 / N/A / **0.947** / **0.667** / 0.469 |
| **RustGraph Phase 1** | **0.444 / 0.577 / 0.502 (56/126/97)** | **0.424 / 0.588 / 0.493** | **2** | **0.609** / **0.552** / **0.600** / 0.632 / 0.359 / 0.438 |
| CBM 0.13.0 (50k★) | 0.460 / 0.526 / 0.490 (51/111/97) | 0.444 / 0.565 / 0.497 | 3 | 0.111 / 0.500 / 0.400 / 0.533 / 0.312 / **0.735** |
| CGC 0.6.16 (4.5k★) | 0.218 / 0.474 / 0.299 (46/211/97) | 0.218 / 0.541 / 0.311 | 12 | 0.222 / 0.333 / N/A / 0.318 / 0.228 / 0.390 |
| RustGraph v0.1.0 | 0.217 / 0.206 / 0.212 (20/92/97) | 0.191 / 0.200 / 0.195 | 4 | 0.364 / 0.244 / 0.400 / 0.125 / 0.103 / 0.179 |

### 6.3 20 题语义向量缺口实证（RustGraph FTS5）

| 查询分组 | 文件级 Hit@5 | 符号级 Hit@5 | 0 命中率 | 平均进程内延迟 | 结论 |
|---|---:|---:|---:|---:|---|
| 精确 / 结构类（10 题） | **100%** | 90% | 0% | 4.48 ms | FTS5 已饱和，无需向量 |
| 纯中文概念类（10 题） | **10%** | 0% | **80%** | 3.89 ms | FTS5 失明，建议 Phase 2 按需开启可选 `semantic-vec`（复用 `:8001` + 512d `int8` 侧表） |

## 7. 2026-12-26 Phase 1.5（`9b5ecdf` / R1 Carbon 盲审 PASS）真机实测战报

测试机：Apple Silicon macOS；复用同一套隔离评测脚本（`run_benchmark.py --only rustgraph`）与同一份 598 文件真实仓快照（518 源文件入库，12,526 符号 / 78,393 边，schema v3）及 35 题 6 语言金标准语料，全程隔离目录执行、零向量依赖、零污染宿主。

### 7.1 598 文件真实仓快照性能（20 轮热查询 P50/P95）

| 工具 / 版本 | 冷索引（wall / report） | 峰值 RSS | 单文件增量（wall / report） | No-op（wall / report） | Search P50/P95 | Callers P50/P95 | Impact P50/P95 | Hook RO / RO+Skeleton P50/P95 | 索引体积 | 分发体积 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **RustGraph Phase 1.5 (`9b5ecdf`)** | **947.6 / 933 ms** | **109.9 MB** | **62.7 / 55 ms** | **11.6 / 5 ms** | **9.35 / 10.53 ms** | **18.43 / 20.12 ms** | **22.28 / 22.88 ms** | **0.190/0.240 ms · 0.933/1.308 ms** | **35.4 MB** | **10.16 MB** |
| RustGraph Phase 1 (`f04f54b`) | 3,068 / 2,571 ms | 74.4 MB | 219.4 / 201 ms | 84.4 / 66 ms | 11.42 / 12.21 ms | 19.82 / 21.43 ms | 24.93 / 25.82 ms | 0.113 / 0.143 ms | 31.1 MB | 9.68 MB |
| RustGraph v0.1.0 (`d8fc6b1`) | 2,429 / 2,409 ms | 70.5 MB | 270.7 / 253 ms | 94.7 / 79 ms | 12.36 / 12.99 ms | 33.79 / 34.93 ms | 308.0 / 311.9 ms | 0.111 / 0.133 ms | 23.1 MB | 9.53 MB |
| colbymchenry/codegraph 1.6.7 | 15,308 ms | 2,099.4 MB | 725.8 ms | 371.1 ms | 141.0 / 146.7 ms | 147.2 / 149.8 ms | 154.6 / 163.0 ms | — | 124.5 MB | 297.9 MB |
| codebase-memory-mcp 0.13.0 | 3,293 ms | 5.8 MB* | 3,531.9 ms | 700.6 ms | 709.8 / 1,757 ms | 1,415 / 2,454 ms | 702.9 / 716.4 ms | — | 208.5 MB | 336.3 MB |
| CodeGraphContext 0.6.16 | 263,828 ms | 3,061.0 MB | 242,369 ms | 235,111 ms | 615.1 / 656.0 ms | 614.2 / 631.9 ms | 1,843 / 1,913 ms | — | 256.9 MB | 209.3 MB |

*\* `codebase-memory-mcp` 为常驻 daemon 架构，`/usr/bin/time -l` 仅测得 CLI 发起进程本身（不含后台 daemon RSS）。*

- **多核与存储演进实证**：`rayon` 分块并行 Tree-sitter 解析 + 线程局部 `Parser` 复用 + 冷建库单事务延迟重建二级索引，冷索引从 `3.07 s → 0.948 s`（**提速 3.24×**，较 `colbym` 快 **16.2×**、较 `CBM` 快 **3.5×**、较 `CGC` 快 **278×**），峰值 RSS 控制在 **109.9 MB**（`< 120 MB`，较 `colbym` 省 **19×**）；增量单文件 `219 ms → 62.7 ms`（`< 100 ms`）；No-op 零写事务快跳 `84.4 ms → 11.6 ms`（report `5 ms`，`< 30 ms`）。
- **Hook `<5ms` SLA 与零写入实证**：20 轮 `open_readonly_offline + project_skeleton(12, 6)` 合计 **P50 0.933 ms / P95 1.308 ms**（仅 skeleton P50 `0.707 ms` / P95 `1.012 ms`），前后 `graph.sqlite` 字节、mtime 与 sha256 严格一致且零 `-wal/-shm/-journal` sidecar；离线 PageRank + 测试文件温和降权将 `T3Error`、`InflightScopes::contains`、`HttpResponse::json`、`SafePathGuard` 等核心生产枢纽排入前列。
- **FTS5 驼峰/蛇形拆词**：新增轻量侧表 `cg_symbols_fts_tokens` 支持 `handleUserLogin` / `open_readonly_offline` / `HTTPServer` 拆词检索且 100% 兼容旧版 v1/v2 库零写只读打开，同时 `Search` P50/P95 进一步优化至 **9.35 / 10.53 ms**（`< 12 ms`）。

### 7.2 35 题 6 语言金标准精度（Micro 汇总）

| 工具 | 全 35 题 P / R / F1（TP/返回/期望） | 共同 32 题（不含 SQL）P / R / F1 | 禁选误报 | 满分题 | 分语言 F1（Go / TS / SQL / JS / Rust / Py） |
|---|---|---|---:|---:|---|
| **RustGraph Phase 1.5 (`9b5ecdf`)** | **0.7176 / 0.9691 / 0.8246 (94/131/97)** | **0.7217 / 0.9765 / 0.8300 (83/115/85)** | **1*** | **24/35** | **0.960** / **0.793** / **0.786** / **1.000** / **0.977** / 0.656 |
| colbym 1.6.7 (81k★) | 0.4552 / 0.6289 / 0.5281 (61/134/97) | 0.4552 / 0.7176 / 0.5571 | 2 | — | 0.476 / 0.500 / N/A / 0.947 / 0.667 / 0.469 |
| RustGraph Phase 1 (`f04f54b`) | 0.4444 / 0.5773 / 0.5022 (56/126/97) | 0.4237 / 0.5882 / 0.4926 | 2 | 7/35 | 0.609 / 0.552 / 0.600 / 0.632 / 0.359 / 0.438 |
| CBM 0.13.0 (50k★) | 0.4595 / 0.5258 / 0.4904 (51/111/97) | 0.4444 / 0.5647 / 0.4974 | 3 | — | 0.111 / 0.500 / 0.400 / 0.533 / 0.312 / **0.735** |
| CGC 0.6.16 (4.5k★) | 0.2180 / 0.4742 / 0.2987 (46/211/97) | 0.2180 / 0.5412 / 0.3108 | 12 | — | 0.222 / 0.333 / N/A / 0.318 / 0.228 / 0.390 |
| RustGraph v0.1.0 (`d8fc6b1`) | 0.2174 / 0.2062 / 0.2116 (20/92/97) | 0.1910 / 0.2000 / 0.1954 | 4 | — | 0.364 / 0.244 / 0.400 / 0.125 / 0.103 / 0.179 |

*\* 唯一 1 条禁选计数来自 J2 评测适配器 `norm_loc` 剥离 owner 将 `Beta::open` 与同文件自由函数 `open` 归一为同一 `(js/beta.js, open)` 定位符；真实跨符号误报为 **0**。Python 召回率已达 **100%（20/20 TP）**，Precision 主要受限于评测脚本 `search` 适配器未传 `--lang` 导致 P7 返回跨语言同名符号。*

- **核心精度跨越**：35 题综合 F1 从 `0.5022 → 0.8246`（**+32.2 个百分点**），反超 81k★ `colbym`（`0.5281`）近 **30 个百分点**；Rust F1 从 `0.359 → 0.977`（21/22 TP，100% P）、JS 达 `1.000`（9/9 TP）、Go 达 `0.960`（12/12 TP）、TS 达 `0.793`（21/22 TP）、SQL 达 `0.786`（11/12 TP）、Python 召回达 `100%`（20/20 TP）。

## 8. 2026-12-26 Phase 1.6（`e139141` · 15 语言全量扩展 + 实时改码对抗终测）

面向用户全部 81 个非 fork 仓库的代码分布，在不引入重型运行时/向量模型且保持 `t3_hub_native_contract` 100% 锁定的前提下，增量接入 9 门 MIT Tree-sitter 语法（Shell / Swift / C / C++ / PowerShell / Java / Kotlin / Objective-C / Zig），合计覆盖 **15 门语言**（99.97% 编程代码，TSX 归入 TypeScript），并经由 R1–R4 Carbon 独立盲审与主会话根因收口、全仓 **151/151 nextest**（含 50 项多语言与任意改码对抗 + 19 项七大类安全/并发/Worktree 对抗 + 5 项原生契约，0 skipped）及 Release 74/74 集成验证。

### 8.1 598 文件真实仓零回归对比（521 源文件入库，含新纳入的 3 个 `.sh` 文件）

| 版本 | 覆盖语言 | 冷索引（wall / report） | 峰值 RSS | 单文件增量（wall / report） | No-op（wall / report） | Search P50/P95 | Callers P50/P95 | Impact P50/P95 | Hook RO P50/P95 | 索引体积 | 分发体积 | 35 题 / 共同 32 题 F1 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **Phase 1.6 (`e139141`)** | **15** | **929.1 / 914 ms** | **112.3 MB** | **66.0 / 58 ms** | **13.2 / 5 ms** | **9.48 / 10.01 ms** | **18.90 / 19.92 ms** | **22.02 / 23.04 ms** | **0.158 / 0.207 ms** | **35.40 MB** | **29.97 MiB** | **0.8246 / 0.8300** |
| Phase 1.5 (`9b5ecdf`) | 6 | 947.6 / 933 ms | 109.9 MB | 62.7 / 55 ms | 11.6 / 5 ms | 9.35 / 10.53 ms | 18.43 / 20.12 ms | 22.28 / 22.88 ms | 0.190 / 0.240 ms | 35.40 MB | 10.16 MiB | 0.8246 / 0.8300 |
| colbym 1.6.7 (81k★) | ~12 | 15,308 ms | 2,099.4 MB | 725.8 ms | 371.1 ms | 141.0 / 146.7 ms | 147.2 / 149.8 ms | 154.6 / 163.0 ms | — | 124.5 MB | 297.9 MB | 0.5281 / 0.5571 |
| CBM 0.13.0 (50k★) | 165 | 3,293 ms | 5.8 MB* | 3,531.9 ms | 700.6 ms | 709.8 / 1,757 ms | 1,415 / 2,454 ms | 702.9 / 716.4 ms | — | 208.5 MB | 336.3 MB | 0.4904 / 0.4974 |

- **速度与内存零退化**：线程局部懒加载 `HashMap<Language, Parser>` 保证未出现的语言零解析器初始化开销；598 文件冷建 **929.1 ms**（反较 Phase 1.5 的 947.6 ms 略快），峰值 RSS **112.3 MB**（仅增 2.4 MB，仍 `< 120 MB`），索引体积 **35.40 MB**（零膨胀），35 题 Micro F1 **0.8246** / 共同 32 题 **0.8300**（逐项零回归，禁选误报仍为 1）。
- **二进制精简实账（静态解析表占比）**：Release 二进制从 `10.16 MiB` 增至 `29.97 MiB`（`31,421,872 B`，仍比 `colbym` 297.9 MB 与 `CBM` 336.3 MB 小 **~10×**）。主要来自纯静态编译期 Tree-sitter 状态机表，按 `.rlib` 体积降序：`swift` 5.46 MiB、`objc` 5.40 MiB、`cpp` 3.62 MiB、`kotlin-ng` 3.43 MiB、`typescript` 3.23 MiB、`bash` 1.44 MiB、`rust` 1.31 MiB、`powershell` 1.17 MiB、`c` 0.80 MiB、`zig` 0.79 MiB、`python` 0.59 MiB、`java` 0.59 MiB、`javascript` 0.56 MiB、`go` 0.34 MiB。
- **任意改码与跨文件失效对抗实证**：`extended_languages.rs` 50 项 Release 全绿——涵盖 15 语言 30 文件批量实时改码零旧符号/旧边/FTS 残留、删除+新增+零写 No-op、6 组跨文件导入/头文件改名断连与恢复、9 门新语言 Git 同秒等长双编辑与 linked worktree 双向隔离、跨文件基类/扩展变更刷新子类接收者（`descendant_qualifiers`）、C++ 命名空间词法作用域优先（`cpp_scoped`）及 `Contest.java`/`Latest.java` 生产文件名零误判。

## 9. 2026-12-27 M0 + M1（`ecfe9d3..9c2164c` · 扫雷提精、预物化 Hook 与核心瘦身实测）

在保持 15 门语言覆盖、`SCHEMA_VERSION = 3` 与 `t3_hub_native_contract.rs` 100% 零修改的前提下，分 6 次经跨家族独立盲审（Carbon + Astra low，最终均 0 BLOCK PASS）完成 M0 前置自愈 + M1 全量交付：**202/202 nextest 全绿（0 skipped）**、8 种语言 feature 组合全通过 Clippy `-D warnings`、总生产代码在新增全部 M0/M1 能力后反而收敛至 **8,682 行**（M1-C1 净削减 `manifest.rs` + `extract/` **-1,699 行 / -40.9%**，与 Phase 1.6 的 8,647 行基本持平）。

### 9.1 关键演进与真机实测（598 文件真实仓 + 35 题双口径精度）

| 指标 | Phase 1.6 (`e139141`) | M1-B2 (`a36b697`) | M1-C2 (`9c2164c`) | 较 Phase 1.6 / CBM 变化 |
|---|---:|---:|---:|---|
| 35 题原版口径 F1（未传 `--lang`） | 0.8246 | **0.8837** | **0.8837** | **+5.91 pts**（29/35 满分，领先 CBM `0.4904` 近 40 分） |
| 35 题 `--lang` 口径 F1（零改 GT） | — | **0.9548** | **0.9548** | **30/35 满分**，召回 **97.94%**（共同 32 题 **0.9655**） |
| Hook RO + `project_skeleton` P50/P95 | 0.933 / 1.308 ms* | **0.205 / 0.389 ms** | **RO P95 0.177 ms** | 预物化 `cg_hook_summary` 使骨架查询压至 **0.029/0.062 ms**（**<5ms 红线 13× 余量**） |
| 单文件局部函数体增量 `incr` | 58 ms | 219 ms（`ORDER BY` 回归） | **31.1 ms** | 去 78k 边排序 + `Edit::ReuseEdges` 跳过重算，**较 P1.6 快近 2×** |
| 新增孤立函数单文件 `incr` | 58 ms | 219 ms | **69.9 ms** | 较 M1-B2 提速 **3.1×** |
| Hot Search P95（20 轮子进程 wall） | 10.01 ms | 16.26 ms | **12.63 ms** | `hydrate_symbols` 改 `UNION ALL` 等值连接命中 `idx_cg_edges_dst_name` |
| 全仓门禁测试数 | 151/151 | 199/199 | **202/202** | 新增 51 项 P0 隔离/混合写者/精度/查询计划回归，0 skipped |

*\* Phase 1.5 (`9b5ecdf`) 518 文件实测口径。*

- **核心工程增量**：
  - **M0 (`ecfe9d3`)**：混合旧 v1/v2 写者降级自愈清空失步侧表、未来 schema 拒写、8 种可选语言分组 feature（`default = ["lang-all"]`，各组合唯一 `EXTRACTOR_VERSION = "8"` 族指纹）。
  - **M1-A (`81e9756`)**：统一 `VisibleScope`、`SnapshotStamp`（worktree 过期检测）、可重入 `ReadSnapshot` 短读事务、`InheritedRebindings` 继承边重消歧、`FileObservation` 四态防截断/不可读误删、有界首建锁退让、`StableSymbolKey` 与预物化 `cg_hook_summary`/`cg_arch_slice`。
  - **M1-B1/B2 (`8394321`, `a36b697`)**：统一 `LangFamily`、中文/反引号 `extract_prompt_code_tokens` 升级、静态 `ManifestIndex`（Cargo/tsconfig/go.mod/pyproject 零新依赖）、显式导入屏障、4 跳有界 `TypeFact` 链、6 项 35 题引擎精准去噪、批量 `hydrate_symbols` 与 `GIT_TRACE*` 环境剥离。
  - **M1-C1/C2 (`22b9b41`, `9c2164c`)**：`manifest.rs` + `extract/` 净减 1,699 行（-40.9%）；128-bit 交换律无序图拓扑哈希 + `idx_cg_edges_unresolved_imports` / `idx_cg_edges_wt_dst_nn` 部分索引 + `hydrate_symbols` 索引探针优化。

## 10. 2026-12-27 M2-A + M3-Core（`60c59f4..e99e116` · ≤100 MB 常驻内存 CSR 与 Agent Context Compiler 终测）

零新增第三方依赖、保持 `t3_hub_native_contract.rs` 100% 零修改与 `DELETE` journal / `t3_strict_ro` 只读零写红线，经独立跨家族盲审（M2-A R1 Carbon PASS；M3-Core R1/R2 Astra low + R3 Carbon PASS，0 BLOCK）完成 **230/230 nextest 全绿（0 skipped）**。生产代码共 **12,750 行**（核心+M1 8,705 + `resident/` 1,812 + `context.rs` 2,233），Release 二进制 **30.13 MiB**（全 15 语言；支持 8 种可选 feature 组合裁剪）。

### 10.1 真实 598 文件仓四桶实测（521 源文件 / 12,536 符号 / 78,665 边 · `e99e116`）

> 严格按四桶口径独立汇报：常驻 `Query Core` 为进程内 3 轮预热 + 50/30 轮采样，与单次 CLI 子进程 `wall` 明确区分，绝不混比。

| 查询 / 原语 | Store SQLite P50 / P95 | **Resident CSR P50 / P95** | 常驻加速比（P95） | 说明 / 对比标杆 |
|---|---:|---:|---:|---|
| `search`（pooled n=150） | 2,078 / 8,794 µs | **4.63 / 6.42 µs** | **1,371×** | 比 CBM `1,757 ms` 快 **273,000×**，比 colbym `146.7 ms` 快 **22,850×** |
| `callers`（depth 2，100 命中） | 3,072 / 3,311 µs | **23.71 / 28.00 µs** | **118×** | 比 CBM `2,454 ms` 快 **87,600×**，比 colbym `149.8 ms` 快 **5,350×** |
| `callees`（depth 2） | 2,575 / 2,792 µs | **0.79 / 0.83 µs** | **3,352×** | 亚微秒级零锁邻接表切片 |
| `impact`（depth 2，80 影响） | 2,898 / 3,324 µs | **36.21 / 42.04 µs** | **79×** | 比 CBM `716.4 ms` 快 **17,040×**，比 colbym `163.0 ms` 快 **3,877×** |
| `project_skeleton(12, 12)` | 19.54 / 21.13 µs | **0.67 / 0.67 µs** | **31.7×** | 预物化 `cg_hook_summary` + 常驻快照双保险 |
| `load_or_refresh` stamp 命中 | — | **14.29 / 14.75 µs** | — | 单条 SQLite `cg_meta` 校验直接复返同一 `Arc<GraphSnapshot>` |
| **M3 `context_pack`**（中文+反引号，6000 预算） | 319.50 / 326.28 ms | **3.53 / 3.97 ms** | **82.1×** | 硬封顶 5730≤6000 字符；Resident ≡ Store 锚点与测试计划全等 |
| **M3 `blast_radius_and_siblings`**（31 文件） | 26.94 / 28.17 ms | **0.080 / 0.081 ms** | **347.8×** | 5 信号同构兄弟召回 + 高风险自动升 `FullRegression` |
| **M3 `impact_diff`**（94 文件 + `schema.rs`） | 162.08 / 167.55 ms | **0.913 / 1.073 ms** | **156.1×** | 硬路径/大范围自动升 `FullRegression` |
| **M3 `architecture_slice`**（12m/12h/24d） | 31.78 / 33.15 ms | **4.01 / 4.31 ms** | **7.7×** | 全项目窗口无关 `topology_digest`，双路字节完全相等 |

### 10.2 内存护栏、CLI 桶与 35 题精度零回归确认

- **受管常驻内存（598 文件真实仓）**：`snapshot.managed_bytes()` = **`11.00 MiB`**（`11,530,141 B`，仅占 `90 MiB` 预算的 **12.2%**，仅为 CBM 336 MB 的 1/30、colbym 2.1 GB 的 1/191）；首次构建常驻快照 `464.3 ms`，单文件改体同步 `214.1 ms` + 重建快照 `450.7 ms`。
- **多项目 LRU 预算护栏压测（`ResidentGraphPool::new(90 MiB)`）**：3 个 1,000 文件 × 60 函数合成仓（总计 **3,000 文件 / 180,000 符号**），单仓受管内存 `37.17 MiB`，轮换加载触发 `evictions = 1` 将池内占用硬控在 **`77.94 MiB ≤ 90 MiB`**，常驻 `search` P95 保持 **`1.46 µs`**（亚毫秒）；注：压测进程包含全量冷同步与全部双路采样的整体 `/usr/bin/time -l` 峰值 RSS 为 `230.8 MiB`（598 仓）/ `276.8 MiB`（3×60k 仓）。
- **CLI 子进程桶（Part A，`n=20`）**：冷索引 `1,010.4 ms`（RSS `114.4 MiB`，DB `39.39 MiB`）、单文件增量 `76.0 ms`、No-op `18.9 ms`、Hook RO-open 循环 P50/P95 **`0.149 / 0.173 ms`**、CLI 子进程 `search`/`callers`/`impact` P95 为 `12.77 / 20.64 / 24.16 ms`。
- **35 题双口径精度零回归**：原版 raw **F1 = `0.8837`**（29/35 满分，Common-32 `0.8842`）；`--lang` 口径 **F1 = `0.9548`**（30/35 满分，召回 `97.94%`，Common-32 **`0.9655`**），禁选误报保持 `1`。

## 11. 2026-12-27 真实项目活体终测复核（`<hub-bin>/t3-hub` @ `7914359` + `RustGraph` @ `e99e116`）

使用已热更的本机真实二进制 `<hub-bin>/t3-hub`（`52 MiB`，sha256 `e034f10d…`），在完全隔离的 `--hub-dir` 临时目录下，对真实多语言仓库 `<reference-monorepo>`（550 源文件 / 13,742 符号 / 89,114 边，覆盖 Rust 372 / TS 83 / JS 68 / SQL 20 / Python 4 / Shell 3，linked worktree 模式）及本仓 `<rustgraph-repo>`（29 文件 / 892 符号 / 6,481 边）执行端到端 MCP 持久化进程与单次 CLI 实测。

### 11.1 真实 `t3-hub` 大仓端到端速度、内存与零写复核（持久化 MCP 25 轮 vs 单次 CLI 5 轮）

- **冷索引与常驻内存**：冷建 wall `2,931 ms`（DB `93.38 MiB`，`schemaVersion = 3`，`journal_mode = delete`，无 `-wal`/`-shm`）；持久化 `t3-hub mcp` 首次 `codegraph_status` 建常驻快照耗时 `2,485.6 ms`（`misses = 1`），**受管常驻内存仅 `12.46 MiB`（`13,067,621 B / 90,000,000 B`，占预算 13.8%）**，178 次实测后整个 `t3-hub mcp` 进程真实 OS RSS = **`143.47 MiB`**，`evictions = 0`。
- **零写与安全红线**：178 次 MCP + 30 次 CLI 只读查询前后 `graph.sqlite` sha256 / 字节数 / `mtime_ns` **100% 未变**；`../../etc/passwd`、非法 `baseRef`、跨项目 `projectRoot` 全部 fail-closed 拦截；1,199 字节超长中英未命中输入 @ `budgetChars=600` 严格压缩至 **`262 B ≤ 600`** 且保留 `FullRegression`。

| 工具（真实 `t3-hub` 550 文件仓） | 持久化 MCP P50 / P95 (ms) | 单次 CLI 中位 (ms) | 端到端加速 | 状态 |
|---|---:|---:|---:|---|
| `codegraph_blast_siblings`（新） | **0.54 / 0.66** | 2,501.8 | **4,607×** | `residentHit=true` ✅ |
| `codegraph_context_pack`（新） | **3.50 / 4.54** | 2,496.7 | **713.8×** | `residentHit=true` ✅ |
| `codegraph_architecture_slice`（新） | **4.37 / 5.09** | 2,514.4 | **575×** | `residentHit=true` ✅ |
| `codegraph_impact_diff`（新，大 diff 32 文件） | 114.4 / 120.0 | 2,609.1 | 22.8× | 命中常驻，但输出 1.19 MB ⚠️ |
| `codegraph_search`（旧） | 500.6 / 523.9 | 493.3 | 0.99× | **未走常驻池（每次 `open_or_sync`）⚠️** |
| `codegraph_callers`（旧） | 877.4 / 908.3 | 887.8 | 1.01× | **未走常驻池（每次 `open_or_sync`）⚠️** |

### 11.2 真实项目 Token 节省实账（磁盘真实字符数，按 `÷4 ~ ÷3.5` 折算 Token 区间）

| 真实工作流场景（`t3-hub` 仓） | 传统整文件 / 全量 Diff 基线 | RustGraph v2 原语返回 | 实测节省 |
|---|---:|---:|---:|
| S1 定位理解核心功能（`context_pack` vs 41 文件全文） | 1,930,546 字（482.6k–551.6k tok） | **5,878 字（1.47k–1.68k tok）** | **−99.70%** |
| S2 改前影响面与兄弟排查（`blast_siblings` vs 5 文件全文） | 200,468 字（50.1k–57.3k tok） | **6,356 字（1.59k–1.82k tok）** | **−96.83%** |
| S3 大范围 PR 影响与选测（`impact_diff` vs diff + 32 改动文件） | 1,521,956 字（380.5k–434.8k tok） | 1,191,272 字（297.8k–340.4k tok） | **−21.73% ⚠️**（待修上限） |
| S4 新接手全仓架构摸底（`architecture_slice` vs 12 Cargo + 11 入口） | 126,880 字（31.7k–36.3k tok） | **5,898 字（1.48k–1.69k tok）** | **−95.35%** |

### 11.3 活体实测检出的 4 项真实缺陷 / 待优化项（供下一轮精准修复）

1. **[P1 · RustGraph `context.rs`] `impact_diff` / `blast_radius_and_siblings` 无 `affectedSymbols` 输出上限**：大 diff（`t3-hub` 32 文件 / `RustGraph` `60c59f4..HEAD`）叠加 `no_overlap_fallback_exported` 回落全文件导出，导致单次输出膨胀至 `1.19 MB`（3,154 条边）/ `247 KB`，吞噬 Token 收益；应在保留全量风险与 `TestPlan` 判定的前提下对返回 `affected_symbols` 增加确定性上限截断（如默认 50 条）并抑制过宽导出回落。
2. **[P1 · `t3-hub` `t3-cli/src/adapter.rs:1784-1840`] 旧工具未走 `ResidentGraphPool`**：`LocalCodeGraphBackend::{search,callers,callees,impact}` 仍每次执行 `self.sync(identity)`（`open_or_sync` 扫盘 + 直查 SQLite），导致常驻 MCP 里 `codegraph_callers` 需 `877 ms`（比同进程内走常驻池的 `blast_siblings` `0.54 ms` 慢 **1,625×**）。
3. **[P2 · `t3-hub` `t3-cli/src/codegraph_cmd.rs:177`] 单次 CLI 误建一次性常驻快照**：`t3-hub codegraph context-pack/blast-siblings/architecture-slice` 每次新建空 `ResidentGraphPool` 花 `~2.48 s` 构造 CSR 后进程即退出；单次 CLI 应跳过常驻建池直走 `ContextView::Store`（可由 `2,500 ms` 压回 `~30–160 ms`）。
4. **[P2 · 运维与细节]** 运行中旧常驻 daemon 进程尚未重载且其余 4 项目磁盘索引仍为 `schema_version=1`；`open_readonly_offline` 不对比 `.git/HEAD` 与 `schemaVersion < 3` 致过期 v1 索引仍报 `stale: false`；单模块桶仓（如 `RustGraph` 全在 `crates/`）`architecture_slice` 误标 `coverage: "partial"`。

## 12. 2026-12-27 Phase 2.1 修复前后真实项目终测对比与实际 Token 节省实账（`RustGraph@2f44f58` + `t3-hub v1.8.0@9e6cb8c`）

完成 RustGraph `2f44f58`（双路 `2048` 有界遍历 + 过滤前单步截断信号 + `50/64/64` 确定性截断 + `sym.id` 精准投递 + 单模块 `coverage = "ok"` + 旧版 v1 `freshness = "stale"`，R3 盲审 PASS，**238/238 全绿**）并同步至 `t3-hub`（`3c52616` + `bcc7b6b` 旧四 MCP 工具接入常驻池 + `9e6cb8c` v1.8.0 零重启热更，新 `<hub-bin>/t3-hub` sha256 `8a980de6…`，全部 5 个本地项目刷新升级至 `schema_version = 3`）后，使用同一 1:1 口径对真实 `t3-hub`（553 文件 / 13,871 符号 / 89,926 边）与 `RustGraph`（29 文件 / 892 符号 / 6,481 边）复测验证：

### 12.1 持久化 MCP 修复前 vs 修复后对比（真实 `t3-hub` 553 文件大仓，每工具 25 轮）

- **常驻内存与零写复核**：CSR 受管常驻仅 **`12.55 MiB / 90 MiB`（13.9%）**，整进程终态 OS RSS **`148.86 MiB`**，`hits = 175 / misses = 1 / evictions = 0`；全部 200+ 次查询前后 `graph.sqlite` sha256 / size / mtime_ns **100% 一致**，`journal_mode = delete`，无 `-wal`/`-shm`。

| 工具（真实 `t3-hub` 大仓） | 修复前 MCP P50 / P95 | **修复后 MCP P50 / P95** | 提升 / 验证结果 |
|---|---:|---:|---|
| **`codegraph_search`**（旧） | 500.6 / 523.9 ms（未走池） | **0.303 / 0.473 ms** | **提速 1,652×（P50）**，25/25 `residentHit=true` ✅ |
| **`codegraph_callers`**（旧） | 877.4 / 908.3 ms（未走池） | **0.256 / 0.376 ms** | **提速 3,427×（P50）**，25/25 `residentHit=true` ✅ |
| **`codegraph_impact`**（旧） | ~500–900 ms（未走池） | **0.266 / 0.395 ms** | **提速 ~2,000×–3,000×**，25/25 `residentHit=true` ✅ |
| **`codegraph_blast_siblings`** | 0.54 / 0.66 ms | **0.490 / 0.702 ms** | 亚毫秒稳定，25/25 `residentHit=true` ✅ |
| **`codegraph_context_pack`** | 3.50 / 4.54 ms | **4.408 / 5.477 ms** | ~4.4 ms 稳定，25/25 `residentHit=true` ✅ |
| **`codegraph_architecture_slice`** | 4.37 / 5.09 ms | **5.071 / 5.583 ms** | ~5.1 ms 稳定；`RustGraph` `coverage` 由 `"partial"` → **`"ok"`** ✅ |
| **`codegraph_impact_diff`**（`--base ace0da6` 大 diff） | 114.4 / 120.0 ms（**1,191,272 字**） | **70.56 / 77.24 ms（41,798 字）** | 体积 **−96.5%（缩 28.5×）**、提速 1.62×，`affectedSymbols 50/6,306`、`affectedFiles 64/399`、`riskLevel=high` + `full_regression` 完整保留 ✅ |

### 12.2 真实项目实际 Token 节省实账（磁盘精确字符，按 `÷4 ~ ÷3.5` 折算 Token 区间）

| 真实项目与场景 | 传统读文件 / 全量 Diff 基线 | RustGraph v2 实测返回 | **实际节省比例** | **单次节省 Token** |
|---|---:|---:|---:|---:|
| **`t3-hub` · S1 定位理解（`context_pack` vs 42 文件）** | 2,051,520 字 | **6,046 字** | **−99.71%** | **51.1万–58.4万 tok** |
| **`t3-hub` · S2 改前影响面（`blast_siblings` vs 15 文件）** | 477,208 字 | **7,829 字** | **−98.36%** | **11.7万–13.4万 tok** |
| **`t3-hub` · S3 大范围 PR（`impact_diff` vs diff + 47 改动文件）** | 5,418,714 字 | **41,798 字** | **−99.23%**（修复前 −21.7%） | **134.4万–153.6万 tok** |
| **`t3-hub` · S4 全仓架构摸底（`architecture_slice`）** | 184,256 字 | **5,900 字** | **−96.80%** | **4.5万–5.1万 tok** |
| **`RustGraph` · S1 定位理解（`context_pack`）** | 617,312 字 | **3,611 字** | **−99.42%** | **15.3万–17.5万 tok** |
| **`RustGraph` · S2 改前影响面（`blast_siblings`）** | 546,064 字 | **4,498 字** | **−99.18%** | **13.5万–15.5万 tok** |
| **`RustGraph` · S3 PR 影响（`impact_diff --base 60c59f4`）** | 458,842 字 | **38,874 字**（修复前 247,055 字） | **−91.53%** | **10.5万–12.0万 tok** |
| **`RustGraph` · S4 架构摸底（`architecture_slice`）** | 3,467 字 | **1,977 字** | **−42.98%** | **372–426 tok** |

### 12.3 全部 5 个本地项目 v3 索引验收与 1 项已知 CLI 边界

- **本地 5 仓全升 `schema_version = 3`（均 `DELETE` journal、零 `-wal`/`-shm`）**：`RustGraph`（29f/892s/6,481e，3.47 MiB）、`Repo-A`（29f/423s/3,467e，1.47 MiB）、`Repo-B`（436f/10,591s/74,123e，46.35 MiB）、`Repo-C`（553 逻辑文件/13,871s/89,926e，49.95 MiB）、`Repo-D`（33f/729s/5,379e，2.36 MiB）。
- **如实记录 1 项单次 CLI 已知退化（不影响 MCP / Daemon 常驻热路径，已于 §13 彻底根治）**：在 553 文件 linked-worktree 大仓上，单次 CLI 使用 `new_oneshot`（0 字节池回落 SQLite `ContextView::Store`）后，叠加 `impact_bounded(..., 2048)` 与 `resolve_seed_symbols` 每次重复执行 `InheritedRebindings::load`，使单次 CLI `context-pack` / `impact-diff` 升至 `130.9 s` / `351.5 s`（而持久 MCP 常驻路径仅 `4.4 ms` / `70.6 ms`）。

## 13. 2026-12-27 Phase 2.2 终端单次 Store 亚秒级根治、精度零下降复核与热更活体终测（`RustGraph@5acb402` + `t3-hub@338bdaa`）

针对 §12.3 检出的 553 文件 linked-worktree 单次离线 CLI（`ContextView::Store`）慢查询，分两轮在 `store/scope.rs`、`query.rs`、`context.rs` 彻底消除 SQLite 查询计划退化（零新依赖、零 schema 变更、零公共契约改动；两轮均由 `gemini-review Carbon` R1 一次 **PASS，0 BLOCK / 0 NOTE**，全仓 **244/244** 零信任门禁通过）：

- **R1 (`f85ae6d`)**：将 `InheritedRebindings::load` 由相关标量子查询（误选 `idx_cg_symbols_kind` 致 `545 ms × ~600`）重写为两次 `idx_cg_symbols_wt_file` 索引查询 + Rust 双向哈希映射（`O(1)` `originals()`）；在 `StoreContextSession` 单个 `ReadSnapshot` 事务内用 `OnceCell` 缓存重绑定；`resolve_seed_symbols` 改为 4 分支 `UNION + CROSS JOIN` 走索引驱动。单次 `Store` 先提速 `5×–13×`（`351.5 s → 33.1 s`、`130.9 s → 9.8 s`）。
- **R2 (`5acb402`)**：进一步通过 `EXPLAIN QUERY PLAN` 根治剩余 5 处热点：① `hydrate_symbols` 两条计数 SQL 缺少 `+e` 导致 `MULTI-INDEX OR` 扫全库 `idx_cg_edges_wt_target` 两次（`~53 ms/次 → 0.2 ms`），改以 `idx_cg_edges_wt_src` / `idx_cg_edges_dst_id` + 预载 `shadowed_edge_paths` 在 Rust 端过滤；② `callers`/`callees` 遍历新增轻量 `resolve_seed_stubs` 跳过无意义的 `hydrate_symbols`；③ `search` 继承族改 Rust BFS + 主键直查消除 `idx_cg_edges_kind`/`idx_cg_symbols_kind` 退化；④ 热边游标移除 overlay 6.2 ms `edge_visible` UNION 子查询并严格保留可见行 `step_limit` 截断语义；⑤ `impact_diff_impl` 按 `rel_path` 缓存 `symbols_in_file`、`find_siblings` 缓存同名搜索、`StoreContextSession` 缓存表存在性探针。

### 13.1 真实 553 文件大仓终端单次 CLI vs 常驻 MCP 终测对比（`<hub-bin>/t3-hub` @ `1b7b3e9a`，`t3-hub@338bdaa`）

`t3-hub`（`338bdaa`）逐字节镜像 `RustGraph@5acb402` 全部 4 个文件（`wire-t3-hub.sh --check` 全部 19 源码文件 + `Cargo.toml` 100% `SAME`，5 包回归 **1,122 passed / 0 failed**）并零重启热更新 `<hub-bin>/t3-hub`（`54,689,264 B`，sha256 `1b7b3e9a…`，运行中宿主进程未重启）后，在独立隔离 `--hub-dir` 对真实 553 文件 linked-worktree 仓（`13,914` 符号 / `90,359` 边，冷建 `2,325 ms`，DB `94.52 MiB`，`journal_mode = delete`）各跑 3 轮冷 OS 子进程取中位数：

| 操作（553 文件 linked-worktree `t3-hub`） | 修复前 CLI (`9e6cb8c`) | R1 库内 Store (`f85ae6d`) | R2 库内 Store (`5acb402`) | **R2 真实终端 CLI (`t3-hub@1b7b3e9a`)** | 终端相对修复前提速 | **R2 常驻 MCP (`t3-hub mcp`)** |
|---|---:|---:|---:|---:|---:|---:|
| `search("read_graph")` | 501 ms | 99.56 ms | 37.15 ms | **91.6 ms** | **5.5×**（库内 **13.5×**） | **0.46 ms** |
| `callers("read_graph", 2)` | 896 ms | 91.21 ms | 35.48 ms | **93.9 ms** | **9.5×**（库内 **25.3×**） | **0.42 ms** |
| `blast-siblings` (`read_graph`, d=2) | 2,933 ms | 271.94 ms | 37.58 ms | **35.2 ms** | **83.3×** | **0.57 ms** |
| `architecture-slice` (12/12/24/3) | 5,270 ms | 831.07 ms | 90.47 ms | **85.8 ms**（`coverage=ok`） | **61.4×** | **5.17 ms** |
| `context-pack` (budget 6000) | **130,905 ms** | 9,787.81 ms | 139.40 ms | **133.4 ms** | **981.6×** | **5.11 ms** |
| `impact-diff` (`ace0da6..9e6cb8c` 大 diff) | **351,458 ms** | 33,053.22 ms | **750.18 ms**（212/53 同输入） | **568.4 ms**（190/47 `changes-file`） | **468.5×–618.4×** | **20.63 ms** |
| `impact-diff --git-diff --base 9e6cb8c` (22 文件) | — | — | — | **262.0 ms**（138 files / 920 syms） | 亚秒级 ✅ | **44.0 ms** |

- **常驻内存与零写入复核**：常驻 MCP `usedBytes = 13,198,079 B`（**12.59 MiB** / 90 MB 预算，14.0%），`hits = 20 / misses = 1 / evictions = 0`，进程真实 OS RSS = **`149.1 MiB`**；索引后、21 次冷进程 CLI 后、21 次常驻 MCP 后三时点 `graph.sqlite` sha256 / size / `mtime_ns` **100% 不变**，全程无 `-wal`/`-shm`/`-journal`。
- **单模块仓库回归**：`RustGraph` 仓 `architecture-slice` 耗时 `9.8 ms`、`coverage = "ok"`，Phase 2.1 修复零回退。

### 13.2 准确度零下降复核（35 题双口径硬证明）与如实记录的边界

- **35 题精度（`5acb402` ≡ `f85ae6d` ≡ `e99e116`，逐题 `diff = []`，0.0000 下降）**：
  - 原始 35 题：`P=0.8051 / R=0.9794 / F1=0.8837`（29/35 满分，forbidden=1）；Common-32：`F1=0.8842`
  - `--lang` 35 题：`P=0.9314 / R=0.9794 / F1=0.9548`（30/35 满分，forbidden=1）；Common-32：**`F1=0.9655`**（28/32 满分）
- **双路一致性边界如实标注**：结构化原语 `blast_radius_and_siblings`、`impact_diff`、`architecture_slice` 在 553 文件真实大仓上 Store 与 Resident **全 JSON 100% 一致**；自由文本 prompt 的 `context_pack` 因 Store（FTS5）与 Resident 内存检索对被遮蔽语料的 BM25 评分微差，存在既有边界差异（`affectedFiles 44 vs 42`，两侧均正确触发 `FullRegression` 保护），保留作为后续独立对齐项。

## 14. 2026-12-30 ~ 2026-12-31 开源前核心演进里程碑摘要（R1-1 / R1-2 / R2 / R3 / S1）

公开仓 `https://github.com/kingmaozi/rustgraph` 发版前（`main @ 342833d`），核心演进里程碑如下（完整量化口径见 §§6–13 与 `CHANGELOG.md`）：

- **R1-1 (`b8fb3e1`)**：双层打包/生成产物过滤 + `.rustgraphignore` + 3 个 `cg_edges` 部分索引（`idx_cg_edges_wt_target`、`idx_cg_edges_dst_id`、`idx_cg_edges_kind`）+ 受控 `auto_vacuum = INCREMENTAL` / `prune` 空间回收（Prune 后体积 `-34.7%`、打包噪音 `100%` 清零）。
- **R1-2 (`6710cdb`)**：`cg_worktrees(slot, worktree_id)` 紧凑槽位映射（`w1/w2...`）+ 外部内容 `cg_symbols_fts (content='cg_symbols', content_rowid='rowid')` + 无内容可删 `cg_symbols_fts_tokens (content='', contentless_delete=1)` + 删除冗余前缀索引（`idx_cg_decl_facts_wt_file`、`idx_cg_contract_sites_wt_file`）。
- **R2 (`cdbe336`)**：`<= 4KB` 确定性 `review_brief` + Markdown 审讯提纲（Token `-82.4%`、3 类漏网 Bug `100%` 召回、存量噪音 `0%` 泄露）。
- **R3 (`00e2721`)**：`context_pack_v3` 信号排序与紧预算裁剪 + `format_context_pack_v3`（Token `-78.2% ~ -83.1%`）+ `read_evidence_fair`（`9×` 切片覆盖）+ 跨语言 `select_minimal_tests`。
- **S1 (`342833d`)**：100% 零 `unsafe` 独立 `crates/t3-core` + 单二进制 `rustgraph` CLI / 12 工具 stdio MCP Server（Release 冷启首包 `3.72 ms` P50 / `4.24 ms` P95、常驻 CSR 热查 `0.07–0.23 ms`、Hook 进程内 RO `0.244 ms` 零写入）。




