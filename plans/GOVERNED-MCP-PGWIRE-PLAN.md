# Governed MCP, PG-Wire BI Endpoint & StarRocks Turnkey Bundle — Plan

**ADR:** [`ADR-0024`](../docs/adr/0024-governed-mcp-pgwire-and-browser-pivot.md) · [`ADR-0001`](../docs/adr/0001-olap-ir-as-architectural-center.md) · [`ADR-0022`](../docs/adr/0022-central-event-dispatcher-and-log-correlation.md)
**SPEC:** [`GOVERNED-MCP-PGWIRE-SPEC.md`](GOVERNED-MCP-PGWIRE-SPEC.md)
**Owner areas:** `crates/rolap-mcp`, `crates/rolap-pgwire`, `crates/rolap-server`, `crates/rolap-desktop`
**Status:** In Progress

---

## 1. Objective & Scope

Extend `OlapAssist`'s single governed semantic layer (`rolap-semantic` + `rolap-ir` + `rolap-governor`) to **AI Agents (MCP)** and **SQL-native BI tools (PostgreSQL wire v3)** without writing custom SQL bypasses or weakening `ADR-0001` row-level security:

1. **Governed MCP Server (`crates/rolap-mcp` + `/mcp` HTTP JSON-RPC 2.0 + stdio):**
   - Exposes 4 typed Model Context Protocol tools over both HTTP `POST /mcp` (mounted on `rolap-server`) and standalone stdio (`rolap-mcp-stdio` binary):
     - `list_cubes` — returns accessible catalogs/cubes with short descriptions.
     - `describe_cube` — returns visible dimensions, hierarchies, levels, and measures (excluding `hidden: true`, grouped by `folder`).
     - `query_cube` — accepts structured semantic coordinates (`catalog`, `cube`, `measures`, `dimensions`, `filters`, `limit`), synthesizes an `OlapQuery`, enforces `ADR-0001` RLS + `rolap-governor` row/timeout caps, executes via the target connector (`ClickHouse` / `StarRocks` / `Doris` / `DuckDB Iceberg`), and returns JSON rows + generated dialect SQL.
     - `drillthrough_cube` — runs governed `DRILLTHROUGH` scoped to cell coordinates and clamped to `MAXROWS`.
   - Every `tools/call` invocation dispatches `EventType::McpToolCalled` through `EventDispatcher` with `request_id`, tool name, caller identity, cube, row count, and latency.
2. **PostgreSQL Wire Protocol v3 BI Endpoint (`crates/rolap-pgwire`):**
   - Listens on configurable `ROLAP_PGWIRE_BIND` (default disabled / `127.0.0.1:5432` when enabled) speaking PostgreSQL v3 startup, `SimpleQuery`, and extended `Parse/Bind/Execute` framing plus catalog inspection (`pg_catalog` / `information_schema.tables` virtual cube tables) so Grafana, Tableau, DBeaver, Metabase, Superset, and `psql` can query cubes as SQL views.
   - Translates parsed cube-table SQL queries (`SELECT dim_col, SUM(measure)... FROM catalog.cube WHERE ... GROUP BY ... LIMIT ...`) through `rolap-ir` — strictly rejecting arbitrary raw backend pass-through SQL so `ADR-0001` RLS and `rolap-governor` limits always hold.
   - Every query dispatches `EventType::PgWireQueryExecuted` via `EventDispatcher`.
3. **Turnkey StarRocks Engine Bundle (`docker/docker-compose.dev.yml` + `templates/connections/`):**
   - Provide verified single-node StarRocks container (`fe` + `be` / `allin1`) paired with deterministic SQL seed (`rolap_sales`) alongside ClickHouse and RustFS + Polaris + DuckDB 2.x so every BI surface (`/xmla`, `/semantic/query`, `/mcp`, PG-wire) can be smoke-tested across engines immediately.
4. **Studio Connectivity Snippets:**
   - Surface copyable Claude Desktop / Cursor `mcpServers` JSON snippet and `psql` / DBeaver PG-wire connection string inside Studio (`Xmla.vue` / `Settings.vue`) with capability detection.

---

## 2. Phases

1. **Phase G1 (`crates/rolap-mcp`):**
   - Create `crates/rolap-mcp` (`McpServer`, JSON-RPC 2.0 `initialize` / `tools/list` / `tools/call`, structured request/response DTOs, `rolap-ir` + `rolap-governor` execution, `EventDispatcher` integration, unit tests).
   - Register in root `Cargo.toml` workspace members.
2. **Phase G2 (`crates/rolap-pgwire`):**
   - Create `crates/rolap-pgwire` (`CubeSqlTranslator` via `sqlparser` → `OlapQuery` / `rolap-ir` lowering, PostgreSQL v3 wire codec & `pg_catalog` metadata shim, TCP listener with `EventDispatcher` hooks, unit tests).
   - Register in root `Cargo.toml` workspace members.
3. **Phase G3 (`crates/rolap-server` wiring & capabilities):**
   - Mount `POST /mcp` on `rolap-server` control router with `"mcp.tools"` and `"pgwire.sql"` capabilities.
   - Optionally spawn `rolap-pgwire` listener from `rolap-server::main` when `ROLAP_PGWIRE_BIND` / config is set, keeping loopback cleartext / TLS policy alignment.
4. **Phase G4 (Studio UI snippets & E2E):**
   - Add copyable **MCP Agent Config** & **PG-Wire SQL Connection** helper cards inside Studio (`Xmla.vue` / `Connections` helper), emit audit events on copy/test, and cover with unit + Playwright tests.

---

## 3. Risks & Mitigations

| Risk | Mitigation |
|---|---|
| AI agent passes unescaped SQL injection or bypasses RLS via MCP | MCP tools accept **only** structured cube/measure/dimension/filter JSON — never arbitrary SQL strings — and compile strictly via `rolap-ir` (`ADR-0001`). |
| PG-wire BI tool fires `SELECT version()` / `information_schema` introspections | Include built-in virtual handlers for `SELECT version()`, `SHOW ...`, `pg_namespace`, `pg_class`, `pg_attribute`, and `information_schema.columns` mapped from `CatalogRegistry`. |
| Unbounded agent loops exhaust warehouse CPU | Enforce `rolap-governor` timeout + `max_rows` (default `500` for MCP `query_cube`, `200` for `drillthrough_cube`) + `InFlightRegistry` cancellation. |
