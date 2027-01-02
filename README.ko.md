<p align="center">
  <img src="assets/logo.svg" alt="RustGraph MCP Logo" width="112" height="112" />
</p>

# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.10.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.10.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

[English](README.md) | [简体中文](README.zh-CN.md) | [日本語](README.ja.md) | **한국어** | [Español](README.es.md)

단일 바이너리, 100% Safe Rust 기반 코드 그래프 엔진 및 MCP 서버입니다. 빠른 심볼 검색, 호출 추적, 영향 범위 분석, 정밀 테스트 선택, 바운디드 에이전트 컨텍스트 팩을 제공하며 네트워크 요청·텔레메트리 없이 엄격한 Git worktree 오버레이 격리를 보장합니다.

## 핵심 특징

- **v0.10.0: L1 지연 재바인딩, CSR/PageRank 가속, P4 무재읽기 핸드오프, L2a 지연 해석 인덱스 및 공개 엔지니어링 헌장**: `hook-mixed`가 `59.48 -> 7.68 ms`(`-87.1%` / `7.75×` 대 `v0.9.0`), `impact(depth=3)` Store RO P95가 `-17.7% / -18.9%`, 단일 파일 증분이 `-34.0% / -33.6% / -27.8% / -9.3%`, P4 상주 MCP 주석 `edit → search`가 `427.6 -> 258.3 ms`(`-39.6%`), 4단어 일괄 검색이 `-17.6%`(`Large-RustTS`) 단축되었습니다. 공개 `.t3/` 헌장·스킬과 G2 전체 접미사 스캔을 추가하고, `.t3/goals.json` 장기 목표 3개 잔여분(`277.0 / 212.6 / 258.3 ms` 대 `220 / 180 / 250 ms`)과 `hook-bare`의 macOS 프로세스 생성·종료 하한(`~4.3–4.8 ms`)을 솔직하게 공개합니다. 전체 표는 5절을 참조하세요.

- **v0.9.0: 일반 INSERT 우선 심볼 쓰기, JS/TS 도달 불가 선언 스캔 생략, 전면 파싱 스케줄링**: `cg_symbols` 행은 일반 `INSERT`를 먼저 시도하고 유일성 충돌 시에만 `INSERT OR REPLACE`로 폴백합니다(인덱스와 외래 키 유지. 제어 실험 심볼 쓰기 루프 `825.1 -> 119.8 ms`). 3개 저장소 콜드 빌드 P50(v0.8.1 대비): Large-RustTS `-25.44%`(`4746.014 -> 3538.747 ms`, P95 `-34.43%`), Large-Polyglot `-16.18%`(`1622.075 -> 1359.704 ms`), Small-Rust `-9.04%`(`350.873 -> 319.167 ms`). linked worktree 베어 Hook은 `25.056 -> 5.267 ms`(`4.76×`, `-78.98%`)로 개선되었으나 여전히 `5 ms`를 초과합니다. Large-RustTS 단일 파일 증분은 `+0.716 ms`(`+0.16%`) 후퇴를 공개합니다. 전체 표는 [CHANGELOG.md](CHANGELOG.md)(v0.9.0 절)를 참조하세요.

- **v0.8.1: 타이트 예산 근거 체인 복원, 단일 ASCII 미스 전체 스캔 제거**: 다중 식별자의 정확 앵커는 식별자 순서대로 라운드 로빈으로 배분되고 `fit()`은 컴팩트한 예산에서도 근거 참조를 보존하므로 `context_pack_v3 -> read_evidence` 체인이 `8,000 B`에서 복원되었습니다. 단일 ASCII 식별자는 정확 SQL·FTS5·분리 토큰 FTS5로 해결한 뒤 전체 스캔을 건너뛰므로 중간 접두사·주석 전용·필드 교차 부분 문자열로만 맞는 결과는 잃을 수 있습니다(비ASCII·다중 단어·경로 질의는 하이브리드 검색 유지). 실측 트레이드오프는 [CHANGELOG.md](CHANGELOG.md)의 v0.8.1 절에서 공개합니다.

- **v0.8.0(R21–R29): 콜드 인덱스 가속, 바이너리 CSR 스냅샷 캐시, 리터럴/본문 근거 및 일괄 검색**: 79개 파일 Rust 저장소 콜드 `index` P50 `-43.8%`(`602.38 -> 338.24 ms`), 455개 파일 다국어 저장소 `-41.3%`(`3036.1 -> 1783.0 ms`). 645개 파일 Rust+TS linked worktree는 P50 시간 `+3.3%` / P95 시간 `-14.8%`로 솔직히 공개하며 단일 변경에 대한 엄밀한 귀속은 주장하지 않습니다. 최대 8개 쿼리를 공유 스냅샷으로 일괄 검색해 프로세스 실행 4회를 1회로 대체합니다: 대형 저장소 4단어 검색 P50 `1690.7 -> 307.77 ms`(`5.49×`, 평균 `1671.90 -> 306.48 ms`). `context-pack`/`review-brief`는 기본적으로 본문 최대 4개를 인라인 포함하고(`--no-snippets` / `"inline_snippets": false`로 비활성; `review-brief` 기본 예산 `12 KiB`, `--budget 4096`이면 `<= 4 KB`), `read-evidence` 기본값은 스니펫당 `16 KiB`·합계 `32 KiB`, `search --context 0..10`은 ±N줄 창을 추가하며(저팬아웃 히트 자동 ±5줄, `--context 0`으로 비활성), Markdown 근거에는 줄마다 `{n}|` 번호가 붙습니다. 상주 스냅샷에는 세대 바인딩 일회용 바이너리 CSR 사이드카(`graph.csr.bin`, 순수 안전 검사 디코딩. SQLite가 정본이며 불일치 시 SQLite로 폴백—제로 카피는 스냅샷 내부 문자열 풀/`u32` 레코드 조회에만 적용되고 파일 디코딩 자체는 포함하지 않음)를 추가했습니다. `RUSTGRAPH_RESIDENT_BUDGET_MB`로 관리 상주 풀을 조정할 수 있습니다(기본 `64 MiB`, `16..=512 MiB`로 클램프. 프로세스 RSS 하드 리밋이 아닙니다).

