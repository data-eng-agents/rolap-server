# XMLA Schema Studio — Technical Specification

> **Status:** Draft v3 · **Date:** 2026-10-01 · **Companion to:** `XMLA_PLAN.md`
> **Supersedes:** v1. Applies final-audit fixes F1–F11.

---

## 1. Overview

The XMLA Schema Studio is a three-tab workspace inside the desktop app's existing "XMLA" menu item:

1. **Discover** — XMLA protocol explorer (existing, unchanged)
2. **Schema Editor** — Monaco-based XML/YAML editor with validation, archive-before-save, version history
3. **Cube Graph** — Vue Flow canvas visualizing cubes as star-schema diagrams

### 1.1 Design principles

| Principle | Rationale |
|---|---|
| **XML and YAML are co-equal** (F2) | The user edits either format as a peer. Neither is "the projection". Conversion is assisted, losses are declared in the loss ledger (§6.3), never silent |
| Block-save-on-invalid (L1–L3b always; L4 degraded per F7) | Never deploy a broken semantic model; never strand the user offline |
| Archive-before-save, idempotent | Governance trail; identical-content save is a no-op (no archive spam) |
| Transport-correct (F1) | Local = parse/shape/IO. Server = semantics/MDX/physical. Enforced by crate deps, not convention |
| Offline-safe | Monaco workers bundled; no CDN; L1/L2 work with the server stopped |
| Strings hardcoded (F5) | Matches every existing page; no partial i18n adoption |

---

## 2. UI/UX specification

### 2.1 Layout

```
┌─────────────────────────────────────────────────────────────────────┐
│  Sidebar  │  Header: [Discover] [Schema Editor] [Cube Graph]       │
│  (existing)│──────────────────────────────────────────────────────── │
│           │  Tab content                                            │
└─────────────────────────────────────────────────────────────────────┘
```

### 2.2 Tab 1 — Discover (existing, unchanged)

Extracted verbatim from `pages/Xmla.vue` into `components/xmla/DiscoverPanel.vue`. No behavioral changes.

### 2.3 Tab 2 — Schema Editor

```
┌─────────────────────────────────────────────────────────────────────┐
│ Toolbar: [Select: schema file ▾] [Save Ctrl+S] [Reload] [Validate] │
│          [XML ⇄ YAML] [Download] [History]          [● dirty]      │
├────────────────┬──────────────────────────────────┬─────────────────┤
│ File list      │  Monaco editor (via @/monaco)     │ Validation      │
│ + search       │  [sales_cube.yaml] [sales_cube.   │ panel           │
│                │   xml]  ← co-equal tabs, not a    │                 │
│ • sales_cube   │  mode toggle                      │ ✓ L1 local      │
│   .yaml        │                                  │ ✓ L2 local      │
│ • sales_cube   │  <Schema name="Sales">           │ ✗ L3 server:    │
│   .xml         │    …                             │   grain missing │
│                │                                  │ ⚠ L4 skipped:   │
│ Archive        │                                  │   datasource    │
│ • 20261001-    │                                  │   unreachable   │
│   093022.bak   │                                  │                 │
└────────────────┴──────────────────────────────────┴─────────────────┘
```

**Co-equal format UX (F2):** each format is its own tab editing its own file.
The `XML ⇄ YAML` button opens a **conversion assistant**: preview of the
generated peer file + loss-ledger warnings (§6.3) + explicit "Write peer
file" confirm. Nothing converts silently.

**Editor:** Monaco imported from `@/monaco` (F4). `QueryEditor.vue` is fixed
in the same change to use it; `getWorkerUrl` is deleted everywhere.

**Toolbar buttons** (dbx `DiagramToolbar.vue` convention, hardcoded labels):

