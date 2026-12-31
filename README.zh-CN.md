# RustGraph

[English](README.md)

单二进制、100% 纯安全 Rust 代码图谱引擎与 MCP Server：符号搜索、调用追踪、影响面分析与有界 Agent 上下文包，零网络、零遥测，严格的 Git worktree 叠加隔离。

## 核心亮点

- 一个二进制 `rustgraph`：CLI + 12 工具 stdio MCP Server，服务端与核心 crate 均以 `#![forbid(unsafe_code)]` 构建；11/12 工具支持紧凑 `format: "markdown"` 模式（`rustgraph_read_evidence` 最高压缩 `-82.0%` 字节/Token，8 个图谱工具合计 `-57.43%`）。
- 15 门语言 Tree-sitter 抽取（Rust、TypeScript/TSX、JavaScript、Python、Go、SQL、Shell、Swift、C、C++、PowerShell、Java、Kotlin、Objective-C、Zig）+ 确定性 SQL DDL 抽取（8 种可选语言 feature 组合，默认 `lang-all`）；Wave 2 四语言跨文件调用解析在 44 例 Rust/TS/Python/Go 夹具上实现 `100.0%` 召回与 `0` 误报，并内置安全的标准库噪声边剪枝。
- 实测性能（Release 构建）：MCP 冷启首包 `3.47 ms` P50、常驻 CSR 热查 `0.07–0.23 ms`（扁平字符串 Arena + `u32` 索引）、Hook 进程内只读打开 `0.20–0.24 ms` 且零写入（预算 `< 5 ms`）。
- 有界且感知 Diff 的 Agent 上下文：`review_brief`（硬上限 `<= 4 KB`）通过单进程 `git cat-file --batch` 自动加载内存基线，实现真实 `SignatureChanged` / `Deleted` / `Renamed` 检测且纯注释改动零误报；`context_pack_v3` 采用零分配预算裁剪（提示 Token 减少 `78.2% ~ 83.1%`）；`select_minimal_tests` 结合 3 跳反向调用链与测试导入亲和度精准选测。
- 落盘 SQLite 存储（`schema_version = 3`）：`STRICT` 表（12 张辅助表采用 `WITHOUT ROWID` 主键聚集）+ `DELETE` journal + `auto_vacuum = INCREMENTAL` + 零写只读 VFS（`t3_strict_ro`）及 WAL 文件头只读守卫；linked worktree 叠加 base scope，互不串扰。

## 安装与构建

需要 `rust-toolchain.toml` 固定的 Rust `1.100.1` 工具链。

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
```

数据目录解析顺序：`--data-dir` 参数、`RUSTGRAPH_DATA_DIR` 环境变量、`$XDG_CACHE_HOME/rustgraph`、`$HOME/.cache/rustgraph`。以 `rustgraph mcp --root /path/to/repo` 启动 MCP Server（加 `--readonly` 时只读查询、不触发同步）。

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
| `rustgraph_status` | — | `sync` | 索引统计 |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | 模块与枢纽摘要 |
| `rustgraph_search` | `query` | `lang`, `kind`, `limit`, `format` | 按名查找符号 |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | 追踪入边调用者 |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | 追踪出边被调者 |
| `rustgraph_impact` | `symbol` | `depth`, `format` | 受影响符号与文件 |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | 影响面、同构兄弟与测试 |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | 有界证据包 |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes`, `max_bytes_per_snippet`, `format` | 读取证据片段 |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes`, `max_depth`, `max_tests`, `format` | Diff 或范围审查简报 |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | 经常共同变更的文件 |
| `rustgraph_select_tests` | `changed_files` | `max_tests`, `format` | 最小测试计划 |

共 11/12 个工具支持可选参数 `format`（取 `markdown` 或 `json`）：`rustgraph_context_pack` 与 `rustgraph_review_brief` 默认 `markdown`，其余 9 个（`rustgraph_skeleton`、`rustgraph_search`、`rustgraph_callers`、`rustgraph_callees`、`rustgraph_impact`、`rustgraph_blast_siblings`、`rustgraph_read_evidence`、`rustgraph_cochange_peers`、`rustgraph_select_tests`）为保持向后兼容默认 `json`。列表参数（`targets`、`symbols`、`files`、`paths`、`changed_files`）取字符串数组；`refs` 取 `rustgraph_context_pack` 返回的证据引用。

## CLI 参考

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
  context-pack [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--base REF] [--file F]... [--max-tests N] [--format markdown|json]
  --version, -V | --help, -h
```

常用示例：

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
rustgraph review-brief --base main --format markdown
rustgraph select-tests --base main --max-tests 10 --format markdown
rustgraph --root /path/to/repo mcp --readonly
```

## 性能

Release 构建在 Apple Silicon（macOS）上的实测。冷启指全新 stdio 进程的首个 MCP 响应；热查指常驻进程内对 CSR 快照的查询；Hook 数字为进程内只读打开耗时。

| 路径 | 实测结果 | 说明 |
|---|---|---|
| MCP 冷启 | 3.47 ms P50 | 全新 stdio 进程首包 |
| 常驻 CSR 热查 | 0.07–0.23 ms | 扁平字符串 Arena + `u32` CSR（P50 提速 7.1%–21.1%） |
| Hook 只读打开 | 0.20–0.24 ms | 单系统调用 `O_NOFOLLOW_ANY`，零写入；预算 < 5 ms |
| `review_brief` | <= 4 KB | 提示 Token -82.4%；自动 `git cat-file --batch` 基线（零注释误报）；热态 -54.2% |
| `context_pack_v3` | P50 -20.9% | 提示 Token -78.2% ~ -83.1%；零分配 `ByteCounter` 预算裁剪 |
| 紧凑 Markdown 模式 | 最高 -82.0% 字节 | 11/12 MCP 工具（`read_evidence` -82.0%，8 图谱工具 -57.43%） |
| 调用解析与选测 | 100.0% 召回 / 0 误报 | 44 例四语言夹具；3 跳反链 + 测试导入亲和度 |

完整方法学、原始表格与回收/过滤数字（`prune` 后体积 -34.7%、打包噪音清零 100%）见 [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md)。

## 工作区与存储

- `crates/t3-core` — 纯安全原语（`SafePathGuard`、`FlockGuard`、`VerifiedProjectIdentity`、`WorktreeContext`、`ro_vfs`、`sha256_hex`、`T3Error` / `T3Result`），零 `unsafe`。
- `crates/t3-rustgraph` — 代码图谱引擎：Tree-sitter 抽取、SQLite 存储、查询与上下文 API。
- `crates/rustgraph-mcp` — `rustgraph` 二进制：CLI + stdio MCP Server。

存储采用 `STRICT` SQLite 表（12 张辅助表 `WITHOUT ROWID`）+ `DELETE` journal + 增量 vacuum + `cg_worktrees` 紧凑槽位 + FTS5 全文搜索。直接读取 SQLite 的下游工具应遵循 [CHANGELOG.md](CHANGELOG.md) 中的槽位解析、`WITHOUT ROWID` 与按 `rowid` 回联指引。

## 文档导航

- [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md) — 对标方法学与实测结果。
- [docs/VECTOR_HYBRID_ANALYSIS.md](docs/VECTOR_HYBRID_ANALYSIS.md) — 可选语义向量分析（默认关闭）。
- [docs/T3_HUB_INTEGRATION.md](docs/T3_HUB_INTEGRATION.md) — 宿主嵌入契约与存储路径。
- [CHANGELOG.md](CHANGELOG.md) — 发版记录与 Schema 说明。

## 协议

MIT License，见 [LICENSE](LICENSE)。
