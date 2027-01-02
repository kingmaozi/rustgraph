<p align="center">
  <img src="assets/logo.svg" alt="RustGraph MCP Logo" width="108" height="108" />
</p>

# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.12.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.12.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

[English](README.md) | **简体中文** | [日本語](README.ja.md) | [한국어](README.ko.md) | [Español](README.es.md)

告别 AI 编程 Agent 在大仓库里盲扫 `grep`、狂读整文件烧光额度的痛点。RustGraph 是纯安全 Rust 编写的单二进制本地代码图谱引擎与 MCP Server——覆盖 15 种语言、0 联网、0 遥测、严格的 Git worktree 隔离，并新增 **5 角色自适应上下文配置（`--profile worker|build|coding|review|explorer`）** 与 Rust `1.101.0` Clippy 兼容。

<p align="center"><img src="assets/benchmark-overview-zh.png" alt="RustGraph v0.11.0 实测总览：修 Bug 总 Token -49.2%、端到端提速 -24.0%、深度审查精确率 88.9%、首答 24/24 全过、符号搜索 20.3x 提速" width="100%" /></p>

## 为什么选择 RustGraph？

| 对比维度 | 无图谱（裸 `grep` / 狂读整文件） | 装上 RustGraph v0.12.0 |
|---|---|---|
| **修 Bug Token 消耗与限流风险** | 盲读整文件（`12.80M` 总 Token、`228` 次原生盲读/搜索），烧光额度且极易触发限流 | 总 Token **`-49.2%`**（`6.51M`）、未缓存输入 **`-36.1%`**（`0.73M`）、盲目读/搜锐减 **`-82.5%`**（仅 `40` 次），48 路找 Bug 另省 **`-43.4%`** |
| **端到端速度与首答通过率** | 多轮慢速翻文件（累计 `1,035 s`），容易漏掉间接调用链 | **`-24.0%` 提速**（`787 s`，含冷建仍 **`-19.0%`**）+ **`24/24` 首答通过**（`140/140` 离线隐藏回归单测全绿）+ 排查 P95 尾延迟 **`-43.2%`**（`260.9 s → 148.3 s`） |
| **跨文件调用链、影响面与 Diff 审查** | 裸 `grep` 容易漏掉跨文件调用链、重导出和链接 worktree 隔离 | **`26.4 ms`** 搜符号、**`6.6 ms`** 链接 worktree 只读 Hook（`< 10 ms`，`0` 写入；进程内 `0.20–0.24 ms`）、深度多文件审查精确率 **`88.9%`**（混合守卫核验较裸审 **`+18.9pp`**，`1 FP` vs `3 FP`） |
| **体积、语言支持与隐私安全** | 依赖 Node/Python/Docker/本地 LLM 重型守护进程（分发 `209–336 MB`、内存 `2–3 GB`） | 单二进制 **`~30 MiB`** 纯安全 Rust（核心 6 语仅 `~10 MiB`）、常驻 MCP 峰值内存 **`46.6 MiB`**、冷启 MCP 首查 **`25.2 ms`**、15 语言、0 联网 0 遥测 |

## 快速安装与 1 行 MCP 接入

### 安装

