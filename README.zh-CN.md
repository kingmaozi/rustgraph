# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.2.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.2.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

[English](README.md) | **简体中文** | [日本語](README.ja.md) | [한국어](README.ko.md) | [Español](README.es.md)

单二进制、100% 纯安全 Rust 代码图谱引擎与 MCP Server：符号搜索、调用追踪、影响面分析、精准测试选择与有界 Agent 上下文包，零网络、零遥测，严格的 Git worktree 叠加隔离。

## 核心亮点

- **Token 消耗大幅下降（`-78%` ~ `-99.7%`）并保护 AI 配额**：以图谱排序的有界上下文包（`context_pack`、`blast_siblings`、`impact_diff`、`review_brief <= 4 KB`）替代盲读整文件与全量 Diff，并在 11/12 个 MCP 工具中支持紧凑 `format: "markdown"`（`rustgraph_read_evidence` 压缩 `-82.0%` / `5.6×`，8 个图谱工具合计 `-57.43%` / `2.35×`）。单次 Diff 感知 `context_pack(include_diff=true)` 较 3 工具链式组合字节再降 `-63.7%`、P50 延迟再降 `-52.4%`，从源头削平 Token 尖峰与高频调用风暴。
- **极低二进制、磁盘与内存占用**：全 15 语言单二进制仅 `~30 MiB`（通过 `t3-rustgraph` 语言 feature 裁剪核心 6 语言仅 `~10 MiB`），较 Node/Python/常驻守护进程方案小 `7×–11×`，零 Node.js、Python、Docker 或本地向量大模型依赖；436–598 文件真实仓 SQLite 索引仅 `31–50 MiB`（小 `3.5×–7.3×`），常驻 CSR 快照仅 `11.0–12.6 MiB`，冷索引峰值 RSS `74–114 MiB`（持久 MCP 稳态 `~143–149 MiB`，省 `14×–27×` 内存），并内置 `90 MiB` 多仓硬 LRU 内存护栏。
- **冷建快、热查亚毫秒、Hook `< 5 ms` 零写入**：598 文件多语言仓冷索引 `0.93 s`（较 `colbymchenry/codegraph` 快 `16.5×`、较 `CodeGraphContext` 快 `284×`），单文件增量 `31–66 ms`，No-op 同步 `5–13 ms`；常驻 CSR 进程内查询 `4.63–36.2 µs`（持久 MCP P50 `0.26–0.30 ms`、MCP 冷启首包 `3.47 ms` P50），Hook 只读打开 `0.20–0.24 ms` P50 且零写入。
- **15 语言高精度解析与感知 Diff 抓 Bug**：覆盖 15 门语言 Tree-sitter 抽取（Rust、TypeScript/TSX、JavaScript、Python、Go、SQL、Shell、Swift、C、C++、PowerShell、Java、Kotlin、Objective-C、Zig）+ 确定性 SQL DDL（8 种可选 feature 组合，默认 `lang-all`）；35 题 6 语言金标准 F1 达 `0.8837`（`--lang` 达 `0.9548`，召回 `97.94%`）；Wave 2 四语言 44 例跨文件调用夹具实现 `100.0%` 召回与 `0` 误报；单进程 `git cat-file --batch` 内存基线支持 `public_api_guard`（`0% -> 100%` 召回）、`git mv` 全文件重命名覆盖（`0% -> 100%`）与纯注释改动零误报；`select_minimal_tests` 融合 3 跳反向调用链与 Diff 义务覆盖（`0% -> 100%` 召回）。
- **100% 纯安全 Rust 与严格 Git Worktree 隔离**：`rustgraph-mcp` 与 `t3-core` 均采用 `#![forbid(unsafe_code)]`；`STRICT` SQLite 存储（`schema_version = 3`、12 张辅助表 `WITHOUT ROWID` 主键聚集、`DELETE` journal 零 `-wal`/`-shm` 残留、`auto_vacuum = INCREMENTAL`）+ 零写只读 VFS（`t3_strict_ro`）与 fail-closed WAL 文件头守卫；linked worktree 叠加 base scope，墓碑严格隔离、互不串扰。

