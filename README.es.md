<p align="center">
  <img src="assets/logo.svg" alt="RustGraph MCP Logo" width="108" height="108" />
</p>

# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.10.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.10.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

[English](README.md) | [简体中文](README.zh-CN.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | **Español**

Deja de permitir que tus agentes de IA quemen tu cuota lanzando ráfagas ciegas de `grep` y leyendo decenas de archivos completos en repositorios grandes. RustGraph es un motor local de grafos de código y servidor MCP en un único binario escrito en Rust 100% seguro: 15 lenguajes, cero red, cero telemetría y aislamiento estricto de Git worktrees.

<p align="center"><img src="assets/benchmark-overview-en.png" alt="Resumen de benchmarks de RustGraph v0.10.0: -46.3% de tokens totales, -21.6% tiempo de corrección, 24/24 a la primera y búsqueda 20.3x más rápida" width="100%" /></p>

## ¿Por qué RustGraph?

| Dimensión | Sin grafo (`grep` ciego / lectura completa) | Con RustGraph v0.10.0 |
|---|---|---|
| **Consumo de tokens y límites de tasa** | Lee archivos enteros a ciegas (`12.80M` tokens totales, `228` lecturas/búsquedas nativas), agotando cuotas | **`-46.3%`** tokens totales (`6.88M`), **`-35.8%`** entrada no cacheada y **`-84.2%`** menos lecturas/`grep` (`36` llamadas) |
| **Velocidad real y aciertos al primer intento** | Navegación lenta en varios turnos (`1,035 s` acumulados) que suele perder llamadores indirectos | **`-21.6%` más rápido** (`812 s`, aún **`-16.0%`** incl. índice en frío) + **`24/24` a la primera** (`140/140` tests de regresión en verde) |
| **Llamadores, radio de impacto y revisión de diffs** | `grep` ignora cadenas entre archivos, re-exportaciones y aislamiento de worktrees | Búsqueda en **`26.4 ms`**, hook de solo lectura **`< 5 ms`** (`0.20–0.24 ms` en proceso), llamadores exactos y `review_brief` con diff |
| **Tamaño, lenguajes y privacidad** | Daemons pesados de Node/Python/Docker/LLM (`209–336 MB` dist, `2–3 GB` RAM) | Un binario **`~30 MiB`** en Rust seguro (`~10 MiB` núcleo de 6 lenguajes), RSS MCP **`46.7 MiB`**, 15 lenguajes, cero red ni telemetría |

## Instalación rápida y configuración MCP en 1 línea

### Instalación

Descarga los binarios precompilados (`macOS arm64` / `Linux x86_64`) desde [GitHub Releases](https://github.com/kingmaozi/rustgraph/releases) y verifica las sumas con `SHA256SUMS.txt`.

O instala con Cargo (requiere Rust `1.100.1` fijado en `rust-toolchain.toml`):

```bash
cargo install --git https://github.com/kingmaozi/rustgraph rustgraph-mcp
```

O compila directamente desde el código fuente:

```bash
git clone https://github.com/kingmaozi/rustgraph.git
cd rustgraph
cargo build --release -p rustgraph-mcp
./target/release/rustgraph --version
```

### Configuración MCP en 1 línea

#### Claude Code

```bash
claude mcp add rustgraph -- rustgraph mcp --root /path/to/repo
```

Configuración por proyecto `.mcp.json`:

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

Añade a `~/.codex/config.toml`:

```toml
[mcp_servers.rustgraph]
command = "rustgraph"
args = ["mcp", "--root", "/path/to/repo"]
```

#### Cursor

Añade a `.cursor/mcp.json` en tu proyecto:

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

Añade a `~/.gemini/config/mcp_config.json` (o abre **Plugins → Installed → MCP Servers → Copy Config File Path** en Antigravity App):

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

Ejecuta `/mcp` en la CLI de Antigravity para comprobar o recargar el servidor.

#### Muse Code

Registra en un solo comando (escribe en `~/.config/muse/settings.json`; pasa `--project` para `<repo>/.mcp.json`):

```bash
# Global (~/.config/muse/settings.json)
muse mcp add rustgraph -- rustgraph mcp --root /path/to/repo

# Por proyecto (<repo>/.mcp.json)
muse mcp add rustgraph --project -- rustgraph mcp --root /path/to/repo
```

#### Cliente MCP stdio genérico

Cualquier cliente MCP stdio usa la misma estructura; define `RUSTGRAPH_DATA_DIR` en `env` para fijar el directorio de índices:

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

### Pruébalo en tu propio repositorio en 10 segundos

No te fíes solo de los números del README: ejecuta estos 3 comandos en cualquier repo para medir el tiempo real de indexación, el tamaño de la base y un resumen de diff:

```bash
time rustgraph --root /path/to/your-repo index
rustgraph --root /path/to/your-repo status
rustgraph --root /path/to/your-repo review-brief --base HEAD --format markdown
```

Orden de resolución del directorio de datos: `--data-dir` → `RUSTGRAPH_DATA_DIR` → `$XDG_CACHE_HOME/rustgraph` → `$HOME/.cache/rustgraph`. Añade `--readonly` para servir consultas sin escribir ni sincronizar.

## Arquitectura de un vistazo

```mermaid
flowchart LR
    S["15 lenguajes (Tree-sitter + SQL DDL)"]
    DB["SQLite STRICT (schema_version=3) + graph.csr.bin"]
    RO["VFS sin escrituras (t3_strict_ro) y aislamiento Git worktree"]
    OUT["12 herramientas MCP y CLI (Markdown compacto por defecto)"]
    S --> DB
    DB --> RO
    RO --> OUT
```

El workspace de Cargo consta de 3 crates bien delimitados:

- `crates/t3-core` — primitivas seguras (`#![forbid(unsafe_code)]`): `SafePathGuard`, `FlockGuard`, `VerifiedProjectIdentity`, `WorktreeContext`, `ro_vfs`, `sha256_hex`, `T3Error` / `T3Result`.
- `crates/t3-rustgraph` — motor estático de grafos para 15 lenguajes: Tree-sitter (Rust, TypeScript/TSX, JavaScript, Python, Go, SQL, Shell, Swift, C, C++, PowerShell, Java, Kotlin, Objective-C, Zig), DDL SQL determinista, almacén SQLite `STRICT`, caché CSR binaria y generación de contexto acotado.
- `crates/rustgraph-mcp` — binario único `rustgraph` (`#![forbid(unsafe_code)]`): CLI y servidor MCP JSON-RPC sobre stdio.

El almacenamiento emplea tablas SQLite `STRICT` (`schema_version = 3`, 12 tablas auxiliares `WITHOUT ROWID`, diario `DELETE` sin residuos `-wal`/`-shm`, `auto_vacuum = INCREMENTAL`) junto a una caché binaria CSR desechable ligada por generación (`graph.csr.bin`, decodificación segura verificada; SQLite sigue siendo la fuente de verdad). El presupuesto de memoria residente se ajusta con `RUSTGRAPH_RESIDENT_BUDGET_MB` (por defecto `64 MiB`, rango `16..=512 MiB` gestionados, no un límite duro de RSS).

## 12 herramientas MCP y referencia CLI

### Herramientas MCP

Las 12 herramientas `rustgraph_*` se exponen mediante stdio JSON-RPC (`initialize`, `tools/list`, `tools/call`):

| Herramienta | Requerido | Opcional | Propósito |
|---|---|---|---|
| `rustgraph_status` | — | `sync`, `format` | Estadísticas del índice |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | Resumen de módulos y hubs |
| `rustgraph_search` | `query` o `queries` (máx. 8) | `lang`, `kind`, `limit`, `context_lines` (`0..10`), `with_body`, `format` | Buscar símbolos/literales; lote de hasta 8 en un snapshot, ventana auto ±5 líneas |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | Rastrear llamadas entrantes |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | Rastrear llamadas salientes |
| `rustgraph_impact` | `symbol` | `depth`, `format` | Símbolos y archivos afectados |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | Impacto, hermanos y pruebas |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `inline_snippets`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | Paquete acotado de evidencia (con diff; hasta 4 cuerpos + 1 llamador por defecto, `inline_snippets:false` desactiva) |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes` (def. `32768`), `max_bytes_per_snippet` (def. `16384`), `format` | Leer fragmentos de evidencia en lote |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes` (def. `12288`; usa `4096` para `<= 4 KB`), `inline_snippets`, `max_depth`, `max_tests`, `format` | Resumen para diffs/rangos con `-old/+new` y Top-K llamadores/guardas a ±6 líneas |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | Archivos que suelen cambiar juntos |
| `rustgraph_select_tests` | Al menos uno: `changed_files`, `changes`, `base_ref`, `include_diff=true` | `max_tests`, `format` (más entradas de diff/archivos) | Plan mínimo de tests con cobertura de obligaciones |

Las 12 herramientas devuelven **Markdown compacto por defecto** (`-55.07%` de carga combinada frente a JSON; pasa `"format": "json"` para JSON estructurado, mientras la CLI `status`/`index`/`hook` conserva JSON por defecto para scripts). Acepta alias tolerantes (`relPath`/`path`, `files`/`paths`, `target`, `changes[]` abreviado), lectura en vivo `"path:42"` / `"path:L10-L40"` sin `fileSha` y rechaza el **100%** de cualquier `projectRoot` fuera del workspace.

### Referencia CLI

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

Ejemplos habituales:

```bash
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
rustgraph context-pack --diff --budget 4096 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --diff --max-tests 10 --format markdown
rustgraph read-evidence src/lib.rs:10-40 src/main.rs:1-20 --format markdown
RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly
```

## Benchmarks medidos y evolución en 11 versiones

Todas las mediciones provienen de compilaciones **Release en Apple Silicon (macOS)** en directorios temporales aislados y **sin filtrar muestras lentas**. Los tres niveles de latencia —**CSR residente en proceso** (`µs`), **MCP stdio persistente** (`ms`) y **CLI en frío** (`ms`)— se reportan siempre por separado.

### 1. Benchmark emparejado de corrección y auditoría en repo real (v0.10.0 vs. sin grafo)

Evaluado en **72 ejecuciones emparejadas en repositorio real con 4 agentes de programación** (24 correcciones de bugs: 6 bugs reales × 4 agentes + 48 investigaciones/auditorías):

| Métrica | Base sin grafo | Con RustGraph v0.10.0 | Impacto neto |
|---|---:|---:|---|
| **Tasa de acierto al primer intento (24 ejecuciones)** | Base (sin grafo) | **`24/24`** (`140/140` tests offline en verde) | Correcciones verificadas |
| **Tokens totales en corrección (24 ejecuciones)** | `12.80M` | **`6.88M`** | **`-46.3%`** |
| **Tokens de entrada no cacheados (24 ejecuciones)** | `1.14M` | **`0.73M`** | **`-35.8%`** |
| **Tiempo acumulado de corrección (24 ejecuciones)** | `1,035 s` | **`812 s`** | **`-21.6%`** (**`-16.0%`** incl. índice en frío) |
| **Lecturas nativas / grep a ciegas (24 ejecuciones)** | `228` | **`36`** | **`-84.2%`** |
| **Total combinado 72 ejecuciones (24 + 48)** | `56/72` aciertos | **`57/72` aciertos** | Tokens **`-33.1%`**, tiempo **`-11.3%`** |
| **Latencia de cola P95 en auditoría multiarchivo** | P95 base | Cola reducida | **`-30.0%`** latencia P95 |

> **Nota honesta de compromiso:** En revisiones a ciegas estrictamente de solo lectura, depender solo de resúmenes comprimidos del grafo sin invocar `read_evidence` para comprobar las guardas completas de flujo puede generar falsos positivos. Combina siempre el grafo con `read_evidence` en auditorías complejas.

### 2. Evolución del motor en 11 versiones en el mismo host (v0.1.0 → v0.10.0)

Mismo equipo (**repositorio real Rust+TS de 771 archivos**, sin filtrar muestras lentas):

| Carga de trabajo (771 archivos Rust+TS) | v0.1.0 | v0.10.0 | Mejora neta |
|---|---:|---:|---|
| **Búsqueda de símbolo (1 término)** | `536.2 ms` | **`26.4 ms`** | **`20.3×`** |
| **Primera consulta MCP en frío** | `415.9 ms` | **`27.3 ms`** | **`15.3×`** |
| **Búsqueda en lote (4 términos)** | `1,890 ms` | **`170.6 ms`** | **`11.1×`** |
| **Hook mixto en worktree enlazado** | `38.6 ms` | **`9.98 ms`** | **`3.9×`** (**`6.2×`** vs. `v0.9.0`) |
| **RAM pico MCP residente (RSS)** | `106.5 MiB` | **`46.7 MiB`** | **`-56%`** (**`2.3×`**) |
| **Cobertura de símbolos extraídos** | `18,897` | **`29,043`** | **`+53.7%`** |
| **Seguridad sin escrituras (solo lectura)** | — / verificado | **`26/26` cero escrituras** | **`100%`** solo lectura |

> **Nota honesta de compromiso:** Frente a `v0.1.0` (sin archivo lateral CSR binario y con menos dimensiones extraídas), la indexación en frío y la incremental por archivo asumen compromisos explícitos de espacio/tiempo; aun así, `v0.10.0` indexa en frío **`1.39×–2.00×`** más rápido que `v0.7.0` y la incremental es **`-34.8%`** más rápida que `v0.9.0`.

### 3. Comparativa directa frente a herramientas CodeGraph populares

Mismo **monorepo multilenguaje de 598 archivos** (521 archivos indexados / ~12.5k símbolos / ~78.7k aristas) y **benchmark dorado de 35 tareas en 6 lenguajes**:

| Métrica | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **Indexación en frío** | **`0.93 s`** (`16.5×` / `3.5×` / `284×` más rápido) | `15.31 s` | `3.29 s` | `263.8 s` |
| **Incremental (1 archivo)** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **Sincronización no-op** | **`5–13 ms`** (informe / real) | `371 ms` | `701 ms` | `235.1 s` |
| **Tamaño del índice en disco** | **`35.4 MB`** | `124.5 MB` (`3.5×`) | `208.5 MB` (`5.9×`) | `256.9 MB` (`7.3×`) |
| **Pico OS RSS** | **`112.3 MB`** (CSR `11.0 MiB`; MCP `~143–149 MiB`) | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **Tamaño de distribución** | **`~30 MiB`** (15 leng.) / **`~10 MiB`** (6 leng.) | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **`search` P50** (CSR / MCP / CLI frío)² | **`4.63 µs`** / **`0.30 ms`** / **`9.5 ms`** | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50** (CSR / MCP / CLI frío)² | **`23.7 µs`** / **`0.26 ms`** / **`18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50** (CSR / MCP / CLI frío)² | **`36.2 µs`** / **`0.27 ms`** / **`22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **Hook RO / inicio frío MCP** | **`0.20–0.24 ms`** RO (0 escrit.) / **`3.47 ms`** MCP P50 | — | — | — |
| **F1 dorado (35 tareas, 6 leng.)** | **`0.8837`** raw / **`0.9548`** (`--lang`, `97.94%` R) | `0.5281` | `0.4904` | `0.2987` |

1. `31.1 ms` en edición local de cuerpo de función; `58 ms` informe / `66.0 ms` real en la ejecución de 15 lenguajes (`69.9 ms` añadiendo una función aislada).
2. Tres niveles estrictamente separados: **CSR en proceso** = consulta en memoria ya cargada (no CLI fría); **MCP** = extremo a extremo stdio persistente; **CLI en frío** = subproceso nuevo (mismo modelo que herramientas externas).
3. `codebase-memory-mcp` ejecuta un daemon en segundo plano; `/usr/bin/time -l` solo mide el lanzador CLI y excluye la RSS del daemon.

### 4. A/B de tres versiones en el mismo host (v0.10.0 vs. v0.9.0)

A/B serial alternado (`v0.7.0` / `v0.9.0` / `v0.10.0`) sobre corpus anonimizados (`Small-Rust`, `Large-RustTS` con worktree enlazado `P1a-wt`, `Large-Polyglot`, `Corpus503`; todos `schema_version = 3`, sin filtrado de muestras lentas):

| Carga de trabajo | v0.9.0 | v0.10.0 | Mejora neta |
|---|---:|---:|---|
| `hook-mixed` (`Large-RustTS` wt enlazado, n=25) | P50 `59.475` / P95 `61.215 ms` | P50 `7.678` / P95 `8.294 ms` | `-87.1%` / `7.75×` (`5.97×` vs `v0.7.0`); idéntico byte a byte |
| `impact(depth=3)` Store RO (sin CSR, n=10) | `hot_sym_1` `293.258 / 300.908`; `hot_sym_2` `296.123 / 310.531 ms` | `238.711 / 247.721`; `239.475 / 251.941 ms` | P95 `-17.68%` / `-18.87%` (P50 `-18.60%` / `-19.13%`); idéntico |
| Incremental por archivo `index` P50 (n=10) | RustTS `419.909`; Polyglot `320.135`; `P1a-wt` `627.568`; Small `153.188 ms` | `276.969`; `212.560`; `453.425`; `139.002 ms` | `-34.0%` / `-33.6%` / `-27.8%` / `-9.3%` |
| P4 MCP persistente `edit → search` (n=12) | Comentario `427.558` (P95 `440.965`); `pub fn` `1,370.574 ms` | `258.347` (P95 `264.692`); `1,297.670 ms` | Comentario `-39.6%`; `pub fn` nuevo `-5.3%` |
| Búsqueda en lote de 4 términos P50 (n=10) | RustTS `220.658`; Small `37.547`; Polyglot `140.308 ms` | `181.807`; `34.917`; `132.558 ms` | `-17.6%` (`9.49×` vs `v0.7.0`) / `-7.0%` / `-5.5%`; 4/4 aciertos |
| Índice en frío P50 (n=3) | RustTS `3,628.271`; Polyglot `1,389.292`; Small `370.552 ms` | `3,514.593`; `1,378.895`; `373.920 ms` | `-3.1%` (`-30.7%` vs `v0.7.0`) / `-0.75%` / `+0.91%` (divulgado) |
| Primera consulta MCP RO en frío + RSS (n=10) | `Large-RustTS` `25.333 ms` (RSS `46.375 MiB`) | `24.962 ms` (RSS `46.516 MiB` / máx. `48.578 MiB`) | `-1.46%` (`<= 35 ms`, cero regresiones) |
| Tiempo real `hook-bare` (n=25) | Small `5.669`; RustTS `5.969 ms` | Small `5.464` (P95 `6.085`); RustTS `5.843 ms` (P95 `6.604 ms`) | `P95(bare)-P95(ver)` = `0.737 ms` / `1.346 ms` |
| Líneas rojas y guardas de equivalencia | `Corpus503` cadena 8 KB `40/40` | `706/706` tests; `13/13` contrato; L2a `0` dif.; `Store == Resident` `0`; `40/40`; RO `34/34` | `0` diferencias semánticas; `0` escrituras |

Divulgaciones: (1) Tres objetivos a largo plazo en `.t3/goals.json` (`220 / 180 / 250 ms`) miden actualmente `277.0 / 212.6 / 258.3 ms`. (2) El reloj de pared de CLI `hook-bare` (`5.46–5.84 ms`) incluye `~4.3–4.8 ms` de sobrecarga de inicio/cierre de proceso en macOS (Rust `main` `~1.02 ms`, sin restar constantes del SO). (3) El worktree enlazado `P1a-wt` presenta un delta `1-ULP` de orden de suma IEEE-754 `f64` en `cg_pagerank` (`1.355e-20`) con `0` diferencias en `fan_in` y `community_id`.

<details>
<summary>Suites de regresión reproducibles dentro del repositorio (10 fixtures)</summary>

- [crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs) — Llamadas entre archivos en 4 lenguajes (44 casos) y hook de worktree
- [crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs) — Renombres `git mv`, `public_api_guard` y obligaciones de diff
- [crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs) — Poda segura de stdlib Node/Python y precisión de alias/variantes Rust
- [crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs) — Alias propios de `Result`/`Option` y receptores `impl` divididos
- [crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs) — Firmas entre crates y auditorías estáticas `.rmeta`/`build.rs`
- [crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs) — Deduplicación multi-worktree (`cg_wt_shares`) y reducción de `cg_edges`
- [crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs) — Precisión de `type_ref`, `rpc_dispatch` y DDL SQL en línea
- [crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs) — Caché de salud, aceleración incremental y llamadores de producción primero
- [crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs](crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs) — Markdown compacto, `read_evidence` en vivo, alias tolerantes y `review_brief`
- [crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs) — Campos en 4 lenguajes, referencias de valor, llamadas multilínea, `select_tests` y decaimiento `1/N`

</details>

## Límites de ingeniería: Tree-sitter vs. LSP

RustGraph es un **analizador heurístico estático basado en Tree-sitter AST + hechos de imports/receptores/tipos, no un compilador completo ni un servidor LSP**. En su propio repositorio Rust de 3 crates (74 archivos indexados), la resolución estática de `calls` es **`55.18%`** (`4,716 / 8,547`; grafo completo **`64.54%` → `67.89%`**). Por diseño, deja sin resolver crates externos, despacho dinámico y expansión de macros antes que adivinar por nombre final y fabricar falsos llamadores.

| Lo que RustGraph resuelve | Lo que RustGraph deliberadamente no adivina (delegar al compilador / LSP) |
|---|---|
| Indexación multilenguaje en milisegundos para 15 lenguajes sin compilar ni precalentar el workspace | Inferencia completa de tipos en crates externos, paquetes de terceros o límites genéricos/traits complejos |
| Aislamiento estricto de Git worktrees enlazados y hooks de solo lectura sin escrituras en `< 5 ms` | Expansión de macros procedimentales/declarativas y generación de código en compilación |
| Grafos de llamadas/impacto guiados por imports, re-exportaciones, alias y receptores, contexto acotado, `review_brief` (`12 KiB` por defecto) y selección mínima de tests | Despacho dinámico o reflexión en ejecución, suposiciones por nombre final entre módulos no relacionados o sustituir a `cargo check` / `tsc` / `go vet` / LSP |

## Documentación y licencia

- [CHANGELOG.md](CHANGELOG.md) — notas de versión, comparativas medidas por versión y notas de esquema.
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — compuertas de lanzamiento y contrato de versión.
- [LICENSE](LICENSE) — licencia MIT.
