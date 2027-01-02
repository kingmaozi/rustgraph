<p align="center">
  <img src="assets/logo.svg" alt="RustGraph MCP Logo" width="108" height="108" />
</p>

# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.11.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.11.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

[English](README.md) | [简体中文](README.zh-CN.md) | [日本語](README.ja.md) | **한국어** | [Español](README.es.md)

대규모 저장소에서 AI 코딩 에이전트가 무작정 `grep`을 돌리고 파일 전체를 읽어 토큰 한도를 태우는 문제를 막습니다. RustGraph는 100% safe Rust 단일 바이너리 로컬 코드 그래프 엔진이자 MCP 서버입니다(15개 언어 지원, 네트워크 0, 텔레메트리 0, 엄격한 Git worktree 격리).

<p align="center"><img src="assets/benchmark-overview-en.png" alt="RustGraph v0.11.0 벤치마크 요약: 총 토큰 -49.2%, 수정 속도 -24.0%, 심층 리뷰 정밀도 88.9%, 첫 시도 24/24 통과, 심볼 검색 20.3배 가속" width="100%" /></p>

## 왜 RustGraph인가요?

| 항목 | 그래프 없음 (무차별 `grep` / 전체 파일 읽기) | RustGraph v0.11.0 적용 후 |
|---|---|---|
| **버그 수정 토큰 소모 및 레이트 리밋** | 전체 파일을 맹목적으로 읽음(총 `12.80M` 토큰, 네이티브 읽기/검색 `228`회) → 한도 소진 및 제한 발생 | 총 토큰 **`-49.2%`**(`6.51M`), 비캐시 입력 **`-36.1%`**(`0.73M`), 무작정 읽기/검색 **`-82.5%`**(`40`회), 48회 버그 탐색도 **`-43.4%`** |
| **종단 간 속도 및 첫 시도 통과율** | 여러 턴에 걸친 느린 파일 탐색(누적 `1,035 s`)으로 간접 호출자 누락 위험 | **`-24.0%` 단축**(`787 s`, 콜드 인덱스 포함 시에도 **`-19.0%`**) + **`24/24` 첫 시도 통과**(오프라인 회귀 테스트 `140/140` 통과) + 감사 P95 꼬리 지연 **`-43.2%`**(`260.9 s → 148.3 s`) |
| **교차 파일 호출자·영향 범위·Diff 리뷰** | 일반 `grep`은 교차 파일 호출 체인, 재내보내기, worktree 격리를 놓침 | 심볼 검색 **`26.4 ms`**, worktree 읽기 전용 Hook **`6.6 ms`**(`< 10 ms`, 쓰기 `0`; 인프로세스 `0.20–0.24 ms`), 심층 리뷰 정밀도 **`88.9%`**(하이브리드 가드 검증 기준 **`+18.9pp`**, `1 FP` vs `3 FP`) |
| **용량·지원 언어·프라이버시** | Node/Python/Docker/로컬 LLM 무거운 데몬(배포 `209–336 MB`, RAM `2–3 GB`) | 단일 **`~30 MiB`** safe Rust 바이너리(핵심 6개 언어 `~10 MiB`), 상주 MCP 피크 RAM **`46.6 MiB`**, 콜드 MCP 첫 쿼리 **`25.2 ms`**, 15개 언어, 네트워크·텔레메트리 0 |

## 빠른 설치 및 1줄 MCP 연동

### 설치

