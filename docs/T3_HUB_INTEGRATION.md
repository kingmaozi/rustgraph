# T3 Hub 原生集成链路

当前包为 `t3-rustgraph v0.1.0`，初始基线取自 `t3-hub@27216c1` 改名前的图谱引擎。本仓（RustGraph）是该 crate 的独立研发仓；运行时仍由 t3-hub 原生二进制加载本 crate，契约测试锁死全部对外面。

## 1. 原生加载链路（谁在用、怎么调）

```
                         ┌────────────────────────────────────────────┐
                         │  t3-rustgraph (本仓 crate, v0.1.0)          │
                         │  RustGraph::open_or_sync  (唯一写路径)       │
                         │  RustGraph::open_readonly_offline (零写RO)   │
                         │  search / callers / callees / impact /       │
                         │  detect_cycles / bloat_signals /             │
                         │  project_skeleton / status                   │
                         └───────▲──────────────▲──────────────▲──────┘
                                 │              │              │
        t3-cli ──────────────────┘              │              │
        (CLI/MCP 门面, hook_cmd,                │              │
         codegraph_cmd, adapter)               │              │
        · Hook 路径只走 readonly               │              │
        · CodeGraphHookBackend trait           │              │
                                               │              │
        t3-daemon router/codegraph.rs ─────────┘              │
        · codegraph:health  → open_readonly_offline           │
          (零写零锁, REMOTE_READONLY)                         │
        · codegraph:refresh → open_or_sync (唯一写者)         │
          返回 status + project_skeleton(12,6)                │
                                                              │
        t3-companion server/fleet.rs ─────────────────────────┘
        · 舰队视图只读检查 → open_readonly_offline
          (注释明示: never open_or_sync)
        · 结果经 companion 协议上浮 HUD

        t3-mcp ── 无直接 t3-rustgraph 依赖；经 t3-daemon/t3-cli 的
                   CodeGraphHookBackend / codegraph RPC 到达引擎。
```

要点：

- **写只有一个入口**：`open_or_sync`，由 daemon 的 `rustgraph:refresh`（兼容 `codegraph:refresh`）与 CLI 同步命令调用；受 `_state/rustgraph.lock`（`LOCK_FILE_NAME`）非阻塞 `flock` 串行，首次建库/迁移走同目录临时文件原子暂存并提交落盘后 `rename` 发布（失败自动清理，绝不留空库遮蔽旧库），busy 时 fail-open 为 stale 只读句柄（`SyncReport.skippedLockBusy=true`；旧库就绪时零等待回退）。
- **读全走只读**：Hook（`SessionStart`/`PreInvocation`，经 `t3-cli hook_cmd` 的 `LocalCodeGraphBackend`）、daemon `rustgraph:health`（兼容 `codegraph:health`）、companion 舰队检查一律 `open_readonly_offline`（优先 `<hub_dir>/rustgraph/...`，三层 `symlink_metadata` 严格 fail-closed 拦截软链，仅 `NotFound` 时零写入回退读取旧 `<hub_dir>/codegraph/...`）；`<5ms` SLA、零网络、零推理、零写入。

## 2. 对外 API 与 JSON 契约

签名与字段由 `crates/t3-rustgraph/tests/t3_hub_native_contract.rs` 以函数指针类型别名 + 实测调用双重锁死（改签名直接编译失败，改字段名直接断言失败）：