| Button | Variant | Size | Icon | Action |
|---|---|---|---|---|
| Select file | `outline` | `sm h-8 px-2 text-xs` | — | Dropdown of `schemas/**/*.{xml,yaml,yml}` |
| Save | `default` | `sm h-8 px-2 text-xs` | `Save h-3.5 w-3.5 mr-1` | L1/L2 local → `schema.validate` IPC → archive → write → reload |
| Reload | `outline` | `sm h-8 px-2 text-xs` | `RefreshCw h-3.5 w-3.5 mr-1` | Discard changes, re-read from disk |
| Validate | `outline` | `sm h-8 px-2 text-xs` | `CheckCircle h-3.5 w-3.5 mr-1` | Same as Save minus write |
| XML ⇄ YAML | `ghost` | `sm h-8 px-2 text-xs` | `ArrowLeftRight h-3.5 w-3.5 mr-1` | Conversion assistant |
| Download | `outline` | `sm h-8 px-2 text-xs` | `Download h-3.5 w-3.5 mr-1` | Save file to disk |
| History | `outline` | `sm h-8 px-2 text-xs` | `History h-3.5 w-3.5 mr-1` | Toggle archive panel |

Dirty `•` badge when `content !== diskContent`; Save disabled when clean.
Shortcuts: `Ctrl+S` save, `Ctrl+Shift+S` save-all, Monaco-native undo/redo.

**Validation panel:** `✓` pass · `✗` fail with `line:col` (click navigates
Monaco) · `⚠` warning. Each check row shows its origin tag: `[local]` or
`[server]` (F1 transparency).

### 2.4 Tab 3 — Cube Graph

Unchanged from v1 (star default per cube, ELK auto-arrange for multi-cube,
`CubeNode`/`JoinEdge`, search, measures toggle, SVG/PNG export).

---

## 3. Data models

### 3.1 Schema file descriptor

```typescript
interface SchemaFile {
  path: string           // workspace-relative, e.g. "schemas/examples/sales_cube.yaml"
  name: string
  kind: 'xml' | 'yaml'
  content: string
  diskContent: string    // optimistic-concurrency token (F6-adjacent)
  dirty: boolean
}
```

### 3.2 Validation result (origin-tagged, F1)

```typescript
interface ValidationResult {
  ok: boolean
  degraded: boolean      // true when L4 skipped (F7)
  checks: ValidationCheck[]
}
interface ValidationCheck {
  level: 'L1' | 'L2' | 'L3' | 'L3b' | 'L4'
  origin: 'local' | 'server'
  name: string
  passed: boolean
  errors: ValidationError[]
}
interface ValidationError {
  line: number; col: number; message: string
  severity: 'error' | 'warning'
}
```

### 3.3 Archive entry (meta v:1)

```typescript
interface ArchiveEntry {
  timestamp: string      // "20261001-093022" (+ "-NN" on collision)
  bakPath: string        // "<base>/archive/xmla/<basename>.<ts>.bak"
  metaPath: string       // same stem + ".meta.json"
  author: string
  diffSummary: string
  validationPassed: boolean
  physicalCheck: 'passed' | 'failed' | 'skipped-unreachable'   // F7
}
```

Meta file carries `v: 1` schema version for forward migration.

### 3.4 Cube graph JSON (server → client, via `schema.cube_graph`)

Unchanged shapes (`CubeGraph`, `CubeNode`, `Measure`, `Dimension`,
`Hierarchy`, `Level`, `Role`) — see v1. Plus `sourceFile` + `sourceLine`
on each entity for click-to-line.

### 3.5 Vue Flow node/edge — unchanged from v1.

---

## 4. Validation rules (origin-tagged)

### L1 — well-formedness `[local]`

| Rule | Error |
|---|---|
| XML parses (`quick-xml`); YAML parses (desktop YAML dep) | `{kind} parse error at line {line}: {detail}` |
| Root is `<Schema>` / `cube:` | `Root must be <Schema> (xml) or cube: (yaml), got {actual}` |

Runs with the server stopped. Target <50ms.

### L2 — shape `[local]`

Same required-attribute/nesting rules as v1 (Schema/Cube/Table/
Dimension/Hierarchy/Level/Measure + valid `aggregator` enum). Applies to
the file's native format; peer-format shape is checked only after
conversion.

