# RustGraph — Agent 工作守则

> 本文件面向在 RustGraph 继续开发的所有 Agent（人或 AI）。先读完再改码。

## 项目定位

- `RustGraph` 是独立公开仓 `https://github.com/kingmaozi/rustgraph`（MIT License），3-crate 工作区：`crates/t3-core`（100% 纯安全零 `unsafe` 核心原语库）、`crates/t3-rustgraph`（代码图谱引擎，crate 名固定为 `t3-rustgraph`）、`crates/rustgraph-mcp`（单二进制 `rustgraph` CLI + 12 工具 stdio MCP Server）。公开仓发布以本仓为准；与宿主 `../t3-hub` 的同步改动须过契约测试与联动检查（见下）。
- 引擎基线源自 `t3-hub@27216c1` 改名前的 Hub 图谱引擎（v0.1.0），此后在本仓独立演进；`crates/t3-rustgraph` 与 `../t3-hub` 继续保持零漂移 ABI 契约（见「与 t3-hub 的关联与原生上线流」）。
- 技术栈：Rust edition 2024 + toolchain `1.100.1`（`rust-toolchain.toml`）、SQLite（`rusqlite` bundled + `STRICT` 表 + `DELETE` journal + `t3_strict_ro` 零写只读 VFS + `auto_vacuum = INCREMENTAL`）、15 语言 Tree-sitter（Rust / TypeScript / TSX / JavaScript / Python / Go / SQL / Shell / Swift / C / C++ / PowerShell / Java / Kotlin / Objective-C / Zig；8 种可选语言 feature 组合，默认 `lang-all`）+ 确定性 SQL DDL 抽取。单机本地库，**不用** WAL、PostgreSQL、Redis、ORM。

## T3 Hub 原生加载硬契约（不可降级）

以下任一条被破坏，`t3-hub` 原生加载即断裂，禁止合入：

1. **身份零漂移**：crate 名 `t3-rustgraph`、版本 `0.1.0`、edition `2024`、toolchain `1.100.1` channel；`[workspace.lints.rust]` / `[workspace.lints.clippy]` 与 `../t3-hub/rust/Cargo.toml` 逐字一致（`unwrap_used`/`expect_used` forbid，`panic`/`todo`/`dbg_macro` deny 等 zero-trust 门禁不可降级、不可加空 `reason` 的 `allow`）。
2. **公共 API 与 JSON 契约锁死**：`crates/t3-rustgraph/tests/t3_hub_native_contract.rs` 以函数指针类型别名 + 调用实测锁死 `RustGraph::open_or_sync`、`RustGraph::open_readonly_offline`、`has_readable_graph`、`rustgraph_dir_for`、`legacy_codegraph_dir_for`、`codegraph_dir_for`、`search`、`callers`、`callees`、`impact`、`detect_cycles`、`bloat_signals`、`project_skeleton`、`status`、`query::extract_prompt_code_tokens`、`CRATE_VERSION` 及全部 public DTO（`SymbolHit`、`EdgeHit`、`ImpactReport`、`BloatReport`、`ProjectSkeleton`、`RustGraphStatus`、`SyncReport`、`Language`、`SymbolKind`、`EdgeKind` 等）的签名与 `camelCase` 字段名（如 `relPath`、`lineStart`、`callerCount`、`canonicalSlug`、`fileCount`、`symbolCount`、`edgeCount`、`riskLevel`、`affectedFiles`、`topModules`、`hubSymbols`）。
   - **只允许向后兼容增量扩展**（新增 DTO 字段须 `#[serde(default, skip_serializing_if=…)]` 或可选、新增 API 不改旧签名）；**禁止**删改任何现有签名或 JSON 字段名/枚举字符串值（含 `Language::TypeScript` 的 serde 值 `type_script` 与 `as_str()` 存储值 `typescript` 的区别，见契约测试）。
   - 保留兼容别名 `CodeGraph`、`CodeGraphStatus`。Hub 完成目录及消费方迁移后方可同步。
   - 消费方：`t3-cli`（CLI/MCP/Hook）、`t3-daemon`（`codegraph:health`/`refresh` 路由）、`t3-companion`（`server/fleet.rs`）以 `t3-rustgraph.workspace = true` 引用；`t3-mcp` 无直接依赖，经 daemon/cli 到达。
3. **磁盘存储契约固定**：`<hub_dir>/rustgraph/<canonical_slug>-<scope_hash12>/graph.sqlite`，仅主路径缺失时只读回退旧 `codegraph/`，任一层软链均拒绝访问；`STRICT` 表、`DELETE` journal（常态无 `-wal`/`-shm` 遗留，`-journal` 仅事务瞬时）、只读打开走 `t3_strict_ro` VFS（真实 SHARED 锁、永不 `immutable=1`）、写路径由 `_state/rustgraph.lock` 非阻塞 `flock` 串行（busy 时 fail-open 到 stale 只读句柄）。
4. **Hook 只读路径 `<5ms` 红线**：`SessionStart`/`PreInvocation` Hook 只读路径必须零网络、零模型推理、**零写入**（不建目录、不建 sidecar、不改 mtime/size）。任何动 `schema.rs`/`store.rs` 的改动（`.t3-risk.json:redHardPaths`）必须用契约测试的零写入断言复验。
5. **项目/Worktree 严格隔离**：overlay 语义——linked worktree 基于 base scope 叠加自身 scope，删除墓碑只在该 worktree 可见；绝不跨项目、跨 worktree 污染，Agent 传入路径不得覆盖 MCP 进程的项目绑定。

