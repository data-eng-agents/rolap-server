# Schema Studio — Technical Specification

> **Status:** Draft v3 · **Date:** 2026-10-01 · **Companion to:** `SCHEMA_PLAN.md`, `XMLA_SPEC.md`
> **Supersedes:** v2. Applies final-audit fixes F1–F11.

---

## 1. Current specification (as-built — unchanged)

Route `schema` kept (no redirect). `Schema.vue` table (B1/B2/broken save), unwired store (B7, now 🟡 root cause), single-file backend commands (B8/B4–B6). See `SCHEMA_PLAN.md §1`.

---

## 2. Target layout — Schema Studio

```
┌──────────────────────────────────────────────────────────────────┐
│ Toolbar: [+ New] [Save Ctrl+S ●] [Validate F5] [Test MDX]       │
│          [History + Diff] [Deploy]    [file: sales_cube.yaml ▾]  │
├──────────┬────────────────────────────────────┬──────────────────┤
│ Explorer │  Code ⇄ Star (trig radial, no ELK) │ Inspector        │
│ + Model  │  Monaco via @/monaco               │ + Validation     │
│ tree     │                                    │ [local]/[server] │
│          │  ── MDX test console (P3) ───────  │                  │
└──────────┴────────────────────────────────────┴──────────────────┘
```

### 2.1 Toolbar (hardcoded labels, F5; dbx button spec)

| Button | Variant | Size | Icon | Shortcut | Action |
|---|---|---|---|---|---|
| New | `default` | `sm h-8 px-2 text-xs` | `Plus h-3.5 w-3.5 mr-1` | `Ctrl+N` | P1: new empty YAML; P4: `NewCubeWizard.vue` |
| Save | `default` | `sm h-8 px-2 text-xs` | `Save h-3.5 w-3.5 mr-1` | `Ctrl+S` | L1/L2 local → `schema.validate` IPC → archive → write → `reload_schema`; disabled when clean |
| Validate | `outline` | `sm h-8 px-2 text-xs` | `CheckCircle h-3.5 w-3.5 mr-1` | `F5` | Validate without saving |
| Test MDX | `outline` | `sm h-8 px-2 text-xs` | `Play h-3.5 w-3.5 mr-1` | `F9` | Focus/run `MdxTestConsole.vue` (P3) |
| History + Diff | `outline` | `sm h-8 px-2 text-xs` | `History h-3.5 w-3.5 mr-1` | `Ctrl+H` | Archive list; diff in P4 |
| Deploy | `outline` | `sm h-8 px-2 text-xs` | `Upload h-3.5 w-3.5 mr-1` | — | Save-if-dirty + `reload_schema` + status toast |
| File select | `outline` | `sm h-8` | — | `Ctrl+P` | All `schemas/**/*.{yaml,yml,xml}` |
| Code ⇄ Star | `ghost` | `sm h-8 px-2 text-xs` | `ArrowLeftRight` | `Ctrl+Shift+V` | Toggle code/star (P2) |

### 2.2 Left — Explorer (P1) + Model tree (P2)

Explorer: glob `schemas/**` + `shared/dimensions/`, search, refresh-on-focus.
Model tree: parsed via `model-tree-builder.ts` (cube → measures / dimensions →
hierarchies → levels / roles), click → Monaco source line via `sourceLine`
map, descriptions as subtitles (J11).

### 2.3 Center — Code (P1) ⇄ Star (P2) + MDX console (P3)

**Code:** Monaco `language: 'yaml'` from `@/monaco` (F4); enum completion for
`aggregation:`/`relationship:`; MDX strings parse-on-type (fast-fail only).
**Star:** trig radial layout (`star-layout.ts`, **no ELK** — F3); fact center,
dims on circle; edge labels `relationship` + `fact_col → dim_col`; click →
inspector + line sync; description tooltips.
**MDX console:** `MdxTestConsole.vue` bottom drawer; runs `execute_mdx`
against a **draft overlay** compiled via `schema.compile_draft` IPC
(in-memory, never persisted); Run disabled unless draft passes L1–L3;
overlay discarded on file switch unless saved.

### 2.4 Right — Inspector (P2 read-only; editable P3+) + Validation (P1)

Inspector shows measure/dimension/role properties + "Go to source".
Validation panel: origin-tagged `[local]`/`[server]` checks L1–L4+L3b,
click-to-error, L4 degraded warning state (F7).

### 2.5 Shortcuts

`Ctrl+S` save · `Ctrl+P` files · `Ctrl+Shift+M` tree · `Ctrl+Shift+V`
code/star · `F5` validate · `F9` console/run · `Ctrl+H` history · `Esc` close.