直接从 [GitHub Releases](https://github.com/kingmaozi/rustgraph/releases) 下载 `macOS arm64` / `Linux x86_64` 预编译二进制，并按 `SHA256SUMS.txt` 校验摘要。

也可通过 Cargo 安装（要求 `rust-toolchain.toml` 固定的 Rust `1.100.1` 工具链）：

```bash
cargo install --git https://github.com/kingmaozi/rustgraph rustgraph-mcp
```

或从源码直接编译：

```bash
git clone https://github.com/kingmaozi/rustgraph.git
cd rustgraph
cargo build --release -p rustgraph-mcp
./target/release/rustgraph --version
```

### 1 行配置 MCP 客户端

#### Claude Code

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

#### Codex CLI

写入 `~/.codex/config.toml`：

```toml
[mcp_servers.rustgraph]
command = "rustgraph"
args = ["mcp", "--root", "/path/to/repo"]
```

#### Cursor

写入项目级 `.cursor/mcp.json`：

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

写入 `~/.gemini/config/mcp_config.json`（或在 Antigravity App 打开 **Plugins → Installed → MCP Servers → Copy Config File Path** 定位配置）：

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

在 Antigravity CLI 中执行 `/mcp` 即可检查或重载已挂载的服务。

#### Muse Code

一行命令完成注册（默认写入全局 `~/.config/muse/settings.json`，加 `--project` 写入 `<repo>/.mcp.json`）：

```bash
# 全局配置 (~/.config/muse/settings.json)
muse mcp add rustgraph -- rustgraph mcp --root /path/to/repo

# 项目级配置 (<repo>/.mcp.json)
muse mcp add rustgraph --project -- rustgraph mcp --root /path/to/repo
```

#### 通用 Stdio MCP 客户端

任意支持 stdio 的 MCP 客户端均可沿用相同配置，并通过 `env.RUSTGRAPH_DATA_DIR` 固定索引目录：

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

### 10 秒在你自己的仓库上自测

不用轻信 README 数字——在任意本地仓库跑这 3 条命令，亲眼验证真实建库耗时、索引体积和 Diff 审查输出：

```bash
time rustgraph --root /path/to/your-repo index
rustgraph --root /path/to/your-repo status
rustgraph --root /path/to/your-repo review-brief --base HEAD --format markdown
```

数据目录优先级：`--data-dir` → `RUSTGRAPH_DATA_DIR` → `$XDG_CACHE_HOME/rustgraph` → `$HOME/.cache/rustgraph`。启动 MCP 时加 `--readonly` 即可纯只读提供查询，不触发同步写入。

## 架构速览

```mermaid
flowchart LR
    S["15 种语言（Tree-sitter + SQL DDL）"]
    DB["STRICT SQLite（schema_version=3）+ graph.csr.bin"]
    RO["零写只读 VFS（t3_strict_ro）& Git worktree 隔离"]
    OUT["12 个 MCP 工具与 CLI（默认紧凑 Markdown）"]
    S --> DB
    DB --> RO
    RO --> OUT
```

仓库由精简的 3-crate Cargo 工作区组成：

- `crates/t3-core` — 纯安全基础原语（`#![forbid(unsafe_code)]`）：`SafePathGuard`、`FlockGuard`、`VerifiedProjectIdentity`、`WorktreeContext`、`ro_vfs`、`sha256_hex`、`T3Error` / `T3Result`。
- `crates/t3-rustgraph` — 15 语言静态代码图谱引擎：Tree-sitter 抽取（Rust、TypeScript/TSX、JavaScript、Python、Go、SQL、Shell、Swift、C、C++、PowerShell、Java、Kotlin、Objective-C、Zig）、确定性 SQL DDL 解析、`STRICT` SQLite 存储、二进制 CSR 缓存与有界上下文构建。
- `crates/rustgraph-mcp` — 单个 `rustgraph` 二进制（`#![forbid(unsafe_code)]`）：CLI 与 stdio JSON-RPC MCP Server。

存储采用 `STRICT` SQLite（`schema_version = 3`、12 张 `WITHOUT ROWID` 辅助表、`DELETE` journal 零 `-wal`/`-shm` 残留、`auto_vacuum = INCREMENTAL`）配合可丢弃的代数绑定二进制 CSR 侧文件（`graph.csr.bin`，纯安全校验解码，SQLite 始终为权威源）。多仓常驻内存由 `RUSTGRAPH_RESIDENT_BUDGET_MB` 调节（默认 `64 MiB`，范围 `16..=512 MiB` 托管池字节，非进程 RSS 硬上限）。

## 12 个 MCP 工具与 CLI 参考

### MCP 工具

服务端通过 stdio JSON-RPC（`initialize`、`tools/list`、`tools/call`）暴露全部 12 个 `rustgraph_*` 工具：

| 工具 | 必填参数 | 可选参数 | 用途 |
|---|---|---|---|
| `rustgraph_status` | — | `sync`, `format` | 索引统计与库信息 |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | 模块与核心枢纽摘要 |
| `rustgraph_search` | `query` 或 `queries`（最多 8 个） | `lang`, `kind`, `limit`, `context_lines`（`0..10`）, `with_body`, `format` | 搜索符号/字面量；单快照批量最多 8 词，低扇出命中自动附 ±5 行窗口 |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | 追踪入向调用链 |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | 追踪出向调用链 |
| `rustgraph_impact` | `symbol` | `depth`, `format` | 影响符号与文件集合 |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | 爆炸半径、同构兄弟与测试 |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `inline_snippets`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `profile`, `format` | 有界证据包（Diff 感知；可选 `profile` 适配 `worker\|build\|coding\|review\|explorer`，省略时与默认输出逐字节一致；默认内联最多 4 段函数体 + 1 个调用方，`inline_snippets:false` 关闭） |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes`（默认 `32768`）, `max_bytes_per_snippet`（默认 `16384`）, `format` | 读取证据片段；支持单次批量读取 |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes`（默认 `12288`；`4096` 恢复 `<= 4 KB`）, `inline_snippets`, `max_depth`, `max_tests`, `format` | 面向 Diff/行段的审查简报，含 `-old/+new` 与 ±6 行 Top-K 调用方/守卫 |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | 历史高频共变更文件 |
| `rustgraph_select_tests` | 至少其一：`changed_files`, `changes`, `base_ref`, `include_diff=true` | `max_tests`, `format`（及附加 Diff/文件参数） | 最小回归测试计划（含 Diff 义务覆盖） |

全部 12 个 MCP 工具默认输出**紧凑 Markdown**（较 JSON 合计减少 **`-55.07%`** 载荷，传 `"format": "json"` 获取结构化 JSON；CLI `status`/`index`/`hook` 为兼容脚本保留默认 JSON）。支持宽容参数别名（`relPath`/`path`、`files`/`paths`、`target`、简写 `changes[]`），`refs` 支持 `"path:42"` / `"path:L10-L40"` 免 `fileSha` 实时读，而任何越界 `projectRoot` 一律 **100% 拒绝**。

### CLI 参考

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
  context-pack [--profile worker|build|coding|review|explorer] [--snippets | --no-snippets] [--diff] [--base REF] [--changes-json JSON] [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--snippets | --no-snippets] [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--diff] [--base REF] [--changes-json JSON] [--file F]... [--max-tests N] [--format markdown|json]
  read-evidence <REF>... [--ref REF]... [--max-bytes N] [--max-per-snippet N] [--format markdown|json]
  --version, -V | --help, -h
```

常用示例：

```bash
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
rustgraph context-pack --diff --budget 4096 --format markdown
rustgraph context-pack --profile explorer --query "open_or_sync" --budget 8000 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --diff --max-tests 10 --format markdown
rustgraph read-evidence src/lib.rs:10-40 src/main.rs:1-20 --format markdown
RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly
```

## 实测基准与 13 版演进

以下全部数据均来自 **Apple Silicon (macOS) Release 构建**与隔离临时目录，**零慢样本过滤**。**进程内常驻 CSR**（`µs`）、**持久 stdio MCP**（`ms`）与 **冷启 CLI 子进程**（`ms`）三档延迟严格分列，绝不混报。

### 1. 真实仓库 5 角色 AI 工作流配对实测（v0.12.0 vs. 无图谱）

基于覆盖 **5 类角色配置**的真实仓库配对实测（`worker` 修 Bug、`review` 深度 Diff 审查、`explorer` 只读跨模块根因排查、`coding` 高危红线修复与 `build` 大型多文件功能构建）：

| 指标 / 角色 | 无图谱基线 | 装上 RustGraph v0.12.0 | 净收益 |
|---|---:|---:|---|
| **`worker` — 修 Bug 首答通过率（24 路配对）** | 基线（无图谱） | **`24/24`**（`140/140` 离线回归单测全绿） | 首答稳定全过 |
| **`worker` — 修 Bug 总 Token 与未缓存输入（24 路）** | `12.80M` 总 / `1.14M` 未缓存 | **`6.51M`** 总 / **`0.73M`** 未缓存 | 总 Token **`-49.2%`**、未缓存 **`-36.1%`**、原生盲读/搜 **`-82.5%`**（`228 → 40`） |
| **`worker` — 修 Bug 累计耗时（24 路）** | `1,035 s` | **`787 s`** | **`-24.0%`**（含冷建仍 **`-19.0%`**） |
| **找 Bug 与排查（48 路严控）** | `57.56M` / P95 `260.9 s` | **`32.56M`** / P95 **`148.3 s`** | Token **`-43.4%`**、未缓存 **`-21.1%`**、累计耗时 **`-11.1%`** / P95 尾延迟 **`-43.2%`** |
| **`review` — 深度多文件审查（12 路混合核验）** | `70.0%`（`7 TP / 3 FP`）、精确行号 `21/56`、`32.81M` Token | **`88.9%`**（`8 TP / 1 FP`）、精确行号 **`23/56`**、**`30.90M`** Token | 精确率 **`+18.9pp`**、误报 **`3 → 1`**、Token **`-5.8%`** |
| **`explorer` — 只读跨模块根因排查（36 路 / 9 题）** | `88.9%` 通过（`4` FP） | **`91.7%`**（`33/36`）、精确率 **`95.7%`**（`3` FP）、精确行号 **`108/108`** | 较无图谱 **`+2.8pp`**（较 `v0.11.0` **`+5.6pp`**）、总 Token **`-30.8%`**（主力 **`-46.0%`**）、含冷建提速 **`-9.2%`**（较 `v0.11.0` **`-18.0%`**、主力 **`-26.8%`**）、CLI 调用 **`-46.5%`** |
| **`coding` — 高危红线修复（24 路 / 4 题）** | 基线（无图谱） | **`100%`** 首答行为通过（`69/69` 单测） | 含冷建提速 **`+3.8%` ~ `+4.1%`**（主力 **`+13.0%`**）；主力总 Token **`+5.7%`**、未缓存 **`+5.6%`** 节省（4-crate 题最高 **`+41.5%`** / **`+34.5%`**） |
| **`build` — 大型多文件功能构建（24 路 / 6 题）** | 细粒度单测 `625/740`、全量宏通过率 `71.4%` | **`100%`** 编译（`24/24`）、细粒度 **`625/740`**（较 `v0.11.0` **`+1.2pp`**）、对决 **`5W / 15T / 4L`** | 总 Token 省 **`+10.4%`**、含冷建提速 **`+18.6%`**（**`1.23×`**）、在役主力宏通过率 **`+1.4pp`**（全量含单退役离群为 `70.1%`、`-1.4pp`） |

> **如实披露权衡：** 纯严控无原生回读模式下，深度多文件审查精确率为 `50.0%`（`6 TP / 6 FP`），开启推荐混合守卫核验后升至 **`88.9%`（`8 TP / 1 FP`）**。`coding` 角色在目标符号已明确的窄范围 2 文件题上存在轻微图谱开销。`build` 角色在役主力宏通过率净胜 **`+1.4pp`**（`5W / 15T / 4L`），全量宏均值 `70.1%` vs `71.4%`（`-1.4pp`）源于单一已退役评测宿主的离群波动。全程保留原始样本、零慢值过滤。

### 2. 13 版同机引擎演进（v0.1.0 → v0.12.0）

同一台机器（**771 文件 Rust+TS 真实仓库**，零慢样本过滤）：

| 工作负载（771 文件 Rust+TS） | v0.1.0 | v0.12.0 | 净提升 |
|---|---:|---:|---|
| **单词符号搜索** | `536.2 ms` | **`26.4 ms`** | **`20.3×`** |
| **MCP 冷启首次查询** | `415.9 ms` | **`26.5 ms`**（基线 `25.2 ms`） | **`15.7×`**（**`15.3×+`**） |
| **4 词批量搜索** | `1,890 ms` | **`170.6 ms`** | **`11.1×`** |
| **链接工作树混合 Hook** | `38.6 ms` | **`6.5 ms`** | **`5.9×`**（较 `v0.9.0` `62.3 ms` 快 **`9.6×`**，`< 8 ms · 0 写入`） |
| **常驻 MCP 峰值内存（RSS）** | `106.5 MiB` | **`47.0 MiB`**（基线 `46.6 MiB`） | **`-56%`**（**`2.3×`**） |
| **抽取符号覆盖** | `18,897` | **`29,043`** | **`+53.7%`** |
| **严格只读零写入安全** | — / 已验证 | **`100%`（`0` 写入）** | **`0` sidecar** |

> **如实披露权衡：** 相比早期没有二进制 CSR 侧文件、抽取维度更少的 `v0.1.0`，冷建库与单文件增量在磁盘与构建时间上有明确权衡。`v0.12.0` 未改动 `v0.11.0` 单文件增量索引写路径（基线 `290.1 ms`），完整保持默认 `context-pack` 输出逐字节一致（`10/10` MD 与 `10/10` JSON），同时新增 5 角色 `--profile` 配置与 Rust `1.101.0` Clippy 兼容。

### 3. 主流代码图谱工具同仓横向对比

同一 **598 文件多语言 Monorepo**（521 索引文件 / ~12.5k 符号 / ~78.7k 边）与 **35 题 6 语言金标准**实测：

| 指标 | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **冷建索引耗时** | **`0.93 s`**（快 `16.5×` / `3.5×` / `284×`） | `15.31 s` | `3.29 s` | `263.8 s` |
| **单文件增量同步** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **空操作同步（No-op）** | **`5–13 ms`**（报告 / 墙钟） | `371 ms` | `701 ms` | `235.1 s` |
| **磁盘索引体积** | **`35.4 MB`** | `124.5 MB`（`3.5×`） | `208.5 MB`（`5.9×`） | `256.9 MB`（`7.3×`） |
| **进程峰值 RSS** | **`112.3 MB`**（CSR `11.0 MiB`；常驻 MCP `~143–149 MiB`） | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **分发体积** | **`~30 MiB`**（15 语）/ **`~10 MiB`**（6 语） | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **`search` P50**（进程内 CSR / MCP / 冷 CLI）² | **`4.63 µs`** / **`0.30 ms`** / **`9.5 ms`** | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50**（进程内 CSR / MCP / 冷 CLI）² | **`23.7 µs`** / **`0.26 ms`** / **`18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50**（进程内 CSR / MCP / 冷 CLI）² | **`36.2 µs`** / **`0.27 ms`** / **`22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **只读 Hook / MCP 冷启** | **`0.20–0.24 ms`** 只读（零写入）/ **`3.47 ms`** MCP P50 | — | — | — |
| **35 题 6 语言金标准 F1** | **`0.8837`** 原始 / **`0.9548`**（`--lang`，`97.94%` 召回） | `0.5281` | `0.4904` | `0.2987` |

1. 局部函数体修改为 `31.1 ms`；15 语言全集实测为报告 `58 ms` / 墙钟 `66.0 ms`（新增独立函数 `69.9 ms`）。
2. 三档延迟严格分列不混报：**进程内 CSR** = 已加载进程内查表 P50（**非**冷启 CLI）；**MCP** = 持久 stdio MCP 端到端 P50；**冷 CLI** = 新进程墙钟 P50（与外部 CLI 工具同口径）。
3. `codebase-memory-mcp` 使用后台守护进程；`/usr/bin/time -l` 仅测到 CLI 启动器，未计入守护进程 RSS。

### 4. v0.12.0 vs. v0.11.0 同机引擎零倒退 A/B（7/7 PASS）

同机串行交替 A/B（`v0.11.0` vs. `v0.12.0`），基于匿名语料库（`Small-Rust`、`Large-RustTS`、`Corpus503`，全量 `schema_version = 3`，零慢样本过滤）：

| 工作负载 | v0.11.0 | v0.12.0 | 净变化 / 守卫 |
|---|---:|---:|---|
| 默认无 `--profile` 逐字节一致性（10q @ `8000 B`） | `10/10` MD、`10/10` JSON | `10/10` MD、`10/10` JSON | `10/10` MD 与 `10/10` JSON 逐字节一致（`0 B` 差异） |
| `Corpus503` `8000 B` `context_pack_v3 → read_evidence`（10q） | `10/10`（`4/4 [ok]`） | `10/10`（`4/4 [ok]`） | `>=4 refs`、`4/4 [ok]`；冷建 `1,902.7 → 1,886.7 ms` |
| `Large-RustTS` `hook-mixed`（n=20） | P50 `6.48` / P95 `6.97 ms` | P50 `6.51` / P95 `6.99 ms` | `< 8 ms`；实词 `20/20`、幻觉 `0/20` |
| `Corpus503` `search` 与 `hook` miss（n=20） | `70.60 ms` / `5.88 ms` | `60.60 ms` / `5.73 ms` | `search` `-14.2%` / `hook` `-2.6%`；误命中 `0/20` |
| `Large-RustTS` 冷建 `index`（`771f / 29,043s`） | `5,586.4 ms`（`99.97 MiB`） | `5,513.2 ms`（`99.96 MiB`） | 冷建 `-1.3%`（`v0.11.0` `290.1 ms` 增量路径未改动） |
| 冷启只读 MCP 首查（n=7） | P50 `27.04 ms`（`46.81 MiB`） | P50 `26.47 ms`（`46.98 MiB`） | 延迟 `-2.1%`；`12` 工具 + `profile` 枚举 |
| `--profile` 预算（`4–10 KB`）与 `--no-snippets`（`8000 B`） | `0` 配置 | `5/5` `<= budget_bytes`；`0` `\|>` 泄漏（`coding`/`explorer`） | `5` 角色预算（`4000–10240 B`）；`4/4` `--no-snippets` 专项（`8000 B`） |
| `--readonly` 全树 SHA-256 零写入 | `100%` PASS（`0` 写入） | `100%` PASS（`0` 写入） | `100%` PASS（`0` sidecar） |
| 工作区测试与 Rust 工具链 | `706+` 单测 | `729/729` 单测（`0` 跳过） | Rust `1.100.1` 与 `1.101.0` Clippy `0` warning |

三条如实披露：(1) 省略 `--profile` / `profile` 时 Markdown 与 JSON 输出与 `v0.11.0` 逐字节一致；(2) 5 角色实测全部保留原始样本、零慢值过滤，并同步披露主力口径与全量口径边界；(3) `schema_version = 3`、`t3-rustgraph` `0.1.0` ABI、12 个 MCP 工具、`0` 新增 `unsafe` 与零写入只读保证全部未变。

<details>
<summary>仓内公开可复现回归测试夹具（16 组）</summary>

- [crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs) — Wave 2 四语言 44 例跨文件调用与工作树 Hook 夹具
- [crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs) — `git mv` 整文件重命名、`public_api_guard` 与 Diff 义务
- [crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs) — Node/Python 标准库安全裁剪与 Rust 工作区别名/变体精度
- [crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs) — 自定义 `Result`/`Option` 包装别名与拆分 `impl` 接收者
- [crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs) — 跨 crate 签名与 `.rmeta`/`build.rs` 静态审计
- [crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs) — 多工作树去重（`cg_wt_shares`）与 `cg_edges` 瘦身
- [crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs) — `type_ref`、`rpc_dispatch` 与内联 SQL DDL 精度
- [crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs) — 同代健康缓存、工作树增量提速与生产代码优先调用方
- [crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs](crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs) — 紧凑 Markdown 格式器、实时 `read_evidence`、宽容别名与 `review_brief`
- [crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs) — 四语言字段索引、值引用、多行调用、`select_tests` 与 `1/N` 共变更衰减
- [crates/t3-rustgraph/tests/v011_pack_budget.rs](crates/t3-rustgraph/tests/v011_pack_budget.rs) — 紧凑预算下 `context_pack_v3 → read_evidence` 可读 `evidence_refs` 保留
- [crates/t3-rustgraph/tests/v011_review_brief.rs](crates/t3-rustgraph/tests/v011_review_brief.rs) — Diff 图例、3 步核查清单与 `review-brief` 体积瘦身
- [crates/t3-rustgraph/tests/v011_compound_recall.rs](crates/t3-rustgraph/tests/v011_compound_recall.rs) — 索引子词交集跨字段复合词召回与零幻觉守卫
- [crates/rustgraph-mcp/tests/v011_search_and_callers.rs](crates/rustgraph-mcp/tests/v011_search_and_callers.rs) — `search` 紧凑自动窗截断警示与 `callers(<=8)` 1-hop `|>` 守卫窗
- [crates/t3-rustgraph/tests/v012_role_profiles.rs](crates/t3-rustgraph/tests/v012_role_profiles.rs) — 5 角色 `ContextProfile` 格式化、严格预算合规、默认逐字节一致与 `--no-snippets` 守卫
- [crates/rustgraph-mcp/tests/v012_role_profiles.rs](crates/rustgraph-mcp/tests/v012_role_profiles.rs) — CLI `context-pack --profile` 与 MCP `rustgraph_context_pack.profile` 端到端契约测试

</details>

## 工程边界：Tree-sitter 与 LSP

RustGraph 是**基于静态 Tree-sitter AST + 导入/接收者/类型事实的启发式解析器，而非完整编译器或 LSP**。在自身 3-crate Rust 仓库（74 个索引文件）上，静态 `calls` 解析率为 **`55.18%`**（`4,716 / 8,547`，全图解析率 **`64.54%` → `67.89%`**）。我们宁可对外部 crate、动态派发与宏展开留白，也不靠尾名乱猜伪造虚假调用方。

| RustGraph 擅长解决的问题 | RustGraph 刻意不猜的问题（交给编译器 / LSP） |
|---|---|
| 15 种语言毫秒级跨语言索引，无需构建或工作区预热 | 第三方 crate、外部包及复杂泛型/Trait 求解边界的完整类型推导 |
| 严格的 Git 链接 worktree 叠加隔离与 `< 10 ms`（`6.6 ms`）零写只读 Hook | 过程宏/声明宏展开与编译期代码生成 |
| 导入、重导出、别名与接收者引导的调用/影响图谱、有界上下文包、Diff 感知 `review_brief`（默认 `12 KiB`）与精准测试建议 | 动态派发/运行时反射目标、跨无关模块的尾名盲猜，或替代 `cargo check` / `tsc` / `go vet` / LSP 做编译期正确性检查 |

## 文档与许可证

- [CHANGELOG.md](CHANGELOG.md) — 版本发布说明、逐版实测对比与 Schema 记录。
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — 发布门禁与版本契约。
- [LICENSE](LICENSE) — MIT 许可证。
