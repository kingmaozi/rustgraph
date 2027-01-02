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

[English](README.md) | [简体中文](README.zh-CN.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | **Español**

Deja de permitir que tus agentes de IA quemen tu cuota lanzando ráfagas ciegas de `grep` y leyendo decenas de archivos completos en repositorios grandes. RustGraph es un motor local de grafos de código y servidor MCP en un único binario escrito en Rust 100% seguro: 15 lenguajes, cero red, cero telemetría, aislamiento estricto de Git worktrees y **perfiles de contexto adaptativos de 5 roles (`--profile worker|build|coding|review|explorer`)** con compatibilidad Clippy para Rust `1.101.0`.

<p align="center"><img src="assets/benchmark-overview-en.png" alt="Resumen de benchmarks de RustGraph v0.11.0: -49.2% de tokens totales, -24.0% tiempo de corrección, 88.9% precisión en revisión profunda, 24/24 a la primera y búsqueda 20.3x más rápida" width="100%" /></p>

## ¿Por qué RustGraph?

| Dimensión | Sin grafo (`grep` ciego / lectura completa) | Con RustGraph v0.12.0 |
|---|---|---|
| **Consumo de tokens y límites de tasa** | Lee archivos enteros a ciegas (`12.80M` tokens totales, `228` lecturas/búsquedas nativas), agotando cuotas | **`-49.2%`** tokens totales (`6.51M`), **`-36.1%`** entrada no cacheada (`0.73M`), **`-82.5%`** menos lecturas/`grep` (`40` llamadas), además de **`-43.4%`** en búsqueda de bugs (48 ejec.) |
| **Velocidad real y aciertos al primer intento** | Navegación lenta en varios turnos (`1,035 s` acumulados) que suele perder llamadores indirectos | **`-24.0%` más rápido** (`787 s`, aún **`-19.0%`** incl. índice en frío) + **`24/24` a la primera** (`140/140` tests de regresión en verde) + **`-43.2%`** latencia P95 en auditoría (`260.9 s → 148.3 s`) |
| **Llamadores, radio de impacto y revisión de diffs** | `grep` ignora cadenas entre archivos, re-exportaciones y aislamiento de worktrees | Búsqueda en **`26.4 ms`**, hook RO en worktree **`6.6 ms`** (`< 10 ms`, `0` escrituras; `0.20–0.24 ms` en proceso), **`88.9%`** precisión en revisión profunda (`+18.9pp`, `1 FP` vs `3 FP` en verificación híbrida) |
| **Tamaño, lenguajes y privacidad** | Daemons pesados de Node/Python/Docker/LLM (`209–336 MB` dist, `2–3 GB` RAM) | Un binario **`~30 MiB`** en Rust seguro (`~10 MiB` núcleo de 6 lenguajes), RAM pico MCP **`46.6 MiB`**, primera consulta MCP en frío **`25.2 ms`**, 15 lenguajes, cero red ni telemetría |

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
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `inline_snippets`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `profile`, `format` | Paquete acotado de evidencia (con diff; `profile` opcional para `worker\|build\|coding\|review\|explorer`, omitido = salida por defecto idéntica byte a byte; hasta 4 cuerpos + 1 llamador por defecto, `inline_snippets:false` desactiva) |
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
  context-pack [--profile worker|build|coding|review|explorer] [--snippets | --no-snippets] [--diff] [--base REF] [--changes-json JSON] [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--snippets | --no-snippets] [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--diff] [--base REF] [--changes-json JSON] [--file F]... [--max-tests N] [--format markdown|json]
  read-evidence <REF>... [--ref REF]... [--max-bytes N] [--max-per-snippet N] [--format markdown|json]
  --version, -V | --help, -h
```

Ejemplos habituales:

```bash
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
rustgraph context-pack --diff --budget 4096 --format markdown
rustgraph context-pack --profile explorer --query "open_or_sync" --budget 8000 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --diff --max-tests 10 --format markdown
rustgraph read-evidence src/lib.rs:10-40 src/main.rs:1-20 --format markdown
RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly
```

## Benchmarks medidos y evolución en 13 versiones

Todas las mediciones provienen de compilaciones **Release en Apple Silicon (macOS)** en directorios temporales aislados y **sin filtrar muestras lentas**. Los tres niveles de latencia —**CSR residente en proceso** (`µs`), **MCP stdio persistente** (`ms`) y **CLI en frío** (`ms`)— se reportan siempre por separado.

### 1. Benchmarks emparejados de 5 roles en repositorios reales (v0.12.0 vs. sin grafo)

Evaluado en **ejecuciones emparejadas en repositorios reales cubriendo los 5 perfiles de rol** (`worker` corrección de bugs, `review` revisión profunda de diffs, `explorer` exploración de causa raíz de solo lectura, `coding` correcciones críticas de alto riesgo y `build` construcción multiarchivo de funcionalidades):

| Métrica / Rol | Base sin grafo | Con RustGraph v0.12.0 | Impacto neto |
|---|---:|---:|---|
| **`worker` — Acierto al primer intento (24 ejec.)** | Base (sin grafo) | **`24/24`** (`140/140` tests offline en verde) | Correcciones verificadas |
| **`worker` — Tokens totales y no cacheados (24 ejec.)** | `12.80M` tot. / `1.14M` no cach. | **`6.51M`** tot. / **`0.73M`** no cach. | **`-49.2%`** totales, **`-36.1%`** no cacheados, **`-82.5%`** lecturas ciegas (`228 → 40`) |
| **`worker` — Tiempo acumulado de corrección (24 ejec.)** | `1,035 s` | **`787 s`** | **`-24.0%`** (**`-19.0%`** incl. índice en frío) |
| **Búsqueda de bugs y auditoría (48 estrictas)** | `57.56M` / P95 `260.9 s` | **`32.56M`** / P95 **`148.3 s`** | Tokens **`-43.4%`**, no cacheado **`-21.1%`**, tiempo **`-11.1%`** / cola P95 **`-43.2%`** |
| **`review` — Revisión profunda multiarchivo (12 híbridas)** | `70.0%` (`7 TP / 3 FP`), líneas exactas `21/56`, `32.81M` tokens | **`88.9%`** (`8 TP / 1 FP`), líneas exactas **`23/56`**, **`30.90M`** tokens | Precisión **`+18.9pp`**, FP **`3 → 1`**, tokens **`-5.8%`** |
| **`explorer` — Causa raíz de solo lectura (36 ejec. / 9 tareas)** | `88.9%` acierto (`4` FP) | **`91.7%`** (`33/36`), prec. **`95.7%`** (`3` FP), **`108/108`** líneas exactas | **`+2.8pp`** vs sin grafo (`+5.6pp` vs `v0.11.0`), **`-30.8%`** tokens (`-46.0%` principal), **`-9.2%`** tiempo incl. frío (`-18.0%` vs `v0.11.0`, `-26.8%` principal), CLI **`-46.5%`** |
| **`coding` — Correcciones críticas de alto riesgo (24 ejec. / 4 tareas)** | Base (sin grafo) | **`100%`** acierto conductual al primer intento (`69/69` tests) | **`+3.8%` a `+4.1%`** más rápido incl. frío (`+13.0%` principal); **`+5.7%`** total y **`+5.6%`** no cacheado en principales (hasta **`+41.5%`** / **`+34.5%`** en 4 crates) |
| **`build` — Funcionalidades multiarchivo (24 ejec. / 6 tareas)** | `625/740` subtests, `71.4%` macro global | **`100%`** compila (`24/24`), **`625/740`** micro (`+1.2pp` vs `v0.11.0`), **`5W / 15T / 4L`** | **`+10.4%`** ahorro tokens, **`+18.6%`** más rápido incl. frío (**`1.23×`**), **`+1.4pp`** macro en entornos activos (`70.1%` global `-1.4pp` por 1 entorno retirado) |

> **Nota honesta de compromiso:** En modo estricto sin relectura nativa, la revisión profunda alcanza `50.0%` (`6 TP / 6 FP`) frente a **`88.9%` (`8 TP / 1 FP`)** con verificación híbrida. En `coding`, tareas estrechas de 2 archivos con símbolos ya nombrados añaden una ligera sobrecarga frente a tareas de varios crates. En `build`, los entornos activos ganan `+1.4pp` macro (`5W / 15T / 4L`), mientras que la media global (`70.1%` vs `71.4%`, `-1.4pp`) refleja un único entorno retirado atípico. Todas las muestras se conservan sin filtrado.

### 2. Evolución del motor en 13 versiones en el mismo host (v0.1.0 → v0.12.0)

Mismo equipo (**repositorio real Rust+TS de 771 archivos**, sin filtrar muestras lentas):

| Carga de trabajo (771 archivos Rust+TS) | v0.1.0 | v0.12.0 | Mejora neta |
|---|---:|---:|---|
| **Búsqueda de símbolo (1 término)** | `536.2 ms` | **`26.4 ms`** | **`20.3×`** |
| **Primera consulta MCP en frío** | `415.9 ms` | **`26.5 ms`** (base `25.2 ms`) | **`15.7×`** (**`15.3×+`**) |
| **Búsqueda en lote (4 términos)** | `1,890 ms` | **`170.6 ms`** | **`11.1×`** |
| **Hook mixto en worktree enlazado** | `38.6 ms` | **`6.5 ms`** | **`5.9×`** (**`9.6×`** vs. `v0.9.0` `62.3 ms`, `< 8 ms · 0 escrit.`) |
| **RAM pico MCP residente (RSS)** | `106.5 MiB` | **`47.0 MiB`** (base `46.6 MiB`) | **`-56%`** (**`2.3×`**) |
| **Cobertura de símbolos extraídos** | `18,897` | **`29,043`** | **`+53.7%`** |
| **Seguridad sin escrituras (solo lectura)** | — / verificado | **`100%` (`0` escrituras)** | **`0` sidecars** |

> **Nota honesta de compromiso:** Frente a `v0.1.0` (sin archivo lateral CSR binario y con menos dimensiones extraídas), la indexación en frío y la incremental por archivo asumen compromisos explícitos de espacio/tiempo. `v0.12.0` deja intacta la ruta incremental de 1 archivo de `v0.11.0` (línea base `290.1 ms`), preserva salida `context-pack` por defecto idéntica byte a byte (`10/10` MD y `10/10` JSON) y añade perfiles `--profile` de 5 roles junto con compatibilidad Clippy para Rust `1.101.0`.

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

### 4. A/B de cero regresiones del motor en el mismo host (v0.12.0 vs. v0.11.0, 7/7 PASS)

A/B serial alternado (`v0.11.0` vs. `v0.12.0`) sobre corpus anonimizados (`Small-Rust`, `Large-RustTS` y `Corpus503`; todos `schema_version = 3`, sin filtrado de muestras lentas):

| Carga de trabajo | v0.11.0 | v0.12.0 | Impacto / Guarda |
|---|---:|---:|---|
| Paridad byte a byte sin `--profile` (10q @ `8000 B`) | `10/10` MD, `10/10` JSON | `10/10` MD, `10/10` JSON | `10/10` MD y `10/10` JSON idénticos (`0 B` dif.) |
| `Corpus503` `8000 B` `context_pack_v3 → read_evidence` (10q) | `10/10` (`4/4 [ok]`) | `10/10` (`4/4 [ok]`) | `>=4 refs`, `4/4 [ok]`; frío `1,902.7 → 1,886.7 ms` |
| `Large-RustTS` `hook-mixed` (n=20) | P50 `6.48` / P95 `6.97 ms` | P50 `6.51` / P95 `6.99 ms` | `< 8 ms`; `20/20` reales, `0/20` alucinaciones |
| `Corpus503` `search` y `hook` miss (n=20) | `70.60 ms` / `5.88 ms` | `60.60 ms` / `5.73 ms` | `search` `-14.2%` / `hook` `-2.6%`; `0/20` falsos |
| `Large-RustTS` `index` en frío (`771f / 29,043s`) | `5,586.4 ms` (`99.97 MiB`) | `5,513.2 ms` (`99.96 MiB`) | `-1.3%` en frío (ruta incremental `v0.11.0` `290.1 ms` intacta) |
| Primera consulta MCP RO en frío (n=7) | P50 `27.04 ms` (`46.81 MiB`) | P50 `26.47 ms` (`46.98 MiB`) | `-2.1%` latencia; `12` herramientas + enum `profile` |
| Presupuesto `--profile` (`4–10 KB`) y `--no-snippets` (`8000 B`) | `0` perfiles | `5/5` `<= budget_bytes`; `0` fugas `\|>` (`coding`/`explorer`) | `5` roles (`4000–10240 B`); `4/4` comprobaciones `--no-snippets` (`8000 B`) |
| Verificación `--readonly` SHA-256 sin escrituras | `100%` PASS (`0` escrit.) | `100%` PASS (`0` escrit.) | `100%` PASS (`0` sidecars) |
| Tests del workspace y toolchains Rust | `706+` tests | `729/729` tests (`0` omitidos) | `0` avisos Clippy en Rust `1.100.1` y `1.101.0` |

Divulgaciones: (1) Omitir `--profile` / `profile` produce Markdown y JSON idénticos byte a byte a `v0.11.0`. (2) Los resultados empíricos de 5 roles conservan todas las muestras sin filtrado y reportan por separado entornos activos/principales y matriz completa. (3) `schema_version = 3`, ABI `t3-rustgraph` `0.1.0`, 12 herramientas MCP, `0` nuevos `unsafe` y solo lectura sin escrituras permanecen intactos.

<details>
<summary>Suites de regresión reproducibles dentro del repositorio (16 fixtures)</summary>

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
- [crates/t3-rustgraph/tests/v011_pack_budget.rs](crates/t3-rustgraph/tests/v011_pack_budget.rs) — Preservación de `evidence_refs` legibles en `context_pack_v3 → read_evidence` bajo presupuesto compacto
- [crates/t3-rustgraph/tests/v011_review_brief.rs](crates/t3-rustgraph/tests/v011_review_brief.rs) — Leyenda diff, lista de verificación de 3 pasos y `review-brief` más ligero
- [crates/t3-rustgraph/tests/v011_compound_recall.rs](crates/t3-rustgraph/tests/v011_compound_recall.rs) — Intersección de sub-tokens indexados para recuperación cruzada y guarda anti-alucinación
- [crates/rustgraph-mcp/tests/v011_search_and_callers.rs](crates/rustgraph-mcp/tests/v011_search_and_callers.rs) — Avisos de truncamiento en `search` y ventanas de guarda `|>` de 1 salto en `callers(<=8)`
- [crates/t3-rustgraph/tests/v012_role_profiles.rs](crates/t3-rustgraph/tests/v012_role_profiles.rs) — Formato `ContextProfile` de 5 roles, cumplimiento de presupuesto, paridad por defecto y guardas `--no-snippets`
- [crates/rustgraph-mcp/tests/v012_role_profiles.rs](crates/rustgraph-mcp/tests/v012_role_profiles.rs) — Tests de contrato E2E para CLI `context-pack --profile` y MCP `rustgraph_context_pack.profile`

</details>

## Límites de ingeniería: Tree-sitter vs. LSP

RustGraph es un **analizador heurístico estático basado en Tree-sitter AST + hechos de imports/receptores/tipos, no un compilador completo ni un servidor LSP**. En su propio repositorio Rust de 3 crates (74 archivos indexados), la resolución estática de `calls` es **`55.18%`** (`4,716 / 8,547`; grafo completo **`64.54%` → `67.89%`**). Por diseño, deja sin resolver crates externos, despacho dinámico y expansión de macros antes que adivinar por nombre final y fabricar falsos llamadores.

| Lo que RustGraph resuelve | Lo que RustGraph deliberadamente no adivina (delegar al compilador / LSP) |
|---|---|
| Indexación multilenguaje en milisegundos para 15 lenguajes sin compilar ni precalentar el workspace | Inferencia completa de tipos en crates externos, paquetes de terceros o límites genéricos/traits complejos |
| Aislamiento estricto de Git worktrees enlazados y hooks de solo lectura sin escrituras en `< 10 ms` (`6.6 ms`) | Expansión de macros procedimentales/declarativas y generación de código en compilación |
| Grafos de llamadas/impacto guiados por imports, re-exportaciones, alias y receptores, contexto acotado, `review_brief` (`12 KiB` por defecto) y selección mínima de tests | Despacho dinámico o reflexión en ejecución, suposiciones por nombre final entre módulos no relacionados o sustituir a `cargo check` / `tsc` / `go vet` / LSP |

## Documentación y licencia

- [CHANGELOG.md](CHANGELOG.md) — notas de versión, comparativas medidas por versión y notas de esquema.
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — compuertas de lanzamiento y contrato de versión.
- [LICENSE](LICENSE) — licencia MIT.