- **빠른 인덱싱 및 엄격한 3계층 지연 시간 분리 표기(동일 조건 apples-to-apples)**: 동일한 598개 파일 다중 언어 모노레포에서 콜드 인덱싱 `0.93 s` vs `15.31 s`(`colbymchenry/codegraph`) / `3.29 s`(`codebase-memory-mcp`) / `263.8 s`(`CodeGraphContext`), 단일 파일 증분 동기화 `31–66 ms` vs `726–3,532 ms`(`CodeGraphContext`는 `242.4 s`), 변경 없음(No-op) 동기화 `5–13 ms`. 지연 시간은 계층별로 엄격히 분리 표기합니다: **인프로세스 상주 CSR 테이블 조회 `4.63–36.2 µs`(콜드 프로세스 CLI 아님)**, 영구 stdio MCP P50 `0.26–0.30 ms`, 신규 CLI 서브프로세스 P50 `9.5–22.0 ms`(외부 CLI와 동일 조건), MCP 콜드 스타트 P50 `3.47 ms`, 무쓰기 읽기 전용 Hook 오픈 P50 `0.20–0.24 ms`.
- **경량 바이너리·디스크·메모리 점유율(동일 조건 apples-to-apples)**: 15개 언어 전체 지원 단일 Rust 바이너리 `~30 MiB`(`t3-rustgraph` feature 축소 시 핵심 6개 언어 `~10 MiB`) vs `209–336 MB`(Node/Python/데몬 기반 도구 대비 `7×–11×` 경량, Node.js·Python·Docker·로컬 LLM/임베딩 런타임 불필요). 동일 598개 파일 저장소 기준 SQLite 인덱스 `35.4 MB`(436–598개 파일 저장소 `31–50 MiB`) vs `124.5–256.9 MB`(`3.5×–7.3×` 절감), 콜드 인덱싱 피크 RSS `112.3 MB`(`74–114 MiB` 범위, 상주 CSR 스냅샷 `11.0–12.6 MiB`, R13 `PackedIndex`로 `build_resident_snapshot` `-25.3% ~ -41.8%` 단축 및 관리 상주 메모리 `-11.55% ~ -15.08%` 추가 절감, 영구 MCP 상주 `~143–149 MiB`) vs `2,099–3,061 MB`(메모리 `14×–27×` 절감) 및 멀티 저장소 하드 `64 MiB` 기본 LRU 풀 가드레일(`RUSTGRAPH_RESIDENT_BUDGET_MB` `16..=512 MiB`)을 제공합니다.
- **바운디드 에이전트 컨텍스트 및 포맷 압축(전체 파일·전체 Diff 무차별 읽기 대비)**: 전체 파일·전체 Diff 무차별 읽기를 `-78%` ~ `-99.7%` 압축합니다(예: `-99.71%`는 **에이전트가 42개 전체 소스 파일을 무차별 읽기하는 경우 대비**이며 수동 `ripgrep` 대비가 아닙니다). 그래프 순위화 바운디드 팩(`context_pack`, `blast_siblings`, `impact_diff`, `review_brief`(기본 `12 KiB`))에 더해 **v0.6.0(R19 `345a38f`)에서는 12개 MCP 도구 전체를 기본 컴팩트 Markdown으로 전환**(`v0.5.0` 대비 듀얼 저장소 직접 Release A/B 11개 조회 도구 합산 페이로드·추정 토큰 **`-55.07%`**: 자체 저장소 `-56.2%` / 400파일 `poly400` `-48.7%`, 의미 보존율 `99.86%`; JSON 필요 시 `"format": "json"` 명시, CLI `status`/`index`/`hook`는 스크립트 호환을 위해 기본 JSON 유지), `fileSha` 생략·`"path:start-end"` 단축 표기 라이브 `read_evidence` 및 신규 `rustgraph read-evidence` CLI, 관대한 MCP 파라미터 별칭(`0/10 -> 10/10` 수용, 워크스페이스 외부 `projectRoot`는 `100%` 엄격 거부), 그리고 `review_brief`(기본 `12 KiB`) 무저하 우선 절단 + 중복 `ContractConsumerUpdate` 집계(`×13 refs`, `2 KB`에서도 P0 공개 API 파괴와 미수정 직접 호출자 `100%` 유지)를 제공합니다. 단일 Diff 인식 `context_pack(include_diff=true)`(3개 도구 연쇄 대비 바이트 `-63.7%`, P50 지연 `-52.4%`)로 토큰 스파이크와 도구 호출 폭주를 완화합니다.
- **15개 언어 정적 분석, 실제 저장소 해석률 공개 및 재현 가능한 회귀 픽스처**: 15개 언어 Tree-sitter 추출(Rust, TypeScript/TSX, JavaScript, Python, Go, SQL, Shell, Swift, C, C++, PowerShell, Java, Kotlin, Objective-C, Zig) 및 결정론적 SQL DDL 지원(8가지 선택적 feature 조합, 기본값 `lang-all`). `RustGraph` 자체 3-crate Rust 저장소(v0.4.0, R17 `5d72341`, direct Release A/B 실측) 기준 `calls` 엣지 정적 해석률은 **`55.18%`**(74개 인덱싱 파일, direct Release A/B `54.94% -> 55.18%`, `4,716 / 8,547`)이며 안전한 Rust/JS/TS/Python/Go 표준 라이브러리 노이즈 가지치기를 포함합니다. 6개 언어 35문항 골드 벤치마크 F1은 `0.8837`(`--lang` 적용 시 `0.9548`, 재현율 `97.94%`). 저장소 내 공개 통제 회귀 픽스처에서는 Wave 2 4개 언어 44케이스 교차 파일 호출 재현율 `100.0%`·오탐 `0`([r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)), `git cat-file --batch` 인메모리 베이스라인 기반 `public_api_guard`(`0% -> 100%`)·`git mv` 전체 파일 리네임(`0% -> 100%`)·주석 전용 변경 오탐 `0`([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)), R12 Node/Python 표준 라이브러리 안전한 가지치기 및 Rust workspace 별칭/열거형 변형 정밀도([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)), 의무 인식 3홉 `select_minimal_tests`(픽스처 재현율 `0% -> 100%`)를 검증합니다. v0.4.0 직접 Release A/B(실제 자체 저장소, 고정 `5d72341` 스냅샷, 74개 인덱싱 파일)에서는 `type_ref`가 `87.69%`(`62.30% -> 87.69%`), `sql_table`이 `89.70%`(인라인 `CREATE TABLE/VIEW` DDL, 가짜 심볼 `0`), 전체 그래프 해석률이 `64.54%`(`52.80% -> 64.54%`)에 도달합니다. 별도로 통제된 교차 언어 회귀 픽스처([r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs))에서는 2–3 세그먼트 `rpc_dispatch` 액션이 `7/7`(`100%`, 자기 루프 `0`, 오탐 `0`)로 바인딩됩니다.
  - R14 커스텀 `Result`/`Option` 래퍼 별칭 및 분할 `impl` 리시버 정밀도 픽스처: [r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs)
  - R15 크로스 crate 시그니처 및 `.rmeta`/`build.rs` 정적 감사 픽스처: [r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs)
  - R16 다중 worktree 중복 제거 및 `cg_edges` 슬리밍 픽스처: [r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)
  - R17 `type_ref`/`rpc_dispatch`/인라인 SQL 정밀도 픽스처: [r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)
  - R18 지연 헬스 캐싱, linked-worktree 증분 가속 및 크로스 crate 별칭/프로덕션 우선 호출자 픽스처: [r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)
  - R19 코어 컴팩트 Markdown 포매터, 라이브 `read_evidence`, 관대한 MCP 인자 및 무저하 `review_brief` 픽스처: [r19_core_markdown_and_ergonomics.rs](crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs)
  - R20 4개 언어 struct/interface/enum 필드 인덱싱, 가드 필드 추적, Rust/JS/ESM 값 참조 및 다중 행 호출 지점, 업그레이드된 `select_tests` 및 `1/N` `cochange_peers` 감쇠 픽스처: [r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)
