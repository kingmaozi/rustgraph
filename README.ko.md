# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.2.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.2.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

[English](README.md) | [简体中文](README.zh-CN.md) | [日本語](README.ja.md) | **한국어** | [Español](README.es.md)

단일 바이너리, 100% Safe Rust 기반 코드 그래프 엔진 및 MCP 서버입니다. 빠른 심볼 검색, 호출 추적, 영향 범위 분석, 정밀 테스트 선택, 바운디드 에이전트 컨텍스트 팩을 제공하며 네트워크 요청·텔레메트리 없이 엄격한 Git worktree 오버레이 격리를 보장합니다.

## 핵심 특징

- **압도적인 토큰 절감(`-78%` ~ `-99.7%`) 및 AI 할당량 보호**: 전체 파일·전체 Diff 무차별 읽기를 그래프 기반 순위화 바운디드 컨텍스트 팩(`context_pack`, `blast_siblings`, `impact_diff`, `review_brief <= 4 KB`)과 12개 중 11개 MCP 도구의 컴팩트 `format: "markdown"`(`rustgraph_read_evidence` `-82.0%` / `5.6×`, 8개 그래프 도구 합산 `-57.43%` / `2.35×`)으로 대체합니다. 단일 Diff 인식 `context_pack(include_diff=true)` 호출은 3개 도구 연쇄 호출 대비 바이트를 `-63.7%`, P50 지연을 `-52.4%` 추가로 절감해 토큰 스파이크와 도구 호출 폭주를 원천 완화합니다.
- **초경량 바이너리·디스크·메모리 점유율**: 15개 언어 전체 지원 단일 Rust 바이너리가 `~30 MiB`(`t3-rustgraph` feature 축소 시 핵심 6개 언어 `~10 MiB`)에 불과해 Node/Python/데몬 기반 도구 대비 `7×–11×` 작으며 Node.js, Python, Docker, 로컬 LLM/임베딩 런타임이 전혀 필요 없습니다. 436–598개 파일 저장소 기준 SQLite 인덱스 `31–50 MiB`(`3.5×–7.3×` 절감), 상주 CSR 스냅샷 `11.0–12.6 MiB`, 콜드 인덱싱 피크 RSS `74–114 MiB`(영구 MCP 상주 `~143–149 MiB`, 메모리 `14×–27×` 절감), 멀티 저장소 하드 `90 MiB` LRU 풀 가드레일을 제공합니다.
- **초고속 인덱싱, 서브밀리초 핫 쿼리, `< 5 ms` 무쓰기 Hook**: 598개 파일 다중 언어 모노레포 콜드 인덱싱 `0.93 s`(`colbymchenry/codegraph` 대비 `16.5×`, `CodeGraphContext` 대비 `284×` 빠름), 단일 파일 증분 동기화 `31–66 ms`, 변경 없음(No-op) 동기화 `5–13 ms`. 인프로세스 CSR 쿼리 `4.63–36.2 µs`(영구 MCP P50 `0.26–0.30 ms`, MCP 콜드 스타트 P50 `3.47 ms`), 무쓰기 읽기 전용 Hook 오픈 P50 `0.20–0.24 ms`.
- **15개 언어 고정밀 분석 및 Diff 인식 버그 탐지**: 15개 언어 Tree-sitter 추출(Rust, TypeScript/TSX, JavaScript, Python, Go, SQL, Shell, Swift, C, C++, PowerShell, Java, Kotlin, Objective-C, Zig) 및 결정론적 SQL DDL 지원(8가지 선택적 feature 조합, 기본값 `lang-all`). 6개 언어 35문항 골드 벤치마크 F1 `0.8837`(`--lang` 적용 시 `0.9548`, 재현율 `97.94%`), Wave 2 4개 언어 44케이스 교차 파일 호출 픽스처 재현율 `100.0%`·오탐 `0`. 단일 프로세스 `git cat-file --batch` 인메모리 베이스라인을 통한 `public_api_guard`(`0% -> 100%` 재현율), `git mv` 전체 파일 리네임 커버리지(`0% -> 100%`), 주석 전용 변경 오탐 `0`, 의무 인식 3홉 `select_minimal_tests`(`0% -> 100%` 재현율)를 달성했습니다.
- **100% Safe Rust 및 엄격한 Git Worktree 격리**: `rustgraph-mcp`와 `t3-core`에 `#![forbid(unsafe_code)]` 적용. `STRICT` SQLite(`schema_version = 3`, 보조 테이블 12개 `WITHOUT ROWID`, `-wal`/`-shm` 잔여물 없는 `DELETE` 저널, `auto_vacuum = INCREMENTAL`)와 무쓰기 읽기 전용 VFS(`t3_strict_ro`) 및 fail-closed WAL 헤더 가드로 linked worktree를 베이스 스코프 위에 교차 오염 없이 격리합니다.

