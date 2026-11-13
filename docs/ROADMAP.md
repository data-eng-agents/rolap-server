# Roadmap

Estimates are calendar weeks of focused work, not effort-hours; treat them as
ordering guidance more than commitments. This revises an earlier, more
optimistic ~22-week estimate — multidimensional-client compatibility work
reliably runs longer than it looks.

## Phase 0 — Compatibility research (3–4 weeks)
- Stand up Excel → SSAS and Excel → eMondrian in parallel (Docker Compose,
  see `docker/`).
- Capture live XMLA traffic (`Discover`/`Execute`) between Excel and each.
- Define the **compatibility corpus**: the curated set of captured
  request/response pairs that later phases are tested against.
- Finalize the OLAP IR spec (types, transformation rules) in `rolap-ir`.

**Exit criterion:** a captured, versioned corpus of real Excel↔eMondrian XMLA
traffic exists in `tests/compat_corpus/`, and the OLAP IR type spec is
written down.

## Phase 1 — Semantic foundation (4–6 weeks)
- `rolap-semantic`: schema parsing for cubes, dimensions, hierarchies,
  levels, measures, relationships, grain semantics.
- Basic RBAC / security model (roles, row predicates — not yet wired into
  query execution).
- ADBC/native connector scaffolding for ClickHouse, Doris, StarRocks, DuckDB
  (connectivity only, not yet used by a query path).

**Exit criterion:** a YAML schema for a real cube loads, validates, and is
queryable via `rolap-semantic`'s Rust API (no MDX/XMLA yet).

## Phase 2 — MDX + OLAP IR (8–12 weeks)
- MDX lexer/parser for the v1 grammar (`docs/SPEC.md#4`).
- Semantic resolver: MDX AST → OLAP IR against the schema from Phase 1.
- Security predicate injection into OLAP IR.

**Exit criterion:** an MDX query from the compatibility corpus parses,
resolves, and produces a correct OLAP IR tree, verified by snapshot tests.

## Phase 3 — ClickHouse execution (4–6 weeks) — **this is the real MVP**
```
Excel → XMLA → MDX → OLAP IR → Relational IR → ClickHouse SQL
      → Arrow → Cellset → MDDataSet → Excel
```
- SQL compiler: Relational IR → ClickHouse SQL.
- Cellset materializer + MDDataSet XML encoder.
- End-to-end: a real Excel PivotTable, live-connected, against ClickHouse.
- **Add DuckDB as a second, CI-cheap SQL-compiler target in this phase**
  (not a v1 product target — see below). DuckDB has no server process, runs
  embedded via ADBC, and needs no container orchestration, so it's the
  fastest way to prove the SQL compiler and `DatabaseConnector` abstraction
  actually vary by backend rather than being ClickHouse-only in practice.
  This pulls DuckDB coverage forward from the original "Phase 1 connector
  scaffolding" list into an active, tested second target in Phase 3.

**Exit criterion:** Phase 3 acceptance test passes — see
`docs/TESTING.md#phase-3-acceptance-test`. This is the milestone to demo.
The same MDX corpus additionally compiles and executes correctly against
DuckDB, proving backend-agnosticism before Doris's heavier infrastructure is
built.

**Status: complete (2026-11-13).** The acceptance suite, the SQL compiler, the
governor, row-level security, the DuckDB target and the live Excel PivotTable
have all landed. Live evidence: `cargo test -p rolap-test-harness --test
xmla_compat` reports **43 passed, 0 failed, 4 ignored** (each parked case
carries its reason in `docs/TESTING.md` § Phase 3 acceptance test → Baseline);
a real Excel PivotTable connected on 2026-11-07 and survived the
multi-measure retest on 2026-11-09 (`docs/USER-JOURNEYS.md` #62/#63); and the
full verification gate is `scripts/verify.ps1`.

Compatibility corpus status (live on `main`, verified 2026-11-13): **43
passed, 0 failed, 4 ignored**, every ignored case carrying the reason it is
parked (see `docs/TESTING.md` § Phase 3 acceptance test). The last two open T4
items — `compat_crossjoin_year_product` (a model gap, closed by the Product
Family level extension) and `compat_basic_measure_on_columns` (`FmtValue`
2-decimal difference, closed by harness normalization) — have been green since.

## Phase 4 — Doris (3–4 weeks)
- Arrow Flight SQL / ADBC connector, with MySQL-protocol fallback mandatory
  (Doris's Flight SQL support is documented upstream as experimental).
- Dialect-specific SQL compilation rules for Doris's table models
  (Unique/Duplicate/Aggregate).

**Exit criterion:** the Phase 3 acceptance test passes again, unmodified,
against a Doris backend.

> **DuckDB is a testing tool, not a v1 product target.** It earns a place in
> the CI matrix because it's cheap to run and good at catching
> backend-specific assumptions early. It does not replace Doris as the
> second production connector, and it is not on the public roadmap as a
> supported deployment target unless a later decision says otherwise — see
> `docs/ARCHITECTURE.md §3.6` for the supported-backend table.

## Phase 5 — Production hardening (6–10 weeks)
- Query governor: resource pools, cardinality caps, cancellation.
- Full caching stack (L0–L3).
- Observability (structured tracing, `rolap diagnose`).
- HA groundwork, load testing.
- Ed25519 licensing service + `rolap license` commands.
- Management UI v1: schema editor, `EXPLAIN MDX`, live query monitor.

**Exit criterion:** the server survives a sustained load test with
adversarial (high-cardinality crossjoin) queries without falling over, and
license activation/renewal/offline flows all work.

## Phase 6 — Power BI (separate milestone, not part of v1)
- Tabular/DAX-compatibility research, repeating Phase 0's corpus-capture
  approach against Power BI's actual client behavior.
- Not scheduled until Phase 3 is stable in production for at least one real
  deployment.

---

## Non-negotiable ordering principle

Compatibility research → semantic model → OLAP IR → ClickHouse MVP → Doris →
Power BI. Building the MDX parser and SQL generator before validating what
Excel actually sends is the single biggest schedule risk on this project;
Phase 0 exists specifically to prevent it.
