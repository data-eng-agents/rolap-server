# XMLA Schema Studio — Implementation Plan

> **Status:** Draft v3 · **Date:** 2026-10-01 · **Authors:** Chief OLAP/BI Design Audit + Chief Data-Eng Fix Pass
> **Supersedes:** v1, v2. Companion to `XMLA_SPEC.md` (contracts).

---

## 0. Audit history

### 0.1 v2 findings (kept — still valid)

G1 (XMLA ≠ Mondrian XML naming) · G2 (physical validation) · G3 (calculated-member MDX) · G4 (archive metadata) · G5 (graph drill-down) · G6 (star layout default) · G7 (conversion underspecified) · G8 (Schema.vue destructive read). See `XMLA_SPEC.md §6` for the corrected mapping.

### 0.2 v3 fix pass — final audit findings (F1–F11) and resolutions

| # | Finding | Resolution (applied in this draft) |
|---|---|---|
| F1 | **Validation split incoherent.** `validate_schema_content`, `preview_as_role`, `compile_draft` were declared as local `#[tauri::command]`s, but L3/L3b/L4 need `rolap-semantic` / `rolap-mdx` / `rolap-connector`, which live in **rolap-server**, not the desktop crate. Per ADR-0007 the mgmt IPC serves local-only ops; per ADR-0001 predicates inject in server-side `rolap-ir`. | **Split enforced:** desktop-local = L1/L2 + file I/O + archive + path guard + entity parse. Server = L3/L3b/L4 + draft compile + role preview, exposed as **mgmt IPC methods** (`schema.validate`, `schema.compile_draft`, `schema.preview_as_role`, `schema.cube_graph`) called via `ipc::call`. `§1.1` diagram redrawn; `XMLA_SPEC.md §5` split into §5A (local) / §5B (server). |
| F2 | **"YAML source-of-truth, XML projection" contradicts the user's explicit "side-by-side" decision.** Plus two wrong mapping rows (`predicate → Grant`, `dim_column → hasAll`). | **Co-equal formats.** Corrected mapping + loss ledger in `XMLA_SPEC.md §6`. Roles map to `<Role>` + vendor extension `<RolapRowSecurity>`; joins map to `Dimension/@foreignKey` + `Hierarchy/@primaryKey` + relationship `<Annotation>`. Unknown Mondrian subtrees preserved in `extensions[]`. |
| F3 | `elkjs` overkill for Schema star canvas (radial = ~20 lines trig). | Dropped from Schema P2 (trig `star-layout.ts`). **Kept for XMLA P2 multi-cube graph only**, where layered layout earns its keep. |
| F4 | "Reuse `QueryEditor.vue` pattern" is the fragile one: `getWorkerUrl: '/monaco-editor-worker.js'` with **no `public/` dir** (verified). `src/monaco.ts` (correct bundled `?worker` imports) is **imported by nothing** (grep-verified). | All new editor code imports `@/monaco`. P1 includes fixing `QueryEditor.vue` to use it and deleting the inline env block. |
| F5 | Plans list `i18n/en.json new keys`, but every page hardcodes English; `vue-i18n` unused in pages. | Dropped. Hardcoded strings, matching existing pages. |
| F6 | B7 rated 🟢 Low. The unwired store is the *root cause* of B1/B2/B4 (state scattered in local refs). | Upgraded to 🟡; v2 store redesign retained. |
| F7 | **Save permanently blocked offline**: L4 needs live `INFORMATION_SCHEMA`. | **Degraded mode:** L1–L3b hard-block always. L4 = hard-error when datasource reachable-and-missing; **warning + recorded skip** (`physical_check: skipped/unreachable` in meta) when unreachable. |
| F8 | `ipc.rs:83` hardcodes `18081` on Windows; `call()` always sends `id: 1`. | Noted in P1: new mgmt methods reuse `ipc::call`; port/config follow-up out of scope. |
| F9 | `get_cube_graph` had the same local-vs-server flaw as F1. | Moved to server mgmt method `schema.cube_graph` (§5B). |
| F10 | P1 acceptance said "store is model-centric" while parsing landed in P2. | **P1 store = files + validation + archive only.** Parsed entities arrive in P2 with `model-tree-builder.ts`. |
| F11 | `./archive/xmla` from process CWD is unsafe (Tauri CWD = bundle dir on Windows). | **Archive base pinned** (see §1.3): resolved from the schema file's workspace root, never `process::cwd()`. |

---

## 1. Architecture (v3 — transport-correct)

### 1.1 System context

