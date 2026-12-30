# GitHub 平行 CodeGraph 生态扫仓与吸收路线图

> 实查日期：2026-12-26（全部 Stars / 语言 / License / 状态均由 `gh api` 当日核实）。严守开源协议红线：只吸收 MIT / Apache-2.0 的架构设计思想，**严禁抄袭无 License 或 Noncommercial 项目源码**。

## 1. 主流平行仓库实查对照（Top 12）

| 仓库 | Stars | 栈 / 协议 | 存储与机制 | 最值得 RustGraph 吸收 | 明确拒绝 |
|---|---:|---|---|---|---|
| `colbymchenry/codegraph` | 81,183 | TS + Rust 核 / MIT | SQLite + FTS5、20 语言、watcher 去抖增量 | 常驻文件事件去抖增量、框架路由/跨层桥接边 | TS 外壳、2.1 GB 峰值内存、20 语言广度摊大饼 |
| `Aider-AI/aider` | 50,605 | Python / Apache-2.0 | Tree-sitter tags + `MultiDiGraph` + PageRank | **离线预计算 PageRank 重要度 + Token 预算截断** | Python 运行时与聊天强耦合 |
| `DeusData/codebase-memory-mcp` | 50,380 | C / MIT | SQLite FTS5 (`cbm_camel_split`) + Louvain + Hybrid LSP | **camelCase/snake_case 分词**、Louvain 架构聚类、diff 变更选测 | 336 MB C 单体、165 语言维护爆炸、侵入式 Agent 安装 |
| `abhigyanpatwari/GitNexus` | 49,303 | TS / PolyForm Noncommercial | 符号/调用/执行流索引 | 借鉴 `trace`（两符号路径）与 `detect_changes` 工具形态 | **非商用禁抄码**；默认改写用户 `AGENTS.md`/hooks |
| `cocoindex-io/cocoindex` | 12,079 | Rust 核 + Py / Apache-2.0 | AST 切分 + 增量 Δ 引擎 | 声明式 Δ 失效语义与 hash/跨度 lineage 字段 | 通用 ETL 大框架 |
| `BloopAI/bloop` | 9,464 | Rust / Apache-2.0（已归档） | Tantivy + Qdrant 混合检索 | 词法/向量分层接口划分参考 | 已停更归档，禁引入 Qdrant/Tauri 依赖 |
| `CodeGraphContext/CodeGraphContext` | 4,512 | Python / MIT | FalkorDBLite / KuzuDB + 可选 SCIP | 可选 SCIP 注入点、边置信度分级与诚实边界声明 | 多图库矩阵、3 GB 内存与 4 分钟冷索引 |
| `salsa-rs/salsa` | 3,082 | Rust / Apache-2.0 | 内存按需增量计算 | 「查询级脏图」思想（先手工 hash 缓存） | 宏框架对 zero-trust lint 的高适配成本 |
| `scip-code/scip` | 962 | Go / Apache-2.0 | `.scip` Protobuf 编译器符号协议 | 可选 `.scip` 精确覆盖层（`confidence=compiler`） | 默认路径强绑定项目必须能成功编译 |
| `github/stack-graphs` | 877 | Rust / Apache-2.0（已归档） | 声明式作用域图（零编译器跨文件） | 按语言借鉴作用域/遮蔽数据模型 | 上游已官方归档，不作依赖 |
| `bartolli/codanna` | 770 | Rust / Apache-2.0 | Tree-sitter 15 语言、MCP + CLI 双通道 | 一次调用返回「符号+调用方+签名」融合上下文载荷 | 默认同步计算 embedding 拖垮建库速度 |
| `sdsrss/code-graph-mcp` | 103 | Rust / MIT | SQLite + `sqlite-vec` + BLAKE3 Merkle | **BLAKE3 Merkle 目录快跳**、axum/FastAPI/Express 路由边、RRF 融合公式 | 端侧 Candle 模型默认开启破坏 `<5ms` Hook |

*(另查：`probelabs/probe` 756★ Apache-2.0 Rust 极速 AST 块检索；`sunerpy/codegraph-rust` 31★ MIT Rust 确定性无 LLM 图谱；`Jakedismo/codegraph-rust` 937★ 无 License 严禁抄代码。)*

## 2. 按 ROI 分级的 RustGraph 演进蓝图

### Phase 1.5（天级 · 低成本冲精度第一）
1. **camelCase / snake_case 感知 FTS5 分词**（吸 `codebase-memory-mcp`）：提升 `handleUserLogin` 类拆分词召回，零延迟代价。
2. **Rust / JS 剩余高精度边补齐**：对照 35 题失分点（如 Rust trait method 派发、JS/TS 链式接收者）把 35 题 F1 从 `0.502` 推至 `>0.65` 全面反超 81k★ `colbym`。
3. **离线 PageRank + Louvain 模块聚类**（吸 `Aider` + `codebase-memory-mcp`）：索引期离线算一次，给 `project_skeleton` 与上下文打包提供核心节点排序与社区视图。

### Phase 2（周级 · 速度天花板 + 按需零膨胀向量）
4. **`rayon` 多核并行 Tree-sitter 解析 + BLAKE3 目录快跳**（吸 `sdsrss`）：598 文件冷索引从 ~3s 压至 ~0.5s，大仓 no-op 同步提速 10–100×。
5. **可选 `--features semantic-vec` 混合检索**：详见 `docs/VECTOR_HYBRID_ANALYSIS.md`——复用本机 `:8001` MLX 服务（+0 MB 二进制、+0 MB 显存），仅对公开符号/模块摘要存 512d `int8` 侧表（+1.5–2.5 MB），仅在自然语言/中文或 FTS5 0 命中时触发 BM25 + Cosine + Fan-in RRF，把中文概念检索 Hit@5 从 10% 拉升到 70–85%+，同时永远不碰 `<5ms` Hook（0.113 ms）。
6. **`trace` + `detect_changes` 工具与跨层 HTTP/RPC/SQL 契约边**：直接服务 `explorer` 与代码盲审。

### Phase 3（可选终极精度层）
7. **可选 `.scip` 编译器边覆盖层**（吸 `scip-code/scip`）：有编译产物时后台吞入 `.scip` 把关键调用边升格到 99%+ 编译器精度；编不过时无缝回落 Tree-sitter 零依赖热图。
