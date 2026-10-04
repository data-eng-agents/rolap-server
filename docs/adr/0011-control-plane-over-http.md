# ADR-0011: Schema control plane over authenticated HTTP

**Status:** Accepted, except the unauthenticated-`/xmla` consequence superseded by ADR-0012
**Date:** 2026-10-01
**Relates to:** ADR-0006 (Tauri desktop app), ADR-0007 (desktop queries over public XMLA)

## Context

The desktop app's Schema Studio needs the server to validate a semantic model
before it is saved. That validation is not local work: L3 needs the semantic
model, L3b needs the MDX expression parser, and L4 needs a live datasource to
check tables and columns against. Those all live in `rolap-server`, not in
`rolap-desktop` (ADR-0001 keeps predicate injection server-side).

The obvious implementation — a Tauri command that calls the validators — is not
possible without giving the desktop crate `rolap-semantic`, `rolap-mdx` and
`rolap-connector` dependencies, and would make the desktop open its own
ClickHouse connection with credentials it does not own.

There was also nowhere to put the logic. ADR-0006 described a management IPC
socket between the desktop and the server, but the implementation never matched:
`crates/rolap-desktop/src/mgmt.rs` *was* the management server, living in the
desktop process, and every method answered `"not yet wired"`. `ipc::call` was
dialling `127.0.0.1:18081` — itself.

Finally, the control plane can reload the loaded schema, which mutates server
state, while `/xmla` on the same listener is unauthenticated. Adding a
state-mutating endpoint needed an explicit auth decision rather than shipping
another open one.

## Decision

The control plane is HTTP on the existing axum listener, authenticated with
HTTP Basic.

Routes: `POST /schema/validate`, `POST /schema/reload`, `GET /schema/list`,
`GET /server/info`. All four require Basic credentials from
`ROLAP_USERNAME` / `ROLAP_PASSWORD`. The desktop reads optional
`server.credentials` from `OlapAssist.yaml` and sends the header. The desktop's
management stub and IPC client are deleted.

Two supporting decisions:

1. **The semantic model moves behind `Arc<RwLock<SemanticModel>>`.** Reload
   must not require a restart. Callers use `AppState::model_snapshot()`, which
   clones the model and drops the guard. This is not a style preference: a
   `RwLockReadGuard` is `!Send`, and `execute_handler` awaits the connector
   while holding the model, so a guard held across that await would not compile
   and would deadlock if it could. Cloning small metadata per request removes
   the whole class of problem. Lock poisoning is tolerated on both read and
   write, because a panic in an unrelated task must not take down Discover and
   Execute.

2. **The control plane fails closed.** With no credentials configured, its
   routes return `503` naming the environment variables. A mutating endpoint
   must never be silently open.

## Consequences

- **No duplicated protocol layer.** The desktop already speaks HTTP to the
  server for XMLA (ADR-0007); the control plane reuses that path and the same
  `reqwest` client, so there is one transport, one proxy-bypass rule, and one
  place where the server URL is configured.
- **Validation becomes reusable.** The same endpoints serve the CLI and CI, so
  "does the committed model still match the database?" becomes a checkable
  question rather than a UI-only concern.
- **`/xmla` stays unauthenticated.** That is the pre-existing `SPEC.md §2.9`
  gap. Gating it now would break the compatibility harness and the Excel
  workbook, which send no credentials. It is tracked as backlog item B11 in
  `DESKTOP_PLAN.md`, not folded in silently.
  *(Superseded by ADR-0012: `/xmla` now uses the same authenticated gate.)*
- **A second transport is avoided.** Implementing the ADR-0006 mgmt socket
  properly in the server would have meant a second wire protocol, a new port,
  and "server not running" handling — for endpoints that are not latency
  sensitive and are naturally HTTP-shaped.
- **Cost: authentication is required on the same listener for management and
  query traffic.** Accepted for v1 given the fail-closed default and the local
  desktop deployment model. Any non-local bind must still ensure credentials are
  configured first.
- **ADR-0006's management-IPC premise is retired.** It described a socket that
  was never implemented as specified. This ADR supersedes that part of it; the
  Tauri app decision itself is unaffected.

## Alternatives rejected

- **Put the validators in the desktop crate.** Requires semantic and connector
  dependencies on the desktop, duplicates rules the query path also needs, and
  makes the desktop hold datasource credentials. Rejected: convenience
  dependency, and it breaks the crate-boundary rule that ADR-0001 rests on.
- **Implement the ADR-0006 mgmt socket in `rolap-server`.** Architecturally
  defensible and it would keep management traffic off the public port, but it
  adds a second transport, a port to configure, and lifecycle handling for
  marginal benefit. Kept in reserve if the control plane ever needs to be
  reachable without HTTP.
- **Leave the reload endpoint unauthenticated for v1.** Rejected: it mutates
  server state, and "we will add auth later" is how open admin endpoints ship.
  Basic Auth with a fail-closed default costs almost nothing.
- **Reuse a regex crate for identifier validation in L4.** The check is a few
  lines; a dependency is not justified.
