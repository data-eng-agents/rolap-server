# SPEC.md — What "done" means for Phase 1 (semantic foundation)

Scope: Phase 1 of `docs/ROADMAP.md` — `rolap-semantic` (schema model,
loader, validator, query API, RBAC model) plus `rolap-connector`
connectivity scaffolding. It does **not** redefine v1 — see
[`docs/SPEC.md`](docs/SPEC.md) for the product scope. Companion plan:
[`PLAN.md`](PLAN.md).

## 1. Functional requirements

1. `rolap-semantic` defines Rust types for every concept in
   `schemas/examples/sales_cube.yaml`: cube (name, description,
   datasource, fact table, grain), measures (plain + calculated),
   dimensions with hierarchies and levels, joins with explicit
   `relationship`, roles with `row_security`.
2. `SemanticModel::load_file` parses that YAML shape; unknown fields are
   rejected (no silent misconfiguration), missing required fields name
   the field.
3. Validation enforces, at minimum: unique names at every scope; closed
   `aggregation` set (`sum`, `count`, `count_distinct`, `min`, `max`,
   `avg`); calculated measures require an `expression`; joins require
   `fact_column`, `dim_column`, `relationship`; grain is required;
   `row_security.dimension` must reference a real dimension.
4. Read-only query API: `cube(name)`, `measures()`, `dimensions()`,
   `hierarchies()`, `levels()`, `roles()`,
   `row_predicate(role, cube)` — sufficient for Phase 2's resolver to
   locate every MDX-referencable object without touching a database.
5. RBAC model: multiple roles per cube; default-deny with no matching
   role; row predicates as a validated AST limited to conjunctions of
   attribute comparisons over dimension attributes and session attributes
   (e.g. `region = $user.region`). Anything outside that grammar is a
   validation error, never silently dropped (fail-safe,
   `docs/SPEC.md` §3).
6. `rolap-connector` exposes a `DatabaseConnector` trait (`connect`,
   `ping`, `capabilities()`) with stub impls for ClickHouse, Doris,
   StarRocks, DuckDB per `docs/ARCHITECTURE.md` §3.6. Connectivity only —
   no query execution path in this phase.
7. Root CI (`.github/workflows/ci.yml`) runs fmt, clippy, and
   `cargo test --workspace` on every push/PR (compatibility suites stay
   in `test-workspace/`, manual until Phase 3).

## 2. Non-functional requirements

- **Test-first** per `AGENTS.md`: every type, rule, and API has its unit
  test written before/with the implementation; bug fixes reproduce first.
- **No database required for unit tests.** Loader/validator/API tests run
  on fixture YAML files; backend smoke tests are `#[ignore]`d without a
  cluster (runnable via `test-workspace/`).
- **Error messages name the rule.** A failed load must say which
  validation rule fired and where (file, cube, object), not just
  "invalid schema".
- **Single source of schema truth.** `schemas/examples/sales_cube.yaml`
  is the contract: types, loader, and docs all trace to it. Extending the
  model means extending that file plus its tests together.

## 3. Acceptance criteria for "Phase 1 is done"

All of the following, together:

1. Every exit criterion in `PLAN.md` (Steps 1.1–1.7) is met.
2. This Rust session passes against `schemas/examples/sales_cube.yaml`:
   load → validate → enumerate cubes/measures/dimensions/levels/roles →
   return the `RegionalManager` row predicate — with no MDX, no XMLA, and
   no database connection.
3. `cargo test --workspace` is green (unit), `cargo clippy --workspace
   --all-targets -- -D warnings` is clean, root CI is green on a real PR.
4. The harness ADR (Step 1.7) is filed and new MDX seed cases go only
   in `test-workspace/tests/mdx/` (scaffold stub corpus frozen).
5. No Phase-2+ code (MDX parsing, IR, SQL, `/xmla`) beyond the existing
   stubs — verified by `cargo build` producing no new public API outside
   `rolap-semantic` and `rolap-connector`.

## 4. Explicit non-goals

Same list as `PLAN.md`'s "Explicitly not in this phase" — plus: no
`rolap-server`/`rolap-cli` behavior changes, no `tests/compat_corpus`
captures (Phase 0 work continues in parallel in `test-workspace/`), no
performance work.