## 프로젝트 전 과정 실측 개선 효과

실제 AI 코딩은 단발성 검색이 아니라 탐색, 정밀 추출, 코딩, 테스트·빌드, 리뷰·배포로 이어지는 5단계 순환 루프입니다. RustGraph는 네트워크 없는 단일 로컬 바이너리로 전 과정을 일관되게 가속합니다:

```mermaid
flowchart LR
    RG["로컬 rustgraph 바이너리 (무네트워크 · 무텔레메트리)"]
    S1["1. 탐색 · skeleton & context_pack (-99.71%)"]
    S2["2. 추출 · context_pack_v3 & read_evidence (-82.0%)"]
    S3["3. 코딩 · blast_siblings & 교차 파일 호출 (100%)"]
    S4["4. 테스트＆빌드 · select_minimal_tests (0% → 100%)"]
    S5["5. 리뷰＆배포 · review_brief ≤ 4 KB & API 가드"]
    RG --> S1
    S1 --> S2
    S2 --> S3
    S3 --> S4
    S4 --> S5
    S5 -.-> S1
```

### AI 코딩 할당량 보호 및 레이트 리밋·계정 제재 리스크 완화

중대형 저장소에서 코드 그래프가 없는 AI 코딩 에이전트는 무차별 전체 읽기 패턴에 빠지기 쉽습니다. 한 턴에 **15–42개 전체 파일**과 수 MB 규모 전체 Diff(**`500K–5.4M` 문자**)를 읽어 들이고 `grep`·`read_file` 도구 호출을 단시간에 폭주시키면, 5시간·일간 구독 할당량을 빠르게 소진하고 공급자의 **TPM / RPM 레이트 리밋**에 반복적으로 걸리게 됩니다. 또한 비정상적인 초고빈도·대용량 자동 요청 스파이크는 구독 서비스의 이상 탐지 시스템에서 계정 플래그나 제한 리스크를 높이는 원인이 됩니다.

RustGraph는 이러한 **엔지니어링 근본 원인**을 로컬 환경에서 깔끔하게 해결합니다(**100% 로컬 실행 · 네트워크 제로 · 텔레메트리 제로**):

- 전체 파일 및 전체 Diff 무차별 읽기를 **`-78%` ~ `-99.7%`** 압축해 매 턴을 그래프 순위화 바이트 예산 안으로 유지합니다.
- 3회 이상의 연쇄 그래프·Diff 도구 호출을 단일 Diff 인식 `context_pack(include_diff=true)`로 통합합니다(3개 도구 연쇄 대비 바이트 **`-63.7%`**, P50 지연 **`-52.4%`** 추가 절감).
- 토큰 스파이크와 도구 호출 폭주를 원천적으로 평탄화해 강도 높은 AI 코딩 워크플로가 안정적이고 저소비·저리스크인 할당량 구간에서 오래 유지되도록 돕습니다.

### 5단계 프로젝트 라이프사이클 실측 비교