## 做项目全过程实测提升

真实 AI 编程不是一次孤立搜索，而是从扫仓理解、精准提取、动手改码、跑测构建到审查上线的 5 步闭环。RustGraph 以本地单二进制、零网络引擎贯通全程：

```mermaid
flowchart LR
    RG["本地 rustgraph 引擎 (零网络 · 零遥测)"]
    S1["1. 扫仓 · skeleton & context_pack (-99.71%)"]
    S2["2. 提取 · context_pack_v3 & read_evidence (-82.0%)"]
    S3["3. 写码 · blast_siblings & 跨文件调用 (100%)"]
    S4["4. 选测构建 · select_minimal_tests (0% → 100%)"]
    S5["5. 审查上线 · review_brief ≤ 4 KB & API 守卫"]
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

- 将大段整文件与全量 Diff 盲读直接压缩 **`-78%` ~ `-99.7%`**，每轮严格落在图谱排序的有界字节预算内。
- 将 3 次以上链式图谱/Diff 查询收敛为单次 Diff 感知 `context_pack(include_diff=true)`（相对 3 工具组合字节再降 **`-63.7%`**、P50 延迟再降 **`-52.4%`**）。
- 从源头削平 Token 尖峰与高频调用风暴，让重度 AI 编程长期稳定运行在健康、低消耗、低风控的配额区间。

### 5 阶段做项目全过程对照表（仓内实测）

| 项目阶段 | 核心原语 | 真实项目实测提升 |
|---|---|---|
| **① 扫仓理解（Explore）** | `skeleton` + `context_pack` | 553 文件仓定位核心逻辑由 **`2,051K → 6.0K` 字符**（**`-99.71%`**，单次省 `~51.1万–58.4万` tokens）；架构摸底降 **`-96.80%`**；6 语 35 题金标准 F1 达 **`0.9548`**（`--lang`，召回 **`97.94%`**，原版 **`0.8837`**）；打包/压缩产物噪音 **`100%`** 清除。 |
| **② 精准提取（Extract）** | `context_pack_v3` + `read_evidence` | `context_pack_v3` 相对 v2 / JSON 再降 **`-78.2%` ~ `-83.1%`**；`read_evidence` 紧凑 Markdown 压缩 **`-82.0%`（`5.6×`）**，`read_evidence_fair` 多文件公平切片覆盖提升 **`9×`**；8 个图谱工具 Markdown 合计压缩 **`-57.43%`（`2.35×`）**；单次 Diff 感知 `context_pack(include_diff=true)` 对比 3 工具组合再省 **`-63.7%`** 字节 / **`-52.4%`** P50 延迟。 |
| **③ 写码防漏（Code）** | `blast_siblings` + 跨文件调用与重命名图谱 | 改前影响面与同构兄弟排查省 **`-98.36%`** 字符；Wave 2 四语言 44 例跨文件调用召回由 **`54.5% → 100.0%`**（误报 **`6 → 0`**）；`git mv` 多行模块重命名（纯移动 + 首行编辑移动）全文件召回由 **`0% → 100%`**，改码前先把跨文件调用方与兄弟函数找全。 |
| **④ 精准测试与 Build 通过率（Test & Build）** | `select_minimal_tests` + R11 Diff 义务 | 融合 3 跳反向调用链 + 测试导入亲和度 + R11 Diff 真实 `impact_between` 义务（删除调用方、重命名导入方、跨语言 `routes.ts -> client.ts -> client.test.ts` 契约消费方），将义务覆盖与精准测试召回由 **`0% → 100%`**。改码迭代期先跑命中单测提前拦住断链与编译/回归失败，收口再过全量构建——在 RustGraph 自身零信任 CI 上持续验证 **`456/456`** nextest、**`461/461`** 连续 3 次 `0` flake、`clippy -D warnings`、`cargo deny` 与 GitHub Actions 3 项 CI 作业（`ubuntu-latest`、`macos-latest`、`cargo-deny`）全绿。 |
| **⑤ 审查与上线（Review & Ship）** | `review_brief` + `public_api_guard` + 只读 Hook | `review_brief` 硬封顶 **`<= 4 KB`**（省 **`-82.4%` / `5.7×`**）；单进程 `git cat-file --batch` 内存基线实现 3 类高频漏网 Bug **`100%`** 召回 + `base_files` 模式 `public_api_guard` 公共 API 破坏召回 **`0% → 100%`**（即使 `0` 内部调用方也能拦住）+ **`0%`** 存量噪音泄露 + 纯注释改动 **`0`** 误报；严格 Git linked-worktree 叠加隔离 + **`0.20–0.24 ms`** 零写只读 Hook。 |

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
| `rustgraph_status` | — | `sync` | 索引统计 |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | 模块与枢纽摘要 |
| `rustgraph_search` | `query` | `lang`, `kind`, `limit`, `format` | 按名查找符号 |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | 追踪入边调用者 |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | 追踪出边被调者 |
| `rustgraph_impact` | `symbol` | `depth`, `format` | 受影响符号与文件 |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | 影响面、同构兄弟与测试 |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | 有界证据包（支持 Diff 感知模式） |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes`, `max_bytes_per_snippet`, `format` | 读取证据片段 |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes`, `max_depth`, `max_tests`, `format` | Diff 或范围审查简报 |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | 经常共同变更的文件 |
| `rustgraph_select_tests` | `changed_files` / `changes` / `base_ref` / `include_diff=true`（四选一至少提供其一） | `max_tests`, `format`（可叠加其余 Diff/文件入参） | 最小测试计划（Diff 入参含义务覆盖） |

共 11/12 个工具支持可选参数 `format`（取 `markdown` 或 `json`）：`rustgraph_context_pack` 与 `rustgraph_review_brief` 默认 `markdown`，其余 9 个（`rustgraph_skeleton`、`rustgraph_search`、`rustgraph_callers`、`rustgraph_callees`、`rustgraph_impact`、`rustgraph_blast_siblings`、`rustgraph_read_evidence`、`rustgraph_cochange_peers`、`rustgraph_select_tests`）为保持向后兼容默认 `json`。列表参数（`targets`、`symbols`、`files`、`paths`、`changed_files`）取字符串数组；`refs` 取 `rustgraph_context_pack` 返回的证据引用；`changes` 取 `ChangedRange` 数组；向 `rustgraph_context_pack` 或 `rustgraph_select_tests` 传入 `include_diff=true` 或 `base_ref` 时会自动解析工作区或基线 Diff 并经单进程 `git cat-file --batch` 加载内存基线。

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
  context-pack [--diff] [--base REF] [--changes-json JSON] [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--diff] [--base REF] [--changes-json JSON] [--file F]... [--max-tests N] [--format markdown|json]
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
rustgraph context-pack --diff --budget 4096 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --diff --max-tests 10 --format markdown
rustgraph select-tests --base main --max-tests 10 --format markdown
rustgraph --root /path/to/repo mcp --readonly
```