```
┌─────────────────────────────────────────────────────────┐
│  XMLA Studio (Tauri Desktop — Vue 3 + shadcn-vue-admin) │
│  Discover │ Schema Editor (Monaco via @/monaco) │ Graph │
└──────┬──────────────────────┬───────────────────┬────────┘
       │                      │                   │
       ▼                      ▼                   ▼
┌─────────────────────────────────────────────────────────┐
│  rolap-desktop (Rust, LOCAL — no semantic deps)         │
│  L1/L2 parse (quick-xml, yaml) · file I/O · archive    │
│  path guard · entity parse for tree/canvas              │
└──────┬──────────────────────────────────────────────────┘
       │  NEW mgmt IPC methods (ipc::call, ADR-0007)
       ▼
┌─────────────────────────────────────────────────────────┐
│  rolap-server (Rust)                                    │
│  schema.validate (L3/L3b/L4) · schema.compile_draft     │
│  schema.preview_as_role · schema.cube_graph             │
│  (rolap-semantic, rolap-mdx, rolap-connector, rolap-ir) │
└─────────────────────────────────────────────────────────┘
```

Rule: **anything needing the semantic model, the MDX parser, or a live
datasource crosses the IPC boundary.** The desktop crate gains no new
workspace dependencies except `quick-xml` (already present via `xmla.rs`)
and a YAML parser for the P2 entity layer.

### 1.2 Save flow (v3 — degraded L4, idempotent, pinned base)

```
Edit → Ctrl+S → L1+L2 LOCAL (fast-fail, <50ms)
  → fail: BLOCK, keep editor
  → pass: schema.validate via IPC (L3/L3b + L4)
      → L3/L3b fail: BLOCK
      → L4 reachable+missing: BLOCK
      → L4 unreachable: WARN, record skip, continue (F7)
  → idempotency: content == disk? → {noop:true}, no archive, toast "No changes"
  → archive current → <base>/archive/xmla/<basename>.<UTC>[-NN].bak + .meta.json (v:1, sha256)
  → atomic write (tmp + rename) → diskContent refresh
  → schema.reload → toast + refresh graph
```

### 1.3 Archive base (F11)

Base dir is **pinned, never CWD**: resolve by walking up from the
canonicalized schema path to the first ancestor containing `schemas/`
(the file must live under it — else reject); base = `<that-ancestor>/archive/xmla`.
Fallback marker chain if `schemas/` missing: `OlapAssist.yaml`, then `.git`.
Unit-tested with temp dirs; no test or implementation may rely on process CWD.

---

## 2. Phases (v3)

### P1 — Editor + Archive + Validation (this change)

**Backend — desktop crate (local):** `commands/schema.rs`: `read_schema_file`, `list_schema_files` (glob, `database?` optional), `validate_local` (L1/L2), `save_schema_file_archived` (orchestrates: local L1/L2 → `schema.validate` IPC → archive → write), `list_schema_archive`, `restore_schema_archive`. Path guard + pinned base + atomic write + idempotent no-op.

**Backend — server (mgmt IPC):** `schema.validate {path, content}` → L3/L3b/L4 report; `schema.cube_graph {path}` → graph JSON. (Draft/role-preview methods arrive in Schema P3/P4; the IPC plumbing is built once here.)

**Frontend:** `Xmla.vue` → tab shell (`DiscoverPanel.vue` extracted verbatim); `SchemaEditorPanel.vue` (Monaco via `@/monaco`, XML+YAML co-equal tabs + conversion assistant); `ArchiveHistory.vue`; `stores/schema.ts` extended with **files + validation + archive only** (F10); hardcoded strings (F5); fix `QueryEditor.vue` to use `@/monaco` (F4).

**Tests:** `cargo test -p rolap-desktop` (naming, traversal, invalid-blocked, idempotent-noop, base-pinning); server tests for `schema.validate` (grain/join/cardinality, MDX parse, physical-miss, unreachable-degraded); Vitest round-trip with loss ledger; Playwright edit→save→archive→restore.

### P2 — Cube Graph (multi-cube)

`schema.cube_graph` already exists from P1. Frontend: `CubeGraphPanel.vue`, `CubeNode.vue`, `JoinEdge.vue`, `cube-graph-adapter.ts`; ELK auto-arrange (**only here**, F3) + star default per cube. Export SVG/PNG.

### P3 — Governance

Archive diff viewer, retention enforcement (`keep 50`, FIFO, `rolap archive prune`), graph editing round-trip decision.

---

## 3. File structure (v3)

```
crates/rolap-desktop/src/commands/schema.rs   (NEW — local ops + orchestration)
crates/rolap-desktop/src/lib.rs               (register)
crates/rolap-server/src/mgmt/schema_validate.rs (NEW — L3/L3b/L4, cube_graph)
apps/desktop/src/pages/Xmla.vue               (tab shell)
apps/desktop/src/components/xmla/{DiscoverPanel,SchemaEditorPanel,ArchiveHistory,
  CubeGraphPanel,CubeNode,JoinEdge}.vue
apps/desktop/src/components/QueryEditor.vue   (FIX — use @/monaco)
apps/desktop/src/lib/xmla/{schema-convert,cube-graph-adapter}.ts
apps/desktop/src/stores/schema.ts             (P1: files+validation+archive)
```

---