| 프로젝트 단계 | RustGraph 핵심 프리미티브 | 실제 워크플로 실측 개선 |
|---|---|---|
| **1. 코드베이스 탐색(Explore)** | `skeleton` + `context_pack` | 553개 파일 저장소에서 핵심 로직 위치 파악 **`2,051K → 6.0K` 문자**(**`-99.71%`**, 호출당 약 `~511k–584k` 토큰 절감). 아키텍처 파악 **`-96.80%`** 절감. 6개 언어 35문항 골드 벤치마크 F1 **`0.9548`**(`--lang`, 재현율 **`97.94%`**, 기본 **`0.8837`**). 번들·압축 산출물 노이즈 **`100%`** 제거. |
| **2. 정밀 추출(Extract)** | `context_pack_v3` + `read_evidence` | `context_pack_v3`는 v2 / JSON 대비 **`-78.2%` ~ `-83.1%`** 추가 절감. `read_evidence` 컴팩트 Markdown **`-82.0%`(`5.6×`)** 압축 + `read_evidence_fair` 다중 파일 공정 슬라이싱으로 커버리지 **`9×`** 확대. 8개 그래프 도구 Markdown 합산 **`-57.43%`(`2.35×`)** 압축. 단일 Diff 인식 `context_pack(include_diff=true)`로 3개 도구 연쇄 대비 바이트 **`-63.7%`** / P50 지연 **`-52.4%`** 추가 절감. |
| **3. 안전 코딩(Code)** | `blast_siblings` + 교차 파일 호출·리네임 그래프 | 수정 전 영향 범위 및 유사 형제 심볼 탐색 문자 **`-98.36%`** 절감. Wave 2 4개 언어 44케이스 교차 파일 호출 재현율 **`54.5% → 100.0%`**(오탐 **`6 → 0`**). `git mv` 다중 행 모듈 리네임(단순 이동 + 상단 편집 동반 이동) 전체 파일 재현율 **`0% → 100%`** 달성으로 수정 전 교차 파일 호출자와 형제 함수를 빠짐없이 확보. |
| **4. 정밀 테스트＆빌드(Test & Build)** | `select_minimal_tests` + R11 Diff 의무 분석 | 3홉 역방향 호출 추적 + 테스트 파일 import 친화도 + R11 실제 Diff `impact_between` 의무(삭제된 호출자, 리네임된 import 참조자, 언어 간 `routes.ts -> client.ts -> client.test.ts` 계약 소비자)를 결합해 의무 커버리지 및 정밀 테스트 재현율을 **`0% → 100%`**로 끌어올림. 수정 반복 중 적중 테스트만 선행 실행해 깨진 참조와 빌드 실패를 조기 차단하고 마무리 시 전체 빌드를 통과. RustGraph 자체 제로트러스트 CI에서 **`456/456`** nextest, **`461/461`** 3회 연속 `0` flake, `clippy -D warnings`, `cargo deny`, GitHub Actions 3개 CI 잡(`ubuntu-latest`, `macos-latest`, `cargo-deny`) 전량 통과를 지속 검증. |
| **5. 리뷰＆배포(Review & Ship)** | `review_brief` + `public_api_guard` + 읽기 전용 Hook | `review_brief` **`<= 4 KB`** 하드 상한(**`-82.4%` / `5.7×`** 절감). 단일 프로세스 `git cat-file --batch` 인메모리 베이스라인으로 빈출 누락 버그 3유형 **`100%`** 재현율 + `base_files` 모드 `public_api_guard` 공개 API 파괴 탐지 **`0% → 100%`**(내부 호출자가 `0`개여도 차단) + 기존 노이즈 유출 **`0%`** + 주석 전용 수정 오탐 **`0`**. 엄격한 Git linked-worktree 오버레이 격리 + **`0.20–0.24 ms`** 무쓰기 읽기 전용 Hook. |

## 설치 및 빌드

`rust-toolchain.toml`에 고정된 Rust `1.100.1` 툴체인이 필요합니다.

```bash
cargo install --git https://github.com/kingmaozi/rustgraph rustgraph-mcp
```

소스에서 직접 빌드:

```bash
git clone https://github.com/kingmaozi/rustgraph.git
cd rustgraph
cargo build --release -p rustgraph-mcp
./target/release/rustgraph --version
```

## 빠른 시작

저장소를 인덱싱한 뒤 CLI로 조회합니다:

```bash
rustgraph --root /path/to/repo index
rustgraph --root /path/to/repo status
rustgraph --root /path/to/repo search handle_request --limit 10 --format markdown
```

데이터 디렉터리 탐색 우선순위: `--data-dir` 플래그, `RUSTGRAPH_DATA_DIR` 환경 변수, `$XDG_CACHE_HOME/rustgraph`, `$HOME/.cache/rustgraph`. MCP 서버는 `rustgraph mcp --root /path/to/repo`로 시작합니다(`--readonly`를 추가하면 동기화를 수행하지 않고 읽기 전용으로 응답합니다).

## MCP 클라이언트 설정

### Claude Code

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