| API | 签名要点 | 锁 |
|---|---|---|
| `RustGraph::open_or_sync(hub_dir, &identity)` | `-> T3Result<(RustGraph, SyncReport)>` | 类型别名 + 建库实测 |
| `RustGraph::open_readonly_offline(hub_dir, &identity)` | `-> T3Result<Option<RustGraph>>` | 同上 + 零写入前后 mtime/size |
| `has_readable_graph(hub_dir, &identity)` | `-> bool` | 校验身份和三层元数据，拒绝软链，不打开 SQLite |
| `rustgraph_dir_for(hub_dir, &identity)`（兼容 `codegraph_dir_for`） | `-> PathBuf` | 路径拼接实测 |
| `search(q, lang, kind, limit)` | `-> Vec<SymbolHit>` | Rust+TS 实测 |
| `callers/callees(target, depth, limit)` | `-> Vec<EdgeHit>` | 调用边实测 |
| `impact(target, depth)` | `-> ImpactReport` | `affectedFiles` 实测 |
| `detect_cycles()` / `bloat_signals()` | `-> Vec<ModuleCycle>` / `BloatReport` | 无环夹具实测 |
| `project_skeleton(max_modules, max_hubs)` | `-> ProjectSkeleton` | RO 实测 |
| `status()` | `-> RustGraphStatus` | RO 实测 |
| `query::extract_prompt_code_tokens(&str)` | `-> Vec<String>` | token 抽取实测 |

DTO 字段全部 `camelCase`（serde `rename_all="camelCase"`），枚举值 `snake_case`。关键字段（节选，完整清单见契约测试）：

- `SymbolHit`: `relPath`, `qualifiedName`, `lineStart`, `lineEnd`, `lineSpan`, `paramCount`, `isExported`, `callerCount`, `calleeCount`, `score`
- `EdgeHit`: `edgeKind`, `srcSymbolId`, `srcName`, `srcRelPath`, `dstName`, `dstSymbolId`, `dstRelPath`, `confidence`
- `ImpactReport`: `maxDepth`, `riskLevel` (`low|medium|high`), `matchedSymbols`, `affectedSymbols`, `affectedFiles`, `affectedModules`
- `RustGraphStatus`: `schemaVersion`, `dbPath`, `canonicalSlug`, `isLinkedWorktree`, `worktreeId`, `indexedHead`, `fileCount`, `symbolCount`, `edgeCount`, `moduleCount`, `cycleCount`, `languages`
- `ProjectSkeleton`: `totalFiles`, `totalSymbols`, `totalEdges`, `topModules`（嵌套 `fileCount/symbolCount/incomingDeps/outgoingDeps`）, `hubSymbols`
- `SyncReport`: `skippedLockBusy`, `isWorktreeOverlay`, `indexedFiles`, `deletedFiles`, `unchangedFiles`, `elapsedMs`
- `BloatReport`: `oversizedFiles`, `oversizedFunctions`, `highParamFunctions`, `duplicateWheels`, `moduleCycles`

易错点（已实测锁定）：`Language::TypeScript` 的 serde 值为 `"type_script"`，而 `as_str()` 存储值为 `"typescript"`——两者不可混改；`SymbolHit.lang/kind` 与 `EdgeHit.edge_kind` 是 `String` 字段，值域由 `as_str()` 定义。

主类型为 `RustGraph` 和 `RustGraphStatus`，兼容别名为 `CodeGraph` 和 `CodeGraphStatus`。

## 3. 存储路径与 `t3_strict_ro` 只读协议

- 路径：主存储为 `<hub_dir>/rustgraph/<canonical_slug>-<scope_hash12>/graph.sqlite`（`rustgraph_dir_for` / 兼容转发的 `codegraph_dir_for` 确定性计算；`_meta.json` 同目录落盘 schema 版本与索引 HEAD；写锁在 `_state/rustgraph.lock`，导出常量 `LOCK_FILE_NAME`）。旧路径 `<hub_dir>/codegraph/<canonical_slug>-<scope_hash12>/graph.sqlite`（`legacy_codegraph_dir_for`）仅在主路径 `NotFound` 时由 `has_readable_graph` 和 `open_readonly_offline` 只读零写回退，新写路径永不创建或触碰 `codegraph/`。
- 表：全部 `STRICT`（`cg_meta/cg_files/cg_symbols/cg_edges/cg_module_deps/cg_memory_links` + FTS5 `cg_symbols_fts`）。
- Journal：`DELETE`（写连接 `PRAGMA journal_mode=DELETE; synchronous=NORMAL; busy_timeout=5000; foreign_keys=ON; cache_size=-64000`）。常态**无** `-wal`/`-shm`，`-journal` 仅事务期间瞬时存在，写者关闭后全部消失——契约测试以「写后无 sidecar + `PRAGMA journal_mode == delete`」双重断言。
- 只读：`schema::open_readonly_offline`（crate 内）以 `t3_core::ro_vfs` 的 `t3_strict_ro` VFS + URI `mode=ro&readonly_shm=1` 打开：零写、零 DDL、零 sidecar 创建、真实 SQLite SHARED 锁（**拒绝 `immutable=1`**，故长活 RO 句柄能看到后续写者提交的新页）、`temp_store=MEMORY` 防 GROUP BY 溢出落盘。打开前拒绝符号链接 sidecar、拒绝「非空 -wal 但无 -shm」的危险状态。
- 隔离：项目根与 linked worktree 经 `t3_core::VerifiedProjectIdentity` 绑定；worktree 视图 = base scope + 本 worktree scope overlay（改/删墓碑/新增只对该 worktree 可见），绝不跨项目污染。

