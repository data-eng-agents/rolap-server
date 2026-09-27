# ADR-0005: Harness consolidation is logical — member crate runs against the live test-workspace stack

**Status:** Accepted
**Date:** 2026-09-27
**Supersedes:** ADR-0004 (revisit clause)

## Context

ADR-0004 kept `test-workspace/` live and `crates/rolap-test-harness/`
a thin stub, deferring consolidation to "before Phase 3". Phase 3 needs
the member crate runnable: `compat_*` server-diff tests and
`sql_compiler.rs` must execute, and they need a live oracle + backends.
Two options were considered:

- **(a) Physical merge**: move live compose/fixtures/corpus/tests into
  the scaffold's root paths (`docker/`, `sample-data/`,
  `crates/rolap-test-harness/`). Forces rebuilding the whole green stack
  (MySQL re-init, WAR rebuild, snapshot renames), reconciles two port
  schemes (8123/9000 live vs 8124/9001 scaffold) and two harness designs,
  all before Phase 3 writes a line of compiler code.
- **(b) Logical consolidation**: keep files where they are; make the
  member crate runnable against the live stack via environment
  overrides (ports, duckdb path). Near-zero re-verification: the stack
  is already green and the member's HTTP calls are identical.

## Decision

Option (b). Concretely:

- `TestEnvironment` ports are env-overridable (`CLICKHOUSE_HTTP_PORT`,
  `CLICKHOUSE_NATIVE_PORT`, defaults 8124/9001 per the scaffold's
  dev-coexistence design). DuckDB path already is (`ROLAP_DUCKDB_SAMPLE`).
- Member `capture_*`/smoke tests run against `test-workspace/` with:
  `CLICKHOUSE_HTTP_PORT=8123 CLICKHOUSE_NATIVE_PORT=9000
  ROLAP_DUCKDB_SAMPLE=test-workspace/sample-data/duckdb/sample.duckdb`.
- Member goldens (`crates/rolap-test-harness/tests/snapshots/`) are
  captured from the live stack; `compat_*` stay `#[ignore]`d until
  `rolap-server` implements `/xmla` (un-ignored case by case in Phase 3).
- Root `docker/`, `sample-data/`, `emondrian-config/`,
  `tests/compat_corpus/` placeholders stay frozen. MDX seed corpus
  single-source remains `test-workspace/tests/mdx/` (member `capture_*`
  tests inline their MDX strings — no file dependency to drift).

## Consequences

- Phase 3 starts immediately against a proven stack instead of paying a
  migration first. `cargo test -p rolap-test-harness` is meaningful today
  (with env set), where before it could never run.
- Two compose files continue to exist; only `test-workspace/`'s ever
  runs. `docs/TESTING.md` §1 gains a pointer to the live layout.
- If dev-backend/test-cluster port coexistence ever becomes real (a
  running `docker-compose.dev.yml` alongside), the scaffold's 8124/9001
  defaults are already the right answer — set them in the test-workspace
  compose at that point, not before.
- Revisit (supersede) if the split causes real pain: corpus edits needed
  in two places, or CI needing a single checkout layout.
