# ADR-0002: DuckDB is a CI/test-only second backend, not a v1 product target

**Status:** Accepted
**Date:** 2026-09-23

## Context

The test harness needed a second SQL backend to prove the
`DatabaseConnector`/SQL-compiler abstraction actually varies by backend,
rather than being ClickHouse-only in practice with a trait that's never
really exercised. The obvious production second target is Apache Doris
(`docs/ROADMAP.md` Phase 4), but standing up a Doris FE/BE cluster in CI
for every PR is heavy, and its Arrow Flight SQL support is documented
upstream as experimental, adding its own instability to a CI job whose
job is to be a stable signal. DuckDB has no server process, runs embedded
via ADBC, and needs no container orchestration.

## Decision

DuckDB is added to the CI test matrix (`docker/docker-compose.test.yml`'s
`duckdb-loader`, `crates/rolap-test-harness/tests/duckdb_smoke.rs`) as a
second backend purely for validating the connector/compiler abstraction
cheaply. It is explicitly **not** promoted to a supported v1 deployment
target — Doris remains the Phase 4 production target.

## Consequences

- Backend-abstraction bugs (code that accidentally assumes
  ClickHouse-specific behavior) get caught by CI before Doris work even
  starts, instead of surfacing for the first time in Phase 4.
- DuckDB and ClickHouse's FoodMart fixture are independently-generated
  synthetic data, not the same dataset — so cross-backend *value* equality
  is not a meaningful test here, only shape/connectivity
  (`docs/TESTING.md §3`). If true cross-backend numeric parity becomes a
  goal, the fixtures need to be generated from one shared source.
- Risk: DuckDB's ease could quietly become "the second backend we
  actually maintain" by default, while Doris support lags, if this
  distinction isn't kept visible. `docs/ARCHITECTURE.md §3.6`'s connector
  table and `docs/ROADMAP.md` both mark DuckDB's role explicitly to guard
  against that.
- If a later decision promotes DuckDB to a real deployment target, this
  ADR should be superseded, not silently ignored.