### Codex CLI

`~/.codex/config.toml`에 추가:

```toml
[mcp_servers.rustgraph]
command = "rustgraph"
args = ["mcp", "--root", "/path/to/repo"]
```

### Google Antigravity (AGY)

전역 설정 파일 `~/.gemini/config/mcp_config.json`에 추가합니다(또는 Antigravity App에서 **Plugins → Installed → MCP Servers → Copy Config File Path**를 열어 실제 설정 파일 경로를 확인하세요. 플러그인 배포 시에는 `plugins/<plugin-name>/mcp_config.json`을 사용합니다):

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

확인 및 관리: Antigravity CLI에서 `/mcp`를 실행해 서버 상태를 확인하거나 다시 로드할 수 있으며, Antigravity App/IDE에서는 **Software Engineering** 레이아웃의 **Plugins → Installed → MCP Servers**(또는 에디터 사이드바의 **... → MCP Servers**)에서 상태를 확인할 수 있습니다.

### Muse Code

CLI 한 줄 명령으로 등록할 수 있습니다(사용자 전역 설정은 `~/.config/muse/settings.json`에 기록되며, `--project` 옵션을 추가하면 저장소 루트의 `.mcp.json`에 기록됩니다):

```bash
# User-global (~/.config/muse/settings.json)
muse mcp add rustgraph -- rustgraph mcp --root /path/to/repo

# Project-scoped (<repo>/.mcp.json)
muse mcp add rustgraph --project -- rustgraph mcp --root /path/to/repo
```

또는 `~/.config/muse/settings.json`(혹은 `<repo>/.mcp.json`)의 `mcpServers` 아래에 수동으로 추가합니다:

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

`muse mcp list`를 실행해 연결 상태를 확인하세요.

### Cursor

프로젝트 범위 `.cursor/mcp.json`:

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

### 범용 MCP 클라이언트

모든 stdio MCP 클라이언트에서 동일한 구성을 사용할 수 있습니다. 디스크 데이터 경로를 고정하려면 `env`에 `RUSTGRAPH_DATA_DIR`을 설정하세요:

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

## MCP 도구

서버는 stdio JSON-RPC(`initialize`, `tools/list`, `tools/call`)를 통해 12개의 `rustgraph_*` 도구를 제공합니다:

| 도구 | 필수 인자 | 선택 인자 | 용도 |
|---|---|---|---|
| `rustgraph_status` | — | `sync` | 인덱스 통계 |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | 모듈 및 허브 요약 |
| `rustgraph_search` | `query` | `lang`, `kind`, `limit`, `format` | 이름 기반 심볼 검색 |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | 유입 호출자 추적 |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | 유출 피호출자 추적 |
| `rustgraph_impact` | `symbol` | `depth`, `format` | 영향받는 심볼 및 파일 |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | 영향 범위, 형제 심볼, 테스트 |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | 바운디드 근거 팩(Diff 인식 모드 지원) |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes`, `max_bytes_per_snippet`, `format` | 근거 코드 스니펫 읽기 |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes`, `max_depth`, `max_tests`, `format` | Diff 또는 지정 범위 리뷰 요약 |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | 자주 함께 변경되는 파일 |
| `rustgraph_select_tests` | `changed_files` / `changes` / `base_ref` / `include_diff=true` 중 최소 1개 | `max_tests`, `format`(위 4개 입력 조합 가능) | 최소 테스트 계획(Diff 입력 시 의무 커버리지 포함) |

12개 중 11개 도구가 `format`(`markdown` 또는 `json`)을 지원합니다. `rustgraph_context_pack`과 `rustgraph_review_brief`는 기본값이 `markdown`이며, 나머지 9개(`rustgraph_skeleton`, `rustgraph_search`, `rustgraph_callers`, `rustgraph_callees`, `rustgraph_impact`, `rustgraph_blast_siblings`, `rustgraph_read_evidence`, `rustgraph_cochange_peers`, `rustgraph_select_tests`)는 하위 호환성을 위해 기본값이 `json`입니다. 목록 인자(`targets`, `symbols`, `files`, `paths`, `changed_files`)는 문자열 배열, `refs`는 `rustgraph_context_pack`이 반환한 근거 참조 배열, `changes`는 `ChangedRange` 객체 배열을 받습니다. `rustgraph_context_pack`과 `rustgraph_select_tests`에 `include_diff=true` 또는 `base_ref`를 넘기면 작업 트리 또는 기준 ref Diff를 자동 계산하고 단일 프로세스 `git cat-file --batch`로 인메모리 베이스라인을 로드합니다.