## 实测提升效果与资源占用

以下数据均来自 Apple Silicon（macOS）隔离临时目录中的 Release 构建实测，完整过程与原始表格见 [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md) 与 [CHANGELOG.md](CHANGELOG.md)。查询延迟严格按三档口径（常驻 CSR 进程内 / 持久 MCP 端到端 / 冷启 CLI 子进程）分别标注，不混比进程内微秒与冷进程墙钟。

### 1. Token 节省与上下文压缩（相对盲读整文件 / 全量 Diff）

在真实 **553 文件多语言仓**（约 13.9k 符号 / 89.9k 边）上，按磁盘精确字符数对比传统整文件/全量 Diff 盲读与 RustGraph 有界返回（按每 Token `3.5–4.0` 字符折算）：

| 真实工作流场景 | 传统整文件 / 全量 Diff 基线 | RustGraph 有界返回 | 实测降幅 | 单次约省 Token |
|---|---:|---:|---:|---:|
| 定位理解核心功能（`context_pack` vs 42 文件全文） | 2,051,520 字符 | **6,046 字符** | **-99.71%** | **~51.1万–58.4万** |
| 改前影响面与同构兄弟排查（`blast_siblings` vs 15 文件全文） | 477,208 字符 | **7,829 字符** | **-98.36%** | **~11.7万–13.4万** |
| 大范围 47 文件 PR 影响评估（`impact_diff` vs diff + 47 改动文件） | 5,418,714 字符 | **41,798 字符** | **-99.23%** | **~134.4万–153.6万** |
| 全仓架构摸底（`architecture_slice`） | 184,256 字符 | **5,900 字符** | **-96.80%** | **~4.5万–5.1万** |

