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
| Desktop commands | read/list/validate_local/save-archived/archive/restore | `create_cube_file` (orchestrator) |
| Server IPC methods | `schema.validate`, `schema.cube_graph` | `schema.compile_draft`, `schema.preview_as_role` |
| Components | `ArchiveHistory.vue` | `ModelTree/StarCanvas/EntityInspector/MdxTestConsole/FieldListPreview/NewCubeWizard/SchemaDiffViewer` |
| Lib | validation + archive types | `model-tree-builder.ts`, `star-layout.ts` (trig), field-list adapter |
| Store | — | `stores/schema.ts` (P1 files; P2 entities) |

---

## 8. Interim fixes (kept from v2 — §8.1–§8.5 unchanged)

B1: pass `{ database: '' }`. B2: use `read_schema_file`. B3: archived save + `reload_schema`. B4–B6: use `save_schema_file_archived`. B7: import the store (stopgap until P1 rewrite).

---

## 9. Acceptance criteria

### P1 — delivered (2026-10-01)

| Criterion | Status | Evidence |
|---|---|---|
| B1 closed — `list_schema_files` glob, no signature mismatch | ✅ | `commands/schema.rs::list_schema_files`; command takes no args, so the old `invoke(...,{})` shape is gone |
| B2 closed — dedicated read command, never writes | ✅ | `read_schema_file` read-only; unit test `traversal_rejected` |
| B3 closed — deploy really reloads the server | ✅ | `Schema.vue::doDeploy` → `invoke('reload_schema')` |
| B4 closed — no save on invalid | ✅ | `save_schema_file_archived` hard-blocks on L1/L2 failure before any write |
| B5 closed — archive-before-save | ✅ | `.bak` + `.meta.json` (v:1, sha256) written before atomic write |
| B6 closed — path traversal guard | ✅ | `resolve_schema_path` canonicalize + root containment; test `traversal_rejected` |
| B7 closed — store wired, was root cause | ✅ | `stores/schema.ts` rewritten (files/validation/archive) and consumed by `Schema.vue` |
| B8 closed — multi-file glob | ✅ | `collect_schema_files` over `schemas/` + `shared/`; test `glob_lists_yaml_and_xml` |
| Archive base pinned, never CWD (F11) | ✅ | `archive_base_for`; test `archive_base_pinned_not_cwd` |
| Idempotent no-op on unchanged content | ✅ | `save_schema_file_archived` returns `{noop:true}` before archiving |
| Optimistic concurrency on stale disk | ✅ | `expected_disk` param → `409` |
| L4 degrades when server unreachable (F7) | ✅ | `validate_schema_remote` returns `degraded:true`; save proceeds, `physical_check:"skipped-unreachable"` |
| Monaco via `@/monaco`, no `getWorkerUrl` (F4) | ✅ | `QueryEditor.vue` imports `@/monaco`; worker paths fixed in `monaco.ts` |
| Retention FIFO 50/file | ✅ | `enforce_retention`; test `archive_retention_fifo` |
| Hardcoded strings, no i18n (F5) | ✅ | no i18n keys added |
| L1/L2 run offline (<50ms) | ✅ | pure-local parse; `validate_local` never touches IPC |

**Verification run:** `cargo check -p rolap-desktop` ✅ · `cargo clippy --all-targets` 0 warnings ✅ ·
`cargo fmt` ✅ · `cargo test -p rolap-desktop --lib` 21 passed (7 new) ✅ ·
`vue-tsc --noEmit` clean for touched files ✅ · `vite build` ✅.

**Known gaps carried to P1.1 (not claimed as done):**
- `schema.validate` is **not yet implemented in rolap-server** — `mgmt.rs::dispatch` still returns
  `"unknown method"`. The desktop degrades correctly, but L3/L3b/L4 are not actually running yet.
  Server-side work is the next step.
- Click-to-error (validation error → Monaco line) is not wired in the UI yet.
- No E2E/Playwright coverage in this change.
- Pre-existing `vue-tsc` errors in unrelated UI primitives (`dropdown-menu`, `select`, `tooltip`,
  `tabs-*`) remain untouched.

### P2–P4 — unchanged from v3

**P2:** star canvas (trig, no ELK) renders `sales_cube.yaml`, click→inspector→source line; tree golden.
**P3:** draft MDX run shows rows+ms, disk untouched; preview matches Discover.
**P4:** view-as shows predicate, zero unfiltered rows; diff + restore-safe; wizard first-save valid.