## 4. 三种集成模式与切换

联动检查使用 Python 3.11+ 的 `tomllib`。Hub 迁移前，`--check` 按旧包名核验三个消费方并报告源码差异。先在 Hub 完成 crate 目录、工作区依赖和消费方切换，再运行 `--sync-to-hub`。

| 模式 | 操作 | 适用 |
|---|---|---|
| 日常开发（默认） | 本仓改码；本仓内置独立零 `unsafe` `crates/t3-core`（根 `Cargo.toml` 中 `t3-core = { path = "crates/t3-core" }`），`crates/t3-rustgraph` 继续通过 `./scripts/wire-t3-hub.sh --check` / `--sync-to-hub` 与 `../t3-hub` 保持零漂移 ABI 契约；`just check` + `just hub-check` | 99% 迭代 |
| Mode 1 同步回 hub | `./scripts/wire-t3-hub.sh --sync-to-hub`：要求 t3-hub 工作树干净 → 备份旧 `t3-rustgraph/{Cargo.toml,src}` 到 `~/.t3/hub/backups/rustgraph-sync-<ts>/` → 同步 → 逐文件 sha256 比对 → 打印原生验证命令 | 改动需同步回宿主 `t3-hub` 仓库时 |
| Mode 2 path 直连 | `./scripts/wire-t3-hub.sh --link-path-snippet` 打印改法（脚本不改 hub）：在 hub 根 `Cargo.toml` 注释 `[workspace] members` 里的 `"crates/t3-rustgraph"` 并将 `t3-rustgraph` 的 `path` 改为 `../../RustGraph/crates/t3-rustgraph`，联调完还原 | 想在真实 hub 进程里试未同步改动 |

## 5. 不重启 T3 的原生热重编验收流

T3 Code 运行中进程不重启、不杀进程；原生验收分三层证据（文件 ≠ 运行时 ≠ 行为）：

1. **编译层**：`cargo test --manifest-path ../t3-hub/rust/Cargo.toml -p t3-rustgraph` 全绿；`cargo check … -p t3-cli -p t3-daemon -p t3-companion` 通过（Mode 2 时先按 snippet 临时改 path）。
2. **落盘层**：`./scripts/wire-t3-hub.sh --sync-to-hub` 的 sha256 逐文件一致 + 备份目录可回滚；或 Mode 2 的 path 指向正确。
3. **行为层**：按 t3-hub 既有安装/热重载流程替换原生二进制（备份旧件、窄范围拷贝）后，在**新开对话**实测：Hook 骨架注入存在且只读路径零写入（前后 `graph.sqlite` mtime/size 不变）、`codegraph:health` 返回 `ok/available`、`codegraph:refresh` 后 `status.fileCount/symbolCount` 与夹具一致、companion 舰队视图可见图谱摘要。任一层失败即回滚备份，不重启 T3 硬试。

注： saved 配置文件存在 ≠ 运行进程已加载。验收报告必须分层陈述证据来源。
