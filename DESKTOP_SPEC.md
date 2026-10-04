# Desktop Studio & Control Plane — Technical Specification

> **Status:** Active · **Date:** 2026-10-01 · **Companion to `DESKTOP_PLAN.md`**
> **Replaces:** `SCHEMA_SPEC.md`, `XMLA_SPEC.md` (deleted).

---

## 1. Layering rule

| Layer | Runs in | Needs |
|---|---|---|
| **Local** (desktop crate) | `rolap-desktop` | parsing, file I/O, archiving, path guards |
| **Server** | `rolap-server` | semantic model, MDX parser, live datasource |

Anything needing the semantic model, the MDX parser, or a datasource crosses the
network boundary. The desktop crate must not gain `rolap-semantic`,
`rolap-mdx`, `rolap-ir`, or `rolap-connector` dependencies. This is enforced by
crate dependencies, not by convention.

---

## 2. Model concurrency

```rust
pub struct AppState {
    model: Arc<RwLock<SemanticModel>>,          // std::sync::RwLock
    connector: Arc<dyn DatabaseConnector + Send + Sync>,
    schema_path: PathBuf,                        // reload source
    started_at: Instant,                         // /server/info uptime
}

impl AppState {
    /// Clone the model out so no guard is ever held across an `.await`.
    /// Poisoning is tolerated: metadata reads must not die because some other
    /// task panicked while writing.
    pub fn model_snapshot(&self) -> SemanticModel {
        self.model.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Swap in a new model. Callers must have validated it first — reload
    /// never installs a model that failed to parse.
    pub fn replace_model(&self, model: SemanticModel) {
        *self.model.write().unwrap_or_else(|e| e.into_inner()) = model;
    }
}
```

**Invariant: snapshot-clone.** Acquire → clone → drop guard → use. A
`std::sync::RwLockReadGuard` is `!Send`; holding one across the `await` in
`execute_handler` → `run_mdx` → `connector.execute()` is a compile error, and a
deadlock if it ever were allowed. `SemanticModel` is `Clone` and models are small
metadata, so per-request cloning is cheap.

`AppState` keeps `#[derive(Clone)]` (all `Arc` fields) so two routers can be
merged with one state.

**Reload is fail-safe.** It re-reads and re-validates through the same loader as
startup. On error it returns `400` and the current model stays in place. A broken
file must never become the live model.

---

## 3. Control plane — HTTP

Mounted on the existing axum listener, merged with `rolap_xmla::routes::router`.

| Route | Auth | Body / query | Response |
|---|---|---|---|
| `POST /schema/validate` | Basic | `{ path, content }` | `ValidationReport` (§4) |
| `POST /schema/reload` | Basic | — | `{ reloaded, path, cube_count }` or `400` |
| `GET /schema/list` | Basic | — | `{ schemas: [{ path, cubes: [String], cube_count }] }` |
| `GET /server/info` | Basic | — | `{ version, backend, uptime }` |

The `list` and `info` shapes are **wire-compatible with what the frontend already
parses** (`SchemaPanel.vue` reads `{schemas: []}`; `ServerStatus.vue` reads
`{version, backend, uptime}`), so porting them requires no frontend edit.

### 3.1 Basic Auth

- Credentials: `ROLAP_USERNAME` / `ROLAP_PASSWORD` on the server.
- Desktop side: optional `server.username` / `server.password` in
  `OlapAssist.yaml`; sent as `Authorization: Basic base64(user:pass)`.
- **Fail closed.** If the server has no credentials configured, control routes
  return `503` with a body naming the two env vars. A state-mutating endpoint
  must never be silently open.
- Wrong or missing credentials → `401` with `WWW-Authenticate: Basic`.
- Comparison is constant-time (small audited helper; no new `subtle` dependency).
- `/xmla` is behind the same gate, not an exemption. This closed backlog B11:
  it previously ran unauthenticated, so anyone who could reach the port could run
  arbitrary MDX against the warehouse. Excel and Power BI both offer username and
  password, so requiring them breaks neither the compat harness (which speaks to
  eMondrian on `:8080`) nor the workbook (which reads ClickHouse on `:8123`).
- `/healthz` is deliberately **not** gated: Compose and uptime probes hold no
  credentials, so gating it would report a healthy server as unhealthy.

