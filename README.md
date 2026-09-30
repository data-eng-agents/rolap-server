# OlapAssist

A Rust ROLAP (Relational OLAP) server that lets Excel PivotTables and Power BI
query ClickHouse and Apache Doris live, over the XMLA/MDX protocol — no cube
processing, no data duplication.

> **Status:** pre-MVP / architecture & planning stage. See
> [`docs/ROADMAP.md`](docs/ROADMAP.md) for where we are and
> [`docs/SPEC.md`](docs/SPEC.md) for what "done" means for v1.

## What this is

Think of it as an open-source, Rust-native alternative to eMondrian /
Mondrian, purpose-built for modern columnar warehouses:

```
Excel / Power BI  →  XMLA (SOAP/HTTP)  →  OlapAssist  →  SQL  →  ClickHouse / Doris
```

`OlapAssist` exposes an `/xmla` endpoint that Excel's "Analysis Services" data
connector and Power BI's XMLA endpoint can talk to directly. Queries arrive as
MDX, get resolved against a semantic model (cubes, dimensions, hierarchies,
measures) you define in YAML, get compiled to dialect-specific SQL, and the
result set is reshaped back into the multidimensional `MDDataSet` format the
client expects.

## Why

- **eMondrian** does this, but it's Java/JDBC and wasn't designed for
  columnar engines like ClickHouse or Doris.
- **XLTable** does this for modern warehouses, but it's closed-source SaaS.
- Nobody has built the Rust-native, ClickHouse/Doris-first version yet.

See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for the full design
rationale, including why this project deliberately does **not** try to be a
full MDX/DAX engine from day one.

## Components

### Desktop Application — OlapAssist Studio

A Tauri 2 + Vue 3 desktop application for managing OlapAssist servers:

| View | Purpose |
|------|---------|
| **Dashboard** | Server status, connection health, recent queries |
| **Connections** | Add/edit/test ClickHouse/DuckDB connections, set active DB |
| **Schema Workspace** | Monaco YAML editor + outline tree + load-on-server |
| **Query Console** | Monaco MDX editor + results grid + history + CSV export |
| **XMLA Explorer** | Discover requests (table/raw/pretty XML), SOAP viewer |
| **Settings** | OlapAssistServer URL (remote support), active DB, session |

**Frontend stack:** Vue 3 + Vite + Pinia + Vue Router + TanStack Table + Monaco Editor + Vue Flow + Tailwind.

**Backend:** Tauri commands forward to the server's `/xmla` endpoint over HTTP (reqwest, no-proxy). MDDataSet responses are parsed into `{columns, rows}` grids in `crates/rolap-desktop/src/xmla.rs`.

### Core Server Crates

| Crate | Purpose |
|-------|---------|
| `rolap-xmla` | SOAP/XMLA HTTP endpoint (axum), Discover/Execute, faults |
| `rolap-mdx` | MDX lexer/parser (logos + chumsky) → AST |
| `rolap-ir` | OLAP IR + Relational IR, the semantic query core |
| `rolap-semantic` | Schema model: cubes, dims, hierarchies, roles, YAML loader |
| `rolap-sql` | Relational IR → dialect SQL (ClickHouse / Doris) |
| `rolap-connector` | DatabaseConnector trait + ADBC/native/MySQL backends |
| `rolap-governor` | Query governance: timeouts, cardinality limits, cancellation |
| `rolap-audit` | Query log types + pluggable sinks (Turso default) |
| `rolap-license` | Ed25519 entitlement verification |
| `rolap-cli` | `olapassist` binary: init, start, schema, query, explain, license… |
| `rolap-server` | Composition root: wires everything into one binary |

### Desktop Application — OlapAssist Studio

| Crate | Purpose |
|-------|---------|
| `rolap-desktop` | Tauri-based desktop app for server management |
| `rolap-desktop` UI | Vue 3 + Tauri 2 frontend for server management |

## Quick Start

```bash
# Build everything
cargo build --workspace

# Run tests
cargo test --workspace

# Generate documentation
cargo doc --workspace --no-deps
# Open target/doc/rolap/index.html in your browser
```

### Run the Server

```powershell
# Set environment variables (PowerShell)
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$env:ROLAP_SCHEMA = "crates/rolap-ir/tests/fixtures/foodmart.yaml"
$env:ROLAP_CLICKHOUSE_ENDPOINT = "127.0.0.1:9000"
$env:ROLAP_CLICKHOUSE_USER = "rolap"
$env:ROLAP_CLICKHOUSE_PASSWORD = "rolap"
$env:ROLAP_CLICKHOUSE_DATABASE = "foodmart"

# Run with MSVC toolchain (Windows)
Start-Process cmd -ArgumentList "/c", "cargo run -p rolap-server" -WorkingDirectory "F:\MyProjects\ROLAP" -NoNewWindow

# Point Excel/Power BI at:
#   http://localhost:8081/xmla
```

### Run the Desktop App

