# PLAN.md — Phase 2: MDX + OLAP IR

This is the actionable build plan for Phase 2 (`docs/ROADMAP.md`):
MDX lexer/parser → semantic resolver → OLAP IR → security predicate injection.
For what "done" means, see [`SPEC.md`](SPEC.md).

Read first: `AGENTS.md` (§0 for this machine's verified environment),
`docs/ARCHITECTURE.md` §3.2–§3.3, `docs/SPEC.md` §4–§5,
`docs/TESTING.md` §2–§4, `crates/rolap-test-harness/PLAN.md`.

## Current state (honest inventory, 2026-09-26)

| Piece | Status |
|-------|--------|
| `crates/rolap-mdx` | Stub (`lib.rs` with `NotImplemented` error) |
| `crates/rolap-ir` | Stub (`lib.rs` with `NotImplemented` error) |
| `crates/rolap-semantic` | **Complete** — types, loader, validator, query API, RBAC predicate AST + default-deny access resolution. 23 tests green. |
| `crates/rolap-sql` | Stub (Phase 3) |
| `crates/rolap-test-harness` | Scaffold with `capture_*`/`compat_*` tests; 9 seed MDX corpus in `test-workspace/tests/mdx/` |
| `test-workspace/` | Live Step-0 env (eMondrian, ClickHouse, DuckDB, 20 green tests, 9 golden snapshots) |
| MDX corpus | 16 hand-authored seed cases in `test-workspace/tests/mdx/` (labeled `# seed`); real mitmproxy captures pending (Phase 0) |

## Steps

### Step 2.1 — `rolap-mdx`: lexer + parser for v1 grammar

**Scope** (per `docs/SPEC.md` §4):
```
SELECT <axis_spec> [, <axis_spec>...] FROM <cube> [WHERE <slicer>]
Members, Children
CrossJoin, Filter, Order, TopCount, NonEmpty
WITH MEMBER (basic calculated measures)
NON EMPTY
```

**Out of scope** (see `docs/SPEC.md` §6): named sets beyond trivial, MDX scripting, complex recursive calculated members, DAX.

**Deliverables**:
- `logos`-based lexer → tokens
- `chumsky` parser combinators → typed AST (nodes for `Select`, `Axis`, `From`, `Where`, `WithMember`, `FunctionCall`, `Member`, `Set`, etc.)
- Error type with span/position, recoverable errors where feasible
- Unit tests per grammar production + round-trip (parse → pretty-print → parse)

**Test-first**: add parser test for each seed MDX corpus file first.

**Exit criterion**: all 16 seed MDX files parse without error; AST round-trips; `cargo test -p rolap-mdx` green.

### Step 2.2 — `rolap-ir`: OLAP IR types + semantic resolver

**OLAP IR** (per `docs/ARCHITECTURE.md` §3.3): the multidimensional query as the client meant it —
`CubeScan`, `MemberSet`, `CalculatedMember`, `TopK`, slicers, axes.
No backend-specific logic here.

**Relational IR** (later, Phase 3): optimized physical plan — `Join`, `Aggregate`, `Filter`.

**Resolver** (Phase 2 scope): MDX AST → OLAP IR against `SemanticModel`.
- Resolve cube name → `SemanticModel::cube()`
- Resolve axis specs → ordered `MemberSet` per axis (COLUMNS, ROWS, PAGE, ...)
- Resolve `WHERE` slicer → `MemberSet` (slicer axis)
- Resolve `WITH MEMBER` → `CalculatedMember` with opaque expression string (Phase 2 stores, doesn't parse)
- Resolve functions: `Members`, `Children`, `CrossJoin`, `Filter`, `Order`, `TopCount`, `NonEmpty`, `Order`
- Security predicate injection: for each role in cube, inject `rbac::Predicate` into OLAP IR **before** lowering (ADR-0001). The resolver takes a `role: Option<&str>` and calls `cube.access(role)` to get `rbac::Access`; `Restricted(pred)` becomes a `Filter` node in OLAP IR; `Deny` is an error.

**Deliverables**:
- `OlapIr` enum with all node types
- `Resolver` struct with `resolve(ast: &MdxAst, model: &SemanticModel, role: Option<&str>) -> Result<OlapIr>`
- Unit tests: resolver for each seed MDX against `sales_cube.yaml` + `RegionalManager` role → produces expected OLAP IR shape (snapshot tested with `insta`)

**Exit criterion**: `cargo test -p rolap-ir` green; each seed MDX produces a valid OLAP IR tree; `RegionalManager` role injects predicate into OLAP IR (snapshot verified).

### Step 2.3 — Integration tests in `crates/rolap-test-harness`

Add integration test that:
1. Loads `sales_cube.yaml`
2. Parses each seed MDX
3. Resolves to OLAP IR with `role = "RegionalManager"`
4. Normalizes OLAP IR (timestamps, IDs redacted)
5. `insta` snapshot test

These run via `cargo test -p rolap-test-harness` once the harness depends on `rolap-mdx` + `rolap-ir`.

**Exit criterion**: `cargo test -p rolap-test-harness` (compatibility suite) passes with new IR snapshot tests.

### Step 2.4 — Expand MDX corpus from real captures (Phase 0 continuation)

This is Phase 0 work continuing in parallel:
- Capture real Excel↔eMondrian traffic via mitmproxy
- Curate into `test-workspace/tests/mdx/` with `-- captured <date>` label
- Update harness tests to include new cases

**Exit criterion**: at least one captured case per `mdx/0X-*/` category (per `crates/rolap-test-harness/PLAN.md` Step 0.6).

## Explicitly not in this phase

- SQL compiler (`rolap-sql`) → Phase 3
- Cellset materializer / MDDataSet encoder (`rolap-xmla`) → Phase 3
- `rolap-server` `/xmla` endpoint → Phase 3
- Doris connector → Phase 4
- Power BI / DAX → Phase 6

## Ordering risks

- **Parser scope creep** — corpus-driven grammar, not spec-driven (`docs/TESTING.md` §2). If a seed MDX doesn't parse, either it's out of v1 scope (document why) or extend grammar minimally.
- **Resolver vs. parser boundary** — parser produces AST; resolver does all semantic validation. Parser errors = syntax; resolver errors = unknown cube/member/function, type mismatches, role access denied.
- **Security predicate timing** — injection must happen at OLAP IR level (ADR-0001), not at SQL generation. Resolver is where it happens.