## CLI 레퍼런스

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

사용 예시:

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

## 실측 효과, 벤치마크 및 리소스 점유량

아래 모든 수치는 Apple Silicon(macOS) 격리 임시 디렉터리에서 Release 빌드로 실측되었으며, 상세 방법론과 원시 표는 [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md) 및 [CHANGELOG.md](CHANGELOG.md)에 수록되어 있습니다. 공정한 비교를 위해 지연 시간은 3단계 계층(인프로세스 CSR / 영구 MCP stdio / 신규 CLI 서브프로세스)으로 엄격히 분리 표기했습니다.

### 1. 토큰 절감 및 컨텍스트 압축(전체 파일 / 전체 Diff 읽기 대비)

실제 **553개 파일 다중 언어 모노레포**(약 13.9k 심볼 / 약 89.9k 엣지)에서 디스크 기준 정확한 문자 수로 전체 파일·전체 Diff 읽기와 RustGraph 바운디드 응답을 비교했습니다(토큰 환산 `3.5–4.0` 문자/토큰):

| 워크플로 시나리오 | 기존 전체 파일 / 전체 Diff 기준선 | RustGraph 바운디드 출력 | 절감률 | 호출당 추정 절감 토큰 |
|---|---:|---:|---:|---:|
| 핵심 기능 위치 파악(`context_pack` vs 42개 파일) | 2,051,520자 | **6,046자** | **-99.71%** | **~511k–584k** |
| 수정 전 영향 범위·형제 탐색(`blast_siblings` vs 15개 파일) | 477,208자 | **7,829자** | **-98.36%** | **~117k–134k** |
| 47개 파일 대형 PR 영향 평가(`impact_diff` vs Diff + 47개 파일) | 5,418,714자 | **41,798자** | **-99.23%** | **~1.34M–1.54M** |
| 저장소 아키텍처 온보딩(`architecture_slice`) | 184,256자 | **5,900자** | **-96.80%** | **~45k–51k** |

소규모 **29개 파일 Rust 저장소**(약 890 심볼 / 약 6.5k 엣지)에서도 동일한 프리미티브가 컨텍스트를 **`-99.42%`**(`context_pack`), **`-99.18%`**(`blast_siblings`), **`-91.53%`**(`impact_diff`), **`-42.98%`**(`architecture_slice`) 절감합니다.

**프로토콜 및 포맷 압축(JSON / 다중 호출 기준선 대비):**

- `review_brief`: **`<= 4 KB`** 하드 상한으로 프롬프트 토큰을 **`-82.4%`(`5.7×`)** 절감하고, 단일 Git diff 실행으로 핫 응답 속도도 `-54.2%`(`2.19×`) 단축.
- `context_pack_v3`: 신호 기반 정렬 + 제로 할당 `ByteCounter` 정밀 예산 맞춤으로 비압축 v2 / JSON 대비 프롬프트 토큰 **`-78.2%` ~ `-83.1%`** 절감, P50 지연 `-20.9%` 단축.
- 단일 Diff 인식 `context_pack(include_diff=true)`: 3개 그래프·Diff 도구 연쇄 호출 대비 바이트 **`-63.7%`**, P50 지연 **`-52.4%`** 추가 절감.
- **11/12 MCP 및 CLI 도구**의 컴팩트 `format: "markdown"`: `rustgraph_read_evidence` **`-82.0%`(`5.6×`)**, 8개 그래프 도구 합산 **`-57.43%`(`2.35×`)** 바이트 압축.
- `read_evidence_fair`: 다중 파일 공정 슬라이싱으로 동일 바이트 예산 내 슬라이스 커버리지 **`9×`** 향상.

### 2. 디스크 공간, 메모리 및 바이너리 점유량