---

## 4. `ValidationReport`

Identical to the shape the desktop already consumes, so the frontend needs no
change.

```json
{
  "ok": false,
  "degraded": false,
  "api_version": 1,
  "checks": [
    { "level": "L3", "origin": "server", "name": "Semantic model",
      "passed": false,
      "errors": [ { "line": 12, "col": 5, "message": "…", "severity": "error" } ] },
    { "level": "L4", "origin": "server", "name": "Physical schema",
      "passed": true, "errors": [] }
  ]
}
```

`api_version` lets the desktop warn on skew without blocking L1/L2.

### 4.1 Levels

| Level | Where | Rule |
|---|---|---|
| **L1** well-formedness | local | XML parses (`quick-xml`) / YAML parses; root is `<Schema>` / `cube:` |
| **L2** shape | local | required attributes, valid `aggregator` / `relationship` enums |
| **L3** semantic | server | reuse `rolap_semantic::validate_cube` rule ids (`required-grain`, `unique-measure-names`, …) |
| **L3b** calculated-member MDX | server | `rolap_mdx::expr::parse` per calculated measure; reject `$user.*` session attributes and subqueries (**ADR-0001**); `rbac::parse_predicate` per role predicate |
| **L4** physical | server | fact/dim table exists, every referenced column exists, `cube.datasource` matches the server's datasource |

L1/L2 run with the server stopped. L3/L3b/L4 require the server.

### 4.2 Degraded semantics

| Datasource state | Behaviour |
|---|---|
| Reachable, everything present | pass |
| Reachable, object missing | **hard error** — save blocked |
| **Unreachable** | `degraded: true`, `physical_check: "skipped-unreachable"`, **save allowed** |

A desktop app that cannot save while offline is unusable; the physical gate must
degrade rather than strand the user.

### 4.3 Line numbers

`rolap_semantic::ValidationError` carries `rule` / `path` / `message` but no line,
and `Error::Yaml` drops serde_yaml's location. `rolap-semantic` is **not**
modified — it is on the query hot path. `validate.rs` resolves lines from the
source text it already holds, by extracting the quoted entity name from `path`
(`"cube Sales > measure 'X'"`) and locating its `name:` line. This is a documented
heuristic; a real YAML span API would replace it later.

### 4.4 L4 identifier safety

L4 interpolates YAML-supplied table and column names into `system.tables` /
`system.columns`. Every identifier is validated against
`^[A-Za-z_][A-Za-z0-9_]*$` **before** interpolation, and rejected otherwise.
Without this the schema editor is a SQL-injection path into the datasource.

---

## 5. Desktop command surface

### 5.1 Local Tauri commands (unchanged)

`read_schema_file` · `list_schema_files` · `validate_local` · `get_cube_graph` ·
`list_schema_archive` · `restore_schema_archive` · `save_schema_file_archived`

`save_schema_file_archived` orchestration, in order:

1. Path guard + pinned archive base.
2. L1/L2 local → hard block on failure.
3. `POST /schema/validate` → L3/L3b block; L4 blocks only when the datasource is
   reachable-and-missing, warns when unreachable.
4. Idempotency: `content == disk` → `{ "noop": true }`, nothing archived.
5. Optimistic concurrency: disk changed since load → `409`.
6. Archive `.bak` + `.meta.json` (v:1, sha256) with FIFO retention (50/file).
7. Atomic write (temp + rename).

The decision logic is a pure function (`decide_save`) with one test per branch.

### 5.2 Repointed to HTTP

| Command | Route | Notes |
|---|---|---|
| `list_schemas` | `GET /schema/list` | wire-compatible |
| `reload_schema` | `POST /schema/reload` | Deploy button |
| `get_server_info` | `GET /server/info` | wire-compatible |
| `validate_schema_remote` | `POST /schema/validate` | — |

### 5.3 Deleted

`health` and `load_schema` (zero frontend callers), plus `mgmt.rs`, `ipc.rs`, the
`socket_path` field, and `default_socket_path()`.

One reqwest client only: `xmla.rs`'s `client()` becomes `pub(crate)`.

---

## 6. Archive format