- **100% Safe Rust 및 엄격한 Git Worktree 격리**: `rustgraph-mcp`와 `t3-core`에 `#![forbid(unsafe_code)]` 적용. `STRICT` SQLite(`schema_version = 3`, 보조 테이블 12개 `WITHOUT ROWID`, `-wal`/`-shm` 잔여물 없는 `DELETE` 저널, `auto_vacuum = INCREMENTAL`)와 무쓰기 읽기 전용 VFS(`t3_strict_ro`) 및 fail-closed WAL 헤더 가드로 linked worktree를 베이스 스코프 위에 교차 오염 없이 격리합니다. v0.4.0 다중 worktree 중복 제거(R16 `e474aba`)는 `cg_wt_shares` + 불변 `s<N>` 슬롯으로 4-worktree DB를 `-51.1% ~ -53.0%` 축소하고(`cg_edges` `-58.3% ~ -78.9%`, freelist `0` 페이지, `wt4` Resident 스냅샷 `-37.5%`), `Store == Resident`가 완전히 일치합니다. R14(`0d7a18c`)는 커스텀 `Result`/`Option` 래퍼 별칭과 분할 `impl` 리시버를 해석하고, R15(`1c5b159`)는 크로스 crate 단일 행 피호출 시그니처(`context_pack_v3`와 `review_brief`(기본 `12 KiB`)에서 `0% -> 100%`)와 `.rmeta` 팬아웃/`build.rs` 정적 감사를 추가합니다. 직접 Release A/B 실측(400개 파일 다중 언어 4-worktree 오버레이, N=20 교대, `v0.3.0` vs `v0.4.0`): `graph.sqlite` `-21.54%` 축소(`10.14 -> 7.95 MiB`, `cg_symbols -43.68%`, `cg_files -44.20%`, 커버리지 하락 없음·뷰당 `+133` 엣지), 핫 쿼리는 노이즈 내 동등(Mean 절대 변화 `<= 2.02%`／트레이드오프: `wt3` 단일 파일 증분 인덱싱 P50 `+41.6%`). 이 중복 제거 레이아웃 위에서 **v0.5.0(R18 `029958d`, `v0.4.0` 대비 직접 Release A/B)**은 `s1` 공유 슬롯 활성 상태(`cg_wt_shares = 1,080`, 뷰당 417개 파일) 전 시나리오에서 `wt3` 단일 파일 증분 P50을 **`-22.72% ~ -34.97%`** 단축하고(`AS1 124.04 -> 80.66 ms` / `1.54×`, `AS2 -25.63%`, `AS3a -28.15%`, `AS3b -22.72%`, `freelist_count = 0`, 커버리지 하락 없음), `large_1200`(1,200개 파일 / 997 `module_deps`) 동일 세대 헬스 핫 쿼리를 **`268.10×`**(`bloat_signals` `1,083.7 -> 4.042 µs`)·**`136.30×`**(`detect_cycles` `522.6 -> 3.834 µs`, Resident 핫 `0.542 / 0.125 µs`, `Store == Resident`, 엄격한 무쓰기; 솔직한 트레이드오프: 첫 콜드 호출 `430 / 385 µs`, `managed_bytes +0.29%–0.36%`, 4엣지 소형 바닥 `1.90×`) 가속하며, `callers("review_brief", 1, 15)` 프로덕션 호출자 재현율을 **`0% -> 100%`**(`tools.rs:557` 엄격 Rank #1, 자체 저장소 `calls +4` / `ALL +8`로 `64.56%`, 콜드 인덱싱 P50 `-3.21%` 및 P95 이상치 1회 `519.96 ms`, RO Hook `60/60` 무쓰기)로 끌어올립니다.

## 엔지니어링 경계: Tree-sitter vs LSP (해결하는 범위 / 의도적으로 추측하지 않는 범위)

**RustGraph는 정적 Tree-sitter AST + import/수신자/타입 사실 기반 휴리스틱 해석 엔진이며, 완전한 컴파일러나 LSP(`rust-analyzer` / `tsc` / `gopls`)가 아닙니다.** 이 경계를 처음부터 투명하게 공개합니다:

- **실제 저장소 정적 해석률 우선 공개(`55.18%`)**: `RustGraph` 자체 3-crate Rust 저장소(v0.4.0, R17 `5d72341` 실측, direct Release A/B) 기준 `calls` 엣지 정적 해석률은 **`55.18%`**(74개 인덱싱 파일, `4,716 / 8,547`, R12 `91772e6`의 역사적 실측은 `54.86%` = `4,082 / 7,441`)입니다. 나머지 약 `45%`는 외부 서드파티 crate, 동적 디스패치/trait 객체, 매크로 확장 또는 타입 미표기 클로저입니다. **RustGraph의 설계 원칙은 "꼬리 이름 추측으로 거짓 호출자를 만들어내기보다 차라리 미해석 상태로 남기는 것"입니다.** R12(`91772e6`)에서도 Node(`node:*`/내장 모듈) 및 Python 표준 라이브러리 안전한 노이즈 가지치기는 로컬 섀도잉 바인딩, 상대 import, 와일드카드 네임스페이스를 엄격히 보존하며, Rust workspace 타입 별칭과 열거형 튜플 변형은 타입/import 근거가 없을 때 어휘적 꼬리 이름 폴백을 거부합니다. v0.4.0(R17 `5d72341`)에서는 전체 그래프 해석률이 `64.54%`(`52.80% -> 64.54%`, `+11.74 pp`)로 상승하고 CLI 읽기 전용 `hook`은 동등 수준(N=30 P50 `3.66 ms -> 3.77 ms`, 엄격한 무쓰기/인프로세스 RO Hook P50 `58.9 µs` / P95 `68.7 µs`)이며, 콜드 인덱싱에는 솔직한 트레이드오프가 있습니다(N=10 P50 `296.15 ms -> 363.54 ms`, `+22.8%`, 추가 복합 엣지 언패킹 비용).
- **「통제된 회귀 픽스처」와 「임의의 실제 프로덕션 코드베이스」 명확히 구분**: 본 README에 인용된 모든 `100.0%` 재현율 및 `0` 오탐 수치는 **저장소 내 공개·재현 가능한 통제 회귀 픽스처 결과**이며, 임의의 프로덕션 코드 전체에 대한 전역 `100%` 재현율이나 절대 `0` 오탐을 보장하지 않습니다:
  - Wave 2 4개 언어 44케이스 교차 파일 호출 픽스처: [r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)
  - R11 `git mv` 전체 파일 리네임 및 `public_api_guard` 픽스처: [r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)
  - R12 Node/Python 표준 라이브러리 안전한 가지치기 및 Rust workspace 별칭/변형 정밀도 픽스처: [r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)
- **컴파일러 / LSP와의 상호 보완 관계**:

| RustGraph가 해결하는 범위 | RustGraph가 의도적으로 추측하지 않는 범위 (컴파일러 / LSP에 위임) |
|---|---|
| 빌드나 워밍업 없이 15개 언어를 밀리초 단위로 교차 인덱싱 | 서드파티 crate·외부 패키지를 넘나드는 완전한 타입 추론 및 복잡한 제네릭/trait 제약 풀이 |
| 엄격한 Git linked-worktree 오버레이 격리 및 `< 5 ms` 무쓰기 읽기 전용 Hook | 프로시저럴/선언적 매크로 확장 및 컴파일 타임 코드 생성 |
| import·재내보내기·별칭·수신자 기반 호출/영향 그래프, 바운디드 컨텍스트 팩, Diff 인식 `review_brief`(기본 `12 KiB`), 최소 테스트 후보 | 동적 디스패치/런타임 리플렉션 대상, 무관한 모듈 간 꼬리 이름 추측, 또는 `cargo check` / `tsc` / `go vet` / LSP를 대체하는 컴파일 타임 정합성 검증 |

밀리초 단위의 다중 언어/Worktree 그래프, 의존 영향 범위 및 바운디드 에이전트 컨텍스트에는 RustGraph를 사용하고, 완전한 컴파일 타임 타입 검사·매크로 확장·정밀 시맨틱 리팩터링은 항상 `cargo check` / `tsc` / `go vet` / LSP를 기준으로 삼으세요.

## 프로젝트 전 과정 실측 개선 효과

실제 AI 코딩은 단발성 검색이 아니라 탐색, 정밀 추출, 코딩, 테스트·빌드, 리뷰·배포로 이어지는 5단계 순환 루프입니다. RustGraph는 네트워크 없는 단일 로컬 바이너리로 전 과정을 일관되게 지원합니다:

```mermaid
flowchart LR
    RG["로컬 rustgraph 바이너리 (무네트워크 · 무텔레메트리)"]
    S1["1. 탐색 · skeleton & context_pack (-99.71% vs 42파일 무차별 읽기)"]
    S2["2. 추출 · context_pack_v3 & read_evidence (-82.0% vs JSON)"]
    S3["3. 코딩 · blast_siblings & 교차 파일 호출 (44케이스 픽스처 100%)"]
    S4["4. 테스트＆빌드 · select_minimal_tests (R11 픽스처 0% → 100%)"]
    S5["5. 리뷰＆배포 · review_brief ≤ 12 KiB 기본값 & API 가드"]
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

- 전체 파일 및 전체 Diff 무차별 읽기를 **`-78%` ~ `-99.7%`** 압축하며(예: `-99.71%`는 에이전트가 42개 전체 소스 파일을 무차별 읽기하는 경우 대비이며 수동 `ripgrep` 대비가 아님), 매 턴을 그래프 순위화 바이트 예산 안으로 유지합니다.
- 3회 이상의 연쇄 그래프·Diff 도구 호출을 단일 Diff 인식 `context_pack(include_diff=true)`로 통합합니다(3개 도구 연쇄 대비 바이트 **`-63.7%`**, P50 지연 **`-52.4%`** 추가 절감).
- 토큰 스파이크와 도구 호출 폭주를 원천적으로 평탄화해 강도 높은 AI 코딩 워크플로가 안정적이고 저소비·저리스크인 할당량 구간에서 오래 유지되도록 돕습니다.

### 5단계 프로젝트 라이프사이클 실측 비교(실측 및 공개 픽스처)

| 프로젝트 단계 | RustGraph 핵심 프리미티브 | 실제 워크플로 및 공개 통제 픽스처 실측 |
|---|---|---|
| **1. 코드베이스 탐색(Explore)** | `skeleton` + `context_pack` | 553개 파일 저장소에서 핵심 로직 위치 파악 **`2,051K → 6.0K` 문자**(**`-99.71%`**, 에이전트가 42개 전체 소스 파일을 무차별 읽기하는 경우 대비이며 수동 `ripgrep` 대비 아님; 호출당 약 `~511k–584k` 토큰 절감). 아키텍처 파악 **`-96.80%`** 절감. 6개 언어 35문항 골드 벤치마크 F1 **`0.9548`**(`--lang`, 재현율 **`97.94%`**, 기본 **`0.8837`**). 번들·압축 산출물 노이즈 **`100%`** 제거. |
| **2. 정밀 추출(Extract)** | `context_pack_v3` + `read_evidence` | `context_pack_v3`는 v2 / JSON 대비 **`-78.2%` ~ `-83.1%`** 추가 절감. v0.6.0(R19 `345a38f`)에서 12개 MCP 도구 전체를 기본 컴팩트 Markdown으로 전환해 듀얼 저장소 직접 Release A/B 11개 조회 도구 합산 **`-55.07%`** 절감(의미 보존 **`99.86%`**, `read_evidence` JSON 대비 `-82.0%` / `5.6×`·`fileSha` 없는 `"path:start-end"` 라이브 읽기 지원, `read_evidence_fair` 다중 파일 공정 슬라이싱 커버리지 **`9×`**). 단일 Diff 인식 `context_pack(include_diff=true)`로 3개 도구 연쇄 대비 바이트 **`-63.7%`** / P50 지연 **`-52.4%`** 추가 절감. v0.8.0: 일괄 `search`(최대 8쿼리·단일 스냅샷), `read_evidence` 기본값 `16 KiB`/`32 KiB`, 줄별 `{n}\|` 번호 근거. v0.8.1: 타이트 예산에서 정확 앵커/근거 참조 복원(유효 라운드 `0/40 -> 40/40`, 전체 읽어들이기 `160/160`). 단일 ASCII 미스는 정확 SQL/FTS5/분리 토큰 FTS5로 전체 스캔을 건너뜁니다(중간 접두사·주석 전용·필드 교차로만 맞는 결과는 잃을 수 있음). v0.9.0: 일반 INSERT 심볼 쓰기(제어 실험 `825.1 -> 119.8 ms`), JS/TS 도달 불가 스캔 생략, 전면 파싱 스케줄링으로 Large-RustTS 콜드 빌드 P50 `-25.44%` 단축(linked 베어 Hook `25.056 -> 5.267 ms`, 여전히 `5 ms` 초과). v0.10.0: L1 지연 재바인딩, L2 CSR/PageRank 및 P4 무재읽기 핸드오프, L2a 지연 해석 인덱스로 `hook-mixed` `-87.1%`(`7.75×`), 단일 파일 증분 `-34.0% / -33.6% / -27.8% / -9.3%`, P4 주석 `edit → search` `-39.6%`. |
| **3. 안전 코딩(Code)** | `blast_siblings` + 교차 파일 호출·리네임 그래프 | 수정 전 영향 범위 및 유사 형제 심볼 탐색 문자 **`-98.36%`** 절감(15개 전체 파일 무차별 읽기 대비). `RustGraph` 자체 3-crate Rust 저장소의 `calls` 정적 해석률은 **`55.18%`**(74개 인덱싱 파일, v0.4.0 R17 `5d72341` direct Release A/B `54.94% -> 55.18%`, `4,716 / 8,547`; 외부 crate·동적 디스패치·매크로는 추측하지 않음). 공개 통제 회귀 픽스처에서 Wave 2 4개 언어 44케이스 교차 파일 호출 재현율 **`54.5% → 100.0%`**(오탐 **`6 → 0`**, [r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)), `git mv` 다중 행 모듈 리네임 전체 파일 재현율 **`0% → 100%`**([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)), R12 Node/Python 표준 라이브러리 안전한 가지치기 및 Rust 별칭/변형 정밀도([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)) 검증. R17 직접 Release A/B(실제 자체 저장소, 74개 인덱싱 파일)는 `type_ref`를 `87.69%`, `sql_table`을 `89.70%`(인라인 `CREATE TABLE/VIEW` DDL, 가짜 심볼 `0`), 전체 그래프 해석률을 `64.54%`로 추가 향상합니다. 별도로 통제된 교차 언어 픽스처([r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs))에서는 `rpc_dispatch` 세그먼트 액션이 `7/7`(`100%`, 자기 루프 `0`, 오탐 `0`)로 바인딩됩니다. v0.5.0(R18 `029958d`, [r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs))은 Rust 크로스 crate `{self as alias}` / 선행 `::` 재내보내기(`calls +4` / `ALL +8`, `64.51% -> 64.56%`)를 추가 해석하고 깊이별 절단 전 `callers()`를 프로덕션 우선 정렬합니다(`callers("review_brief", 1, 15)` 프로덕션 재현율 `0% -> 100%`, `tools.rs:557` Rank #1). v0.7.0(R20 `c5b69c0`, [r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs))은 4개 언어 struct/interface/enum 필드 인덱싱(`0/6 -> 6/6`, 크로스 crate 가드 필드 `0 -> 1`, 짧은 일반 이름 `0 FP`), Rust/JS/ESM 비호출 값 참조 및 정적 `await import('./x')`(`1/13 -> 13/13`, `0 FP`), 동일 함수 내 다중 행 `callers` 완전 보존(`1/3 -> 3/3`, 컴팩트 `:14,15,16`)을 추가해 자체 저장소 전체 해석률을 `64.36% -> 67.89%`(`+1,700` 해석 엣지; 솔직한 트레이드오프: 콜드 인덱싱 P50 `+41.42%`, DB `+13.47%`)로 높였습니다. v0.8.0: AST 경유 본문 내 리터럴 히트 해결, 프로덕션 우선 순위, 파일 간 다양성. |
| **4. 정밀 테스트＆빌드(Test & Build)** | `select_minimal_tests` + R11 Diff 의무 분석 | 3홉 역방향 호출 추적 + 테스트 파일 import 친화도 + R11 실제 Diff `impact_between` 의무(삭제된 호출자, 리네임된 import 참조자, 언어 간 `routes.ts -> client.ts -> client.test.ts` 계약 소비자)를 결합해 R11 통제 Diff 의무 픽스처의 의무 커버리지와 정밀 테스트 재현율을 **`0% → 100%`**로 끌어올림. v0.7.0(R20 `c5b69c0`, [r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs))은 `select_tests`를 동일 파일 `#[cfg(test)]`·크로스 crate 통합 테스트·JS/TS·공변경 계약 테스트까지 확장(Rust `1/4 -> 4/4` 및 미표기 헬퍼 오선 `0`; JS/TS `1/6 -> 6/6` 및 `0 FP`). 수정 반복 중 적중 테스트만 선행 실행해 깨진 참조와 빌드 실패를 조기 차단하고 마무리 시 전체 빌드를 통과. RustGraph 자체 제로트러스트 CI에서 **`706/706`** nextest + 3회 연속 워크스페이스 soak `0` flake, `clippy -D warnings`, `cargo deny`, GitHub Actions 3개 CI 잡(`ubuntu-latest`, `macos-latest`, `cargo-deny`) 전량 통과를 지속 검증. |
| **5. 리뷰＆배포(Review & Ship)** | `review_brief` + `public_api_guard` + 읽기 전용 Hook | `review_brief` **`12 KiB` 기본값**(`--budget 4096`이면 `<= 4 KB`) 하드 상한(**`-82.4%` / `5.7×`** 절감. 구 `<= 4 KB` 상한 기준 실측이며 v0.8.0 기본값은 12 KiB), v0.6.0(R19 `345a38f`)에서 무저하 우선 절단 및 중복 `ContractConsumerUpdate` 집계(`×N refs`, `2 KB`·`4 KB` 모두 P0 공개 API 파괴와 미수정 직접 호출자 **`100%`** 유지), v0.7.0(R20 `c5b69c0`)에서 필드 시그니처 변경 위험 상향(`medium -> high` + `public_api_guard`)과 최대 `150`개 파일 대상 `cochange_peers` 부드러운 `1/N` 감쇠(50개 파일 실제 기능 커밋 정밀 재현, 160개 파일 대량 마이그레이션 `0` 노이즈) 추가. 단일 프로세스 `git cat-file --batch` 인메모리 베이스라인으로 공개 회귀 픽스처 기준 빈출 누락 버그 3유형 **`100%`** 재현율 + `base_files` 모드 `public_api_guard` 공개 API 파괴 픽스처 탐지 **`0% → 100%`**(내부 호출자가 `0`개여도 차단) + 기존 노이즈 유출 **`0%`** + 주석 전용 수정 오탐 **`0`**([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)). 엄격한 Git linked-worktree 오버레이 격리 + **`0.20–0.24 ms`** 무쓰기 읽기 전용 Hook. v0.8.0: `-old/+new` Diff 헝크, Top-K 호출자/가드 ±6줄, 기본 예산 `12 KiB`(`--budget 4096`이면 `<= 4 KB`). |

## 설치 및 빌드

[GitHub Releases](https://github.com/kingmaozi/rustgraph/releases)에서 사전 빌드된 `macOS arm64` / `Linux x86_64` 바이너리를 직접 다운로드하고 `SHA256SUMS.txt`로 체크섬을 검증할 수 있습니다.

또는 소스에서 설치(`rust-toolchain.toml`에 고정된 Rust `1.100.1` 툴체인 필요):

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
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
```

데이터 디렉터리 탐색 우선순위: `--data-dir` 플래그, `RUSTGRAPH_DATA_DIR` 환경 변수, `$XDG_CACHE_HOME/rustgraph`, `$HOME/.cache/rustgraph`. MCP 서버는 `rustgraph mcp --root /path/to/repo`로 시작합니다(`--readonly`를 추가하면 동기화를 수행하지 않고 읽기 전용으로 응답합니다).

일괄 검색 및 바운디드 컨텍스트(v0.8.0): 한 번의 `search` 호출에 여러 단어를 전달하면 스냅샷 하나를 공유합니다—`rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown`—`--context`를 생략하면 저팬아웃 히트에 자동 ±5줄 창이 붙고(`--context 0`으로 비활성), `RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly`로 관리 상주 풀을 조정할 수 있습니다(기본 `64 MiB`, `16..=512 MiB` 클램프. 프로세스 RSS 하드 리밋이 아닙니다).

## 내 저장소에서 10초 만에 직접 검증하기

README의 벤치마크 숫자를 그대로 믿을 필요는 없습니다. 직접 보유한 저장소에 아래 3개 명령을 복사해 실행하면 10초 안에 실제 인덱싱 시간, 디스크 SQLite 크기, 심볼/엣지 수, Diff 인식 리뷰 요약을 직접 확인할 수 있습니다:

```bash
time rustgraph --root /path/to/your-repo index
rustgraph --root /path/to/your-repo status
rustgraph --root /path/to/your-repo review-brief --base HEAD --format markdown
```

- **`index`**: 내 코드베이스의 실제 콜드 인덱싱 소요 시간을 직접 측정합니다.
- **`status`**: 정확한 `fileCount`, `symbolCount`, `edgeCount`, 언어별 분포, `dbPath`를 출력합니다(`dbPath`에 `ls -lh`를 실행해 실제 `graph.sqlite` 디스크 크기를 바로 확인할 수 있습니다).
- **`review-brief --base HEAD`**: 현재 작업 트리 변경분에 대한 실시간 `12 KiB` 기본값(`--budget 4096`이면 `<= 4 KB`) Diff 인식 리뷰 요약을 생성합니다(브랜치 비교는 `--base main` 사용).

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
| `rustgraph_status` | — | `sync`, `format` | 인덱스 통계 |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | 모듈 및 허브 요약 |
| `rustgraph_search` | `query` 또는 `queries`(최대 8) | `lang`, `kind`, `limit`, `context_lines`(`0..10`), `with_body`, `format` | 이름/리터럴 검색. 단일 스냅샷에서 최대 8쿼리 일괄 실행, 저팬아웃 히트 자동 ±5줄 창 |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | 유입 호출자 추적 |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | 유출 피호출자 추적 |
| `rustgraph_impact` | `symbol` | `depth`, `format` | 영향받는 심볼 및 파일 |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | 영향 범위, 형제 심볼, 테스트 |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `inline_snippets`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | 바운디드 근거 팩(Diff 인식. 기본 최대 본문 4개+호출자 1개 인라인, `inline_snippets:false`로 비활성) |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes`(기본 `32768`), `max_bytes_per_snippet`(기본 `16384`), `format` | 근거 스니펫 읽기. 여러 ref를 한 번의 호출로 일괄 |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes`(기본 `12288`. `4096`이면 `<= 4 KB`), `inline_snippets`, `max_depth`, `max_tests`, `format` | Diff 또는 범위 리뷰 요약. `-old/+new` 헝크와 Top-K 호출자/가드 ±6줄 포함 |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | 자주 함께 변경되는 파일 |
| `rustgraph_select_tests` | `changed_files` / `changes` / `base_ref` / `include_diff=true` 중 최소 1개 | `max_tests`, `format`(위 4개 입력 조합 가능) | 최소 테스트 계획(Diff 입력 시 의무 커버리지 포함) |

12개 MCP 도구 전체가 `format`(`markdown` 또는 `json`)을 지원하며 **v0.6.0부터 기본값이 컴팩트 `markdown`**입니다(`v0.5.0` 대비 합산 페이로드 `-55.07%`; 구조화 JSON이 필요하면 `"format": "json"`을 명시하세요. CLI `rustgraph status`/`index`/`hook`는 스크립트 호환성을 위해 기본 `json`을 유지합니다). 목록 인자(`targets`, `symbols`, `files`, `paths`, `changed_files`)는 문자열 배열 또는 단일 문자열을 모두 허용하며, `relPath`/`path`, `files`/`paths`, `target`, 단축형 `changes[]`, 워크스페이스 일치 `projectRoot`(범위 외 `projectRoot`는 엄격 거부) 등 관대한 별칭을 지원합니다. `refs`는 `"path:42"` / `"path:L10-L40"` 단축 표기, `fileSha` 없는 라이브 범위 객체 또는 `rustgraph_context_pack`이 반환한 전체 `EvidenceRef`를 받으며, `changes`는 단축 문자열·객체 또는 `ChangedRange`를 받습니다. `rustgraph_context_pack`과 `rustgraph_select_tests`에 `include_diff=true` 또는 `base_ref`를 넘기면 작업 트리 또는 기준 ref Diff를 자동 계산하고 단일 프로세스 `git cat-file --batch`로 인메모리 베이스라인을 로드합니다.

## CLI 레퍼런스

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
    REF: path:42 or path:L10-L40. Please batch multiple refs in one call.
    Up to four context bodies and a caller are on by default. Disable with --no-snippets or enable with --snippets (alias --with-evidence).
  --version, -V | --help, -h
```

사용 예시:

```bash
rustgraph --root /path/to/repo hook --prompt "fix login timeout"
rustgraph skeleton --max-modules 12 --format markdown
rustgraph search parse_config --lang rust --limit 10 --format markdown
rustgraph search parse_config handle_request --context 5 --format markdown
rustgraph search parse_config --format markdown
rustgraph search parse_config --context 0 --format markdown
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
rustgraph read-evidence src/lib.rs:10-40 --format markdown
rustgraph read-evidence src/lib.rs:10-40 src/main.rs:1-20 --format markdown
RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly
```

## 실측 효과, 벤치마크 및 리소스 점유량

아래 모든 수치는 Apple Silicon(macOS) 격리 임시 디렉터리에서 Release 빌드로 실측되었으며, 기록은 [CHANGELOG.md](CHANGELOG.md)와 이 저장소의 재현 가능한 테스트 스위트(`crates/t3-rustgraph/tests/`)에 있습니다. 완전 동일 조건(apples-to-apples)의 동종 비교를 먼저 제시하고, 지연 시간은 3단계 계층(인프로세스 상주 CSR 조회 / 영구 MCP stdio / 신규 CLI 서브프로세스)으로 엄격히 분리 표기했습니다.

### 1. 주요 오픈소스 CodeGraph 도구와의 동일 저장소 비교(완전 동일 조건 apples-to-apples)

Apple Silicon(macOS) 격리 디렉터리에서 동일한 **598개 파일 다중 언어 모노레포** 스냅샷(인덱싱 소스 521개 파일 / 약 12.5k 심볼 / 약 78.7k 엣지)과 **6개 언어 35문항 골드 벤치마크**를 측정한 결과입니다. 완전 동일 조건의 인덱싱 시간, 디스크 크기, RSS 및 배포 크기 지표를 최상단에 배치했습니다:

| 지표 | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **콜드 인덱싱 시간** | **`0.93 s`**(`16.5×` / `3.5×` / `284×` 빠름) | `15.31 s` | `3.29 s` | `263.8 s` |
| **단일 파일 증분 동기화** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **No-op 동기화** | **`5–13 ms`**(report / wall) | `371 ms` | `701 ms` | `235.1 s` |
| **디스크 인덱스 크기** | **`35.4 MB`** | `124.5 MB`(`3.5×`) | `208.5 MB`(`5.9×`) | `256.9 MB`(`7.3×`) |
| **피크 OS RSS** | **`112.3 MB`**(상주 CSR `11.0 MiB`; 영구 MCP `~143–149 MiB`) | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **배포 크기** | **`~30 MiB`**(15개 언어) / **`~10 MiB`**(6개 언어) | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **`search` P50**(인프로세스 CSR / MCP / 콜드 CLI)² | **`4.63 µs`**(인프로세스 상주 CSR, 콜드 CLI 아님) / `0.30 ms` / **`9.5 ms`**(콜드 CLI) | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50**(인프로세스 CSR / MCP / 콜드 CLI)² | **`23.7 µs` / `0.26 ms` / `18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50**(인프로세스 CSR / MCP / 콜드 CLI)² | **`36.2 µs` / `0.27 ms` / `22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **Hook RO 오픈 / MCP 콜드 스타트** | **`0.20–0.24 ms`** RO(무쓰기) / **`3.47 ms`** MCP P50 | — | — | — |
| **6개 언어 35문항 골드 F1** | **`0.8837`** 기본 / **`0.9548`**(`--lang`, 재현율 `97.94%`) | `0.5281` | `0.4904` | `0.2987` |

1. 로컬 함수 본문 수정은 `31.1 ms`, 15개 언어 Phase 1.6 측정은 `58 ms` report / `66.0 ms` wall(신규 독립 함수 추가 `69.9 ms`)입니다. R9(400개 파일 콜드 인덱싱 `-11.0%` / CSR 구축 `-12.2%`)에 이어 R13(`b9c29b3`, [r13_packed_csr_and_snapshot_speed.rs](crates/t3-rustgraph/tests/r13_packed_csr_and_snapshot_speed.rs))은 `build_resident_snapshot` P50을 `-25.3% ~ -41.8%`(자체 저장소 / 400개 파일 `synth_400`), 관리 상주 메모리를 `-11.55% ~ -15.08%`, 자체 저장소 콜드 인덱싱 P50을 `-8.8%`(P95 `-13.4%`), 단일 파일 증분 P50을 `-5.7%`, `synth_400` 상주 `search` P50을 `-11.5%`(P95 `-27.3%`) 추가 단축했습니다.
2. 세 지연 계층을 섞지 않고 별도 표기했습니다: **인프로세스 CSR** = 598개 파일 스냅샷의 기동 완료 프로세스 내 상주 CSR 테이블 조회 P50(**콜드 프로세스 CLI 기동이 아님**; `callees` depth 2는 `0.79 µs`, 독립 `rustgraph-mcp` 핫 CSR 쿼리는 `0.07–0.23 ms`, 플랫 아레나 + `u32` CSR로 `7.1%–21.1%` 가속), **MCP** = 553개 파일 다중 언어 모노레포 영구 stdio MCP 종단 간 P50, **콜드 CLI** = 598개 파일 스냅샷 신규 OS 서브프로세스 월타임 P50(외부 CLI 도구와 완전 동일 조건).
3. `codebase-memory-mcp`는 백그라운드 데몬 구조를 사용하므로 `/usr/bin/time -l`은 CLI 런처 프로세스만 측정하며 데몬 본체의 RSS는 포함하지 않습니다.

### 2. 디스크 공간, 메모리 및 바이너리 점유량

| 리소스 항목 | RustGraph(실측) | 비교 / 가드레일 |
|---|---|---|
| **바이너리 크기(15개 언어 전체 `lang-all`)** | **`~30 MiB`**(`29.97–30.13 MiB`) | `CodeGraphContext`(`209.3 MB`), `colbymchenry/codegraph`(`297.9 MB`), `codebase-memory-mcp`(`336.3 MB`) 대비 **`7×–11×` 경량**. Node/Python/Docker/LLM 런타임 불필요 |
| **바이너리 크기(핵심 6개 언어)** | **`~10 MiB`**(`10.16 MiB`) | `t3-rustgraph` `--no-default-features` 적용(Rust, TS/TSX, JS, Python, Go, SQL; 8가지 선택적 feature 조합) |
| **디스크 인덱스(`graph.sqlite`, 약 30개 파일)** | **`1.5–3.5 MiB`**(`1.47–3.47 MiB`) | 29–33개 파일 저장소 실측(423–892 심볼 / 3.5k–6.5k 엣지) |
| **디스크 인덱스(`graph.sqlite`, 436–598개 파일)** | **`31–50 MiB`**(약 `63 KB/파일`, `2.95 KB/심볼`) | 598개 파일 동일 저장소: **`35.4 MB`** vs `colbym` `124.5 MB`(**`3.5×`**), `codebase-memory-mcp` `208.5 MB`(**`5.9×`**), `CodeGraphContext` `256.9 MB`(**`7.3×`**). `DELETE` 저널로 **`-wal`/`-shm` 잔여 파일 제로** |
| **상주 CSR 메모리(`managed_bytes`)** | **`11.0–12.6 MiB`**(550–598개 파일 저장소) | 순수 Safe 플랫 문자열 아레나(`Intern`) + `u32` 인덱스(R9 `-5.0%`) + R13 `PackedIndex` 플랫 역색인(관리 상주 메모리 **`-11.55% ~ -15.08%`** 추가 절감 및 `build_resident_snapshot` P50 **`-25.3% ~ -41.8%`** 단축), `64 MiB` 예산의 `17%–20%` |
| **바이너리 CSR 스냅샷 캐시(v0.8.0)** | 사이드카 `graph.csr.bin`, P50 `2,532,883 B`(79개 파일)~`19,898,464 B`(645개 파일) | 일회용 가속기: 세대 바인딩 헤더+SHA-256 트레일러, 순수 안전 검사 디코딩, SQLite 정본 및 불일치 시 폴백. 삭제해도 안전 |
| **멀티 저장소 LRU 메모리 가드레일** | **구 `90 MB`(실제 90000000바이트) 기준 `77.9 MiB` 과거 결과 · 현 기본 `64 MiB` 풀 LRU 축출** | 과거 결과(`64 MiB`에서 재측정하지 않음): 1,000개 파일 저장소 3개(총 3,000개 파일 / 180,000 심볼, 합계 `77.9 MiB`)를 구 `90 MB`(90000000바이트) 풀에서 계측했을 때 인프로세스 상주 CSR `search` P95 `1.46 µs`; 현 기본 `64 MiB` 풀(`RUSTGRAPH_RESIDENT_BUDGET_MB` `16..=512 MiB`)에서는 예산을 초과한 스냅샷을 LRU로 축출 |
| **전체 프로세스 피크 OS RSS** | 콜드 인덱싱 **`74–114 MiB`**(598개 파일 `112.3 MB`) · 영구 MCP **`~143–149 MiB`** | `colbym`(`2,099 MB`) 대비 **`14×–19×` 절감**, `CodeGraphContext`(`3,061 MB`) 대비 **`21×–27×` 절감** |

**디스크 저장소 경량화 메커니즘(`schema_version = 3`):**

- 이중 번들·생성 산출물 필터 + `.rustgraphignore`로 인덱싱 전 번들 노이즈 **`100%`** 차단.
- `PRAGMA auto_vacuum = INCREMENTAL` + `prune`으로 정리 후 DB 크기 **`-34.7%`** 회수.
- 컴팩트 worktree 슬롯(`cg_worktrees`: `w1`, `w2`, …) + 외부 콘텐츠 FTS5(`content='cg_symbols'`) + 콘텐츠리스 삭제 FTS5(`content='', contentless_delete=1`)로 스코프 간 문자열 중복 저장 제거.
- 12개 보조 `STRICT` 테이블의 `WITHOUT ROWID` 기본키 클러스터링 + 부분 인덱스 `idx_cg_symbols_body_hash`(`WHERE body_hash <> ''`)로 DB 크기 **`-6.9%` ~ `-8.0%`** 추가 절감(`Impact` P95도 `-20%` 단축).
- 안전한 다중 언어 표준 라이브러리 노이즈 가지치기: R8(Rust / Python / Go)이 다중 언어 픽스처 총 엣지를 **`-59.21%`**, DB 크기를 **`-13.76%`** 절감하고 자체 저장소 `calls` 해석률을 `47.51% -> 54.67%`로 향상시켰습니다. R12(`91772e6`)는 근거 기반 가지치기를 JS/TS Node(`node:*`/내장 모듈)와 Python 표준 라이브러리로 확장하고 Rust workspace 타입 별칭/열거형 변형 해석을 더해 `RustGraph` 자체 저장소 `calls` 해석률을 **`54.86%`**(`4,082 / 7,441`, 기존 해석 엣지 회귀 `0`)로 높였습니다([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)). v0.4.0(R17 `5d72341`, 74개 인덱싱 파일, direct Release A/B)은 **`55.18%`**(`4,716 / 8,547`, v0.3.0 대비 `54.94% -> 55.18%`)까지 추가로 도달합니다. R16(`e474aba`)은 `cg_wt_shares` + 불변 `s<N>` 슬롯으로 linked worktree 공유를 추가로 중복 제거합니다: 4-worktree DB `-51.1% ~ -53.0%`, `cg_edges` `-58.3% ~ -78.9%`, freelist `0` 페이지([r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)).

### 3. 토큰 절감 및 컨텍스트 압축(에이전트의 전체 파일 / 전체 Diff 무차별 읽기 대비)

실제 **553개 파일 다중 언어 모노레포**(약 13.9k 심볼 / 약 89.9k 엣지)에서 에이전트가 전체 파일·전체 Diff를 무차별 읽기하는 경우와 RustGraph 바운디드 응답을 디스크 기준 정확한 문자 수로 비교했습니다(토큰 환산 `3.5–4.0` 문자/토큰). **기준선 안내**: `-99.71%` 등의 절감률은 **에이전트가 42개 전체 소스 파일을 무차별 읽기하는 경우 대비**이며 수동 `ripgrep` 대비가 아닙니다.

| 워크플로 시나리오 | 에이전트 무차별 읽기 기준선(전체 파일 / Diff) | RustGraph 바운디드 출력 | 절감률(무차별 읽기 대비) | 호출당 추정 절감 토큰 |
|---|---:|---:|---:|---:|
| 핵심 기능 위치 파악(`context_pack` vs 42개 전체 파일 무차별 읽기) | 2,051,520자 | **6,046자** | **-99.71%** | **~511k–584k** |
| 수정 전 영향 범위·형제 탐색(`blast_siblings` vs 15개 전체 파일 무차별 읽기) | 477,208자 | **7,829자** | **-98.36%** | **~117k–134k** |
| 47개 파일 대형 PR 영향 평가(`impact_diff` vs 전체 Diff + 47개 전체 파일) | 5,418,714자 | **41,798자** | **-99.23%** | **~1.34M–1.54M** |
| 저장소 아키텍처 온보딩(`architecture_slice` vs 전체 모듈 파일) | 184,256자 | **5,900자** | **-96.80%** | **~45k–51k** |

소규모 **29개 파일 Rust 저장소**(약 890 심볼 / 약 6.5k 엣지)에서도 동일한 프리미티브가 전체 파일·전체 Diff 무차별 읽기 컨텍스트를 **`-99.42%`**(`context_pack`), **`-99.18%`**(`blast_siblings`), **`-91.53%`**(`impact_diff`), **`-42.98%`**(`architecture_slice`) 절감합니다.

**프로토콜 및 포맷 압축(JSON / 다중 호출 기준선 대비):**

- `review_brief`: **`12 KiB` 기본값**(`--budget 4096`이면 `<= 4 KB`) 하드 상한으로 프롬프트 토큰을 **`-82.4%`(`5.7×`)**(구 `<= 4 KB` 상한 기준 실측, v0.8.0 기본 예산 12 KiB) 절감하고, 단일 Git diff 실행으로 핫 응답 속도도 `-54.2%`(`2.19×`) 단축. v0.6.0에서 무저하 우선 절단 및 중복 `ContractConsumerUpdate` 집계(`poly400` 기준 `×13 refs`, `2 KB`에서도 P0 공개 API 파괴 및 미수정 직접 호출자 `100%` 보존) 추가.
- `context_pack_v3`: 신호 기반 정렬 + 제로 할당 `ByteCounter` 정밀 예산 맞춤으로 비압축 v2 / JSON 대비 프롬프트 토큰 **`-78.2%` ~ `-83.1%`** 절감, P50 지연 `-20.9%` 단축.
- 단일 Diff 인식 `context_pack(include_diff=true)`: 3개 그래프·Diff 도구 연쇄 호출 대비 바이트 **`-63.7%`**, P50 지연 **`-52.4%`** 추가 절감.
- **12개 전체 MCP 및 CLI 도구**의 컴팩트 `format: "markdown"`(v0.6.0부터 MCP 기본 Markdown, JSON은 `"format": "json"`): 듀얼 저장소 직접 Release A/B 11개 조회 도구 합산 **`-55.07%`** 절감(의미 보존 `99.86%`; 자체 저장소 `-56.2%` / `poly400` `-48.7%`; `rustgraph_read_evidence` `-82.0%` / `5.6×`).
- `read_evidence_fair`: 다중 파일 공정 슬라이싱으로 동일 바이트 예산 내 슬라이스 커버리지 **`9×`** 향상.

### 4. 정확도, 통제 회귀 픽스처 및 Worktree 안전성

- **실제 저장소 정적 `calls` 해석률 및 R12 안전한 표준 라이브러리 가지치기**: `RustGraph` 자체 3-crate Rust 저장소(v0.4.0, R17 `5d72341`, R12 `91772e6`는 안전한 표준 라이브러리 가지치기와 Rust workspace 별칭/변형 정밀도에 기여)에서 `calls` 엣지 정적 해석률은 **`55.18%`**(74개 인덱싱 파일, direct Release A/B `54.94% -> 55.18%`, `4,716 / 8,547`)이며, 나머지 약 `45%`(외부 crate, trait 객체/동적 디스패치, 매크로 확장, 미표기 클로저)는 꼬리 이름 추측 대신 의도적으로 미해석 상태로 남깁니다. R12의 공개 재현 픽스처([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs))는 import 근거 기반 Node(`node:*`/내장 모듈)·Python 표준 라이브러리 안전한 노이즈 가지치기(로컬 섀도잉, 상대 import, 와일드카드 네임스페이스 보존)와 Rust workspace 타입 별칭·열거형 튜플 변형 해석(근거 부재 시 어휘 폴백 0)을 검증합니다. R14([r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs))는 커스텀 `Result`/`Option` 래퍼 별칭과 분할 `impl` 리시버를 해석합니다(통제 재현율 `12/12`, 오탐 `0`). R15([r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs))는 크로스 crate 시그니처(`0% -> 100%`, 동일 crate `+0 B`)와 `.rmeta`/`build.rs` 감사를 커버하고, R17([r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs))은 위의 `type_ref`/`rpc_dispatch`/인라인 DDL 정밀도를 커버합니다.
- **6개 언어 35문항 골드 벤치마크(Go / TS / SQL / JS / Rust / Python)**: 기본 **`F1 = 0.8837`**(`29/35` 만점), `--lang` 필터 적용 시 **`F1 = 0.9548`**(재현율 **`97.94%`**, **`30/35` 만점**, SQL 제외 공통 32문항 **`0.9655`**) — `colbymchenry/codegraph`(`0.5281`), `codebase-memory-mcp`(`0.4904`), `CodeGraphContext`(`0.2987`)보다 **`+35.6` ~ `+58.5`%p** 앞섭니다.
- **통제 회귀 픽스처 — Wave 2 4개 언어 교차 파일 호출 및 `git mv` 리네임**: 공개 44케이스 고난도 Rust / TypeScript / Python / Go 회귀 픽스처([r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs): 임의 워크스페이스 구조, `pub use` 재내보내기, `#[path]`, `await`/`Promise<T>`, `tsconfig` paths, Python 타입·유니온 어노테이션, Go 다중 반환 `:=` 및 동일 패키지 교차 파일 호출·이종 패키지 격리)에서 재현율 **`54.5% -> 100.0%`**, 오탐 **`6 -> 0`** 달성. 공개 R11 리네임 픽스처([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs))에서 다중 행 `git mv` 모듈 리네임(단순 이동 및 상단 편집 동반 이동) 전체 파일 심볼·구 import 참조 재현율 **`0% -> 100%`** 달성.
- **통제 회귀 픽스처 — Diff 인식 `review_brief` 및 `public_api_guard`**: 단일 프로세스 `git cat-file --batch`로 인메모리 베이스라인을 자동 로드(최대 64개 파일, 비 Git·초기 커밋 전 환경 안전 폴백)해 `SignatureChanged` / `Deleted` / `Renamed` 탐지, 잔여 호출자·계약 소비자 추적, `base_files` 모드 `public_api_guard`를 제공하며, 공개 회귀 스위트([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs))에서 내부 호출자 `0`개여도 공개 export 삭제·시그니처 변경 **`0% -> 100%`** 탐지, 빈출 누락 버그 3유형 **`100%`** 재현율, 주석·공백 전용 변경 오탐 **`0`**, 기존 노이즈 유출 **`0%`** 달성.
- **통제 회귀 픽스처 — 의무 인식 최소 테스트 선택(`select_minimal_tests`)**: 3홉 역방향 호출 탐색(`direct_call > transitive_call > profile_coverage > test_import > module_or_stem`), 테스트 파일 import 친화도, R11 실제 Diff `impact_between` 의무(삭제된 호출자, 리네임된 import 참조자, 언어 간 `routes.ts -> client.ts -> client.test.ts` 계약 소비자)를 결합해 통제 Diff 의무 픽스처에서 의무 커버리지와 정밀 테스트 재현율을 **`0% -> 100%`**로 높입니다.
- **엄격한 Git worktree 격리 및 무쓰기 안전성**: linked worktree는 `cg_worktrees` 컴팩트 슬롯을 통해 베이스 스코프에 오버레이되며 삭제 툼스톤은 해당 worktree에만 국한되어 교차 worktree·교차 프로젝트 오염이 발생하지 않습니다. 읽기 전용 Hook은 `t3_strict_ro`(실제 SQLite `SHARED` 락, `immutable=1` 미사용), macOS 단일 시스템콜 `O_NOFOLLOW_ANY`, fail-closed 20바이트 WAL 헤더 가드를 사용하며 `open_readonly_offline + project_skeleton`이 `0.205 ms` P50 / `0.389 ms` P95로 `< 5 ms` 예산을 크게 밑돕니다. R16(`e474aba`) 공유는 4-worktree 픽스처에서 `Store == Resident` 완전 일치를 유지하면서 DB를 `-51.1% ~ -53.0%` 축소합니다([r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)). 나아가 v0.5.0(R18 `029958d`, [r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs))은 `cg_wt_shares = 1,080` 활성 AS1–AS3b 시나리오에서 linked-worktree 증분 P50을 `-22.72% ~ -34.97%` 단축하고(`freelist_count = 0`), 동일 세대 헬스 쿼리를 무쓰기 캐싱합니다(`large_1200`에서 `bloat_signals` `268.10×`, `detect_cycles` `136.30×`, `Store == Resident`, 엄격한 무쓰기).
- **투명한 적용 범위(구조적 검색 vs 개념적 의미 검색)**: 어휘·구조 기반 FTS5는 심볼·식별자 질의에서 파일 수준 Hit@5 **`100%`**를 달성하지만 순수 개념적·다국어 의미 질의는 설계상 FTS5 범위를 벗어납니다. RustGraph는 기본적으로 순수 어휘·구조 검색을 유지하며, 내장 모델 가중치나 외부 추론 의존성은 전혀 없습니다.

버전별 실측 비교 표와 스키마 안내는 [CHANGELOG.md](CHANGELOG.md)에, 릴리스 게이트와 버전 계약은 [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md)에 있습니다.

### 5. v0.10.0 대 v0.9.0 실측 개선(동일 머신 3버전 A/B)

동일 머신 직렬 교대 3버전 A/B(`v0.7.0` / `v0.9.0` / R31 `712185d`, `4a010a4`에서 확정). 익명화 코퍼스: `Small-Rust`, `Large-RustTS`(linked worktree `P1a-wt` 포함), `Large-Polyglot`, `Corpus503`(모두 `schema_version = 3`). 모든 원본 샘플 보존 및 느린 값 필터링 없음, P50/P95는 최근접 순위.

| 워크로드 | v0.9.0 | v0.10.0 | 순 개선 |
|---|---:|---:|---|
| `hook-mixed`(`Large-RustTS` linked wt, n=25) | P50 `59.475` / P95 `61.215 ms` | P50 `7.678` / P95 `8.294 ms` | `-87.1%` / `7.75×`(`v0.7.0` 대비 `5.97×`). 바이트 동일 |
| `impact(depth=3)` Store RO(CSR 삭제, n=10) | `hot_sym_1` `293.258 / 300.908`, `hot_sym_2` `296.123 / 310.531 ms` | `238.711 / 247.721`, `239.475 / 251.941 ms` | P95 `-17.68%` / `-18.87%`(P50 `-18.60%` / `-19.13%`). 바이트 동일 |
| 단일 파일 증분 `index` P50(n=10) | RustTS `419.909`, Polyglot `320.135`, `P1a-wt` `627.568`, Small `153.188 ms` | `276.969`, `212.560`, `453.425`, `139.002 ms` | `-34.0%` / `-33.6%` / `-27.8%` / `-9.3%` |
| P4 상주 MCP `edit → search`(n=12) | 주석 `427.558`(P95 `440.965`), `pub fn` `1,370.574 ms` | `258.347`(P95 `264.692`), `1,297.670 ms` | 주석 `-39.6%`. 추가 `pub fn` `-5.3%` |
| 4단어 일괄 검색 P50(n=10) | RustTS `220.658`, Small `37.547`, Polyglot `140.308 ms` | `181.807`, `34.917`, `132.558 ms` | `-17.6%`(`v0.7.0` 대비 `9.49×`) / `-7.0%` / `-5.5%`. 4단어 전량 적중 |
| 콜드 인덱싱 P50(n=3) | RustTS `3,628.271`, Polyglot `1,389.292`, Small `370.552 ms` | `3,514.593`, `1,378.895`, `373.920 ms` | `-3.1%`(`v0.7.0` 대비 `-30.7%`) / `-0.75%` / `+0.91%`(공개) |
| 콜드 RO MCP 첫 쿼리 + RSS(n=10) | `Large-RustTS` `25.333 ms`(RSS `46.375 MiB`) | `24.962 ms`(RSS `46.516 MiB` / max `48.578 MiB`) | `-1.46%`(`<= 35 ms`, 후퇴 없음) |
| `hook-bare` 실측 시간(n=25) | Small `5.669`, RustTS `5.969 ms` | Small `5.464`(P95 `6.085`), RustTS `5.843 ms`(P95 `6.604 ms`) | `P95(bare)-P95(ver)` = `0.737 ms` / `1.346 ms` |
| 가드레일 및 등가성 검증 | `Corpus503` 8 KB 체인 `40/40` | `706/706` 테스트, `13/13` 계약, L2a 엣지 차이 `0`, `Store == Resident` `0`, `40/40`, RO `34/34` | 4개 그룹 의미 차이 `0`. 쓰기 `0` |

메커니즘: L1 지연 재바인딩(`store/scope.rs`, `query.rs`, `context.rs`), L2 칼 1/3 CSR·PageRank 가속(`resident/csr.rs`, `store/rank.rs`), 칼 2 `RustGraph::open_or_sync_with_pool` 기반 P4 무재읽기 핸드오프 및 L2a 지연 해석 인덱스(`store/resolve.rs`), 공개 `.t3/` 헌장·`.agents/skills/`·G2 전체 접미사 스캔(`253973b`). 공개: (1) `.t3/goals.json` 장기 목표 3개(`220 / 180 / 250 ms`)는 현재 `277.0 / 212.6 / 258.3 ms`(`v0.9.0` 대비 `-33.6%–-39.6%`, 잔여분은 단일 빌더 `csr::load`와 원자적 영속화), (2) CLI `hook-bare` 실측 시간 `5.46–5.84 ms`에는 macOS 프로세스 생성·종료 하한 `~4.3–4.8 ms`가 포함됨(Rust `main` `~1.02 ms`, OS 상수 미차감), (3) linked worktree `P1a-wt`의 `cg_pagerank`에 1-ULP IEEE-754 f64 합산 순서 미세 차이 `1.355e-20`(대 `v0.9.0`, `1.735e-18` 대 cold)가 있으며 `fan_in`과 `community_id` 차이는 `0`. `t3-rustgraph`는 `0.1.0` ABI 유지, `schema_version = 3`, MCP 도구 12개, 신규 `unsafe` `0`개이며 기존 DB는 마이그레이션·쓰기 없이 읽기 전용으로 열립니다. 전체 표는 [CHANGELOG.md](CHANGELOG.md)를 참조하세요.

## 워크스페이스 및 스토리지

- `crates/t3-core` — 100% Safe 핵심 프리미티브(`SafePathGuard`, `FlockGuard`, `VerifiedProjectIdentity`, `WorktreeContext`, `ro_vfs`, `sha256_hex`, `T3Error` / `T3Result`), `unsafe` 제로.
- `crates/t3-rustgraph` — 코드 그래프 엔진: Tree-sitter 추출, SQLite 스토리지, 쿼리 및 컨텍스트 API.
- `crates/rustgraph-mcp` — `rustgraph` 바이너리: CLI 및 stdio MCP 서버.

스토리지는 `STRICT` SQLite 테이블(보조 12개 테이블 `WITHOUT ROWID`), `DELETE` 저널, 증분 vacuum, `cg_worktrees` 컴팩트 슬롯, FTS5 전문 검색을 사용합니다. SQLite를 직접 읽는 하위 도구는 [CHANGELOG.md](CHANGELOG.md)의 슬롯 해석, `WITHOUT ROWID` 및 `rowid` 조인 가이드를 참고하세요.

## 문서

- [CHANGELOG.md](CHANGELOG.md) — 릴리스 노트, 버전별 실측 비교 및 스키마 안내.
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — 릴리스 게이트 및 버전 계약.

## 라이선스

MIT License 하에 배포됩니다. 자세한 내용은 [LICENSE](LICENSE)를 참고하세요.