在较小的 **29 文件 Rust 仓**（约 890 符号 / 6.5k 边）上，同样原语也可将上下文分别压降 **`-99.42%`**（`context_pack`）、**`-99.18%`**（`blast_siblings`）、**`-91.53%`**（`impact_diff`）与 **`-42.98%`**（`architecture_slice`）。

**协议与格式级压缩（相对 JSON / 多工具链式基线）：**

- `review_brief`：硬封顶 **`<= 4 KB`**，提示 Token 降低 **`-82.4%`（`5.7×`）**；单次 Git diff 调用同时将热态 `review_brief` 提速 `-54.2%`（`2.19×`）。
- `context_pack_v3`：信号排序 + 零分配 `ByteCounter` 紧预算裁剪，相对未压缩 v2 / JSON 再降提示 Token **`-78.2%` ~ `-83.1%`**，同时 P50 延迟下降 `-20.9%`。
- 单次 Diff 感知 `context_pack(include_diff=true)`：相对 3 工具链式组合字节再省 **`-63.7%`**、P50 延迟再降 **`-52.4%`**。
- **11/12 MCP & CLI 工具**支持紧凑 `format: "markdown"`：`rustgraph_read_evidence` 压缩 **`-82.0%`（`5.6×`）**，8 个图谱工具合计压缩 **`-57.43%`（`2.35×`）**。
- `read_evidence_fair`：多文件公平证据切片在同字节预算下将切片覆盖率提升 **`9×`**。

### 2. 磁盘、内存与二进制占用空间

| 资源维度 | RustGraph 实测 | 对比与护栏 |
|---|---|---|
| **单二进制体积（全 15 语言 `lang-all`）** | **`~30 MiB`**（`29.97–30.13 MiB`） | 较 `CodeGraphContext`（`209.3 MB`）、`colbymchenry/codegraph`（`297.9 MB`）、`codebase-memory-mcp`（`336.3 MB`）**小 `7×–11×`**；零 Node/Python/Docker/向量模型依赖 |
| **单二进制体积（核心 6 语言）** | **`~10 MiB`**（`10.16 MiB`） | `t3-rustgraph` 关闭默认 feature 仅留 Rust/TS/JS/Py/Go/SQL（8 种可选语言 feature 组合） |
| **磁盘索引（`graph.sqlite`，约 30 文件仓）** | **`1.5–3.5 MiB`**（`1.47–3.47 MiB`） | 实测 29–33 文件仓（423–892 符号 / 3.5k–6.5k 边） |
| **磁盘索引（`graph.sqlite`，436–598 文件仓）** | **`31–50 MiB`**（约 `63 KB/文件`、`2.95 KB/符号`） | 598 文件同仓 **`35.4 MB`** vs `colbym` `124.5 MB`（**`3.5×`**）、`codebase-memory-mcp` `208.5 MB`（**`5.9×`**）、`CodeGraphContext` `256.9 MB`（**`7.3×`**）；常态 `DELETE` journal **零 `-wal`/`-shm` 残留** |
| **常驻 CSR 内存（`managed_bytes`）** | **`11.0–12.6 MiB`**（550–598 文件仓） | 纯安全扁平字符串 Arena（`Intern`）+ `u32` 索引（较装箱字符串再降 `-5.0%`），仅占 `90 MiB` 预算的 `12%–14%` |
| **多仓库硬 LRU 内存护栏** | **`77.9 MiB <= 90 MiB`** | 3 个 1,000 文件仓（共 3,000 文件 / 180,000 符号）默认 `90 MiB` 预算池自动 LRU 淘汰硬控，常驻 `search` P95 保持 `1.46 µs` |
| **整进程峰值 OS RSS** | 冷索引 **`74–114 MiB`** · 持久 MCP **`~143–149 MiB`** | 较 `colbym`（`2,099 MB`）省 **`14×–19×`**、较 `CodeGraphContext`（`3,061 MB`）省 **`21×–27×`** |