| 리소스 항목 | RustGraph(실측) | 비교 / 가드레일 |
|---|---|---|
| **바이너리 크기(15개 언어 전체 `lang-all`)** | **`~30 MiB`**(`29.97–30.13 MiB`) | `CodeGraphContext`(`209.3 MB`), `colbymchenry/codegraph`(`297.9 MB`), `codebase-memory-mcp`(`336.3 MB`) 대비 **`7×–11×` 경량**. Node/Python/Docker/LLM 런타임 불필요 |
| **바이너리 크기(핵심 6개 언어)** | **`~10 MiB`**(`10.16 MiB`) | `t3-rustgraph` `--no-default-features` 적용(Rust, TS/TSX, JS, Python, Go, SQL; 8가지 선택적 feature 조합) |
| **디스크 인덱스(`graph.sqlite`, 약 30개 파일)** | **`1.5–3.5 MiB`**(`1.47–3.47 MiB`) | 29–33개 파일 저장소 실측(423–892 심볼 / 3.5k–6.5k 엣지) |
| **디스크 인덱스(`graph.sqlite`, 436–598개 파일)** | **`31–50 MiB`**(약 `63 KB/파일`, `2.95 KB/심볼`) | 598개 파일 동일 저장소: **`35.4 MB`** vs `colbym` `124.5 MB`(**`3.5×`**), `codebase-memory-mcp` `208.5 MB`(**`5.9×`**), `CodeGraphContext` `256.9 MB`(**`7.3×`**). `DELETE` 저널로 **`-wal`/`-shm` 잔여 파일 제로** |
| **상주 CSR 메모리(`managed_bytes`)** | **`11.0–12.6 MiB`**(550–598개 파일 저장소) | 순수 Safe 플랫 문자열 아레나(`Intern`) + `u32` 인덱스(박스 문자열 대비 `-5.0%`), `90 MiB` 예산의 `12%–14%` |
| **멀티 저장소 LRU 메모리 가드레일** | **`77.9 MiB <= 90 MiB`** 상한 | 1,000개 파일 저장소 3개(총 3,000개 파일 / 180,000 심볼)를 기본 `90 MiB` 풀 내에서 자동 LRU 축출, 상주 `search` P95 `1.46 µs` 유지 |
| **전체 프로세스 피크 OS RSS** | 콜드 인덱싱 **`74–114 MiB`** · 영구 MCP **`~143–149 MiB`** | `colbym`(`2,099 MB`) 대비 **`14×–19×` 절감**, `CodeGraphContext`(`3,061 MB`) 대비 **`21×–27×` 절감** |

**디스크 저장소 경량화 메커니즘(`schema_version = 3`):**

- 이중 번들·생성 산출물 필터 + `.rustgraphignore`로 인덱싱 전 번들 노이즈 **`100%`** 차단.
- `PRAGMA auto_vacuum = INCREMENTAL` + `prune`으로 정리 후 DB 크기 **`-34.7%`** 회수.
- 컴팩트 worktree 슬롯(`cg_worktrees`: `w1`, `w2`, …) + 외부 콘텐츠 FTS5(`content='cg_symbols'`) + 콘텐츠리스 삭제 FTS5(`content='', contentless_delete=1`)로 스코프 간 문자열 중복 저장 제거.
- 12개 보조 `STRICT` 테이블의 `WITHOUT ROWID` 기본키 클러스터링 + 부분 인덱스 `idx_cg_symbols_body_hash`(`WHERE body_hash <> ''`)로 DB 크기 **`-6.9%` ~ `-8.0%`** 추가 절감(`Impact` P95도 `-20%` 단축).
- 안전한 다중 언어 표준 라이브러리 노이즈 가지치기로 다중 언어 픽스처 총 엣지 **`-59.21%`**, DB 크기 **`-13.76%`** 절감, 자체 저장소 `calls` 해석률 `47.51% -> 54.67%` 향상(기존 해석 엣지 회귀 `0`).

### 3. 주요 오픈소스 CodeGraph 도구와의 동일 저장소 비교

Apple Silicon(macOS) 격리 디렉터리에서 동일한 **598개 파일 다중 언어 모노레포** 스냅샷(인덱싱 소스 521개 파일 / 약 12.5k 심볼 / 약 78.7k 엣지)과 **6개 언어 35문항 골드 벤치마크**를 측정한 결과입니다:

