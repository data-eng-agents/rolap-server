# Schema Studio — Audit & Implementation Plan

> **Status:** Draft v3 · **Date:** 2026-10-01 · **Companion to:** `SCHEMA_SPEC.md`, `XMLA_PLAN.md`
> **Supersedes:** v2. Applies final-audit fixes F1–F11.

---

## 1. Current state audit

### 1.1 What exists today

| File | Lines | Purpose |
|---|---|---|
| `pages/Schema.vue` | 153 | File list + `<textarea>` editor + Save/Copy/Load-on-Server |
| `stores/schema.ts` | 50 | Pinia store (persisted) — exported via `stores/index.ts`, **imported by zero pages** (grep-verified) |
| `commands/mod.rs:164-214` | 51 | `list_schema_files` + `save_schema_file` |

### 1.2 Critical bugs (kept from v1/v2 — all still open)

| # | Bug | Severity | Evidence |
|---|---|---|---|
| B1 | **Signature mismatch** — frontend calls `invoke('list_schema_files', {})` but backend requires `database: String` | 🔴 Critical | `Schema.vue:23` vs `mod.rs:166` |
| B2 | **Destructive read** — `loadFile()` calls `save_schema_file` with `content: ''` to read a file | 🔴 Critical | `Schema.vue:39` |
| B3 | **No server reload** — "Load on Server" calls `save_schema_file` but never invokes `schema.reload` | 🟡 Medium | `Schema.vue:61-69` |
| B4 | **No validation** — saves any content without checking YAML/XML validity | 🟡 Medium | `mod.rs:204-214` |
| B5 | **No archive** — overwrites file in place, no backup | 🟡 Medium | `mod.rs:211` |
| B6 | **No path traversal guard** — `save_schema_file` writes to any path | 🟡 Medium | `mod.rs:211` |
| B7 | **Store unwired — root cause, not cleanup.** `stores/schema.ts` is exported but imported nowhere; all state lives in page-local `ref()`s, which is *why* B1/B2/B4 exist (no shared contracts, no validation hook point, nothing to test) | 🟡 Medium (upgraded from 🟢, F6) | `Schema.vue:12-18`, grep: zero importers |
| B8 | **Single hardcoded file** — `list_schema_files` returns one file from config, not a glob | 🟡 Medium | `mod.rs:185-199` |

### 1.3 User-facing impact

- **Schema page is non-functional** — list call fails (B1), falls back to localStorage
- **Editing is blind** — plain textarea, no highlighting, no errors
- **Save is destructive** — no archive, no validation, no undo
- **"Load on Server" doesn't reload** (B3)

---

## 2. Design decision (v2, confirmed in v3): separate Studio

Schema stays a **separate modeling workspace**; XMLA Studio stays the
protocol/deploy surface. They share the backend service layer
(`XMLA_SPEC.md §5A/§5B`). No duplication: commands, validation types, and
`ArchiveHistory.vue` are shared; tree/canvas/inspector/console are
Schema-only.

---

## 3. User-needs map (J1–J12, unchanged from v2)

J1 new-cube wizard · J2 measure/expression editing · J3 star canvas ·
J4 model tree · J5 Excel field-list preview · J6 embedded MDX test ·
J7 5-layer validation · J8 archive + diff + restore · J9 multi-file +
conformed dims · J10 role editor + view-as · J11 descriptions surfaced ·
J12 real deploy via `schema.reload`.

---

## 4. v3 corrections applied (F1–F11, Schema scope)