**磁盘存储多轮瘦身机制（`schema_version = 3`）：**

- 构建/压缩产物双层过滤 + `.rustgraphignore`：**`100%`** 清除 bundle 噪音，不入索引。
- `PRAGMA auto_vacuum = INCREMENTAL` + `prune` 回收空闲页：清理后磁盘体积再降 **`-34.7%`**。
- 多 worktree 紧凑槽位（`cg_worktrees`：`w1`、`w2`…）+ 外部内容 FTS5（`content='cg_symbols'`）+ 无内容可删 FTS5（`content='', contentless_delete=1`）：避免跨作用域重复存文本。
- 12 张 `STRICT` 辅助表采用 `WITHOUT ROWID` 主键聚集 + 部分索引 `idx_cg_symbols_body_hash`（`WHERE body_hash <> ''`）：磁盘体积再降 **`-6.9%` ~ `-8.0%`**（`Impact` P95 同步降 `-20%`）。
- 安全标准库噪声边剪枝（Rust / Python / Go）：多语言夹具总边数降 **`-59.21%`**、库体积降 **`-13.76%`**，自仓 `calls` 解析率由 `47.51% -> 54.67%` 且已解析边 `0` 回归。

### 3. 与主流开源 CodeGraph 工具同仓对比

Apple Silicon（macOS）独立隔离目录实测：同一份 **598 文件真实多语言仓**（521 源文件入库 / 约 12.5k 符号 / 约 78.7k 边）与 **35 题 6 语言金标准语料**：

| 指标 | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **冷索引耗时** | **`0.93 s`**（快 `16.5×` / `3.5×` / `284×`） | `15.31 s` | `3.29 s` | `263.8 s` |
| **单文件增量** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **No-op 同步** | **`5–13 ms`**（report / wall） | `371 ms` | `701 ms` | `235.1 s` |
| **`search` P50**（CSR / MCP / CLI）² | **`4.63 µs` / `0.30 ms` / `9.5 ms`** | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50**（CSR / MCP / CLI）² | **`23.7 µs` / `0.26 ms` / `18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50**（CSR / MCP / CLI）² | **`36.2 µs` / `0.27 ms` / `22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **Hook 只读打开 / MCP 冷启首包** | **`0.20–0.24 ms`** RO（零写入） / **`3.47 ms`** MCP P50 | — | — | — |
| **磁盘索引体积** | **`35.4 MB`** | `124.5 MB`（`3.5×`） | `208.5 MB`（`5.9×`） | `256.9 MB`（`7.3×`） |
| **峰值 OS RSS** | **`112.3 MB`**（CSR `11.0 MiB`；持久 MCP `~143–149 MiB`） | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **分发体积** | **`~30 MiB`**（15 语）/ **`~10 MiB`**（6 语） | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **35 题 6 语言金标准 F1** | **`0.8837`** 原版 / **`0.9548`**（`--lang`，召回 `97.94%`） | `0.5281` | `0.4904` | `0.2987` |

