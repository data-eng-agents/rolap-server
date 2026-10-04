# Desktop Studio & Control Plane — Plan

> **Status:** Active · **Date:** 2026-10-01
> **Replaces:** `SCHEMA_PLAN.md`, `SCHEMA_SPEC.md`, `XMLA_PLAN.md`, `XMLA_SPEC.md` (deleted).
> **Contracts live in `DESKTOP_SPEC.md`.** Rationale for the control plane lives in
> `docs/adr/0011-control-plane-over-http.md`.

---

## 1. What this covers

Everything the Tauri desktop app needs from the server, and everything the server
must expose to serve it:

- **Schema Studio** (`/schema`) — edit a semantic model, validate it, archive
  before every save, deploy.
- **XMLA Studio** (`/xmla`) — Discover explorer + cube star-schema canvas.
- **The control plane** — server-side validation, reload, schema list, server info.

Schema Studio and XMLA Studio are deliberately **separate workspaces** that share
one backend service layer. They were separate in v2 and that decision was
re-confirmed during implementation.

---

## 2. Delivered (verified 2026-10-01)

### 2.1 Schema Studio P1 — commit `294a543`

Closes the eight audit findings on the old page:

| # | Bug | Fix |
|---|---|---|
| B1 | `list_schema_files` signature mismatch (call always failed) | New glob-based command, no required args |
| B2 | Destructive read (`save_schema_file` with empty content to *read*) | Dedicated read-only `read_schema_file` |
| B3 | "Load on Server" never reloaded | Deploy now calls the real reload path |
| B4 | No validation | L1/L2 local, L3/L3b/L4 server, block-on-invalid |
| B5 | No archive | `.bak` + `.meta.json` (v:1, sha256) before every write |
| B6 | No path-traversal guard | Canonicalize + workspace containment |
| B7 | Store exported but imported nowhere (root cause of B1/B2/B4) | Store rewritten model-first and wired |
| B8 | Single hardcoded file | Glob over `schemas/**` + `shared/**` |

Also landed: pinned archive base (never process CWD), idempotent no-op saves,
409 optimistic concurrency, degraded L4 when the datasource is unreachable,
Monaco via the bundled worker environment, FIFO retention, click-to-error,
`Ctrl+P` file switcher.

### 2.2 XMLA Studio P1 — commit `8106926`

Three-tab shell (Discover / Schema / Cube Graph) with the active schema file in
the header. Discover extracted with no behaviour change. Star-schema canvas on
Vue Flow: fact centred, dimensions ringed, join edges labelled with cardinality
and column mapping, plus filter, measure toggle, inspector, minimap.

### 2.3 Query page freeze — commit `8890d17`

`watch([tabs, ...], ..., { deep: true })` walked every cell of every result grid on
each mutation. Replaced with cheap signatures over only the persisted fields. Also
fixed `cancelExecution` missing from the store's exports (Cancel silently did
nothing) and an unguarded template dereference.

### 2.4 Decisions taken during implementation

| Decision | Why |
|---|---|
| Schema Studio stays separate from XMLA Studio | Distinct personas: semantic modeller vs protocol inspector. Merging serves neither well. |
| The XMLA **Schema** tab links to Schema Studio instead of embedding an editor | Schema Studio already owns editing/validation/archive. A second editor is duplication. Both read the same Pinia store, so they cannot disagree about the loaded file. |
| `get_cube_graph` is a **local** command, not a server method | It needs only parsing — no semantic model, no MDX parser, no datasource. Keeping it local lets the canvas render with the server stopped, and respects the local/server dependency boundary. |
| XML and YAML are **co-equal** formats | The user edits either as a peer. Neither is "the projection". Conversion is assisted and losses are declared, never silent (see `DESKTOP_SPEC.md` §7). |
| No `elkjs` for the star layout | A radial star is ~20 lines of trigonometry. ELK is reserved for a genuine multi-cube layered graph. |
| Hardcoded UI strings, no i18n keys | Matches every existing page; partial i18n adoption is worse than none. |
| Frontend tests run on Node's built-in runner | Node 24 strips TypeScript natively, so the suite needs no new dependency. Adding Vitest for ~150 lines of pure logic was not warranted. |

---

## 3. Next: the control plane

### 3.1 Problem

`schema.validate` does not exist on the server, so L3/L3b/L4 are **degraded, not
running**. The desktop degrades correctly, but nothing enforces the semantic or
physical gate. Worse, the mgmt IPC the desktop calls is a **stub inside the
desktop crate** — `mgmt.rs` answers `"not yet wired"` for every method — so there
was never anywhere to put the logic.

### 3.2 Where it lives

HTTP control plane on `rolap-server`, merged into the existing axum router
alongside `/xmla`. The desktop calls it with the same `reqwest` client (proxy
bypassed) it already uses for XMLA, per ADR-0007. The desktop's mgmt stub and its
IPC client are deleted.

Full rationale, including why not the mgmt socket and why not the desktop crate,
is in `docs/adr/0011-control-plane-over-http.md`.

### 3.3 Basic Auth

The control plane is authenticated with HTTP Basic.