## 与 t3-hub 的关联与原生上线流

- 本仓内置独立纯安全 `crates/t3-core`（`#![forbid(unsafe_code)]`，100% 零 `unsafe`；根 `Cargo.toml` 中 `t3-core = { path = "crates/t3-core" }`），编译期强类型、单一真源，禁止另行复制分叉。`crates/t3-rustgraph` 继续通过 `./scripts/wire-t3-hub.sh --check` / `--sync-to-hub` 与 `../t3-hub` 保持零漂移 ABI 契约。
- **严禁在本仓任务中修改或重启正在运行的 T3 Code；严禁顺手改脏 `../t3-hub` 工作树**（可能有并发会话在施工）。对 t3-hub 只做纯只读复制/比对，除非任务明确授权同步。
- 上线两选一（详见 `docs/T3_HUB_INTEGRATION.md`、`README.md`）：
  - **Mode 1 同步回 hub**：`./scripts/wire-t3-hub.sh --sync-to-hub`（默认要求 t3-hub 工作树干净、同步前自动备份到 `~/.t3/hub/backups/rustgraph-sync-<ts>/`、同步后逐文件 sha256 比对），随后在 t3-hub 跑全量回归并重编 `t3-cli` 原生加载（**不重启 T3**，按 t3-hub 热重编流程验收）。
  - **Mode 2 本地 path 直连**：`./scripts/wire-t3-hub.sh --link-path-snippet` 打印精确改法（脚本本身不改 t3-hub），手动把 hub 根 `Cargo.toml` 的 `t3-rustgraph` path 指向 `../../RustGraph/crates/t3-rustgraph` 联调，完后还原。

## Schema 变更纪律

- 凡修改 SQLite 表结构、`schema_version`、FTS5 布局、索引策略或 `cg_worktrees` 槽位映射，必须在同一次变更中同步更新 `CHANGELOG.md` 的 Storage & Schema Notes（专节 `### SQLite Storage & Schema Notes (schema_version = 3)`），告知直接读取 `graph.sqlite` 的下游工具适配方式（如经 `cg_worktrees` 将逻辑 `worktree_id` 解析为紧凑 `slot`、按 `rowid` 回联 `cg_symbols`）。

## 向量混合检索开发护栏

- 默认核心路径（`open_or_sync`、`<5ms` Hook、`search` 结构检索）**严禁**内嵌重型推理运行时或大权重文件进二进制。
- 任何语义向量能力必须放在可选 Cargo feature（如 `semantic-vec`，默认关闭）之后，复用本机已有 `:8001` 本地向量服务（`EmbedProvider` 抽象，零重复占显存），采用「公开符号/模块摘要 + Matryoshka 256d/512d + `int8` 量化侧表 + 异步非阻塞索引」，绝不阻塞同步与 Hook。量化/体积/延迟实测与分阶段方案见 `docs/VECTOR_HYBRID_ANALYSIS.md`。
- 未经实测证明不引入新模型依赖；引入 feature 时同步更新 `deny.toml` 许可证白名单并让 `cargo deny check` 退出 0。

## 对标评测纪律

- 与外部 CodeGraph（CodeGraphContext / codebase-memory-mcp / GitNexus 等）及旧版 `t3-rustgraph` 对比，必须使用**固定 commit 夹具仓库 + 可复现脚本**，记录：冷索引耗时、增量单文件耗时、P50/P95 查询延迟、DB 体积、峰值 RSS、调用边精确率/召回率、Worktree 隔离结果。指标体系与实测模板见 `docs/BENCHMARK_VS_CODEGRAPH.md`。
- 评测产物落 `bench-results/`（gitignore），不得把真实用户代码/聊天/本地数据库复制进仓库。

## 门禁要求（每次提交前，退出码必须 0）

```bash
./scripts/rust-gate.sh              # fmt --check + clippy -D warnings + nextest(>0) + doc tests + cargo deny
./scripts/wire-t3-hub.sh --check    # 与 ../t3-hub 零漂移（channel/版本/lints/消费方引用/src 差异摘要）
```

- `rust-gate.sh` 退出码：`0` 通过、`1` BLOCKED/FAIL、`2` DEGRADED（工具缺失，**不算通过**，须如实报告并补跑等价命令）。
- 红线：非测试 `.rs` 禁 `unwrap()`/`expect()`/`panic!()`/`todo!()`/`dbg!()` 与 `unsafe`；禁空 `reason=` 的 `allow`/`expect`、禁新增 `#[ignore]`、禁 `autotests=false`。改 Bug 须先红后绿（先写复现测试看红，再修到绿），不得改旧断言凑绿。
- `Cargo.toml` 锁文件（根）与 `clippy.toml`/`deny.toml`/`rust-toolchain.toml`/`scripts/rust-gate.sh`/`.t3-risk.json` 为锁定文件：相对 `T3_GATE_BASE`（默认 `HEAD`）的改动会被 gate 拦截；纯依赖变更须 `ALLOW_DEP_CHANGE=1` 并过 `cargo deny`。首次提交前无 `HEAD` 时 gate 跳过 diff 段、只跑未跟踪 `.rs` 扫描（bootstrap 例外，不要依赖此例外做日常变更）。
- 构建产物只留在本仓 `target/`，**禁止共享 `CARGO_TARGET_DIR`**；禁止 `git push`（除非任务明确授权）、禁止把 `~/.t3/hub/` 本地数据库/密钥/聊天内容入仓。
