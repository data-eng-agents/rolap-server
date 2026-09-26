# ADR-0003: Embedded Turso is the default control-plane store; Postgres is the HA upgrade path

**Status:** Accepted
**Date:** 2026-09-23

## Context

The control plane needs somewhere to persist dynamic metadata (users,
roles) and the per-query audit log (`docs/OBSERVABILITY.md`). The
original plan defaulted to Postgres. Requiring a Postgres server for a
single-node install works against the CLI's stated zero-friction-install
principle (`docs/CLI.md`) — a `rolap init` that also requires standing up
and configuring a separate database server is a heavier install than the
rest of the product's story implies.

`tursodatabase/turso` is a pure-Rust, embedded, SQLite-compatible,
async/tokio-native database engine — no C toolchain to link, no server
process, single file. As of this decision it's actively developed but
young: real storage-durability fixes are still landing (checked via its
issue tracker at decision time), and like SQLite it enforces a single
writer per database file at the process level. Multi-process concurrent
writes (the Business/Enterprise HA case, multiple `rolap-server` nodes)
would require Turso's hosted Turso Cloud sync service — a dependency not
every self-hoster wants purely to get HA.

## Decision

`rolap-audit`'s `TursoSink` (feature `turso`) is the default `QueryLogSink`
— embedded, single file, enabled by default, no server to install.
`PostgresSink` (feature `postgres`, opt-in) remains available and is the
documented path for Business/Enterprise multi-node HA deployments. Both
implement the same `QueryLogSink` trait and store the same
`QueryLogEntry` shape (`docs/OBSERVABILITY.md §2`), so switching later is
a config change, not a rewrite.

## Consequences

- Single-node/Community installs get a genuinely zero-external-dependency
  control plane.
- HA deployments aren't blocked on Turso's multi-writer story maturing —
  Postgres is there today for that case.
- Carries real risk for the Community-tier default specifically: Turso is
  young enough that a storage-durability bug could affect the audit log
  (compliance-sensitive data) before Postgres would. Acceptable for a v1
  default given the log is operational/audit data, not the customer's
  actual warehouse data — but worth re-evaluating as Turso matures or if a
  durability issue is observed in practice.
- If Turso's multi-writer/HA story matures (or its Postgres-wire-protocol
  mode, noted as experimental at decision time, becomes viable for this
  use case), this ADR should be revisited rather than assumed to still
  hold indefinitely.