---

## 3. Data models

### 3.1 Schema file descriptor (P1)

```typescript
interface SchemaFile {
  path: string   // workspace-relative
  name: string
  kind: 'xml' | 'yaml'
  content: string
  diskContent: string   // optimistic-concurrency token
  dirty: boolean
}
```

### 3.2 Parsed entities (P2 — not P1, F10)

`ParsedCube` (+ `Measure`/`Dimension`/`Hierarchy`/`Level`/`Role` per
`XMLA_SPEC.md §3.4`) with `sourceFile` + `sourceLine` on every entity.

### 3.3 Validation / archive types

Shared — `XMLA_SPEC.md §3.2` (origin-tagged, `degraded` flag) and `§3.3`
(meta `v: 1`, `physicalCheck` field).

### 3.4 Draft overlay (P3)

```typescript
interface DraftOverlay {
  path: string; content: string; compiledAt: string; valid: boolean
}
```

---

## 4. Store — `stores/schema.ts` (F10: phased)

**P1 (files-only):**
```typescript
files: SchemaFile[]; activePath: string | null
validation: ValidationResult | null; archive: ArchiveEntry[]
loadFiles() / selectFile() / updateContent() / validate() / save() / restore()
```
**P2 adds:** `cubes: ParsedCube[]`, `activeEntity`, `selectEntity()`.
**P3 adds:** `draft: DraftOverlay | null`, `runDraftMdx()`.
Persist `activePath` + UI prefs only; never file contents.

---

## 5. API contracts

### 5.1 Shared (see `XMLA_SPEC.md §5A/§5B`)

Local: `read_schema_file`, `list_schema_files`, `validate_local`,
`save_schema_file_archived`, `list_schema_archive`, `restore_schema_archive`.
Server IPC: `schema.validate`, `schema.cube_graph`. Archive base pinned
(`XMLA_PLAN.md §1.3`); idempotent no-op; 409 on stale disk; retention FIFO.

### 5.2 Schema-only

#### `create_cube_file {path, cube}` — desktop orchestrator (P4)

Generates canonical YAML locally → `schema.validate` IPC → refuse if
L1–L4 fail → local write (new file, no archive) → `{path}`. Traversal-guarded.

#### `schema.compile_draft {path, content}` — server IPC (P3)

In-memory L1–L3 compile, no disk write. → `{valid, errors[]}`.

#### `schema.preview_as_role {path, content, role, mdx}` — server IPC (P4)

Predicate injected in `rolap-ir` (ADR-0001). → `{columns, rows,
predicate_applied}`. Any predicate error → query fails, zero rows.
Desktop never sees unfiltered data.

---

## 6. YAML conventions (multi-file)

```
schemas/<cube>.yaml            # one cube per file; cube.name unique repo-wide
schemas/examples/sales_cube.yaml
shared/dimensions/<dim>.yaml   # conformed dimension
```

```yaml
dimensions:
  - ref: shared/dimensions/geo.yaml
    join: { fact_column: region_id, dim_column: id, relationship: many_to_one }
```

Missing `ref` → L3 error with line. Duplicate `cube.name` → L3 error.

---

## 7. Field-list preview (P3)

Read-only Excel-style tree cross-checked vs `DISCOVER_DIMENSIONS`/
`DISCOVER_MEASURES`; mismatch → warning + "redeploy" hint.

---

## 8. Security considerations

Traversal guard · L3b injection rules · role edits to `events` table
(ADR-0003) · hash-verified restore · optimistic concurrency ·
**draft/role-preview execute server-side only** (F1) · governed `execute_mdx`
path (timeouts, cardinality caps) · archive base pinned (F11).

---

## 9. Testing strategy (v3)

**Rust (desktop):** roundtrip read, traversal, glob, backup creation,
no-overwrite, **idempotent noop**, **base-pinning under varying CWD**,
409-conflict, retention FIFO.
**Rust (server):** L3 rules, L3b rejects, duplicate-name, missing-ref,
L4 miss-blocks, **L4-unreachable degrades**, `api_version` present.
**Vitest:** `model-tree-builder` golden (`sales_cube.yaml` → 1/3/2/2/7),
click-to-line map, field-list vs Discover fixture, trig layout (fact
centered, no overlap).
**Playwright:** save→archive→restore, offline-save-with-skip,
star-canvas click→inspector→source, draft MDX run (disk untouched),
role preview (predicate shown, no unfiltered rows), wizard first-save valid.