[GitHub Releases](https://github.com/kingmaozi/rustgraph/releases)에서 `macOS arm64` / `Linux x86_64` 사전 빌드 바이너리를 다운로드하고 `SHA256SUMS.txt`로 체크섬을 검증하세요.

또는 Cargo로 설치합니다(`rust-toolchain.toml`에 고정된 Rust `1.100.1` 필요):

```bash
cargo install --git https://github.com/kingmaozi/rustgraph rustgraph-mcp
```

소스에서 직접 빌드하는 경우:

```bash
git clone https://github.com/kingmaozi/rustgraph.git
cd rustgraph
cargo build --release -p rustgraph-mcp
./target/release/rustgraph --version
```

### 1줄 MCP 클라이언트 설정

#### Claude Code

```bash
claude mcp add rustgraph -- rustgraph mcp --root /path/to/repo
```

프로젝트 범위 `.mcp.json`:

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

`~/.codex/config.toml`에 추가:

```toml
[mcp_servers.rustgraph]
command = "rustgraph"
args = ["mcp", "--root", "/path/to/repo"]
```

#### Cursor

프로젝트 범위 `.cursor/mcp.json`에 추가:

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

`~/.gemini/config/mcp_config.json`에 추가합니다(Antigravity App의 **Plugins → Installed → MCP Servers → Copy Config File Path**에서도 확인 가능):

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

Antigravity CLI에서 `/mcp`를 실행해 마운트된 서버를 확인하거나 다시 로드하세요.

#### Muse Code

한 줄 명령으로 등록합니다(기본값 `~/.config/muse/settings.json`, `--project` 지정 시 `<repo>/.mcp.json`):

```bash
# 사용자 전역 (~/.config/muse/settings.json)
muse mcp add rustgraph -- rustgraph mcp --root /path/to/repo

# 프로젝트 범위 (<repo>/.mcp.json)
muse mcp add rustgraph --project -- rustgraph mcp --root /path/to/repo
```

#### 일반 Stdio MCP 클라이언트

모든 stdio MCP 클라이언트가 동일한 스키마를 사용하며, `env.RUSTGRAPH_DATA_DIR`로 인덱스 경로를 고정할 수 있습니다:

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

### 내 저장소에서 10초 만에 직접 확인하기

README 수치만 믿지 마시고, 보유한 저장소에서 아래 3줄을 실행해 실제 인덱싱 시간·DB 크기·Diff 리뷰 출력을 직접 확인해 보세요:

```bash
time rustgraph --root /path/to/your-repo index
rustgraph --root /path/to/your-repo status
rustgraph --root /path/to/your-repo review-brief --base HEAD --format markdown
```

데이터 디렉터리 우선순위: `--data-dir` → `RUSTGRAPH_DATA_DIR` → `$XDG_CACHE_HOME/rustgraph` → `$HOME/.cache/rustgraph`. `--readonly`를 붙이면 동기화 쓰기 없이 읽기 전용으로만 쿼리합니다.

## 아키텍처 한눈에 보기

```mermaid
flowchart LR
    S["15개 언어 (Tree-sitter + SQL DDL)"]
    DB["STRICT SQLite (schema_version=3) + graph.csr.bin"]
    RO["무쓰기 읽기 전용 VFS (t3_strict_ro) & Git worktree 격리"]
    OUT["12개 MCP 도구 & CLI (기본 압축 Markdown)"]
    S --> DB
    DB --> RO
    RO --> OUT
```

간결한 3-crate Cargo 워크스페이스로 구성됩니다:

- `crates/t3-core` — 100% safe 기본 프리미티브(`#![forbid(unsafe_code)]`): `SafePathGuard`, `FlockGuard`, `VerifiedProjectIdentity`, `WorktreeContext`, `ro_vfs`, `sha256_hex`, `T3Error` / `T3Result`.
- `crates/t3-rustgraph` — 15개 언어 정적 코드 그래프 엔진: Tree-sitter 추출(Rust, TypeScript/TSX, JavaScript, Python, Go, SQL, Shell, Swift, C, C++, PowerShell, Java, Kotlin, Objective-C, Zig), SQL DDL 파싱, `STRICT` SQLite 저장소, 바이너리 CSR 캐시, 컨텍스트 팩 빌더.
- `crates/rustgraph-mcp` — 단일 `rustgraph` 바이너리(`#![forbid(unsafe_code)]`): CLI 및 stdio JSON-RPC MCP 서버.

저장소는 `STRICT` SQLite(`schema_version = 3`, `WITHOUT ROWID` 보조 테이블 12개, `-wal`/`-shm` 잔여물이 없는 `DELETE` 저널, `auto_vacuum = INCREMENTAL`)와 폐기 가능한 세대 바인딩 바이너리 CSR 사이드카(`graph.csr.bin`, 안전 검증 디코딩, SQLite가 항상 원본)를 사용합니다. 상주 메모리 풀은 `RUSTGRAPH_RESIDENT_BUDGET_MB`(기본 `64 MiB`, `16..=512 MiB` 관리 바이트 기준)로 조정합니다.

## 12개 MCP 도구 및 CLI 레퍼런스

### MCP 도구

stdio JSON-RPC(`initialize`, `tools/list`, `tools/call`)를 통해 12개의 `rustgraph_*` 도구를 노출합니다:

| 도구 | 필수 | 선택 | 용도 |
|---|---|---|---|
| `rustgraph_status` | — | `sync`, `format` | 인덱스 통계 |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | 모듈 및 허브 요약 |
| `rustgraph_search` | `query` 또는 `queries` (최대 8) | `lang`, `kind`, `limit`, `context_lines` (`0..10`), `with_body`, `format` | 심볼/리터럴 검색(단일 스냅샷 최대 8개 배치, 저팬아웃 시 자동 ±5줄) |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | 인바운드 호출 추적 |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | 아웃바운드 호출 추적 |
| `rustgraph_impact` | `symbol` | `depth`, `format` | 영향받는 심볼 및 파일 |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | 영향 범위, 형제 심볼 및 테스트 |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `inline_snippets`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | 제한된 근거 팩(Diff 인식, 기본 본문 최대 4개+호출자 1개 인라인, `inline_snippets:false`로 해제) |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes` (기본 `32768`), `max_bytes_per_snippet` (기본 `16384`), `format` | 근거 스니펫 읽기(다건 배치 지원) |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes` (기본 `12288`, `<= 4 KB`는 `4096`), `inline_snippets`, `max_depth`, `max_tests`, `format` | Diff/범위 리뷰 요약(`-old/+new` 및 ±6줄 Top-K 호출자/가드) |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | 자주 함께 변경되는 파일 |
| `rustgraph_select_tests` | 다음 중 최소 1개: `changed_files`, `changes`, `base_ref`, `include_diff=true` | `max_tests`, `format` (및 추가 diff/파일 인자) | 최소 테스트 계획(Diff 의무 커버리지 포함) |

12개 도구 모두 기본 응답이 **압축 Markdown**입니다(JSON 대비 합산 페이로드 **`-55.07%`** 감소, 구조화 JSON이 필요하면 `"format": "json"` 지정, CLI `status`/`index`/`hook`은 스크립트 호환성을 위해 기본 JSON 유지). 관대한 별칭(`relPath`/`path`, `files`/`paths`, `target`, 축약 `changes[]`)과 `fileSha` 없는 `"path:42"` / `"path:L10-L40"` 실시간 읽기를 지원하며, 워크스페이스 외부 `projectRoot`는 **100% 거부**합니다.

### CLI 레퍼런스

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
  --version, -V | --help, -h
```

자주 쓰는 예시:

```bash
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
rustgraph context-pack --diff --budget 4096 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --diff --max-tests 10 --format markdown
rustgraph read-evidence src/lib.rs:10-40 src/main.rs:1-20 --format markdown
RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly
```

## 실측 벤치마크 및 12개 릴리스 진화

모든 수치는 **Apple Silicon (macOS) Release 빌드**에서 느린 샘플 필터링 없이 측정되었습니다. **인프로세스 CSR**(`µs`), **상주 stdio MCP**(`ms`), **콜드 CLI 서브프로세스**(`ms`)의 3단계 지연 시간은 절대 섞지 않고 분리해 표기합니다.

### 1. 실제 저장소 AI 버그 수정 및 감사 페어 벤치마크 (v0.11.0 vs. 그래프 없음)

**4개 코딩 에이전트로 진행한 72회 실제 저장소 페어 실행**(버그 수정 `24`회: 실제 버그 `6`건 × `4` 에이전트 + 버그 탐색/감사 `48`회, 심층 다중 파일 리뷰 `12`회 포함):

| 지표 | 그래프 없음 기준선 | RustGraph v0.11.0 적용 | 순 효과 |
|---|---:|---:|---|
| **버그 수정 첫 시도 통과율 (24회 페어)** | 기준선 (그래프 없음) | **`24/24`** (오프라인 회귀 테스트 `140/140` 통과) | 첫 시도 안정 통과 |
| **버그 수정 총 토큰 (24회 엄격)** | `12.80M` | **`6.51M`** | **`-49.2%`** (7세대 최고, `v0.10.0` 대비 **`-5.4%`**, 전체 과금 18회 하위 집합 **`-48.7%`**, `v0.10.0` 대비 **`-15.1%`**) |
| **버그 수정 비캐시 입력 토큰 (24회 엄격)** | `1.14M` | **`0.73M`** | **`-36.1%`** |
| **버그 수정 누적 소요 시간 (24회 엄격)** | `1,035 s` | **`787 s`** | **`-24.0%`** (콜드 인덱스 포함 시 **`-19.0%`**) |
| **무차별 네이티브 파일 읽기 / grep 호출 (24회 엄격)** | `228` | **`40`** | **`-82.5%`** |
| **버그 탐색 및 감사 (48회 엄격)** | `57.56M` / P95 `260.9 s` | **`32.56M`** / P95 **`148.3 s`** | 토큰 **`-43.4%`** (`v0.10.0` 대비 **`-19.0%`**), 비캐시 입력 **`-21.1%`**, 누적 시간 **`-11.1%`** / P95 꼬리 지연 **`-43.2%`** |
| **심층 다중 파일 리뷰 (12회 하이브리드)** | `70.0%` (`7 TP / 3 FP`), 정확 행 `21/56`, `32.81M` 토큰 | **`88.9%`** (`8 TP / 1 FP`), 정확 행 **`23/56`**, **`30.90M`** 토큰 | 정밀도 **`+18.9pp`**, FP **`-67%`**, 가중 재현율 **`30.0%`** (**`+4.6pp`**), 토큰 **`-5.8%`** |
| **작업별 프로덕션 라우팅 (72회)** | 48회 감사 정밀도 `91.4%` (`74 TP / 7 FP`) | 48회 감사 정밀도 **`93.5%`** (`72 TP / 5 FP`) | 48회 정밀도 **`+2.2pp`**, 72회 합산 총 토큰 **`-18.6%`** (엄격 전용 **`-44.5%`**) |

> **솔직한 트레이드오프 공개:** 네이티브 재확인 없는 엄격 모드에서 심층 다중 파일 리뷰는 상위 조기 반환 가드와 `HEAD~1` 기준선 컨텍스트 누락으로 정밀도가 `50.0%`(`6 TP / 6 FP`)입니다. 권장 하이브리드 검증(그래프 좌표 + 네이티브 소스 가드/기준선 확인)을 사용하면 **`88.9%`(`8 TP / 1 FP`)**로 높아집니다. 엄격 48회 전체 통과 수는 `31/48`(전체 과금 36회 하위 집합 `25/36` 기준선과 동일)이며 느린 값 필터링은 없습니다.

### 2. 동일 호스트 12개 릴리스 엔진 진화 (v0.1.0 → v0.11.0)

동일 호스트(**771개 파일 Rust+TS 실제 저장소**, 느린 샘플 필터링 없음):

| 워크로드 (771개 파일 Rust+TS) | v0.1.0 | v0.11.0 | 순 향상 |
|---|---:|---:|---|
| **단일어 심볼 검색** | `536.2 ms` | **`26.4 ms`** | **`20.3×`** |
| **콜드 MCP 첫 쿼리** | `415.9 ms` | **`25.2 ms`** | **`16.5×`** (**`15.3×+`**) |
| **4어 배치 검색** | `1,890 ms` | **`170.6 ms`** | **`11.1×`** |
| **링크 worktree 혼합 Hook** | `38.6 ms` | **`6.6 ms`** | **`5.8×`** (`v0.9.0` `62.3 ms` 대비 **`9.4×`**, `< 10 ms · 0 쓰기`) |
| **상주 MCP 피크 메모리 (RSS)** | `106.5 MiB` | **`46.6 MiB`** | **`-56%`** (**`2.3×`**) |
| **추출 심볼 커버리지** | `18,897` | **`29,043`** | **`+53.7%`** |
| **엄격한 읽기 전용 무쓰기 안전성** | — / 검증됨 | **`100%` (쓰기 `0`)** | **사이드카 `0`** |

> **솔직한 트레이드오프 공개:** 바이너리 CSR 사이드카가 없고 추출 차원이 적었던 `v0.1.0`과 비교하면 콜드 인덱싱과 단일 파일 증분 빌드에 공간·시간 트레이드오프가 있습니다. 그럼에도 `v0.11.0`의 콜드 인덱싱은 `v0.7.0`보다 빠르며, 단일 파일 증분 동기화는 `v0.10.0` 대비 **`-3.0%`**(`299.0 → 290.1 ms`) 개선되었습니다.

### 3. 주요 코드 그래프 도구와의 동일 조건 비교

동일한 **598개 파일 다국어 모노레포**(인덱싱 521개 파일 / 약 12.5k 심볼 / 약 78.7k 엣지) 및 **35문항 6개 언어 골드 벤치마크**:

| 지표 | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **콜드 인덱스 시간** | **`0.93 s`** (`16.5×` / `3.5×` / `284×` 빠름) | `15.31 s` | `3.29 s` | `263.8 s` |
| **단일 파일 증분** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **No-op 동기화** | **`5–13 ms`** (리포트 / 실측) | `371 ms` | `701 ms` | `235.1 s` |
| **디스크 인덱스 크기** | **`35.4 MB`** | `124.5 MB` (`3.5×`) | `208.5 MB` (`5.9×`) | `256.9 MB` (`7.3×`) |
| **피크 OS RSS** | **`112.3 MB`** (CSR `11.0 MiB`, 상주 MCP `~143–149 MiB`) | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **배포 크기** | **`~30 MiB`** (15개 언어) / **`~10 MiB`** (6개 언어) | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **`search` P50** (CSR / MCP / 콜드 CLI)² | **`4.63 µs`** / **`0.30 ms`** / **`9.5 ms`** | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50** (CSR / MCP / 콜드 CLI)² | **`23.7 µs`** / **`0.26 ms`** / **`18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50** (CSR / MCP / 콜드 CLI)² | **`36.2 µs`** / **`0.27 ms`** / **`22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **RO Hook / MCP 콜드 시작** | **`0.20–0.24 ms`** RO (무쓰기) / **`3.47 ms`** MCP P50 | — | — | — |
| **35문항 6개 언어 골드 F1** | **`0.8837`** raw / **`0.9548`** (`--lang`, `97.94%` R) | `0.5281` | `0.4904` | `0.2987` |

1. 로컬 함수 본문 수정은 `31.1 ms`, 15개 언어 검증은 리포트 `58 ms` / 실측 `66.0 ms`(신규 독립 함수 추가 `69.9 ms`).
2. 3단계 지연은 엄격히 구분됩니다: **인프로세스 CSR** = 이미 로드된 프로세스 내부 조회 P50(콜드 CLI 아님), **MCP** = 상주 stdio MCP 종단 간 P50, **콜드 CLI** = 새 OS 서브프로세스 실측 P50(외부 CLI 도구와 동일 조건).
3. `codebase-memory-mcp`는 백그라운드 데몬을 사용하므로 `/usr/bin/time -l`은 CLI 런처만 측정하고 데몬 RSS는 제외합니다.

### 4. v0.11.0 vs. v0.10.0 동일 호스트 엔진 무회귀 A/B

익명 코퍼스(`Small-Rust`, `Large-RustTS`, `Corpus503`, 모두 `schema_version = 3`, 느린 샘플 필터링 없음)에서 직렬 교대 A/B(`v0.10.0` vs. `v0.11.0`):

| 워크로드 | v0.10.0 | v0.11.0 | 순 향상 |
|---|---:|---:|---|
| `Corpus503` `8000 B` `context_pack_v3 → read_evidence` (10q) | `10/10` (`4/4 [ok]`) | `10/10` (`4/4 [ok]`) | `>=4 refs`, `4/4 [ok]` |
| `Large-RustTS` `hook-mixed` (n=20) | P50 `6.78` / P95 `8.00 ms` | P50 `6.49` / P95 `7.45 ms` (최종 `6.63 / 7.23 ms`) | P50 `-4.3%` / P95 `-6.9%`, 오탐 `0/20` |
| `Corpus503` `hook` miss (n=20) | P50 `5.70 ms` | P50 `5.86 ms` (최종 검증) | `+20 ms` 회귀 없음 |
| 복합 식별자 교차 필드 재현 | `0`건 | `1`건 | `0 → 1`, 환각 가드 `0/20` |
| `Large-RustTS` 단일 파일 증분 `index` (n=7) | P50 `299.0 ms` | P50 `290.1 ms` | `-3.0%` (`indexedFiles == 1`) |
| 콜드 RO MCP 첫 쿼리 (n=7) | P50 `25.3 ms` (RAM `46.6 MiB`) | P50 `25.2 ms` (RAM `46.6 MiB`) | `-0.4%`, RAM 회귀 없음 |
| `review-brief` Diff 페이로드 크기 | `10,381 B` / `8,839 B` | `8,165 B` / `6,150 B` | `-21.4%`~`-30.4%` + 체크리스트 & `|>` 가드 |
| `search` 기본 자동 창 페이로드 | `1,447 B` | `854 B` | `-41.0%` + 생략 안내 |
| `--readonly` 전체 트리 SHA-256 무쓰기 검증 | `100%` PASS (쓰기 `0`) | `100%` PASS (쓰기 `0`) | `100%` PASS (사이드카 `0`) |

공개 사항: (1) 네이티브 재확인 없는 엄격 모드에서 심층 다중 파일 리뷰 정밀도는 `50.0%`(`6 TP / 6 FP`)이며 권장 하이브리드 검증(그래프 좌표 + 가드/기준선 확인)에서는 **`88.9%`(`8 TP / 1 FP`)**입니다. (2) 엄격 48회 전체 통과 수는 `31/48`(전체 과금 36회 `25/36` 기준선과 동일)이며 느린 값 필터링은 없습니다. (3) `schema_version = 3`, `t3-rustgraph` `0.1.0` ABI, 12개 MCP 도구, `unsafe` 추가 `0`, 무쓰기 읽기 전용 보장은 그대로 유지됩니다.

<details>
<summary>저장소 내 재현 가능한 회귀 테스트 픽스처 (14개 스위트)</summary>

- [crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs) — Wave 2 4개 언어 44케이스 교차 파일 호출 및 worktree Hook
- [crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs) — `git mv` 전체 파일 이름 변경, `public_api_guard`, Diff 의무
- [crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs) — 안전한 Node/Python 표준 라이브러리 가지치기 및 Rust 별칭/배리언트 정밀도
- [crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs) — 사용자 정의 `Result`/`Option` 별칭 및 분할 `impl` 수신자
- [crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs) — 크레이트 간 시그니처 및 `.rmeta`/`build.rs` 정적 감사
- [crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs) — 다중 worktree 중복 제거(`cg_wt_shares`) 및 `cg_edges` 경량화
- [crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs) — `type_ref`, `rpc_dispatch`, 인라인 SQL DDL 정밀도
- [crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs) — 동일 세대 상태 캐시, 증분 가속, 프로덕션 우선 호출자
- [crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs](crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs) — 압축 Markdown 포매터, 실시간 `read_evidence`, 관대한 별칭, `review_brief`
- [crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs) — 4개 언어 필드 인덱싱, 값 참조, 다중 줄 호출, `select_tests`, `1/N` 공동 변경 감쇠
- [crates/t3-rustgraph/tests/v011_pack_budget.rs](crates/t3-rustgraph/tests/v011_pack_budget.rs) — 소형 예산에서 `context_pack_v3 → read_evidence` `evidence_refs` 보존
- [crates/t3-rustgraph/tests/v011_review_brief.rs](crates/t3-rustgraph/tests/v011_review_brief.rs) — Diff 범례, 3단계 검증 체크리스트 및 경량 `review-brief`
- [crates/t3-rustgraph/tests/v011_compound_recall.rs](crates/t3-rustgraph/tests/v011_compound_recall.rs) — 인덱스 하위 토큰 교차 복합어 재현 및 환각 가드
- [crates/rustgraph-mcp/tests/v011_search_and_callers.rs](crates/rustgraph-mcp/tests/v011_search_and_callers.rs) — `search` 기본 자동 창 생략 안내 및 `callers(<=8)` 1-hop `|>` 가드 창

</details>

## 엔지니어링 경계: Tree-sitter vs. LSP

RustGraph는 **정적 Tree-sitter AST + import/수신자/타입 사실 기반 휴리스틱 해석기이며, 완전한 컴파일러나 LSP가 아닙니다**. 자체 3-crate Rust 저장소(74개 인덱싱 파일)의 정적 `calls` 해석률은 **`55.18%`**(`4,716 / 8,547`, 전체 그래프 **`64.54%` → `67.89%`**)입니다. 외부 크레이트, 동적 디스패치, 매크로 확장은 끝 이름만으로 추측해 가짜 호출자를 만들지 않고 의도적으로 미해결 상태로 남겨 둡니다.

| RustGraph가 해결하는 것 | RustGraph가 의도적으로 추측하지 않는 것 (컴파일러 / LSP에 위임) |
|---|---|
| 빌드나 워크스페이스 예열 없이 15개 언어를 밀리초 단위로 교차 인덱싱 | 서드파티 크레이트, 외부 패키지, 복잡한 제네릭/트레이트 경계의 완전한 타입 추론 |
| 엄격한 Git 링크 worktree 오버레이 격리 및 `< 10 ms`(`6.6 ms`) 무쓰기 읽기 전용 Hook | 절차적/선언적 매크로 확장 및 컴파일 타임 코드 생성 |
| import, 재내보내기, 별칭, 수신자 기반 호출/영향 그래프, 제한된 컨텍스트 팩, Diff 기반 `review_brief`(기본 `12 KiB`), 최소 테스트 제안 | 동적 디스패치/런타임 리플렉션 대상, 무관한 모듈 간 끝 이름 추측, `cargo check` / `tsc` / `go vet` / LSP 대체 |

## 문서 및 라이선스

- [CHANGELOG.md](CHANGELOG.md) — 릴리스 노트, 버전별 실측 비교, 스키마 안내.
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — 릴리스 게이트 및 버전 계약.
- [LICENSE](LICENSE) — MIT 라이선스.