1. 局部函数体修改为 `31.1 ms`；15 语言 Phase 1.6 实测为 `58 ms` report / `66.0 ms` wall（新增孤立函数 `69.9 ms`）。在 400 文件夹具上，R9 亦将冷索引缩短 `-11.0%`、CSR 构建缩短 `-12.2%`。
2. 三档口径严格分开呈现、绝不混比：**CSR** = 598 文件快照上的进程内常驻 CSR P50（`callees` depth 2 为 `0.79 µs`；独立 `rustgraph-mcp` 常驻 CSR 热查为 `0.07–0.23 ms`，扁平 Arena + `u32` CSR 提速 `7.1%–21.1%`）；**MCP** = 553 文件多语言仓上的持久 stdio MCP 端到端 P50；**CLI** = 598 文件快照上的全新 OS 子进程冷启墙钟 P50（与外部 CLI 工具同口径）。
3. `codebase-memory-mcp` 采用后台常驻 daemon 架构，`/usr/bin/time -l` 仅测得 CLI 发起进程本身，不含后台 daemon 内存。

### 4. 代码理解精度、抓 Bug 能力与 Worktree 隔离

- **35 题 6 语言金标准（Go / TS / SQL / JS / Rust / Python）**：原版口径 **`F1 = 0.8837`**（29/35 满分），加 `--lang` 过滤达 **`F1 = 0.9548`**（召回 **`97.94%`**、**`30/35` 满分**，共同 32 题不含 SQL 达 **`0.9655`**），领先 `colbymchenry/codegraph`（`0.5281`）、`codebase-memory-mcp`（`0.4904`）与 `CodeGraphContext`（`0.2987`）**35.6–58.5 个百分点**。
- **Wave 2 四语言跨文件调用解析与 `git mv` 重命名覆盖**：在 44 例高难 Rust / TypeScript / Python / Go 夹具（任意 workspace 布局、`pub use` 重导出、`#[path]`、`await`/`Promise<T>`、`tsconfig` 路径、Python 类型/联合注解、Go 多值 `:=` 与同包跨文件调用及跨包隔离）上，召回率由 **`54.5% -> 100.0%`**，误报由 **`6 -> 0`**；多行模块 `git mv` 重命名（纯移动及首行编辑移动）全文件符号与旧导入方召回由 **`0% -> 100%`**。
- **感知 Diff 的 `review_brief` 与 `public_api_guard`**：自动通过单进程 `git cat-file --batch` 加载内存基线（上限 64 文件，非 Git / 未提交仓库优雅降级），实现真实 `SignatureChanged` / `Deleted` / `Renamed` 识别、残余调用方/契约消费方召回以及 `base_files` 模式 `public_api_guard`（公共导出删除/签名破坏召回 **`0% -> 100%`**，即使 `0` 内部调用方也能拦住）——3 类高频漏网 Bug **`100%` 召回**、纯注释/空白改动 **`0` 误报**、存量噪音 **`0%` 泄露**。
- **义务感知最小测试选择（`select_minimal_tests`）**：融合 3 跳反向调用链（`direct_call > transitive_call > profile_coverage > test_import > module_or_stem`）、测试文件导入亲和度与 R11 Diff 真实 `impact_between` 义务（删除调用方、重命名导入方、跨语言 `routes.ts -> client.ts -> client.test.ts` 契约消费方），将义务覆盖与精准测试召回由 **`0% -> 100%`**。
- **Worktree 严格隔离与零写入安全**：linked worktree 经 `cg_worktrees` 紧凑槽位叠加 base scope，删除墓碑仅在本 worktree 生效、绝不跨 worktree 或跨项目污染；只读路径采用 `t3_strict_ro` 零写只读 VFS（真实 SQLite `SHARED` 锁、永不 `immutable=1`）、macOS 单系统调用 `O_NOFOLLOW_ANY` 及 fail-closed 20 字节 WAL 文件头守卫（`open_readonly_offline + project_skeleton` 实测 `0.205 ms` P50 / `0.389 ms` P95，远低于 `< 5 ms` 预算）。
- **透明的能力边界（结构检索 vs 语义概念检索）**：纯 FTS5 在精确/结构类符号检索上已达 `100%` 文件级 Hit@5，纯概念/跨语种语义提问则天然超出词法检索范围；可选语义向量架构保持默认关闭、按需启用，详见 [docs/VECTOR_HYBRID_ANALYSIS.md](docs/VECTOR_HYBRID_ANALYSIS.md)。

完整方法学、阶段演进与原始表格见 [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md)。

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