- **Base is pinned, never process CWD.** Walk up from the canonicalized schema
  path to the first ancestor containing `schemas/`; fall back to
  `OlapAssist.yaml`, then `.git`. A Tauri binary's CWD is its bundle directory
  on Windows, so CWD-relative archiving would scatter backups.
- Layout `<base>/archive/xmla/<basename>.<UTC>[-NN].bak` + `.meta.json`.
- Meta `v: 1`: `{v, timestamp, author, source_path, diff_summary,
  validation_passed, physical_check, file_size_bytes, content_hash}`.
- Restore verifies `content_hash`, re-archives the current file first, then
  writes.

---

## 7. XML ⇄ YAML (designed, not built — backlog B7)

Formats are **co-equal**. Conversion is assisted and losses are declared.

| YAML | Mondrian XML |
|---|---|
| `cube.name` | `<Cube name>` |
| `cube.description` | `<Cube caption>` |
| `cube.datasource` | rolap `<Annotation name="datasource">` |
| `cube.fact_table` | star: `Dimension/@foreignKey` + cube `<Table>`; snowflake: `<Join>` |
| `cube.grain` | `<Annotation name="grain">` |
| `measures[]` | `<Measure name column aggregator>` / `<CalculatedMember name formula>` |
| `dimensions[].join.fact_column` | `<Dimension @foreignKey>` |
| `dimensions[].join.dim_column` | `<Hierarchy @primaryKey>` + `<Level @column>` |
| `dimensions[].join.relationship` | `<Annotation name="relationship">` |
| `dimensions[].hierarchies/levels` | `<Hierarchy name>` / `<Level name column>` |
| `roles[].row_security` | `<RolapRowSecurity dimension predicate/>` (rolap extension) |

Native Mondrian grants (`<SchemaGrant>`/`<CubeGrant>`/`<HierarchyGrant>`/
`<MemberGrant>`) import into `grants[]` and export unchanged; they coexist with
`<RolapRowSecurity>`. A Grant is *member visibility* and is deliberately **not**
used for a row predicate.

**Loss ledger (never silent).** YAML→XML inlines `ref:` includes (origin recorded
in a comment). XML→YAML preserves non-OLAP subtrees (e.g. `<AggTable>`) verbatim
in `extensions[]` and re-emits them. The round-trip test asserts model equality
*plus* `extensions[]` stability.

---

## 8. Cube graph contract

`get_cube_graph` (local) returns `{ cubes: [...], notes: [...] }`. Node/edge
types live in `apps/desktop/src/lib/xmla/cube-graph-adapter.ts`.

- One fact node per cube; one dimension node per dimension.
- Dimension ids are **cube-scoped** (`dim:Sales.Product`) so two cubes can each
  declare a `Product` dimension without colliding.
- Edges run fact → dimension, labelled with cardinality and `fact_col → dim_col`.
- `.xml` input currently returns an empty cube list plus an explanatory note
  (backlog B8).

---

## 9. Test matrix

| Rule | Test |
|---|---|
| L1/L2 offline, per format | desktop `validate_local_report` unit tests |
| Archive base never CWD | `archive_base_pinned_not_cwd` |
| Path traversal | `traversal_rejected` |
| Retention FIFO | `archive_retention_fifo` |
| Every save-gate branch | 7 tests on the pure `decide_save` |
| Noop / 409 / degraded | same 7 tests |
| Cube graph shape | `cube_graph_golden_shape` (1 cube / 3 measures / 2 dims / 7 levels) |
| L3 rule ids | server `tests/validate.rs` |
| L3b rejects `$user.*`, subqueries, malformed expr, bad predicate | server `tests/validate.rs` |
| L4 missing table / missing column | server, fake `DatabaseConnector` |
| L4 unreachable ⇒ degraded, not error | server, connector returning `Error::Connection` |
| L4 identifier injection rejected | server |
| Reload swaps model; invalid YAML keeps old model | server `tests/reload.rs` |
| No deadlock under concurrent read-during-reload | server, threaded |
| Basic Auth: 401 wrong creds, 503 unset creds, 200 valid | server route tests |
| Signature never reads `result` (freeze regression) | `queryTabs.test.ts`, poisoned getter |
| Graph geometry | `cube-graph-adapter.test.ts`, 10 cases |
| XMLA compatibility | `cargo test -p rolap-test-harness` — **mandatory gate** |