| 지표 | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **콜드 인덱싱 시간** | **`0.93 s`**(`16.5×` / `3.5×` / `284×` 빠름) | `15.31 s` | `3.29 s` | `263.8 s` |
| **단일 파일 증분 동기화** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **No-op 동기화** | **`5–13 ms`**(report / wall) | `371 ms` | `701 ms` | `235.1 s` |
| **`search` P50**(CSR / MCP / CLI)² | **`4.63 µs` / `0.30 ms` / `9.5 ms`** | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50**(CSR / MCP / CLI)² | **`23.7 µs` / `0.26 ms` / `18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50**(CSR / MCP / CLI)² | **`36.2 µs` / `0.27 ms` / `22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **Hook RO 오픈 / MCP 콜드 스타트** | **`0.20–0.24 ms`** RO(무쓰기) / **`3.47 ms`** MCP P50 | — | — | — |
| **디스크 인덱스 크기** | **`35.4 MB`** | `124.5 MB`(`3.5×`) | `208.5 MB`(`5.9×`) | `256.9 MB`(`7.3×`) |
| **피크 OS RSS** | **`112.3 MB`**(CSR `11.0 MiB`; 영구 MCP `~143–149 MiB`) | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **배포 크기** | **`~30 MiB`**(15개 언어) / **`~10 MiB`**(6개 언어) | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **6개 언어 35문항 골드 F1** | **`0.8837`** 기본 / **`0.9548`**(`--lang`, 재현율 `97.94%`) | `0.5281` | `0.4904` | `0.2987` |

1. 로컬 함수 본문 수정은 `31.1 ms`, 15개 언어 Phase 1.6 측정은 `58 ms` report / `66.0 ms` wall(신규 독립 함수 추가 `69.9 ms`)입니다. 400개 파일 픽스처에서는 R9 최적화로 콜드 인덱싱 `-11.0%`, CSR 구축 `-12.2%`도 달성했습니다.
2. 세 지연 계층을 섞지 않고 별도 표기했습니다: **CSR** = 598개 파일 스냅샷 인프로세스 상주 CSR P50(`callees` depth 2는 `0.79 µs`, 독립 `rustgraph-mcp` 핫 CSR 쿼리는 `0.07–0.23 ms`, 플랫 아레나 + `u32` CSR로 `7.1%–21.1%` 가속), **MCP** = 553개 파일 다중 언어 모노레포 영구 stdio MCP 종단 간 P50, **CLI** = 598개 파일 스냅샷 신규 OS 서브프로세스 월타임 P50(외부 CLI 도구와 동일 조건).
3. `codebase-memory-mcp`는 백그라운드 데몬 구조를 사용하므로 `/usr/bin/time -l`은 CLI 런처 프로세스만 측정하며 데몬 본체의 RSS는 포함하지 않습니다.

### 4. 정확도, 버그 탐지 및 Worktree 안전성