```powershell
# Ensure OlapAssist.yaml exists next to the executable (or set ROLAP_ASSIST_CONFIG)
# Then run with MSVC toolchain (Windows)

# Option 1: Using the batch file
run_desktop.bat

# Option 2: Manual with PowerShell
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$env:ROLAP_SCHEMA = "crates/rolap-ir/tests/fixtures/foodmart.yaml"
$env:ROLAP_CLICKHOUSE_ENDPOINT = "127.0.0.1:9000"
$env:ROLAP_CLICKHOUSE_USER = "rolap"
$env:ROLAP_CLICKHOUSE_PASSWORD = "rolap"
$env:ROLAP_CLICKHOUSE_DATABASE = "foodmart"
Start-Process cmd -ArgumentList "/c", "cargo run -p rolap-desktop" -WorkingDirectory "F:\MyProjects\ROLAP" -NoNewWindow

# For frontend development (separate terminal):
cd crates/rolap-desktop/apps/desktop
npm run dev  # Vite dev server on http://localhost:1420
```

See [`HOW-To-Guides.md`](HOW-To-Guides.md) for the full guide.

## Development

### Prerequisites

- Rust (stable, latest)
- Docker Desktop (for ClickHouse, Doris, eMondrian)
- Visual Studio 2022 with C++ workload (Windows)
- Node.js 18+ (for frontend)

### Test Environment

```bash
# Start test infrastructure
docker compose -f test-workspace/docker-compose.test.yml up -d

# Run compatibility tests
cargo test --workspace --exclude rolap-server --exclude rolap-audit
```

### Documentation

```bash
# Generate docs (requires MSVC on Windows)
cmd /c "`"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat`" x64 >nul 2>&1 && set CC=cl && set CXX=cl && cargo doc --workspace --no-deps"

# Open target/doc/rolap/index.html
```

## Project Layout

```
OlapAssist/
├── crates/
│   ├── rolap-xmla/        # SOAP/XMLA HTTP endpoint (axum), Discover/Execute, faults
│   ├── rolap-mdx/         # MDX lexer/parser (logos + chumsky) → AST
│   ├── rolap-ir/          # OLAP IR + Relational IR, the semantic query core
│   ├── rolap-semantic/    # Schema model: cubes, dims, hierarchies, roles, YAML loader
│   ├── rolap-sql/         # Relational IR → dialect SQL (ClickHouse / Doris)
│   ├── rolap-connector/   # DatabaseConnector trait + ADBC/native/MySQL backends
│   ├── rolap-governor/    # Query governance: timeouts, cardinality limits, cancellation
│   ├── rolap-audit/       # Query log types + pluggable sinks (Turso default)
│   ├── rolap-license/     # Ed25519 entitlement verification
│   ├── rolap-cli/         # `olapassist` binary: init, start, schema, query, explain, license…
│   ├── rolap-server/      # Composition root: wires everything into one binary
│   └── rolap-test-harness/ # eMondrian/ClickHouse/DuckDB compatibility + SQL-compiler tests
│   └── rolap-desktop/     # Tauri-based desktop app for server management
├── docs/                  # Architecture, spec, roadmap, testing, observability, CLI, licensing
│   └── adr/               # Architecture Decision Records — one file per decision
├── AGENTS.md              # Working rules for contributors and AI coding agents
├── schemas/examples/      # Example cube/dimension YAML schemas
├── docker/                # Local dev environment (ClickHouse, Doris, eMondrian for diffing)
└── .github/workflows/     # CI
```

## Documentation Index

| Document | Description |
|----------|-------------|
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | System architecture and component design |
| [`docs/SPEC.md`](docs/SPEC.md) | v1 specification and non-goals |
| [`docs/ROADMAP.md`](docs/ROADMAP.md) | Project roadmap and milestones |
| [`docs/TESTING.md`](docs/TESTING.md) | Compatibility testing strategy |
| [`docs/OBSERVABILITY.md`](docs/OBSERVABILITY.md) | Logging, metrics, tracing |
| [`docs/CLI.md`](docs/CLI.md) | CLI command reference |
| [`docs/LICENSING.md`](docs/LICENSING.md) | Licensing model |
| [`docs/adr/`](docs/adr/) | Architecture Decision Records |

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for the full dev workflow,
[`AGENTS.md`](AGENTS.md) for the working rules this repo expects (ADRs,
test-first, environment setup), and
[`docs/TESTING.md`](docs/TESTING.md) for how the Excel/eMondrian compatibility
corpus works.

## License

Core query engine (XMLA, MDX, semantic model, ClickHouse/Doris connectors,
single-node deployment) is free and open under [Apache 2.0](LICENSE).
Optional paid tiers (HA, SSO, advanced RLS, audit logging) are gated by a
signed entitlement token — see [`docs/LICENSING.md`](docs/LICENSING.md).

## Key Links

- [GitHub Repository](https://github.com/your-org/olapassist)
- [Issue Tracker](https://github.com/your-org/olapassist/issues)
- [Discussions](https://github.com/your-org/olapassist/discussions)
- [Changelog](CHANGELOG.md)