### L3 — semantic model `[server → schema.validate]`

Grain declared · fact table non-empty · join columns present · valid
relationship enum · valid aggregation · calculated has expression ·
role predicate non-empty · `cube.name` unique repo-wide · `ref:` targets
resolve.

### L3b — calculated-member MDX `[server → schema.validate]`

Parses in `rolap-mdx` · no session-attribute refs · no subqueries (ADR-0001).

### L4 — physical schema `[server → schema.validate, DEGRADED per F7]`

| Datasource state | Behavior |
|---|---|
| Reachable, object missing | **Hard error**, block save |
| Reachable, all present | Pass |
| **Unreachable** | **Warning** `datasource "{ds}" unreachable — physical check skipped`; save allowed; `physicalCheck: skipped-unreachable` recorded in meta |

---

## 5. API contracts

### 5A. Desktop-local Tauri commands (`commands/schema.rs`)

No `rolap-semantic`/`rolap-mdx`/`rolap-connector` deps. Pure parse/shape/IO.

**`read_schema_file {path}`** → `{path, name, kind, content}`.
Errors: `File not found` · `Path traversal detected`.

**`list_schema_files {database?}`** → `{files: [{path, name, kind}]}` globbing
`schemas/**/*.{xml,yaml,yml}` (+ `shared/`). Fixes B1/B8.

**`validate_local {path, content}`** → L1/L2 `ValidationResult` only. Never
touches the network.

**`save_schema_file_archived {path, content}`** — orchestrator:
1. Path guard + pinned base (§7). 2. L1/L2 local (fail → block).
3. `schema.validate` via `ipc::call` (server down → L3/L4 marked
   `skipped-unreachable`, continue with warning). 4. Idempotency:
   `content == disk` → `{noop: true}`, no archive. 5. Optimistic
   concurrency: disk changed since load → `409 conflict` + reload/overwrite/
   diff choice. 6. Archive (`.bak` + `.meta.json` v:1) with retention FIFO.
7. Atomic write (tmp + rename). 8. Return `{archive_path, meta_path}`.
Write does **not** reload; caller invokes `reload_schema` (existing command).

**`list_schema_archive {path}` / `restore_schema_archive {path, archive_path}`**
— restore re-archives current first, verifies `content_hash`, then writes.

### 5B. Server mgmt IPC methods (rolap-server, called via `ipc::call`)

**`schema.validate {path, content}`** → full L3/L3b/L4 report (+ `api_version`).
Desktop warns on version skew, never blocks L1/L2 over it.

**`schema.cube_graph {path}`** → §3.4 JSON (F9 fix: server-owned).

**`schema.compile_draft {path, content}`** → `{valid, errors[]}` in-memory
compile, no disk write (Schema P3 test console).

**`schema.preview_as_role {path, content, role, mdx}`** → `{columns, rows,
predicate_applied}`; predicate injected server-side in `rolap-ir`
(ADR-0001); any predicate error → query fails, zero rows (Schema P4).

Transport note (F8): reuse `ipc::call`; the hardcoded `18081` Windows port
is a separate config follow-up, out of scope.

---

## 6. XML ⇄ YAML conversion (co-equal, F2)

### 6.1 Corrected canonical mapping

| YAML path | XML element | Notes |
|---|---|---|
| `cube.name` | `<Cube name>` | |
| `cube.description` | `<Cube caption>` | |
| `cube.datasource` | `<Cube>` rolap annotation `datasource` | No Mondrian equivalent; namespaced annotation |
| `cube.fact_table` | star: `<Dimension @foreignKey>` on each dim + `<Table>` in cube; snowflake: `<Join>` | `schema.table` split |
| `cube.grain` | `<Annotation name="grain">` | |
| `measures[]` | `<Measure name column aggregator>` / `<CalculatedMember name formula>` | |
| `dimensions[].join.fact_column` | `<Dimension @foreignKey>` | **(corrected — was ForeignKeyLink)** |
| `dimensions[].join.dim_column` | `<Hierarchy @primaryKey>` (+ `<Level @column>`) | **(corrected — was hasAll)** |
| `dimensions[].join.relationship` | `<Annotation name="relationship">` on the Dimension | |
| `dimensions[].hierarchies[]/levels[]` | `<Hierarchy name>` / `<Level name column>` | |
| `roles[].name` | `<Role name>` | |
| `roles[].row_security.{dimension,predicate}` | `<RolapRowSecurity dimension predicate/>` child of `<Role>` (rolap vendor extension) | **(corrected — was Grant; a Grant is member visibility, not a row predicate)** |

