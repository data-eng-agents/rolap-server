# rolap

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
Excel / Power BI  →  XMLA (SOAP/HTTP)  →  rolap  →  SQL  →  ClickHouse / Doris
```

`rolap` exposes an `/xmla` endpoint that Excel's "Analysis Services" data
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

## Project layout

```
rolap/
├── crates/
│   ├── rolap-xmla/        # SOAP/XMLA HTTP endpoint (axum), Discover/Execute, faults
│   ├── rolap-mdx/         # MDX lexer/parser (logos + chumsky) → AST
│   ├── rolap-ir/          # OLAP IR + Relational IR, the semantic query core
│   ├── rolap-semantic/    # Schema model: cubes, dims, hierarchies, roles, YAML loader
│   ├── rolap-sql/         # Relational IR → dialect SQL (ClickHouse / Doris)
│   ├── rolap-connector/   # DatabaseConnector trait + ADBC/native/MySQL backends
│   ├── rolap-cache/       # L0-L3 cache layers (moka): metadata, members, plans, results
│   ├── rolap-governor/    # Query governance: timeouts, cardinality limits, cancellation
│   ├── rolap-audit/       # Query log types + pluggable sinks (Turso default, Postgres for HA)
│   ├── rolap-license/     # Ed25519 entitlement verification (Community tier ships free)
│   ├── rolap-cli/         # `rolap` binary: init, start, schema, query, explain, license…
│   ├── rolap-server/      # Composition root: wires everything into one binary
│   └── rolap-test-harness/ # eMondrian/ClickHouse/DuckDB compatibility + SQL-compiler tests
├── docs/                  # Architecture, spec, roadmap, testing, observability, CLI, licensing
│   └── adr/               # Architecture Decision Records — one file per decision
├── AGENTS.md              # Working rules for contributors and AI coding agents
├── schemas/examples/      # Example cube/dimension YAML schemas
├── tests/compat_corpus/   # Captured Excel↔eMondrian XMLA traffic used as golden files
├── docker/                # Local dev environment (ClickHouse, Doris, eMondrian for diffing)
└── .github/workflows/     # CI
```

## Quick start (target UX — not yet implemented)

```bash
# install
curl -sSf https://get.rolap.dev | sh

# scaffold a project, connect a warehouse, define a cube interactively
rolap init

# point Excel/Power BI at:
#   http://localhost:8080/xmla

# see the SQL a query compiles to, without running it
rolap explain 'SELECT [Measures].[Sales] ON 0 FROM [Sales]'
```

## Development

Requires Rust (stable, latest) and Docker.

```bash
git clone <repo>
cd rolap
docker compose -f docker/docker-compose.dev.yml up -d   # ClickHouse + Doris
cargo build
cargo test
```

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for the full dev workflow,
[`AGENTS.md`](AGENTS.md) for the working rules this repo expects (ADRs,
test-first, environment setup), and
[`docs/TESTING.md`](docs/TESTING.md) for how the Excel/eMondrian compatibility
corpus works. To actually stand up the eMondrian test environment and run
it, see [`crates/rolap-test-harness/PLAN.md`](crates/rolap-test-harness/PLAN.md),
[`SPEC.md`](crates/rolap-test-harness/SPEC.md), and
[`How-To-Test.md`](crates/rolap-test-harness/How-To-Test.md).

## Scope for v1 (the MVP)

**In scope:** Excel PivotTables, live against ClickHouse, over XMLA/MDX, with
RBAC, calculated measures, and basic query governance.

**Explicitly out of scope for v1:** full MDX surface, DAX, Power BI authoring
mode, XMLA write/processing, TMSL, partitions, arbitrary MDX scripting.

Full detail in [`docs/SPEC.md`](docs/SPEC.md#non-goals-for-v1).

## License

Core query engine (XMLA, MDX, semantic model, ClickHouse/Doris connectors,
single-node deployment) is free and open under [Apache 2.0](LICENSE).
Optional paid tiers (HA, SSO, advanced RLS, audit logging) are gated by a
signed entitlement token — see [`docs/LICENSING.md`](docs/LICENSING.md).
