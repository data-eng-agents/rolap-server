# Architecture Decision Records

One file per decision, numbered sequentially, never renumbered or deleted —
if a decision is reversed, a new ADR supersedes the old one; the old one
stays, marked `Superseded`. This is what makes ADRs useful months later:
you can see *why* something was decided, not just what the current state
is, and you can see when and why that changed.

## Index

| # | Title | Status |
|---|---|---|
| [0001](0001-olap-ir-as-architectural-center.md) | OLAP IR (not the MDX parser or SQL generator) is the architectural center | Accepted |
| [0002](0002-duckdb-ci-only-test-backend.md) | DuckDB is a CI/test-only second backend, not a v1 product target | Superseded by ADR-0016 |
| [0003](0003-turso-default-control-plane-store.md) | Embedded Turso is the default control-plane store; Postgres is the HA upgrade path | Accepted |
| [0004](0004-test-workspace-live-harness.md) | test-workspace is the live harness | Accepted |
| [0005](0005-harness-logical-consolidation.md) | Harness logical consolidation | Accepted |
| [0006](0006-tauri-desktop-app.md) | Tauri desktop app for server management | Proposed |
| [0007](0007-desktop-queries-over-public-xmla.md) | Desktop query path uses the public XMLA HTTP endpoint | Accepted |
| [0008](0008-vue3-component-stack.md) | Vue 3 component stack for OlapAssist Studio | Accepted |
| [0009](0009-mddataset-parsing-in-rust-backend.md) | MDDataSet-to-grid parsing lives in the Rust backend | Accepted |
| [0010](0010-clickhouse-endpoint-127001.md) | Use `127.0.0.1`, never `localhost`, for ClickHouse native endpoints | Accepted |
| [0011](0011-control-plane-over-http.md) | Schema control plane over authenticated HTTP; retires ADR-0006's management IPC | Accepted, except the unauthenticated-`/xmla` consequence superseded by ADR-0012 |
| [0012](0012-authenticated-xmla-data-plane.md) | XMLA data plane uses the same authenticated HTTP gate | Accepted |
| [0013](0013-remote-server-deployment.md) | Remote deployment keeps XMLA-over-HTTP; adds service install, TLS and capability discovery | Proposed |
| [0014](0014-keychain-credential-storage.md) | Server credentials live in the OS keychain, referenced by the config | Proposed |
| [0015](0015-certificate-pinning.md) | Pin the server certificate beside the system trust store, not instead of it | Proposed |
| [0016](0016-duckdb-hybrid-lakehouse-federation.md) | Hybrid execution routing — native OLAP pushdown plus DuckDB Lakehouse & federation | Accepted |
| [0017](0017-multi-catalog-datasource-registry.md) | Dynamic multi-catalog and multi-datasource registry | Proposed |
| [0018](0018-power-bi-tabular-and-flight-sql.md) | Dual-track Power BI compatibility via Flight SQL DirectQuery and XMLA Tabular/DAX | Proposed |
| [0019](0019-centralized-log-and-audit-manager.md) | Centralized Log, Event, and Query Audit Manager | Accepted |
| [0020](0020-visual-cube-designer-bidirectional-yaml.md) | Visual Cube Designer with bidirectional GitOps YAML synchronization | Proposed |

## When to write one

Write an ADR for anything a future contributor would reasonably ask "why
did we do it this way?" about — in practice: choice of core dependency or
storage engine, a change to crate boundaries or the OLAP IR/Relational IR
split, anything that trades off against a documented non-goal, and any
reversal of a prior ADR. Don't write one for routine implementation
choices that `docs/ARCHITECTURE.md` or a crate's own doc comments already
cover adequately — an ADR records a *decision with real alternatives*, not
every design detail.

## Format

Copy [`template.md`](template.md). Keep it short — a long ADR doesn't get
read. Every ADR has:

- **Status**: `Proposed` → `Accepted` (or `Rejected`) → optionally
  `Superseded by ADR-00XX` later.
- **Context**: the situation/constraint that forced a decision, in a
  paragraph or two.
- **Decision**: one or two sentences, stated plainly.
- **Consequences**: what this makes easier, what it makes harder, and what
  it explicitly rules out. This section is the point of the exercise —
  don't skip the "makes harder" half.

## Numbering

Next number is index length + 1. Don't reuse a number even if an ADR is
rejected before being accepted — `Rejected` ADRs stay in the index too;
"we considered this and said no, here's why" is exactly as useful as "we
considered this and said yes."
