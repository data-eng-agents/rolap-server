# PLAN.md — Phase 1: Semantic foundation

This is the actionable build plan for **Phase 1** (`docs/ROADMAP.md`):
schema parsing, RBAC model, and connector scaffolding — no MDX, no XMLA,
no query execution yet. For what "done" means, see [`SPEC.md`](SPEC.md).

Read first: `AGENTS.md` (§0 for this machine's verified environment),
`docs/ARCHITECTURE.md` (§3.3–§3.6), `docs/SPEC.md` (§2.13: YAML-first
schemas), `crates/rolap-test-harness/PLAN.md` (how Step 0 got built).

## Current state (honest inventory, 2026-09-26)

| Piece | Status |
|---|---|
| `crates/*` (13 crates) | Stubs only: `lib.rs`/`main.rs` with placeholder `Error`, real `Cargo.toml` deps |
| `schemas/examples/sales_cube.yaml` | Illustrative example (cube, measures, 2 dims, 1 role with `predicate: "true"` TODO) — **not validated by any parser** |
| `test-workspace/` | **Live Step-0 implementation, green**: compose stack (eMondrian/MySQL/ClickHouse/DuckDB), 20 passing harness tests, 9 golden files, 16-file MDX seed corpus, working Excel workbook |
| `crates/rolap-test-harness/` | Empty stub (lib + test-file skeletons). The working harness lives in `test-workspace/` instead — see "Harness question" below |
| `docker/` | Scaffold placeholders (`docker-compose.dev.yml`, test compose, Dockerfiles). The working equivalents live in `test-workspace/` |
| `sample-data/`, `emondrian-config/`, `tests/` | READMEs/placeholders (`.gitkeep` corpus). Real fixtures live in `test-workspace/` |
| `.github/` | **Missing** (moved to `test-workspace/.github`, inactive there). No root CI yet |
| WSL `rolap` distro | Does not exist; all work so far is Windows-native (see `AGENTS.md` §0) |

## Steps

### Step 1.1 — Root CI + lint baseline

Create `.github/workflows/ci.yml` (unit `cargo test --workspace`,
`cargo fmt --check`, `clippy -- -D warnings`, per `docs/TESTING.md` §5).
Compatibility jobs stay manual/`test-workspace` until Phase 3 — do **not**
wire golden files into CI yet.

Local toolchain note (verified 2026-09-26): `rolap-server` (via
`rolap-audit`'s default `turso` feature) needs a C toolchain
(`turso`/`aegis` build C/C++ via `cc-rs`) that this Windows machine does
not have — full `cargo check --workspace` fails here on `clang-cl.exe`,
while `cargo check --workspace --exclude rolap-server --exclude
rolap-audit` plus `cargo check -p rolap-audit --no-default-features` are
green. Do **not** "fix" this by dropping the default: the server stub
deliberately opens the embedded query log (ADR-0003). CI
(`ubuntu-latest`, has `cc`) is the enforcement point for the full
workspace; if local Windows builds of the server are needed, install LLVM
or MSVC Build Tools first.

- **Exit criterion:** a PR touching `crates/` runs lint+unit green.

### Step 1.2 — `rolap-semantic`: schema model types

Define the Rust types for cube/dimension/hierarchy/level/measure/
calculated-member/relationship/role exactly as `schemas/examples/sales_cube.yaml`
shapes them (that file is the contract, not a sketch — extend it, don't
drift from it). Closed enums where the domain is closed (`Aggregation`:
`sum`/`count`/`count_distinct`/`min`/`max`/`avg`; `Relationship`:
`many_to_one`/`one_to_many`/`one_to_one`).

- Test-first: unit tests constructing valid + invalid models.
- **Exit criterion:** `cargo test -p rolap-semantic` covers every type with
  at least one positive and one negative case.

### Step 1.3 — `rolap-semantic`: YAML loader + validator

Parse `sales_cube.yaml` into the Step 1.2 types (`serde_yaml`, already a
dep). Validator rules (additive — each gets its own test):
unique cube/dimension/level/measure/role names; every `join.fact_column`
and level/measure `column` non-empty and unique within its table scope;
`aggregation` from the closed set; calculated measures carry an
`expression` string (stored opaquely — MDX expression parsing is Phase 2);
every role's `row_security.dimension` names a real dimension; grain text
required on the cube.

- **Exit criterion:** `SemanticModel::load_file("schemas/examples/sales_cube.yaml")`
  succeeds; a `tests/` fixture with 5+ broken schemas fails with a message
  naming the exact rule violated (cf. `docs/TESTING.md` test-first rule).

### Step 1.4 — `rolap-semantic`: queryable Rust API

Read-only query API over the loaded model, shaped by what Phase 2's
resolver will need: `cube(name)`, `measures(cube)`, `dimensions(cube)`,
`levels(dimension)`, `find_member_path(...)` stubs returning model
references (no data access — member *enumeration* is Phase 3/L1 cache).
Plus `roles()` and `row_predicate(role, cube)` returning the raw predicate
string (parsed, not enforced — enforcement is Phase 2 injection per
ADR-0001).

- **Exit criterion:** ROADMAP's Phase-1 exit verbatim — the example YAML
  loads, validates, and is queryable via this API. Covered by doc-tests.

### Step 1.5 — RBAC model hardening

Roles beyond the example: multiple roles per cube, default-deny when no
role matches, predicate promoted from `string` to a small validated AST
(equality/membership conjunctions over dimension attributes + session
attributes, e.g. `region = $user.region`). Anything not expressible fails
validation loudly (fail-safe per `docs/SPEC.md` §3, never silent
unfiltered).

- **Exit criterion:** `RegionalManager`-style fixture with a real predicate
  validates; adversarial fixtures (unknown attribute, empty predicate,
  role without cube) are rejected with rule-naming errors.

### Step 1.6 — `rolap-connector`: connectivity scaffolding

`DatabaseConnector` trait (connect, ping, backend `Capabilities`), one
scaffolded impl per ARCHITECTURE §3.6 row (ClickHouse, Doris, StarRocks,
DuckDB). **Connectivity only** — no query path. Reuse proven parameters
from `test-workspace` (native `clickhouse-arrow` for ClickHouse, ADBC with
the `duckdb_adbc_init` entrypoint for DuckDB, `rolap`-style users — see
`test-workspace/README.md` § "Environment notes").

- Tests: `#[ignore]`d smoke tests per backend (need a live cluster;
  ClickHouse/DuckDB runnable today via `test-workspace/`).
- **Exit criterion:** `cargo test -p rolap-connector` passes (unit);
  smoke tests are written and individually verified manually at least once.

### Step 1.7 — Harness question (decision, not code)

`crates/rolap-test-harness` (stub) vs `test-workspace/` (live, green).
Options: (a) keep both — workspace member holds only future `compat_*`
server-diff tests, environment stays in `test-workspace/`; (b) migrate the
live harness into the member crate. Decide with an ADR **in this phase**
(it's a crate-boundary decision), implement the mechanical part now, leave
`compat_*` ignored until Phase 2/3.

- **Exit criterion:** ADR filed; no duplicated MDX corpus (single source
  of truth for seed `.mdx` files).

## Explicitly not in this phase

- MDX lexer/parser (`rolap-mdx`), OLAP IR (`rolap-ir`) — Phase 2.
- SQL compiler (`rolap-sql`), cellsets, `/xmla` serving — Phase 3.
- Doris backend beyond scaffolded trait impl — Phase 4.
- License enforcement, governor, cache, audit sinks beyond stubs — Phase 5.
- Power BI — Phase 6. `tests/compat_corpus/` stays `.gitkeep` until
  Phase-0 mitmproxy captures land (hand-authored seed stays in
  `test-workspace/tests/mdx/`, labeled).

## Ordering risks

- **Validation strictness vs. example drift.** If a new schema need appears,
  extend `sales_cube.yaml` + validator + tests together; never loosen the
  validator to fit one file.
- **Predicate AST scope creep.** Phase 1 predicates stay conjunctions of
  attribute comparisons. Anything richer is Phase 2 grammar work — say no.
- **WSL vs Windows-native.** All commands below assume `AGENTS.md` §0
  (Windows-native, verified). If the `rolap` WSL distro gets created,
  update `AGENTS.md` and re-verify this plan's commands there.