- Credentials come from `ROLAP_USERNAME` / `ROLAP_PASSWORD` on the server.
- The desktop reads optional `server.username` / `server.password` from
  `OlapAssist.yaml` and sends the header.
- **Fail closed:** if the server has no credentials configured, control routes
  return `503` naming the env vars. A state-mutating endpoint must never be
  accidentally open.
- Comparison is constant-time. No `subtle` dependency is added; the comparison is
  a small audited function.

`/xmla` itself stays unauthenticated for now — that is the pre-existing
`SPEC.md §2.9` gap and gating it would break the compat harness and the Excel
workbook. It is tracked as its own item, not folded in silently.

### 3.4 Critical path: the model behind a lock

Reload mutates the semantic model, but `AppState.model` is currently an immutable
`SemanticModel` on the query hot path. The one thing that can break Excel
compatibility is holding a lock guard across an `.await`: `execute_handler` passes
the model into `run_mdx(...).await`, which awaits the connector, and a
`std::sync::RwLockReadGuard` is `!Send`.

**Invariant: snapshot-clone.** Acquire the lock, clone the model, drop the guard,
then use the clone. `SemanticModel` is `Clone` and models are small metadata, so
this is cheap and removes an entire class of async-locking bugs. The threaded
reload test proves no deadlock.

### 3.5 Phases

| Phase | Work | State |
|---|---|---|
| **CP** | `rolap-xmla`: `AppState.model` → `Arc<RwLock<SemanticModel>>` + `model_snapshot()`; update the two call sites and `pipeline::app_state()` | Doing |
| **V** | `rolap-server`: `validate.rs` (L3/L3b/L4) + route tests | Doing |
| **A** | `rolap-server`: `auth.rs` Basic Auth middleware, fail-closed | Doing |
| **C** | `rolap-server`: `control.rs` — validate / reload / list / info | Doing |
| **D** | `rolap-desktop`: delete `mgmt.rs` + `ipc.rs`; repoint commands to HTTP with the auth header; delete dead `health` and `load_schema` | Doing |
| **E** | ADR-0011 + ADR-0006 revision; close R1/X1 | Doing |

### 3.6 Commit order

The hot-path edit ships as its own commit so it can be reviewed alone:

1. `test(rolap-server):` validation + reload tests (red)
2. `feat(rolap-xmla):` RwLock model + snapshot-clone  ← critical path
3. `feat(rolap-server):` validate.rs + control routes + Basic Auth
4. `refactor(rolap-desktop)!:` delete mgmt/ipc stub, repoint commands
5. `docs(adr):` ADR-0011 + ADR-0006 revision

---

## 4. Backlog (carried forward — nothing dropped)

| # | Item | Notes |
|---|---|---|
| B1 | **Playwright E2E** | No E2E specs. Unit coverage is strong but save→archive→restore is unverified through the UI. |
| B2 | **Model tree + inspector** (Schema P2) | Data source (`get_cube_graph` + golden test) is ready; the Vue Flow tree UI is not built. |
| B3 | **`sourceLine` on entities** | `get_cube_graph` returns names only, so the model tree cannot yet jump to a source line. |
| B4 | **MDX test console** (Schema P3) | Needs `schema.compile_draft` on the server. Draft must never be persisted. |
| B5 | **Excel field-list preview** | Cross-check the tree against `DISCOVER_DIMENSIONS`/`MEASURES`. |
| B6 | **Role preview, diff viewer, cube wizard** (Schema P4) | Needs `schema.preview_as_role` and `create_cube_file`. |
| B7 | **XML⇄YAML conversion assistant** | Co-equal-format UX is designed (`DESKTOP_SPEC.md` §7) but not built. |
| B8 | **XML → cube graph** | `get_cube_graph` returns an empty cube list + a note for `.xml`. |
| B9 | **Canvas SVG/PNG export** | — |
| B10 | **ELK multi-cube layered layout** | `elkjs` not installed. The star layout rings facts when >1 cube, which is not a true layered graph. |
| B11 | **Auth on `/xmla`** | **Done.** Both planes behind `auth::verify`. 401 + challenge on bad/missing creds, 503 when unconfigured, `/healthz` left open. Verified live and by `tests/auth_gate.rs`. |
| B12 | **Pre-existing `vue-tsc` errors** | `dropdown-menu`, `select`, `tooltip`, `tabs-*` primitives fail typecheck independently of this work. |

---

## 5. Risks

| Risk | Mitigation |
|---|---|
| Lock guard held across `.await` | Snapshot-clone invariant; it is a compile error if violated; threaded reload test |
| Reload swaps in a broken model | Reload re-validates through the same loader; on error return `400` and keep the current model |
| Hot-path regression invisible to unit tests | The XMLA compat suite is a mandatory gate, not optional |
| SQL injection via a schema file | L4 interpolates YAML-supplied identifiers into `system.tables`/`system.columns`; every identifier is validated against `^[A-Za-z_][A-Za-z0-9_]*$` **before** interpolation, with a test |
| Control plane exposed without auth | Fail closed when credentials are unset; documented in ADR-0011 |
| Deleting `ipc.rs` orphans `tokio`/`anyhow` | Verify with `cargo check` after removal rather than assuming |