### 6.2 Native Mondrian role grants

`<SchemaGrant>/<CubeGrant>/<HierarchyGrant>/<MemberGrant>` import into
`grants[]` (verbatim subtrees) and export unchanged. They coexist with
`<RolapRowSecurity>`.

### 6.3 Loss ledger (declared, never silent)

| Direction | Lossless except |
|---|---|
| YAML → XML | `ref:` includes are inlined (origin recorded in `<!-- ref: ... -->`); unknown YAML keys → `<Annotation>` |
| XML → YAML | Non-OLAP Mondrian elements (e.g. `<AggTable>`, `<UserDefinedFunction>`) → preserved verbatim in `extensions[]` and re-emitted; never dropped |

Round-trip test asserts model equality **plus** `extensions[]` stability.

---

## 7. Archive format (v3)

Base: **pinned** per `XMLA_PLAN.md §1.3` (walk up from canonicalized schema
path to ancestor containing `schemas/`; fallback `OlapAssist.yaml`, `.git`;
never CWD). Layout `<base>/archive/xmla/<basename>.<UTC>[-NN].bak`.

Meta (`v: 1`): `{v, timestamp, author, source_path, diff_summary,
validation_passed, physical_check, file_size_bytes, content_hash
(sha256, verified on restore)}`.

Retention: keep 50 per file, FIFO enforced inside `save_schema_file_archived`;
`rolap archive prune --keep N` for manual runs.

---

## 8. Error handling (v3 deltas)

| Scenario | Behavior |
|---|---|
| L1/L2 fail | Block, keep editor (works offline) |
| L3/L3b fail | Block, keep editor |
| L4 reachable+missing | Block, keep editor |
| L4 unreachable | **Warn + allow**; record skip in meta (F7) |
| Identical content | `{noop:true}` toast, no archive (idempotency) |
| Stale disk (409) | Reload / overwrite / diff dialog |
| Server down at save | L3/L4 skipped-unreachable; L1/L2 still gate |
| Archive write failure | Block, keep editor |
| Traversal attempt | Reject + log security event |

---

## 9. Security considerations

Unchanged from v1 (traversal guard, L3b injection rules, role-change audit
to `events` table per ADR-0003, hash-verified restore, optimistic
concurrency) **plus**: `preview_as_role`/`compile_draft` execute only
server-side; the desktop never sees unfiltered rows.

---

## 10. Testing strategy (v3 deltas)

Rust (desktop): naming/collision, traversal, invalid-blocked, **idempotent
noop**, **base-pinning under varying CWD**, 409-conflict, retention FIFO.
Rust (server): L3 rules, L3b rejects, L4 miss-blocks, **L4-unreachable
degrades**, `api_version` present. Vitest: round-trip + `extensions[]`
stability, adapter, trig layout. Playwright: save/archive/restore,
offline-save-with-skip, graph render, auto-layout.

---

## 11. Open questions — resolved

| # | Resolution |
|---|---|
| Q1 Schema redirect? | **Resolved:** Schema stays a separate Studio (`SCHEMA_PLAN.md` v2). |
| Q2 Archive location? | **Resolved:** `<workspace>/archive/xmla` with pinned base (§7), never CWD. |
| Q3 Graph editing? | P3 (read-only P2). |
| Q4 MDX grammar? | Full `rolap-mdx` grammar, evaluated server-side in `schema.validate`. |
| Q5 Validate on keystroke? | Save + manual only (server round-trip cost). |
