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

[English](README.md) | [简体中文](README.zh-CN.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | **Español**

Motor de grafo de código y servidor MCP en un único binario Rust 100% seguro, diseñado para búsqueda ultrarrápida de símbolos, trazado de llamadas, análisis de impacto, selección precisa de pruebas y paquetes de contexto acotados para agentes. Cero red, cero telemetría y aislamiento estricto de overlays en `worktrees` de Git.

## Puntos destacados

- **v0.10.0: rebindings perezosos L1, aceleración CSR/PageRank, traspaso sin relectura P4, índice de resolución perezoso L2a y carta pública de ingeniería**: `hook-mixed` baja `59.48 -> 7.68 ms` (`-87.1%` / `7.75×` frente a `v0.9.0`), el P95 de `impact(depth=3)` Store RO baja `-17.7% / -18.9%`, el incremental de un archivo baja `-34.0% / -33.6% / -27.8% / -9.3%`, `edit → search` de comentario en MCP persistente P4 baja `427.6 -> 258.3 ms` (`-39.6%`) y la búsqueda por lotes de cuatro términos baja `-17.6%` (`Large-RustTS`). Añade la carta pública `.t3/`, skills y escaneo G2 de sufijo completo; divulga con transparencia el margen pendiente en 3 metas de `.t3/goals.json` (`277.0 / 212.6 / 258.3 ms` frente a `220 / 180 / 250 ms`) y el suelo de arranque/cierre de macOS en `hook-bare` (`~4.3–4.8 ms`). Tabla completa en la sección 5.

- **v0.9.0: escrituras de símbolos con INSERT simple primero, omisión de escaneos de declaración imposibles en JS/TS y programación de análisis adelantada**: las filas de `cg_symbols` prueban primero `INSERT` simple y solo recurren a `INSERT OR REPLACE` ante conflicto de unicidad (índices y claves foráneas intactos; bucle de escritura controlado `825.1 -> 119.8 ms`). Indexado en frío P50 en los tres repositorios frente a v0.8.1: Large-RustTS `-25.44%` (`4746.014 -> 3538.747 ms`, P95 `-34.43%`), Large-Polyglot `-16.18%` (`1622.075 -> 1359.704 ms`), Small-Rust `-9.04%` (`350.873 -> 319.167 ms`). El hook desnudo en el worktree vinculado mejora de `25.056 -> 5.267 ms` (`4.76×`, `-78.98%`) pero sigue por encima de `5 ms`; el incremental de un archivo en Large-RustTS retrocede `+0.716 ms` (`+0.16%`), divulgado. La tabla completa está en [CHANGELOG.md](CHANGELOG.md) (sección v0.9.0).

- **v0.8.1: cadena de evidencia con presupuesto ajustado restaurada y eliminación del escaneo completo en fallos de un solo identificador ASCII**: Los anclajes exactos por identificador se reparten en round-robin siguiendo el orden de los identificadores y `fit()` preserva las referencias de evidencia con presupuestos compactos, lo que restaura la cadena `context_pack_v3 -> read_evidence` con `8,000 B`. Un identificador ASCII único se resuelve con SQL exacto, FTS5 y FTS5 por tokens divididos y después omite el escaneo completo en caso de fallo, por lo que pueden perderse resultados alcanzables solo por subcadenas internas, solo en comentarios o cruzando campos (las consultas no ASCII, de varias palabras y de rutas mantienen la búsqueda híbrida). Las contrapartidas medidas se divulgan en la sección v0.8.1 de [CHANGELOG.md](CHANGELOG.md).

- **v0.8.0 (R21–R29): indexación en frío acelerada, caché binaria de instantáneas CSR, evidencia literal/de cuerpo y búsqueda por lotes**: P50 de `index` en frío `-43.8%` en un repositorio Rust de 79 archivos (`602.38 -> 338.24 ms`) y `-41.3%` en uno políglota de 455 archivos (`3036.1 -> 1783.0 ms`). El `worktree` vinculado Rust+TS de 645 archivos se divulga honestamente con P50 `+3.3%` de tiempo / P95 `-14.8%` de tiempo, sin atribuir estrictamente a un único cambio. Una búsqueda por lotes (hasta 8 consultas en una instantánea compartida) sustituye cuatro lanzamientos de proceso: P50 de cuatro términos `1690.7 -> 307.77 ms` (`5.49×`, media `1671.90 -> 306.48 ms`) en el repositorio grande. `context-pack`/`review-brief` ahora incluyen en línea hasta cuatro cuerpos por defecto (desactívalos con `--no-snippets` / `"inline_snippets": false`; presupuesto por defecto de `review-brief`: `12 KiB`, `--budget 4096` para `<= 4 KB`), `read-evidence` usa por defecto `16 KiB` por fragmento y `32 KiB` en total, `search --context 0..10` añade ventanas de ±N líneas (automático ±5 en resultados de baja dispersión, `--context 0` lo desactiva) y la evidencia Markdown se numera por línea (`{n}|`). La instantánea residente gana un archivo lateral CSR binario desechable ligado a la generación (`graph.csr.bin`, decodificación pura y segura con comprobaciones; SQLite sigue siendo la fuente autoritativa y el respaldo ante cualquier discrepancia: solo las consultas internas a la instantánea sobre el pool de cadenas y registros `u32` son copia cero, no la decodificación del archivo). `RUSTGRAPH_RESIDENT_BUDGET_MB` ajusta el pool residente gestionado (por defecto `64 MiB`, limitado a `16..=512 MiB`; bytes gestionados, no un límite estricto de RSS del proceso).

- **Indexado rápido y niveles de latencia estrictamente separados (comparación equivalente apples-to-apples)**: `0.93 s` de indexado en frío en un monorepo de 598 archivos frente a `15.31 s` (`colbymchenry/codegraph`), `3.29 s` (`codebase-memory-mcp`) y `263.8 s` (`CodeGraphContext`); `31–66 ms` de sincronización incremental de un archivo frente a `726–3,532 ms` (`242.4 s` en `CodeGraphContext`); `5–13 ms` en no-op. La latencia se reporta estrictamente por nivel: **`4.63–36.2 µs` para búsquedas en tabla CSR residente en proceso (no CLI de proceso frío)**, `0.26–0.30 ms` P50 en MCP stdio persistente, `9.5–22.0 ms` P50 en subproceso CLI en frío (mismo modelo que herramientas CLI externas), `3.47 ms` P50 en arranque en frío MCP y `0.20–0.24 ms` P50 en apertura de hook de solo lectura sin escrituras.
- **Huella mínima en binario, disco y RAM (comparación equivalente apples-to-apples)**: Único binario Rust de `~30 MiB` para los 15 lenguajes (`~10 MiB` para los 6 lenguajes núcleo recortando features de `t3-rustgraph`) frente a `209–336 MB` en alternativas con Node/Python/daemons (`7×–11×` menor, sin Node.js, Python, Docker ni motores LLM/embeddings locales). Sobre el mismo repositorio de 598 archivos, el índice SQLite ocupa `35.4 MB` (`31–50 MiB` en repos de 436–598 archivos) frente a `124.5–256.9 MB` (`3.5×–7.3×` menor) y el pico RSS de indexado en frío es `112.3 MB` (rango `74–114 MiB`; snapshot CSR residente `11.0–12.6 MiB` con R13 `PackedIndex` reduciendo `build_resident_snapshot` en `-25.3% ~ -41.8%` y la RAM residente gestionada en `-11.55% ~ -15.08%`, MCP persistente `~143–149 MiB`) frente a `2,099–3,061 MB` (`14×–27×` menos RAM), con tope estricto LRU multi-repositorio de `64 MiB` por defecto (`RUSTGRAPH_RESIDENT_BUDGET_MB` `16..=512 MiB`).
- **Contexto acotado para agentes y compresión de formato (frente a lectura ciega de archivos / diffs completos)**: Reduce la lectura ciega de archivos y diffs completos entre `-78%` y `-99.7%` (p. ej., `-99.71%` **frente a un agente que lee a ciegas 42 archivos fuente completos**, no frente a `ripgrep` manual), mediante paquetes acotados ordenados por grafo (`context_pack`, `blast_siblings`, `impact_diff`, `review_brief` (`12 KiB` por defecto)) y **en v0.6.0 (R19 `345a38f`) Markdown compacto por defecto en las 12 herramientas MCP** (`-55.07%` de carga útil y tokens estimados combinados en 11 herramientas de consulta en A/B directo Release frente a `v0.5.0`: `-56.2%` en repo propio / `-48.7%` en `poly400` de 400 archivos, retención semántica del `99.86%`; pasa `"format": "json"` para JSON estructurado; CLI `status`/`index`/`hook` mantienen JSON por defecto por compatibilidad con scripts), `read_evidence` en vivo sin fricción (omitiendo `fileSha`, atajo `"path:start-end"` y nuevo subcomando CLI `rustgraph read-evidence`), alias tolerantes de parámetros MCP (`0/10 -> 10/10` aceptados manteniendo rechazo del `100%` para `projectRoot` fuera del espacio de trabajo) y truncado prioritario sin degradación en `review_brief` (`12 KiB` por defecto) + agregación de `ContractConsumerUpdate` duplicados (`×13 refs`, conservando el `100%` de APIs P0 rotas y llamadores directos no modificados incluso en `2 KB`). Una sola llamada `context_pack(include_diff=true)` recorta otro `-63.7%` de bytes y `-52.4%` de latencia P50 frente a cadenas de 3 herramientas, aplanando picos de tokens y ráfagas de llamadas.
- **Análisis estático en 15 lenguajes, tasa real de resolución y suites de regresión reproducibles**: Extracción Tree-sitter para 15 lenguajes (Rust, TypeScript/TSX, JavaScript, Python, Go, SQL, Shell, Swift, C, C++, PowerShell, Java, Kotlin, Objective-C y Zig) más DDL SQL determinista (8 combinaciones opcionales de features, por defecto `lang-all`). En el propio repositorio Rust de 3 crates de `RustGraph` (v0.4.0, R17 `5d72341`, A/B directo con binarios Release), la tasa de resolución estática de aristas `calls` es **`55.18%`** (74 archivos indexados, A/B directo `54.94% -> 55.18%`, `4,716 / 8,547`) con poda segura de stdlib en Rust/JS/TS/Python/Go; F1 `0.8837` sin filtro / `0.9548` con `--lang` (`97.94%` de recall) en el benchmark oro de 35 tareas y 6 lenguajes. En las suites públicas de regresión controlada del repositorio: `100.0%` de recall / `0` FP en Wave 2 de 44 casos entre archivos ([r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)), líneas base en memoria `git cat-file --batch` con `public_api_guard` (`0% -> 100%`) y renombrados `git mv` completos (`0% -> 100%`) más `0` FP en cambios solo de comentarios ([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)), poda segura de stdlib Node/Python y precisión de alias/variantes en workspaces Rust ([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)), y `select_minimal_tests` de 3 saltos consciente de obligaciones (`0% -> 100%` en suite controlada). En el A/B directo con binarios Release de v0.4.0 (repo real, snapshot fijo `5d72341`, 74 archivos indexados), `type_ref` alcanza el `87.69%` (`62.30% -> 87.69%`), `sql_table` el `89.70%` (DDL `CREATE TABLE/VIEW` en línea, `0` símbolos falsos) y la resolución de grafo completo el `64.54%` (`52.80% -> 64.54%`). Por separado, en la suite controlada de regresión entre lenguajes ([r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)), las acciones `rpc_dispatch` de 2–3 segmentos se enlazan `7/7` (`100%`, `0` auto-bucles, `0` FP).
  - Suite R14 de precisión de alias envoltorio personalizados de `Result`/`Option` y receptores `impl` divididos: [r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs)
  - Suite R15 de firmas entre crates y auditoría estática `.rmeta`/`build.rs`: [r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs)
  - Suite R16 de deduplicación multi-worktree y slimming de `cg_edges`: [r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)
  - Suite R17 de precisión `type_ref`/`rpc_dispatch`/SQL en línea: [r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)
  - Suite R18 de caché perezosa de salud, aceleración incremental de linked-worktree y alias entre crates / `callers()` priorizando producción: [r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)
  - Suite R19 de formateadores Markdown compactos en núcleo, `read_evidence` en vivo, argumentos MCP tolerantes y `review_brief` sin degradación: [r19_core_markdown_and_ergonomics.rs](crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs)
  - Suite R20 de indexación de campos struct/interface/enum en 4 lenguajes, rastreo de campos guarda, referencias de valor Rust/JS/ESM y llamadas multilínea, `select_tests` mejorado y decaimiento `1/N` en `cochange_peers`: [r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)
- **Rust 100% seguro y aislamiento estricto de `worktrees` de Git**: `#![forbid(unsafe_code)]` en `rustgraph-mcp` y `t3-core`; SQLite `STRICT` (`schema_version = 3`, 12 tablas auxiliares `WITHOUT ROWID`, journal `DELETE` sin residuos `-wal`/`-shm`, `auto_vacuum = INCREMENTAL`); VFS de solo lectura sin escrituras (`t3_strict_ro`) con protección fail-closed de cabecera WAL; los `worktrees` enlazados se superponen sobre el ámbito base sin filtraciones cruzadas. La deduplicación multi-worktree de v0.4.0 (R16 `e474aba`) reduce las BD de 4 worktrees un `-51.1% ~ -53.0%` (`cg_edges` `-58.3% ~ -78.9%`, `0` páginas freelist, snapshot Resident de `wt4` `-37.5%`) con `cg_wt_shares` + ranuras inmutables `s<N>` y paridad `Store == Resident`; R14 (`0d7a18c`) resuelve alias envoltorio personalizados de `Result`/`Option` y receptores `impl` divididos, y R15 (`1c5b159`) añade firmas de callee de una sola línea entre crates (`0% -> 100%` en `context_pack_v3` y `review_brief` (`12 KiB` por defecto)) más auditorías estáticas de fan-out `.rmeta` / `build.rs`. En medición A/B directa con binarios Release (overlay 4-worktree multilenguaje de 400 archivos, N=20 alternando, `v0.3.0` frente a `v0.4.0`): `graph.sqlite` se reduce un `-21.54%` (`10.14 -> 7.95 MiB`, `cg_symbols -43.68%`, `cg_files -44.20%`, sin pérdida de cobertura y `+133` aristas por vista) y las consultas calientes quedan en paridad dentro del ruido (delta Mean absoluto `<= 2.02%`; contrapartida: indexado incremental de un archivo en `wt3` P50 `+41.6%`). Sobre ese diseño deduplicado, **v0.5.0 (R18 `029958d`, A/B directo con Release frente a `v0.4.0`)** acelera el indexado incremental de un archivo en `wt3` en todos los escenarios con ranuras `s1` activas (`cg_wt_shares = 1,080`, 417 archivos/vista) entre **`-22.72%` y `-34.97%`** (`AS1 124.04 -> 80.66 ms` / `1.54×`, `AS2 -25.63%`, `AS3a -28.15%`, `AS3b -22.72%`, `freelist_count = 0`, cero pérdida de cobertura), acelera las consultas de salud de la misma generación en `large_1200` (1,200 archivos / 997 `module_deps`) **`268.10×`** (`bloat_signals` `1,083.7 -> 4.042 µs`) y **`136.30×`** (`detect_cycles` `522.6 -> 3.834 µs`; Resident caliente `0.542 / 0.125 µs`, `Store == Resident`, cero escrituras estricto; contrapartidas honestas: primera llamada fría `430 / 385 µs`, `managed_bytes +0.29%–0.36%`, piso de 4 aristas `1.90×`), y eleva el recall de producción de `callers("review_brief", 1, 15)` de **`0% -> 100%`** (`tools.rs:557` Rank #1; repo propio `calls +4` / `ALL +8` al `64.56%`, indexado en frío P50 `-3.21%` con 1 valor atípico P95 de `519.96 ms`, RO hook `60/60` cero escrituras).

## Límites de ingeniería: Tree-sitter vs. LSP (qué resuelve y qué decide no adivinar)

**RustGraph es un motor de resolución heurística estática basado en AST de Tree-sitter + importaciones/receptores/hechos de tipo — no es un compilador completo ni un servidor LSP (`rust-analyzer`, `tsc`, `gopls`).** Exponer este límite con transparencia es una decisión de diseño deliberada:

- **Tasa real de resolución estática en repositorio real primero (`55.18%`)**: En el propio repositorio Rust de 3 crates de `RustGraph` (medición v0.4.0, R17 `5d72341`; A/B directo con binarios Release), la tasa de resolución estática de aristas `calls` es **`55.18%`** (74 archivos indexados, `4,716 / 8,547`; la medición histórica de R12 `91772e6` fue `54.86%` = `4,082 / 7,441`). El `~45%` restante corresponde a crates externos de terceros, despacho dinámico / objetos trait, expansión de macros o clausuras sin anotación de tipo. **Principio de diseño: RustGraph prefiere dejar una arista sin resolver antes que adivinar por nombre final y fabricar llamadores falsos.** En R12 (`91772e6`), la poda segura de ruido de stdlib de Node (`node:*` / módulos integrados) y Python también preserva estrictamente las variables locales sombreadas, importaciones relativas y espacios de nombres comodín, mientras que los alias de tipo y variantes tupla de enums en workspaces Rust rechazan cualquier respaldo léxico cuando falta evidencia de tipo o importación. En v0.4.0 (R17 `5d72341`), la resolución de grafo completo sube al `64.54%` (`52.80% -> 64.54%`, `+11.74 pp`) con paridad del `hook` de solo lectura por CLI (N=30 P50 `3.66 ms -> 3.77 ms`, cero escrituras estricto; Hook RO en proceso P50 `58.9 µs` / P95 `68.7 µs`) y una contrapartida honesta en el indexado en frío (N=10 P50 `296.15 ms -> 363.54 ms`, `+22.8%`, por el desempaquetado adicional de aristas compuestas).
- **Distinción clara entre «suites de regresión controlada» y «cualquier código de producción real»**: Toda cifra de `100.0%` de recall o `0` falsos positivos citada en este README corresponde a **suites de regresión controlada públicas y reproducibles dentro del repositorio**, y en ningún caso insinúa `100%` de recall global ni `0` falsos positivos absolutos sobre cualquier base de código real arbitraria:
  - Suite Wave 2 de 44 casos de llamadas entre archivos en 4 lenguajes: [r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)
  - Suite R11 de renombrados completos `git mv` y `public_api_guard`: [r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)
  - Suite R12 de poda segura de stdlib Node/Python y precisión de alias/variantes en workspaces Rust: [r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)
- **Relación complementaria con compiladores y LSP**:

| Qué resuelve RustGraph | Qué decide no adivinar RustGraph (delegado al compilador / LSP) |
|---|---|
| Indexado multilenguaje en milisegundos en 15 lenguajes sin paso de compilación ni calentamiento | Inferencia de tipos completa a través de crates externos, paquetes de terceros o restricciones genéricas/trait complejas |
| Aislamiento estricto de overlays en `worktrees` enlazados de Git y hooks de solo lectura `< 5 ms` sin escrituras | Expansión de macros procedimentales/declarativas y generación de código en compilación |
| Grafos de llamadas/impacto guiados por imports, re-exports, alias y receptores, paquetes de contexto acotados, `review_brief` (`12 KiB` por defecto) consciente del diff y pistas de pruebas mínimas | Destinos de despacho dinámico / reflexión en tiempo de ejecución, adivinación por nombre final entre módulos ajenos o sustituir `cargo check` / `tsc` / `go vet` / LSP para verificar corrección de compilación |

Usa RustGraph cuando necesites grafos multilenguaje/worktree en milisegundos, superficie de dependencias y contexto acotado para agentes; mantén siempre `cargo check` / `tsc` / `go vet` / tu LSP como fuente de verdad para la verificación de tipos en compilación.

## Impacto medido en todo el ciclo de vida del proyecto

Programar con IA en proyectos reales no es una búsqueda aislada, sino un ciclo continuo de 5 etapas: explorar, extraer, codificar, probar/compilar y revisar/desplegar. RustGraph opera de extremo a extremo como un único binario local sin red:

```mermaid
flowchart LR
    RG["Binario local rustgraph (Cero red · Cero telemetría)"]
    S1["1. Explorar · skeleton & context_pack (-99.71% vs. 42 archivos)"]
    S2["2. Extraer · context_pack_v3 & read_evidence (-82.0% vs. JSON)"]
    S3["3. Codificar · blast_siblings & llamadas entre archivos (suite 44 casos 100%)"]
    S4["4. Probar y compilar · select_minimal_tests (suite R11 0% → 100%)"]
    S5["5. Revisar y desplegar · review_brief ≤ 12 KiB por defecto & API guard"]
    RG --> S1
    S1 --> S2
    S2 --> S3
    S3 --> S4
    S4 --> S5
    S5 -.-> S1
```

### Protección de cuotas de IA y reducción del riesgo de límites de tasa y restricciones de cuenta

En repositorios medianos y grandes, un agente de código sin grafo estructural suele recurrir a la lectura ciega: cargar **15–42 archivos completos** y diffs de varios megabytes (**`500K–5.4M` caracteres** en un solo turno) mientras dispara ráfagas repetitivas de `grep` y `read_file`. Ese patrón agota rápidamente las cuotas de 5 horas o diarias, dispara con frecuencia los **límites de tasa TPM / RPM** del proveedor y eleva el riesgo de que los picos anómalos de tráfico automatizado de alta frecuencia activen alertas o restricciones en la cuenta de suscripción.

RustGraph resuelve esta **causa raíz de ingeniería** directamente en tu máquina — **100% local, cero red, cero telemetría**:

- Comprime la lectura ciega de archivos y diffs completos entre **`-78%` y `-99.7%`** (p. ej., `-99.71%` frente a un agente que lee a ciegas 42 archivos fuente completos, no frente a `ripgrep` manual), manteniendo cada turno dentro de presupuestos estrictos de bytes ordenados por grafo.
- Condensa cadenas de 3 o más consultas de grafo y diff en una única llamada `context_pack(include_diff=true)` (**`-63.7%`** menos bytes y **`-52.4%`** menos latencia P50 frente a una cadena de 3 herramientas).
- Aplana de raíz los picos de tokens y las tormentas de llamadas a herramientas para que los flujos intensivos de desarrollo asistido por IA operen de forma sostenible en franjas de cuota sanas, eficientes y de bajo riesgo.

### Comparativa medida por etapa del ciclo de vida (flujos reales y suites públicas)

| Etapa | Primitivas de RustGraph | Mejora medida en flujos reales y suites de regresión públicas |
|---|---|---|
| **1. Exploración (`Explore`)** | `skeleton` + `context_pack` | La localización de lógica núcleo en un repositorio de 553 archivos baja de **`2,051K → 6.0K` caracteres** (**`-99.71%`** frente a un agente leyendo a ciegas 42 archivos completos, no frente a `ripgrep` manual; ahorra `~511k–584k` tokens/llamada); la exploración de arquitectura se reduce **`-96.80%`**; el benchmark oro de 6 lenguajes y 35 tareas alcanza F1 **`0.9548`** (`--lang`, recall **`97.94%`**; sin filtro **`0.8837`**); ruido de bundles/minificados eliminado al **`100%`**. |
| **2. Extracción precisa (`Extract`)** | `context_pack_v3` + `read_evidence` | `context_pack_v3` recorta otro **`-78.2%` a `-83.1%`** sobre v2/JSON; v0.6.0 (R19 `345a38f`) cambia las 12 herramientas MCP a Markdown compacto por defecto (**`-55.07%`** de carga útil y tokens estimados en 11 herramientas en A/B directo Release dual-repo, **`99.86%`** de retención semántica; `read_evidence` `-82.0%` / `5.6×` frente a JSON, atajo en vivo `"path:start-end"` sin `fileSha`, `read_evidence_fair` **`9×`** de cobertura multi-archivo); un único `context_pack(include_diff=true)` ahorra **`-63.7%`** en bytes y **`-52.4%`** en latencia P50 frente a encadenar 3 herramientas. v0.8.0: `search` por lotes (hasta 8 consultas, una instantánea), valores por defecto de `read_evidence` `16 KiB`/`32 KiB`, evidencia numerada `{n}\|` por línea. v0.8.1: anclajes exactos/referencias restaurados con presupuesto ajustado (`0/40 -> 40/40` rondas válidas, `160/160` lecturas correctas); un fallo de un solo ASCII omite el escaneo completo con SQL exacto/FTS5/FTS5 por tokens divididos (pueden perderse resultados solo por subcadena interna/comentario/cruce de campos). v0.9.0: escrituras con INSERT simple (`825.1 -> 119.8 ms` en experimento controlado), omisión de escaneos imposibles en JS/TS y programación adelantada reducen el P50 en frío de Large-RustTS en `-25.44%` (hook desnudo vinculado `25.056 -> 5.267 ms`, aún sobre `5 ms`). v0.10.0: rebindings perezosos L1, aceleración CSR/PageRank L2 + traspaso sin relectura P4 e índice perezoso L2a recortan `hook-mixed` `-87.1%` (`7.75×`), el incremental `-34.0% / -33.6% / -27.8% / -9.3%` y `edit → search` de comentario P4 `-39.6%`. |
| **3. Codificación segura (`Code`)** | `blast_siblings` + grafo de llamadas y renombrados | El análisis previo de radio de impacto y funciones hermanas ahorra **`-98.36%`** de caracteres (frente a leer a ciegas 15 archivos completos); en el propio repo Rust de `RustGraph`, la resolución estática de `calls` es **`55.18%`** (74 archivos indexados, v0.4.0 R17 `5d72341` A/B directo `54.94% -> 55.18%`, `4,716 / 8,547`) porque no se adivinan aristas externas/dinámicas/macros. En suites públicas de regresión controlada: Wave 2 (4 lenguajes, 44 casos) pasa de **`54.5% → 100.0%`** de recall (FP **`6 → 0`**, [r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)), los renombrados multilínea `git mv` alcanzan **`0% → 100%`** ([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)) y R12 verifica la poda segura de stdlib Node/Python y la precisión de alias/variantes en Rust ([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)). El A/B directo de R17 con el repo real (74 archivos indexados) eleva además `type_ref` al `87.69%`, `sql_table` al `89.70%` (DDL `CREATE TABLE/VIEW` en línea, `0` símbolos falsos) y la resolución de grafo completo al `64.54%`. Por separado, la suite controlada entre lenguajes ([r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)) enlaza las acciones por segmentos `rpc_dispatch` a `7/7` (`100%`, `0` auto-bucles, `0` FP). v0.5.0 (R18 `029958d`, [r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)) resuelve además re-exportaciones entre crates Rust `{self as alias}` / `::` (`calls +4` / `ALL +8`, `64.51% -> 64.56%`) y ordena `callers()` priorizando producción por profundidad antes de truncar (recall de producción de `callers("review_brief", 1, 15)` `0% -> 100%`, `tools.rs:557` Rank #1). v0.7.0 (R20 `c5b69c0`, [r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)) añade indexación de campos struct/interface/enum en 4 lenguajes (`0/6 -> 6/6`, campo guarda entre crates `0 -> 1`, `0 FP` en nombres cortos), referencias de valor Rust/JS/ESM e `await import('./x')` estático (`1/13 -> 13/13`, `0 FP`), y preservación completa de `callers` multilínea en la misma función (`1/3 -> 3/3`, `:14,15,16` compacto), elevando la resolución del repo propio del `64.36% -> 67.89%` (`+1,700` aristas resueltas; contrapartida honesta: indexado en frío P50 `+41.42%`, BD `+13.47%`). v0.8.0: los literales también se resuelven dentro de los cuerpos vía AST, orden producción-primero y diversidad entre archivos. |
| **4. Pruebas selectivas y compilación (`Test & Build`)** | `select_minimal_tests` + obligaciones diff R11 | Combina recorrido inverso de 3 saltos + afinidad de importaciones de prueba + obligaciones reales `impact_between` de R11 (llamadores eliminados, importadores tras renombrado y consumidores de contrato entre lenguajes `routes.ts -> client.ts -> client.test.ts`), elevando en la suite controlada de obligaciones diff R11 la cobertura y el recall de pruebas selectivas de **`0% → 100%`**. v0.7.0 (R20 `c5b69c0`, [r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)) amplía además `select_tests` a `#[cfg(test)]` intra-archivo, pruebas de integración entre crates, suites JS/TS y pruebas de contrato por cocambio (`1/4 -> 4/4` en Rust con `0` FP en helpers sin anotación; `1/6 -> 6/6` en JS/TS con `0 FP`). Ejecutar primero las pruebas impactadas detecta referencias rotas y fallos de compilación antes de la suite completa — verificado de forma continua en la CI zero-trust de RustGraph (**`706/706`** nextest + `3×` soak completo del workspace con `0` flakes, `clippy -D warnings`, `cargo deny` y los 3 jobs de GitHub Actions en `ubuntu-latest`, `macos-latest` y `cargo-deny` en verde). |
| **5. Revisión y despliegue (`Review & Ship`)** | `review_brief` + `public_api_guard` + hook solo lectura | Presupuesto por defecto **`12 KiB`** (`--budget 4096` para `<= 4 KB`) (`-82.4%` / `5.7×`, medido con el antiguo tope `<= 4 KB`; v0.8.0 usa 12 KiB por defecto), reforzado en v0.6.0 (R19 `345a38f`) con truncado prioritario sin degradación y agregación de `ContractConsumerUpdate` duplicados (`×N refs`, conservando el **`100%`** de APIs P0 rotas y llamadores directos no modificados tanto en `2 KB` como en `4 KB`) y en v0.7.0 (R20 `c5b69c0`) con escalado de riesgo por cambio de firma de campos (`medium -> high` + `public_api_guard`) más decaimiento suave `1/N` en `cochange_peers` hasta `150` archivos (commits reales de `50` archivos recuperados, migraciones masivas de `160` archivos `0` ruido); la línea base en memoria mediante un solo proceso `git cat-file --batch` logra en la suite pública de regresión **`100%`** de recall en 3 clases frecuentes de bugs escapados + `public_api_guard` en modo `base_files` con recall de rupturas de API pública **`0% → 100%`** (incluso con `0` llamadores internos) + **`0%`** de fuga de ruido preexistente + **`0`** falsos positivos en cambios solo de comentarios ([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)); aislamiento estricto de `worktrees` enlazados de Git + hook de solo lectura sin escrituras en **`0.20–0.24 ms`**. v0.8.0: hunks `-old/+new`, llamantes/guardas Top-K a ±6 líneas, presupuesto por defecto `12 KiB` (`--budget 4096` para `<= 4 KB`). |

## Instalación y compilación

Descarga binarios precompilados para `macOS arm64` / `Linux x86_64` directamente desde [GitHub Releases](https://github.com/kingmaozi/rustgraph/releases) y verifica las sumas con `SHA256SUMS.txt`.

O instala desde el código fuente (requiere la toolchain de Rust `1.100.1` fijada en `rust-toolchain.toml`):

```bash
cargo install --git https://github.com/kingmaozi/rustgraph rustgraph-mcp
```

O compilar desde el código fuente:

```bash
git clone https://github.com/kingmaozi/rustgraph.git
cd rustgraph
cargo build --release -p rustgraph-mcp
./target/release/rustgraph --version
```

## Inicio rápido

Indexa un repositorio y consúltalo desde la CLI:

```bash
rustgraph --root /path/to/repo index
rustgraph --root /path/to/repo status
rustgraph --root /path/to/repo search handle_request --limit 10 --format markdown
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
```

Orden de resolución del directorio de datos: bandera `--data-dir`, variable de entorno `RUSTGRAPH_DATA_DIR`, `$XDG_CACHE_HOME/rustgraph` y `$HOME/.cache/rustgraph`. Inicia el servidor MCP con `rustgraph mcp --root /path/to/repo` (añade `--readonly` para atender consultas sin disparar sincronizaciones).

Búsqueda por lotes y contexto acotado (v0.8.0): pasa varios términos en una sola llamada a `search` para compartir una instantánea: `rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown`; si omites `--context`, los resultados de baja dispersión reciben automáticamente una ventana de ±5 líneas (`--context 0` la desactiva). Ajusta el pool residente gestionado con `RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly` (por defecto `64 MiB`, limitado a `16..=512 MiB`; bytes gestionados, no un límite estricto de RSS del proceso).

## Pruébalo en tu propio repositorio en 10 segundos

No confíes a ciegas en los benchmarks de un README: ejecuta estos 3 comandos en cualquier repositorio propio para medir en menos de 10 segundos el tiempo real de indexado, el tamaño real de SQLite en disco, los conteos de símbolos/aristas y el resumen de revisión consciente del diff:

```bash
time rustgraph --root /path/to/your-repo index
rustgraph --root /path/to/your-repo status
rustgraph --root /path/to/your-repo review-brief --base HEAD --format markdown
```

- **`index`**: mide el tiempo real de indexado en frío sobre tu propio código.
- **`status`**: muestra los valores exactos de `fileCount`, `symbolCount`, `edgeCount`, desglose por lenguaje y `dbPath` (ejecuta `ls -lh` sobre `dbPath` para verificar el tamaño real en disco de `graph.sqlite`).
- **`review-brief --base HEAD`**: genera en vivo un resumen de revisión consciente del diff de `12 KiB` por defecto (`--budget 4096` para `<= 4 KB`) sobre tus cambios actuales del árbol de trabajo (o usa `--base main` para comparar contra una rama).

## Configuración de clientes MCP

### Claude Code

```bash
claude mcp add rustgraph -- rustgraph mcp --root /path/to/repo
```

Archivo `.mcp.json` a nivel de proyecto:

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

Añade en `~/.codex/config.toml`:

```toml
[mcp_servers.rustgraph]
command = "rustgraph"
args = ["mcp", "--root", "/path/to/repo"]
```

### Google Antigravity (AGY)

Añade en la configuración global `~/.gemini/config/mcp_config.json` (o abre **Plugins → Installed → MCP Servers → Copy Config File Path** en Antigravity App para obtener la ruta activa del archivo de configuración; los plugins usan `plugins/<plugin-name>/mcp_config.json`):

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

Verificación y gestión: ejecuta `/mcp` en la CLI de Antigravity para consultar o recargar los servidores, o abre **Plugins → Installed → MCP Servers** en el diseño **Software Engineering** de Antigravity App/IDE (o **... → MCP Servers** en la barra lateral del editor) para revisar el estado.

### Muse Code

Regístralo en una sola línea desde la CLI (a nivel de usuario escribe en `~/.config/muse/settings.json`; con `--project` escribe en `.mcp.json` en la raíz del repositorio):

```bash
# User-global (~/.config/muse/settings.json)
muse mcp add rustgraph -- rustgraph mcp --root /path/to/repo

# Project-scoped (<repo>/.mcp.json)
muse mcp add rustgraph --project -- rustgraph mcp --root /path/to/repo
```

O añádelo manualmente bajo `mcpServers` en `~/.config/muse/settings.json` (o `<repo>/.mcp.json`):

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

Ejecuta `muse mcp list` para verificar el estado del servidor montado.

### Cursor

Archivo `.cursor/mcp.json` a nivel de proyecto:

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

### Cliente MCP genérico

Cualquier cliente MCP sobre stdio usa el mismo formato; define `RUSTGRAPH_DATA_DIR` en `env` para fijar el directorio de datos en disco:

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

## Herramientas MCP

El servidor expone 12 herramientas `rustgraph_*` sobre stdio JSON-RPC (`initialize`, `tools/list`, `tools/call`):

| Herramienta | Obligatorios | Opcionales | Propósito |
|---|---|---|---|
| `rustgraph_status` | — | `sync`, `format` | Estadísticas del índice |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | Resumen de módulos y hubs |
| `rustgraph_search` | `query` o `queries` (máx. 8) | `lang`, `kind`, `limit`, `context_lines` (`0..10`), `with_body`, `format` | Buscar símbolos/literales; hasta 8 consultas por lotes en una instantánea, ventanas automáticas de ±5 líneas en resultados de baja dispersión |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | Trazar llamadas entrantes |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | Trazar llamadas salientes |
| `rustgraph_impact` | `symbol` | `depth`, `format` | Símbolos y archivos afectados |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | Impacto, hermanos y pruebas |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `inline_snippets`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | Paquete acotado de evidencia (consciente del diff; hasta 4 cuerpos + 1 llamante en línea por defecto, desactívalo con `inline_snippets:false`) |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes` (por defecto `32768`), `max_bytes_per_snippet` (por defecto `16384`), `format` | Leer fragmentos de evidencia; agrupa varias referencias en una llamada |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes` (por defecto `12288`; `4096` para `<= 4 KB`), `inline_snippets`, `max_depth`, `max_tests`, `format` | Resumen de revisión de un diff o rangos, con hunks `-old/+new` y llamantes/guardas Top-K a ±6 líneas |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | Archivos modificados juntos con frecuencia |
| `rustgraph_select_tests` | Al menos uno de: `changed_files`, `changes`, `base_ref`, `include_diff=true` | `max_tests`, `format` (admite combinar las 4 entradas) | Plan mínimo de pruebas (las entradas diff incluyen cobertura de obligaciones) |

Las 12 herramientas MCP aceptan `format` (`markdown` o `json`) y **devuelven `markdown` compacto por defecto desde v0.6.0** (`-55.07%` de carga combinada frente a `v0.5.0`; pasa `"format": "json"` para JSON estructurado, mientras que la CLI `rustgraph status`/`index`/`hook` conserva `json` por defecto por compatibilidad con scripts). Las listas (`targets`, `symbols`, `files`, `paths`, `changed_files`) aceptan arreglos de cadenas o una cadena única, con alias tolerantes (`relPath`/`path`, `files`/`paths`, `target`, `changes[]` abreviado y `projectRoot` coincidente aceptado mientras cualquier `projectRoot` fuera del espacio de trabajo se rechaza estrictamente). `refs` acepta atajos `"path:42"` / `"path:L10-L40"`, rangos en vivo sin `fileSha` o referencias `EvidenceRef` completas de `rustgraph_context_pack`; `changes` acepta atajos en cadena/objeto u objetos `ChangedRange` completos; al indicar `include_diff=true` o `base_ref`, `rustgraph_context_pack` y `rustgraph_select_tests` calculan automáticamente el diff del árbol de trabajo o respecto a `base_ref` cargando líneas base en memoria mediante `git cat-file --batch`.

## Referencia CLI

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

Ejemplos:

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

## Impacto medido, benchmarks y huella de recursos

Todas las mediciones provienen de compilaciones Release en Apple Silicon (macOS) dentro de directorios temporales aislados, documentadas en [CHANGELOG.md](CHANGELOG.md) y en las suites de pruebas reproducibles de este repositorio (`crates/t3-rustgraph/tests/`). Primero se presentan las comparaciones estrictamente equivalentes (apples-to-apples) sobre el mismo repositorio, y los niveles de latencia (CSR residente en proceso, MCP stdio persistente y subproceso CLI en frío) se informan por separado sin mezclar escalas.

### 1. Comparativa directa frente a herramientas CodeGraph populares (apples-to-apples)

Medido sobre la misma instantánea de **monorepo multilenguaje de 598 archivos** (521 archivos fuente indexados / ~12.5k símbolos / ~78.7k aristas) y el **benchmark oro de 35 tareas en 6 lenguajes** en directorios aislados sobre Apple Silicon (macOS). Las métricas estrictamente equivalentes de indexado, disco, RSS y tamaño de distribución aparecen primero:

| Métrica | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **Tiempo de indexado en frío** | **`0.93 s`** (`16.5×` / `3.5×` / `284×` más rápido) | `15.31 s` | `3.29 s` | `263.8 s` |
| **Incremental de un archivo** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **Sincronización no-op** | **`5–13 ms`** (report / wall) | `371 ms` | `701 ms` | `235.1 s` |
| **Tamaño del índice en disco** | **`35.4 MB`** | `124.5 MB` (`3.5×`) | `208.5 MB` (`5.9×`) | `256.9 MB` (`7.3×`) |
| **Pico OS RSS** | **`112.3 MB`** (CSR residente `11.0 MiB`; MCP persistente `~143–149 MiB`) | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **Tamaño de distribución** | **`~30 MiB`** (15 langs) / **`~10 MiB`** (6 langs) | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **`search` P50** (CSR en proceso / MCP / CLI frío)² | **`4.63 µs`** (CSR residente en proceso, no CLI frío) / `0.30 ms` / **`9.5 ms`** (CLI frío) | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50** (CSR en proceso / MCP / CLI frío)² | **`23.7 µs` / `0.26 ms` / `18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50** (CSR en proceso / MCP / CLI frío)² | **`36.2 µs` / `0.27 ms` / `22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **Apertura RO Hook / arranque en frío MCP** | **`0.20–0.24 ms`** RO (cero escrituras) / **`3.47 ms`** MCP P50 | — | — | — |
| **Benchmark oro 35 tareas / 6 langs F1** | **`0.8837`** raw / **`0.9548`** (`--lang`, `97.94%` R) | `0.5281` | `0.4904` | `0.2987` |

1. `31.1 ms` en edición local del cuerpo de una función; `58 ms` report / `66.0 ms` wall en la ejecución Phase 1.6 de 15 lenguajes (`69.9 ms` al añadir una función aislada). Sobre R9 (`-11.0%` en frío / `-12.2%` construcción CSR en 400 archivos), R13 (`b9c29b3`, [r13_packed_csr_and_snapshot_speed.rs](crates/t3-rustgraph/tests/r13_packed_csr_and_snapshot_speed.rs)) redujo además `build_resident_snapshot` P50 en `-25.3% ~ -41.8%` (propio repo / `synth_400` de 400 archivos), la RAM residente gestionada en `-11.55% ~ -15.08%`, el indexado en frío propio en `-8.8%` P50 (`-13.4%` P95), el incremental de un archivo en `-5.7%` P50 y `search` residente en `synth_400` en `-11.5%` P50 (`-27.3%` P95).
2. Los tres niveles de latencia se presentan por separado sin mezclar escalas: **CSR en proceso** = búsqueda en tabla CSR residente en memoria dentro de un proceso ya cargado sobre la instantánea de 598 archivos (**no** arranque de proceso CLI frío; `callees` profundidad 2 tarda `0.79 µs`; las consultas CSR en caliente de `rustgraph-mcp` tardan `0.07–0.23 ms`, `7.1%–21.1%` más rápido con arena plana + CSR `u32`); **MCP** = P50 extremo a extremo en MCP stdio persistente sobre el monorepo multilenguaje de 553 archivos; **CLI frío** = tiempo real P50 de un subproceso de SO nuevo sobre la instantánea de 598 archivos (mismo modelo de invocación en frío que las herramientas CLI externas).
3. `codebase-memory-mcp` utiliza un daemon en segundo plano; `/usr/bin/time -l` mide únicamente el proceso lanzador CLI y excluye el RSS del daemon.

### 2. Espacio en disco, RAM y tamaño del binario

| Recurso | RustGraph (Medido) | Comparativa / Límite de control |
|---|---|---|
| **Tamaño del binario (15 lenguajes, `lang-all`)** | **`~30 MiB`** (`29.97–30.13 MiB`) | **`7×–11×` menor** que `CodeGraphContext` (`209.3 MB`), `colbymchenry/codegraph` (`297.9 MB`) y `codebase-memory-mcp` (`336.3 MB`); cero runtime Node/Python/Docker/LLM |
| **Tamaño del binario (6 lenguajes núcleo)** | **`~10 MiB`** (`10.16 MiB`) | `t3-rustgraph` con `--no-default-features` (Rust, TS/TSX, JS, Python, Go, SQL; 8 combinaciones opcionales de features) |
| **Índice en disco (`graph.sqlite`, ~30 archivos)** | **`1.5–3.5 MiB`** (`1.47–3.47 MiB`) | Medido en repositorios de 29–33 archivos (423–892 símbolos / 3.5k–6.5k aristas) |
| **Índice en disco (`graph.sqlite`, 436–598 archivos)** | **`31–50 MiB`** (`~63 KB/archivo`, `~2.95 KB/símbolo`) | Repositorio de 598 archivos: **`35.4 MB`** vs. `colbym` `124.5 MB` (**`3.5×`**), `codebase-memory-mcp` `208.5 MB` (**`5.9×`**), `CodeGraphContext` `256.9 MB` (**`7.3×`**); journal `DELETE` con **cero archivos `-wal`/`-shm`** |
| **RAM CSR residente (`managed_bytes`)** | **`11.0–12.6 MiB`** (repos de 550–598 archivos) | Arena plana de cadenas 100% segura (`Intern`) + índices `u32` (R9 `-5.0%`) + listas invertidas planas `PackedIndex` de R13 (otro **`-11.55% ~ -15.08%`** en RAM y **`-25.3% ~ -41.8%`** en `build_resident_snapshot` P50); `17%–20%` del presupuesto de `64 MiB` |
| **Caché binario de instantáneas CSR (v0.8.0)** | Archivo lateral `graph.csr.bin`, P50 `2,532,883 B` (79 archivos) a `19,898,464 B` (645 archivos) | Acelerador desechable: cabecera ligada a la generación + tráiler SHA-256, decodificación pura y segura con comprobaciones, SQLite autoritativo con respaldo ante discrepancias; borrarlo es seguro |
| **Límite de memoria LRU multi-repositorio** | **`77.9 MiB` histórico con el antiguo `90 MB` (90000000 bytes) · pool actual `64 MiB` con desalojo LRU** | Resultado histórico (sin nueva medición con `64 MiB`): 3 repositorios de 1,000 archivos (3,000 archivos / 180,000 símbolos en total, `77.9 MiB` combinados) medidos con el pool antiguo de `90 MB` (90000000 bytes) dieron un P95 de `search` CSR residente en proceso de `1.46 µs`; con el pool actual por defecto de `64 MiB` (`RUSTGRAPH_RESIDENT_BUDGET_MB` `16..=512 MiB`), las instantáneas que superan el presupuesto se desalojan por LRU |
| **Pico RSS de SO del proceso completo** | **`74–114 MiB`** indexado en frío (`112.3 MB` en repo de 598 archivos) · **`~143–149 MiB`** MCP persistente | **`14×–19×` menos RAM** que `colbym` (`2,099 MB`) y **`21×–27×` menos** que `CodeGraphContext` (`3,061 MB`) |

**Mecanismos de adelgazamiento en disco (`schema_version = 3`):**

- Filtrado en doble capa de bundles/salidas generadas + `.rustgraphignore` elimina **`100%`** del ruido de bundles antes de indexar.
- `PRAGMA auto_vacuum = INCREMENTAL` + `prune` recupera **`-34.7%`** del tamaño de la base tras la limpieza.
- Ranuras compactas de `worktree` (`cg_worktrees`: `w1`, `w2`, …) + FTS5 de contenido externo (`content='cg_symbols'`) + FTS5 sin contenido borrable (`content='', contentless_delete=1`) evitan duplicar texto de símbolos entre ámbitos.
- 12 tablas auxiliares `STRICT` agrupadas con `WITHOUT ROWID` + índice parcial `idx_cg_symbols_body_hash` (`WHERE body_hash <> ''`) reducen el tamaño de la BD en **`-6.9%` a `-8.0%`** (y `Impact` P95 en `-20%`).
- Poda segura de ruido de bibliotecas estándar multilenguaje: R8 (Rust / Python / Go) redujo las aristas totales del benchmark multilenguaje en **`-59.21%`** y el tamaño de BD en **`-13.76%`**, elevando la tasa de resolución de `calls` en el propio repo de `47.51% -> 54.67%`; R12 (`91772e6`) amplió la poda segura basada en evidencia a la stdlib de Node en JS/TS (`node:*` / integrados) y Python además de alias de tipo y variantes enum en workspaces Rust, elevando la resolución de `calls` en el propio repo `RustGraph` a **`54.86%`** (`4,082 / 7,441`) con `0` regresiones en aristas resueltas ([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)). v0.4.0 (R17 `5d72341`, 74 archivos indexados, A/B directo con binarios Release) alcanza además **`55.18%`** (`4,716 / 8,547`; `54.94% -> 55.18%` frente a v0.3.0). R16 (`e474aba`) deduplica además el uso compartido de worktrees enlazados con `cg_wt_shares` + ranuras inmutables `s<N>`: las BD de 4 worktrees se reducen un `-51.1% ~ -53.0%` con `cg_edges` `-58.3% ~ -78.9%` y `0` páginas freelist ([r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)).

### 3. Ahorro de tokens y compresión de contexto (frente a lectura ciega de archivos / diffs completos)

Medido en un **monorepo real multilenguaje de 553 archivos** (~13.9k símbolos / ~89.9k aristas) comparando el recuento exacto de caracteres en disco cuando un agente lee a ciegas archivos o diffs completos frente a las respuestas acotadas de RustGraph (ahorro estimado a `3.5–4.0` caracteres/token). **Nota de línea base:** porcentajes como `-99.71%` se miden **frente a un agente que lee a ciegas 42 archivos fuente completos** — no frente a `ripgrep` manual.

| Escenario de trabajo | Línea base de lectura ciega del agente (archivos / diff) | Salida acotada de RustGraph | Reducción (vs. lectura ciega) | Tokens ahorrados est. / llamada |
|---|---:|---:|---:|---:|
| Localización de funcionalidad núcleo (`context_pack` vs. lectura ciega de 42 archivos completos) | 2,051,520 caracteres | **6,046 caracteres** | **-99.71%** | **~511k–584k** |
| Radio de impacto y hermanos previos a editar (`blast_siblings` vs. lectura ciega de 15 archivos completos) | 477,208 caracteres | **7,829 caracteres** | **-98.36%** | **~117k–134k** |
| Impacto de PR grande de 47 archivos (`impact_diff` vs. diff completo + 47 archivos completos) | 5,418,714 caracteres | **41,798 caracteres** | **-99.23%** | **~1.34M–1.54M** |
| Exploración inicial de arquitectura (`architecture_slice` vs. archivos completos de módulos) | 184,256 caracteres | **5,900 caracteres** | **-96.80%** | **~45k–51k** |

En un **repositorio Rust más pequeño de 29 archivos** (~890 símbolos / ~6.5k aristas), las mismas primitivas reducen el contexto de lectura ciega en **`-99.42%`** (`context_pack`), **`-99.18%`** (`blast_siblings`), **`-91.53%`** (`impact_diff`) y **`-42.98%`** (`architecture_slice`).

**Compresión de protocolo y formato (frente a JSON / múltiples llamadas):**

- `review_brief`: presupuesto por defecto de **`12 KiB`** (`--budget 4096` para `<= 4 KB`), reduciendo tokens de prompt en **`-82.4%` (`5.7×`)** (medido con el antiguo tope `<= 4 KB`; v0.8.0 usa 12 KiB por defecto) y acelerando ejecuciones en caliente en `-54.2%` (`2.19×`) con una sola invocación de Git diff; v0.6.0 añade truncado prioritario sin degradación y agregación de `ContractConsumerUpdate` duplicados (`×13 refs` en `poly400`, preservando el `100%` de APIs P0 rotas y llamadores directos no modificados incluso en `2 KB`).
- `context_pack_v3`: ordenación por señal + ajuste de presupuesto sin asignaciones con `ByteCounter` que recorta tokens de prompt en **`-78.2%` a `-83.1%`** (frente a v2 sin comprimir / JSON) y baja la latencia P50 en `-20.9%`.
- Llamada única `context_pack(include_diff=true)`: ahorra **`-63.7%`** de bytes y **`-52.4%`** de latencia P50 frente a encadenar 3 llamadas de grafo/diff.
- `format: "markdown"` compacto en **las 12 herramientas MCP y CLI** (por defecto en MCP desde v0.6.0; pasa `"format": "json"` para JSON): el A/B directo Release en dos repositorios reduce la carga combinada en **`-55.07%`** en 11 herramientas de consulta (retención semántica `99.86%`; `-56.2%` repo propio / `-48.7%` `poly400`; `rustgraph_read_evidence` `-82.0%` / `5.6×`).
- `read_evidence_fair`: el particionado equitativo multi-archivo multiplica por **`9×`** la cobertura de fragmentos dentro del mismo presupuesto de bytes.

### 4. Precisión, suites de regresión controlada y seguridad de `worktrees`

- **Tasa real de resolución estática de `calls` y poda segura de stdlib R12**: En el propio repositorio Rust de 3 crates de `RustGraph` (v0.4.0, R17 `5d72341`; R12 `91772e6` aportó la poda segura de stdlib y la precisión de alias/variantes en workspaces Rust), la tasa de resolución estática de aristas `calls` es **`55.18%`** (74 archivos indexados, A/B directo `54.94% -> 55.18%`, `4,716 / 8,547`); el `~45%` restante (crates externos, objetos trait/despacho dinámico, macros, clausuras sin anotar) se deja intencionadamente sin resolver en lugar de adivinarlo por nombre final. La suite reproducible de R12 ([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)) verifica la poda segura basada en evidencia de importaciones para stdlib de Node (`node:*`/integrados) y Python (preservando variables locales sombreadas, imports relativos y espacios de nombres comodín) junto con la resolución de alias de tipo y variantes tupla de enums en workspaces Rust sin respaldo léxico. R14 ([r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs)) resuelve alias envoltorio personalizados de `Result`/`Option` y receptores `impl` divididos (recall controlado `12/12`, `0` FP); R15 ([r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs)) cubre firmas entre crates (`0% -> 100%`, intra-crate `+0 B`) y auditorías `.rmeta`/`build.rs`; R17 ([r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)) cubre la precisión `type_ref`/`rpc_dispatch`/DDL en línea anterior.
- **Benchmark oro de 35 tareas y 6 lenguajes (Go / TS / SQL / JS / Rust / Python)**: **`F1 = 0.8837`** sin filtro (`29/35` perfectas) y **`F1 = 0.9548`** con `--lang` (`97.94%` de recall, **`30/35` perfectas**, 32 tareas comunes sin SQL **`0.9655`**) — entre **`+35.6` y `+58.5` puntos porcentuales** por delante de `colbymchenry/codegraph` (`0.5281`), `codebase-memory-mcp` (`0.4904`) y `CodeGraphContext` (`0.2987`).
- **Suite de regresión controlada — llamadas entre archivos Wave 2 (4 lenguajes) y renombrados `git mv`**: En la suite pública de alta dificultad de 44 casos en Rust / TypeScript / Python / Go ([r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs): workspaces arbitrarios, re-exportaciones `pub use`, `#[path]`, `await`/`Promise<T>`, rutas `tsconfig`, anotaciones tipadas/unión en Python, retornos múltiples `:=` y llamadas entre archivos del mismo paquete en Go con aislamiento entre paquetes), el recall subió de **`54.5% -> 100.0%`** y los falsos positivos bajaron de **`6 -> 0`**. En la suite pública de renombrados R11 ([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)), los renombrados de módulos multilínea con `git mv` (movimiento puro y movimiento con edición en cabecera) logran **`0% -> 100%`** de recall completo de símbolos e importadores antiguos.
- **Suite de regresión controlada — `review_brief` consciente del diff y `public_api_guard`**: Carga automáticamente líneas base en memoria con un solo proceso `git cat-file --batch` (hasta 64 archivos, degradación controlada fuera de Git o sin commits) para detectar `SignatureChanged` / `Deleted` / `Renamed`, localizar llamadores residuales y consumidores de contrato, y ejecutar `public_api_guard` en modo `base_files` — alcanzando en la suite pública de regresión ([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)) **`0% -> 100%`** de recall en eliminaciones o cambios de firma de exportaciones públicas incluso con `0` llamadores internos, **`100%`** de recall en 3 clases frecuentes de bugs escapados, **`0`** falsos positivos en ediciones solo de comentarios/espacios y **`0%`** de fuga de ruido preexistente.
- **Suite de regresión controlada — selección mínima de pruebas consciente de obligaciones (`select_minimal_tests`)**: Combina recorrido inverso de 3 saltos (`direct_call > transitive_call > profile_coverage > test_import > module_or_stem`), afinidad de importaciones de pruebas y obligaciones reales `impact_between` de R11 (llamadores eliminados, importadores tras renombrado y consumidores de contrato entre lenguajes `routes.ts -> client.ts -> client.test.ts`), elevando en la suite controlada de obligaciones diff la cobertura y el recall de pruebas selectivas de **`0% -> 100%`**.
- **Aislamiento estricto de `worktrees` de Git y cero escrituras**: Los `worktrees` enlazados se superponen al ámbito base mediante ranuras compactas (`cg_worktrees`) con lápidas de borrado estrictas por `worktree` y cero contaminación cruzada entre `worktrees` o proyectos; los hooks de solo lectura emplean `t3_strict_ro` (bloqueos reales `SHARED` de SQLite, nunca `immutable=1`), llamada única `O_NOFOLLOW_ANY` en macOS y guardia fail-closed de cabecera WAL de 20 bytes (`0.205 ms` P50 / `0.389 ms` P95 en `open_readonly_offline + project_skeleton`, muy por debajo del presupuesto de `< 5 ms`). El uso compartido de R16 (`e474aba`) mantiene identidad `Store == Resident` en suites de 4 worktrees a la vez que reduce las BD un `-51.1% ~ -53.0%` ([r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)); v0.5.0 (R18 `029958d`, [r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)) recorta el P50 incremental en linked-worktree `-22.72% ~ -34.97%` en AS1–AS3b con `cg_wt_shares = 1,080` activo (`freelist_count = 0`) y cachea consultas de salud de la misma generación sin escrituras (`268.10×` `bloat_signals`, `136.30×` `detect_cycles` en `large_1200`, `Store == Resident`, cero escrituras estricto).
- **Límite de alcance transparente (consultas estructurales vs. conceptuales)**: El motor FTS5 léxico/estructural alcanza `100%` de Hit@5 a nivel de archivo en búsquedas por símbolo/identificador, mientras que las consultas puramente conceptuales entre idiomas quedan fuera de FTS5 por diseño. RustGraph se mantiene por defecto en la recuperación puramente léxica/estructural, sin pesos de modelo embebidos ni dependencias de inferencia externa.

Las tablas de comparación medidas por versión y las notas de esquema se encuentran en [CHANGELOG.md](CHANGELOG.md), y las puertas de publicación y el contrato de versiones se definen en [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md).

### 5. Mejoras medidas de v0.10.0 frente a v0.9.0 (A/B de tres versiones en la misma máquina)

A/B serial alternado de tres versiones en la misma máquina (`v0.7.0` / `v0.9.0` / R31 `712185d`, finalizado en `4a010a4`) sobre corpus anonimizados (`Small-Rust`, `Large-RustTS` con worktree vinculado `P1a-wt`, `Large-Polyglot`, `Corpus503`; todos con `schema_version = 3`). Se conservan todas las muestras brutas sin filtrar valores lentos; P50/P95 por rango más cercano.

| Carga | v0.9.0 | v0.10.0 | Mejora neta |
|---|---:|---:|---|
| `hook-mixed` (`Large-RustTS` linked wt, n=25) | P50 `59.475` / P95 `61.215 ms` | P50 `7.678` / P95 `8.294 ms` | `-87.1%` / `7.75×` (`5.97×` vs `v0.7.0`); byte a byte idéntico |
| `impact(depth=3)` Store RO (sin CSR, n=10) | `hot_sym_1` `293.258 / 300.908`; `hot_sym_2` `296.123 / 310.531 ms` | `238.711 / 247.721`; `239.475 / 251.941 ms` | P95 `-17.68%` / `-18.87%` (P50 `-18.60%` / `-19.13%`); idéntico |
| Incremental de un archivo `index` P50 (n=10) | RustTS `419.909`; Polyglot `320.135`; `P1a-wt` `627.568`; Small `153.188 ms` | `276.969`; `212.560`; `453.425`; `139.002 ms` | `-34.0%` / `-33.6%` / `-27.8%` / `-9.3%` |
| MCP persistente P4 `edit → search` (n=12) | Comentario `427.558` (P95 `440.965`); `pub fn` `1,370.574 ms` | `258.347` (P95 `264.692`); `1,297.670 ms` | Comentario `-39.6%`; `pub fn` añadido `-5.3%` |
| Búsqueda por lotes de cuatro términos P50 (n=10) | RustTS `220.658`; Small `37.547`; Polyglot `140.308 ms` | `181.807`; `34.917`; `132.558 ms` | `-17.6%` (`9.49×` vs `v0.7.0`) / `-7.0%` / `-5.5%`; 4/4 aciertos |
| Indexado en frío P50 (n=3) | RustTS `3,628.271`; Polyglot `1,389.292`; Small `370.552 ms` | `3,514.593`; `1,378.895`; `373.920 ms` | `-3.1%` (`-30.7%` vs `v0.7.0`) / `-0.75%` / `+0.91%` (divulgado) |
| Primera consulta en frío MCP RO + RSS (n=10) | `Large-RustTS` `25.333 ms` (RSS `46.375 MiB`) | `24.962 ms` (RSS `46.516 MiB` / max `48.578 MiB`) | `-1.46%` (`<= 35 ms`, sin regresión) |
| Reloj de pared `hook-bare` (n=25) | Small `5.669`; RustTS `5.969 ms` | Small `5.464` (P95 `6.085`); RustTS `5.843 ms` (P95 `6.604 ms`) | `P95(bare)-P95(ver)` = `0.737 ms` / `1.346 ms` |
| Guardarraíles y equivalencia | Cadena `Corpus503` 8 KB `40/40` | `706/706` pruebas; `13/13` contrato; L2a `0` dif. aristas; `Store == Resident` `0`; `40/40`; RO `34/34` | `0` diferencias semánticas en 4 grupos; `0` escrituras |

Mecanismo: rebindings perezosos L1 (`store/scope.rs`, `query.rs`, `context.rs`), aceleraciones CSR/PageRank L2 cuchillas 1/3 (`resident/csr.rs`, `store/rank.rs`), traspaso sin relectura P4 en cuchilla 2 vía `RustGraph::open_or_sync_with_pool`, e índice de resolución perezoso L2a (`store/resolve.rs`), además de la carta pública `.t3/`, `.agents/skills/` y escaneo G2 de sufijo completo (`253973b`). Divulgaciones: (1) 3 metas a largo plazo de `.t3/goals.json` (`220 / 180 / 250 ms`) miden actualmente `277.0 / 212.6 / 258.3 ms` (`-33.6%` a `-39.6%` frente a `v0.9.0`; el resto proviene de `csr::load` con un solo constructor y la persistencia atómica); (2) el reloj de pared de `hook-bare` en CLI (`5.46–5.84 ms`) incluye `~4.3–4.8 ms` de arranque/cierre de proceso en macOS (`main` en Rust `~1.02 ms`, sin restar constante del SO); (3) el worktree vinculado `P1a-wt` presenta una diferencia de orden de suma IEEE-754 f64 de 1-ULP en `cg_pagerank` (`1.355e-20` frente a `v0.9.0`, `1.735e-18` frente a frío), con `0` diferencias en `fan_in` y `community_id`. `t3-rustgraph` mantiene ABI `0.1.0`, `schema_version = 3`, 12 herramientas MCP y `0` `unsafe` nuevos; las BD existentes se abren en solo lectura sin escrituras ni migración. Las tablas completas están en [CHANGELOG.md](CHANGELOG.md).

## Espacio de trabajo y almacenamiento

- `crates/t3-core` — primitivas 100% seguras (`SafePathGuard`, `FlockGuard`, `VerifiedProjectIdentity`, `WorktreeContext`, `ro_vfs`, `sha256_hex`, `T3Error` / `T3Result`); cero `unsafe`.
- `crates/t3-rustgraph` — motor de grafo de código: extracción Tree-sitter, almacenamiento SQLite y APIs de consulta y contexto.
- `crates/rustgraph-mcp` — binario `rustgraph`: CLI y servidor MCP sobre stdio.

El almacenamiento utiliza tablas SQLite `STRICT` (`WITHOUT ROWID` en 12 tablas auxiliares), journal `DELETE`, vacuum incremental, ranuras compactas en `cg_worktrees` y búsqueda de texto completo FTS5. Quienes lean SQLite directamente deben seguir las indicaciones de resolución de ranuras, `WITHOUT ROWID` y uniones por `rowid` en [CHANGELOG.md](CHANGELOG.md).

## Documentación

- [CHANGELOG.md](CHANGELOG.md) — notas de versión, comparaciones medidas por versión y detalles de esquema.
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — puertas de publicación y contrato de versiones.

## Licencia

Distribuido bajo la Licencia MIT. Consulta [LICENSE](LICENSE).