| Fix | Change vs v2 |
|---|---|
| F1 transport split | `compile_draft`, `preview_as_role`, L3/L3b/L4 are **server mgmt IPC methods**, not local Tauri commands. Desktop orchestrates via `ipc::call`. `create_cube_file` = local YAML generation + `schema.validate` IPC + local write. |
| F3 no ELK in Schema | P2 star canvas uses trig `star-layout.ts` (~20 lines). No `elkjs` in Schema at any phase. |
| F4 monaco.ts | All editor code imports `@/monaco`. P1 fixes `QueryEditor.vue` (delete inline env + dead `getWorkerUrl`; `public/` doesn't exist). |
| F5 strings | Hardcoded, matching existing pages. No i18n keys. |
| F7 degraded L4 | Unreachable datasource → warning + recorded skip, save allowed. Reachable+missing → block. |
| F10 store phasing | **P1 store = files + validation + archive only.** Parsed entities (`cubes[]`, `activeEntity`) arrive in P2 with `model-tree-builder.ts`. |
| F11 archive base | Pinned per `XMLA_PLAN.md §1.3` (never CWD). |
| B7 upgrade | 🟡 Medium, framed as root cause (see §1.2). |

---

## 5. Target design — Schema Studio (unchanged layout, corrected notes)

```
┌──────────────────────────────────────────────────────────────────┐
│ Toolbar: [+ New] [Save Ctrl+S ●] [Validate F5] [Test MDX]       │
│          [History + Diff] [Deploy]    [file: sales_cube.yaml ▾]  │
├──────────┬────────────────────────────────────┬──────────────────┤
│ Explorer │  Code ⇄ Star toggle (trig layout,  │ Inspector        │
│ + Model  │  no ELK) + Monaco via @/monaco     │ + Validation     │
│ tree     │                                    │ ([local]/[server]│
│          │  ── MDX test console (P3, draft    │  origin tags)    │
│ shared/  │     overlay via schema.compile_    │                  │
│ ▸ dim_   │     draft IPC)                     │                  │
└──────────┴────────────────────────────────────┴──────────────────┘
```

Toolbar follows dbx button spec; labels hardcoded (F5).

---

## 6. Phases (v3)

### P1 — Table stakes

- **Desktop crate:** `commands/schema.rs` — `read_schema_file`, `list_schema_files` (glob, fixes B1/B8), `validate_local` (L1/L2), `save_schema_file_archived` (L1/L2 → `schema.validate` IPC → idempotent no-op → 409 on stale disk → archive w/ pinned base + retention → atomic write), `list_schema_archive`, `restore_schema_archive` (hash-verified). Fixes B2–B6.
- **Server:** `schema.validate` (L3/L3b/L4 + degraded mode + `api_version`).
- **Frontend:** Monaco via `@/monaco` replaces `<textarea>`; multi-file explorer (+`shared/`); validation panel with origin tags + click-to-error; dirty guard + `Ctrl+S`/`F5`/`Ctrl+P`; real deploy (`save` → `reload_schema`).
- **Store P1:** files + validation + archive only (F10). Entity layer in P2.
- **Also:** fix `QueryEditor.vue` to `@/monaco` (F4).
- **Tests:** desktop (naming, traversal, invalid-blocked, noop, base-pinning, 409, FIFO); server (L3 rules, L3b rejects, L4 miss/degraded); Playwright (save→archive→restore, offline-save-with-skip).

### P2 — See the model

`StarCanvas.vue` (trig radial, **no ELK**), `ModelTree.vue`, read-only `EntityInspector.vue`, `model-tree-builder.ts` (local YAML dep), canvas↔line sync, description tooltips. Store gains parsed entities. Tests: tree golden on `sales_cube.yaml`, click-to-line map, canvas render E2E.

### P3 — Test the model

`MdxTestConsole.vue` (draft overlay via `schema.compile_draft` IPC + governed `execute_mdx`), `FieldListPreview.vue` cross-checked vs Discover. Run disabled unless draft passes L1–L3.

### P4 — Govern & onboard

`preview_as_role` IPC + role picker (fail-safe, ADR-0001/0003), Monaco diff viewer, `NewCubeWizard.vue` → `create_cube_file` (generate → `schema.validate` → write), retention enforcement.

---

## 7. Shared vs separate (v3 — transport-aware)

| Layer | Shared with XMLA Studio | Schema-only |
|---|---|---|
| Desktop commands | read/list/validate_local/save-archived/archive/restore/**get_cube_graph** | `create_cube_file` (orchestrator, P4) |
| Server IPC methods | `schema.validate` (not yet implemented — R1) | `schema.compile_draft`, `schema.preview_as_role` |
| Components | `ArchiveHistory.vue`, store | `ModelTree/StarCanvas/EntityInspector/MdxTestConsole/FieldListPreview/NewCubeWizard/SchemaDiffViewer` |
| Lib | validation + archive types | `model-tree-builder.ts`, `star-layout.ts` (trig), field-list adapter |
| Store | — | `stores/schema.ts` (P1 files; P2 entities) |

**Correction vs v3:** `schema.cube_graph` was planned as a server IPC method.
It shipped as a **local** command (`commands::schema::get_cube_graph`) doing
pure `serde_yaml` entity extraction, so the star canvas renders with the
server stopped. This still respects the F1 boundary — it needs no semantic
model, no MDX parser and no datasource, only parsing. XML input is not yet
projected (R2).

---

## 8. Interim fixes — REMOVED (superseded by P1)

The stopgap patches for the broken page (pass `{database:''}`, read via
`read_schema_file`, archived save + `reload_schema`, import the store) were
never needed: P1 replaced the page outright. No interim patch is required
any more. Retained only as history in §1.2 (B1-B8).

---

## 9. P1 status

### Done (verified 2026-10-01)

All eight original bugs (B1-B8) are closed, plus the final-audit fixes:
path-traversal guard, pinned archive base (F11), idempotent no-op, 409
optimistic concurrency, degraded L4 when the server is unreachable (F7),
Monaco via the bundled worker environment (F4), FIFO retention, and the
model-first store (B7 root cause).

`get_cube_graph` was added as a **local** YAML entity extractor (not the
server method originally planned) so the star canvas works with the server
stopped; it reuses the pure-parse boundary from XMLA_PLAN.md §1.1.

Also added beyond the original P1 scope: `click-to-error` (validation error →
Monaco line via `QueryEditor.revealLine`) and the `Ctrl+P` file-switcher
focus.

**Verification:** `cargo check` ✅ · `clippy --all-targets` 0 warnings ✅ ·
`fmt` ✅ · `cargo test --lib` **31 passed (17 new)** ✅ · `vue-tsc` clean for
touched files ✅ · `vite build` ✅.

### Remaining (not claimed done)

| # | Item | Notes |
|---|---|---|
| R1 | `schema.validate` on rolap-server | `mgmt.rs::dispatch` still returns "unknown method". L3/L3b/L4 are **degraded, not running**. The desktop handles this correctly, but the semantic/physical gate does not exist yet. Highest-priority gap. |
| R2 | XML entity extraction | `get_cube_graph` returns an empty cube list + note for `.xml`. Mondrian element scanning is P2 work. |
| R3 | E2E coverage | No Playwright specs. Unit coverage is solid (31 tests) but save→archive→restore is unverified through the UI. |
| R4 | P2 star canvas / model tree / inspector | The data source (`get_cube_graph` + golden test) is ready; the Vue Flow UI is not built. |
| R5 | P3 MDX test console + field-list preview | Not started. Needs `schema.compile_draft` on the server. |
| R6 | P4 role preview, diff viewer, new-cube wizard | Not started. Needs `schema.preview_as_role` and `create_cube_file`. |
| R7 | Pre-existing `vue-tsc` errors | `dropdown-menu`, `select`, `tooltip`, `tabs-*` primitives fail typecheck independently of this work. Untouched. |
| R8 | Model tree click-to-line (`sourceLine`) | Entities carry no source offsets yet; `get_cube_graph` returns names only. |

### P2-P4 scope (unchanged)

**P2:** star canvas (trig, no ELK), model tree, read-only inspector,
click-to-line, description tooltips.
**P3:** draft MDX run via `schema.compile_draft` + governed `execute_mdx`,
Excel field-list preview cross-checked against Discover.
**P4:** `preview_as_role` role picker (fail-safe, ADR-0001/0003), Monaco diff
viewer, new-cube wizard. (Retention enforcement already shipped in P1.)