- **6개 언어 35문항 골드 벤치마크(Go / TS / SQL / JS / Rust / Python)**: 기본 **`F1 = 0.8837`**(`29/35` 만점), `--lang` 필터 적용 시 **`F1 = 0.9548`**(재현율 **`97.94%`**, **`30/35` 만점**, SQL 제외 공통 32문항 **`0.9655`**) — `colbymchenry/codegraph`(`0.5281`), `codebase-memory-mcp`(`0.4904`), `CodeGraphContext`(`0.2987`)보다 **`+35.6` ~ `+58.5`%p** 앞섭니다.
- **Wave 2 4개 언어 교차 파일 호출 해석 및 `git mv` 리네임 커버리지**: Rust / TypeScript / Python / Go 고난도 44케이스 픽스처(임의 워크스페이스 구조, `pub use` 재내보내기, `#[path]`, `await`/`Promise<T>`, `tsconfig` paths, Python 타입·유니온 어노테이션, Go 다중 반환 `:=` 및 동일 패키지 교차 파일 호출·이종 패키지 격리)에서 재현율 **`54.5% -> 100.0%`**, 오탐 **`6 -> 0`** 달성. 다중 행 `git mv` 모듈 리네임(단순 이동 및 상단 편집 동반 이동)에서도 전체 파일 심볼·구 import 참조 재현율 **`0% -> 100%`** 달성.
- **Diff 인식 `review_brief` 및 `public_api_guard`**: 단일 프로세스 `git cat-file --batch`로 인메모리 베이스라인을 자동 로드(최대 64개 파일, 비 Git·초기 커밋 전 환경 안전 폴백)해 정확한 `SignatureChanged` / `Deleted` / `Renamed` 탐지, 잔여 호출자·계약 소비자 추적, `base_files` 모드 `public_api_guard`(내부 호출자 `0`개여도 공개 export 삭제·시그니처 변경 **`0% -> 100%`** 탐지) 제공 — 빈출 누락 버그 3유형 **`100%` 재현율**, 주석·공백 전용 변경 오탐 **`0`**, 기존 노이즈 유출 **`0%`**.
- **의무 인식 최소 테스트 선택(`select_minimal_tests`)**: 3홉 역방향 호출 탐색(`direct_call > transitive_call > profile_coverage > test_import > module_or_stem`), 테스트 파일 import 친화도, R11 실제 Diff `impact_between` 의무(삭제된 호출자, 리네임된 import 참조자, 언어 간 `routes.ts -> client.ts -> client.test.ts` 계약 소비자)를 결합해 의무 커버리지와 정밀 테스트 재현율을 **`0% -> 100%`**로 높입니다.
- **엄격한 Git worktree 격리 및 무쓰기 안전성**: linked worktree는 `cg_worktrees` 컴팩트 슬롯을 통해 베이스 스코프에 오버레이되며 삭제 툼스톤은 해당 worktree에만 국한되어 교차 worktree·교차 프로젝트 오염이 발생하지 않습니다. 읽기 전용 Hook은 `t3_strict_ro`(실제 SQLite `SHARED` 락, `immutable=1` 미사용), macOS 단일 시스템콜 `O_NOFOLLOW_ANY`, fail-closed 20바이트 WAL 헤더 가드를 사용하며 `open_readonly_offline + project_skeleton`이 `0.205 ms` P50 / `0.389 ms` P95로 `< 5 ms` 예산을 크게 밑돕니다.
- **투명한 적용 범위(구조적 검색 vs 개념적 의미 검색)**: 어휘·구조 기반 FTS5는 심볼·식별자 질의에서 파일 수준 Hit@5 **`100%`**를 달성하지만 순수 개념적·다국어 의미 질의는 설계상 FTS5 범위를 벗어납니다. 선택적 시맨틱 벡터 아키텍처는 기본 비활성 옵트인으로 유지됩니다([docs/VECTOR_HYBRID_ANALYSIS.md](docs/VECTOR_HYBRID_ANALYSIS.md) 참조).

전체 방법론, 단계별 변화 및 원시 측정 표는 [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md)에서 확인할 수 있습니다.

## 워크스페이스 및 스토리지

- `crates/t3-core` — 100% Safe 핵심 프리미티브(`SafePathGuard`, `FlockGuard`, `VerifiedProjectIdentity`, `WorktreeContext`, `ro_vfs`, `sha256_hex`, `T3Error` / `T3Result`), `unsafe` 제로.
- `crates/t3-rustgraph` — 코드 그래프 엔진: Tree-sitter 추출, SQLite 스토리지, 쿼리 및 컨텍스트 API.
- `crates/rustgraph-mcp` — `rustgraph` 바이너리: CLI 및 stdio MCP 서버.

스토리지는 `STRICT` SQLite 테이블(보조 12개 테이블 `WITHOUT ROWID`), `DELETE` 저널, 증분 vacuum, `cg_worktrees` 컴팩트 슬롯, FTS5 전문 검색을 사용합니다. SQLite를 직접 읽는 하위 도구는 [CHANGELOG.md](CHANGELOG.md)의 슬롯 해석, `WITHOUT ROWID` 및 `rowid` 조인 가이드를 참고하세요.

## 문서

- [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md) — 벤치마크 방법론 및 실측 결과.
- [docs/VECTOR_HYBRID_ANALYSIS.md](docs/VECTOR_HYBRID_ANALYSIS.md) — 선택적 시맨틱 벡터 분석(기본 비활성).
- [docs/T3_HUB_INTEGRATION.md](docs/T3_HUB_INTEGRATION.md) — 호스트 임베딩 계약 및 스토리지 경로.
- [CHANGELOG.md](CHANGELOG.md) — 릴리스 노트 및 스키마 안내.

## 라이선스

MIT License 하에 배포됩니다. 자세한 내용은 [LICENSE](LICENSE)를 참고하세요.
