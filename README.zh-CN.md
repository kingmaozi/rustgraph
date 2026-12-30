# RustGraph

[English](README.md)

单二进制、100% 纯安全 Rust 代码图谱引擎与 MCP Server：符号搜索、调用追踪、影响面分析与有界 Agent 上下文包，零网络、零遥测，严格的 Git worktree 叠加隔离。

## 核心亮点

- 一个二进制 `rustgraph`：CLI + 12 工具 stdio MCP Server，服务端与核心 crate 均以 `#![forbid(unsafe_code)]` 构建。
- 15 门语言 Tree-sitter 抽取（Rust、TypeScript/TSX、JavaScript、Python、Go、SQL、Shell、Swift、C、C++、PowerShell、Java、Kotlin、Objective-C、Zig）+ 确定性 SQL DDL 抽取；8 种可选语言 feature 组合，默认 `lang-all`。
- 实测性能（Release 构建）：MCP 冷启首包 3.72 ms P50、常驻 CSR 热查 0.07-0.23 ms、Hook 进程内只读打开 0.244 ms 且零写入（预算 < 5 ms）。
- 面向 Agent 的有界上下文：`review_brief` 硬上限 <= 4 KB；`context_pack_v3` 经信号排序与紧预算裁剪，提示 Token 减少 78.2% ~ 83.1%。
- 落盘 SQLite 存储：`STRICT` 表 + `DELETE` journal + `auto_vacuum = INCREMENTAL` + 零写只读 VFS；linked worktree 叠加 base scope，互不串扰。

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
rustgraph --root /path/to/repo search handle_request --limit 10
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
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs` | 模块与枢纽摘要 |
| `rustgraph_search` | `query` | `lang`, `kind`, `limit` | 按名查找符号 |
| `rustgraph_callers` | `symbol` | `depth`, `limit` | 追踪入边调用者 |
| `rustgraph_callees` | `symbol` | `depth`, `limit` | 追踪出边被调者 |
| `rustgraph_impact` | `symbol` | `depth` | 受影响符号与文件 |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests` | 影响面、同构兄弟与测试 |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | 有界证据包 |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes`, `max_bytes_per_snippet` | 读取证据片段 |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes`, `max_depth`, `max_tests`, `format` | Diff 或范围审查简报 |
| `rustgraph_cochange_peers` | `paths` | `limit` | 经常共同变更的文件 |
| `rustgraph_select_tests` | `changed_files` | `max_tests` | 最小测试计划 |

出现 `format` 时取 `markdown` 或 `json`。列表参数（`targets`、`symbols`、`files`、`paths`、`changed_files`）取字符串数组；`refs` 取 `rustgraph_context_pack` 返回的证据引用。

## CLI 参考

```text
rustgraph [--root DIR] [--data-dir DIR] COMMAND
  mcp [--readonly]
  index | status | hook [--prompt TEXT]
  search QUERY [--lang LANG] [--kind KIND] [--limit N]
  callers SYMBOL | callees SYMBOL [--depth N] [--limit N]
  impact SYMBOL [--depth N]
  context-pack [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--base REF] [--file F]... [--max-tests N]
  --version, -V | --help, -h
```

常用示例：

```bash
rustgraph --root /path/to/repo hook --prompt "fix login timeout"
rustgraph search parse_config --lang rust --limit 10
rustgraph callers handle_request --depth 2
rustgraph callees handle_request --depth 2
rustgraph impact handle_request --depth 2
rustgraph context-pack --symbol handle_request --budget 4096 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --base main --max-tests 10
rustgraph --root /path/to/repo mcp --readonly
```

## 性能

Release 构建在 Apple Silicon（macOS）上的实测。冷启指全新 stdio 进程的首个 MCP 响应；热查指常驻进程内对 CSR 快照的查询；Hook 数字为进程内只读打开耗时。

| 路径 | 实测结果 | 说明 |
|---|---|---|
| MCP 冷启 | 3.72 ms P50 / 4.24 ms P95 | 全新进程首包 |
| 常驻 CSR 热查 | 0.07-0.23 ms | 常驻进程 |
| Hook 只读打开 | 0.244 ms | 零写入；预算 < 5 ms |
| `review_brief` | <= 4 KB | 提示 Token -82.4% |
| `context_pack_v3` | — | 提示 Token -78.2% ~ -83.1% |

完整方法学、原始表格与回收/过滤数字（`prune` 后体积 -34.7%、打包噪音清零 100%）见 [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md)。

## 工作区与存储

- `crates/t3-core` — 纯安全原语（`SafePathGuard`、`FlockGuard`、`VerifiedProjectIdentity`、`WorktreeContext`、`ro_vfs`、`sha256_hex`、`T3Error` / `T3Result`），零 `unsafe`。
- `crates/t3-rustgraph` — 代码图谱引擎：Tree-sitter 抽取、SQLite 存储、查询与上下文 API。
- `crates/rustgraph-mcp` — `rustgraph` 二进制：CLI + stdio MCP Server。

存储采用 `STRICT` SQLite 表 + `DELETE` journal + 增量 vacuum + `cg_worktrees` 紧凑槽位 + FTS5 全文搜索。直接读取 SQLite 的下游工具应遵循 [CHANGELOG.md](CHANGELOG.md) 中的槽位解析与按 `rowid` 回联指引。

## 文档导航

- [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md) — 对标方法学与实测结果。
- [docs/VECTOR_HYBRID_ANALYSIS.md](docs/VECTOR_HYBRID_ANALYSIS.md) — 可选语义向量分析（默认关闭）。
- [docs/T3_HUB_INTEGRATION.md](docs/T3_HUB_INTEGRATION.md) — 宿主嵌入契约与存储路径。
- [CHANGELOG.md](CHANGELOG.md) — 发版记录与 Schema 说明。

## 协议

MIT License，见 [LICENSE](LICENSE)。