## 4. Dependencies (verified 2026-10-01)

| Package | Purpose | Status |
|---|---|---|
| `monaco-editor@^0.57` | Editor via `@/monaco` | ✅ installed; wire up |
| `@vue-flow/core/background/controls/minimap` | Graph canvas | ✅ installed (verified in node_modules) |
| `elkjs` | XMLA P2 multi-cube layout only | ➕ new, `npm install elkjs`, bundled import (offline-safe) |
| `quick-xml` (Rust) | L1 XML parse in desktop crate | ✅ already a dependency (xmla.rs) |
| YAML parser (Rust, desktop) | L1 YAML + P2 entities | ➕ new, required for local parse |
| `fast-xml-parser` (JS) | — | ❌ dropped; server is authoritative, DOMParser suffices for fast-fail |

---

## 5. Risks (v3 additions)

| Risk | Mitigation |
|---|---|
| IPC method version skew (desktop newer than server) | `schema.validate` returns `api_version`; desktop warns on mismatch, never blocks L1/L2 |
| L4 latency on big schemas | Server caches `INFORMATION_SCHEMA` per datasource+TTL; validate on Save/manual only |
| Archive growth | Retention FIFO enforced in `save_schema_file_archived` itself, not a separate job |
| CWD-dependent paths (F11) | Base-pinning + traversal tests; `OlapAssist.yaml`/`.git` fallback chain |

---

## 6. Acceptance criteria

### P1 — delivered (2026-10-01)

| Criterion | Status | Evidence |
|---|---|---|
| 3-tab shell (Discover / Schema / Cube Graph) | ✅ | `pages/Xmla.vue`; tab state + active-file selector in the header |
| Discover preserved with no regression | ✅ | `components/xmla/DiscoverPanel.vue`; request-type select, restrictions, properties, pretty/raw toggle, copy, download all retained |
| Star canvas renders the cube model | ✅ | `components/xmla/CubeGraphPanel.vue` + `CubeNode.vue` on Vue Flow; fact centred, dimensions ringed, join edges labelled `many_to_one` + `fact_col → dim_col` |
| Canvas controls + minimap + background | ✅ | `<Controls/>`, `<MiniMap/>`, `<Background/>` |
| Filter, show/hide measures, auto-layout, inspector | ✅ | presentation-only filter (star shape stays stable), measure toggle, trig re-layout, click-to-inspect |
| L1/L2 run offline; L3+ degrade | ✅ | `get_cube_graph` is a local `serde_yaml` extractor; the canvas works with the server stopped |
| Split enforced — desktop has no semantic deps | ✅ | `cargo tree` for rolap-desktop pulls no `rolap-semantic`/`rolap-mdx`/`rolap-connector` |
| No `elkjs` for the star layout (F3) | ✅ | `star-layout` is pure trigonometry inside `cube-graph-adapter.ts` |
| No i18n keys (F5) | ✅ | hardcoded labels, matching every other page |
| Archive base pinned (F11) | ✅ | reused from Schema Studio; not re-implemented |

**Verification:** `cargo test -p rolap-desktop --lib` **31 passed** ✅ ·
`clippy --all-targets` 0 warnings ✅ · `vue-tsc` clean for touched files ✅ ·
`node --test src/lib/xmla/cube-graph-adapter.test.ts` **10 passed** ✅ · `vite build` ✅.

**Two deliberate deviations from v3, both recorded in SCHEMA_PLAN.md §7:**

1. **The Schema tab does not duplicate the editor.** It routes to Schema Studio
   instead. Schema Studio already owns editing/validation/archive/deploy;
   building a second editor here would be the duplication the v2 audit
   rejected. The graph tab consumes the *same* Pinia store, so the canvas and
   the editor never disagree about which file is loaded.
2. **`get_cube_graph` is a local command, not the planned server IPC method.**
   It needs only parsing — no semantic model, no MDX parser, no datasource —
   so it respects the F1 boundary while working offline.

### Not done (carried forward)

| # | Item |
|---|---|
| X1 | `schema.validate` on rolap-server (blocks real L3/L3b/L4 — shared with Schema Studio R1) |
| X2 | XML⇄YAML conversion assistant + loss ledger (`XMLA_SPEC.md §6`) — the co-equal-format UX is not built |
| X3 | XML schemas produce no cube graph (`get_cube_graph` returns empty + note for `.xml`; shared with Schema Studio R2) |
| X4 | SVG/PNG export of the canvas |
| X5 | Multi-cube layered layout — ELK is still not installed; the star layout rings facts when >1 cube but is not a true layered graph |
| X6 | E2E/Playwright coverage |

### P2–P4 — unchanged from v3

**P2:** multi-cube layered graph (`elkjs` bundled import), min zoom/virtuality
for large models, graph inspector editing.
**P3:** archive diff viewer, retention enforcement surfaced in the UI.
**P4:** graph→YAML round-trip, undo/redo, role visualization.
