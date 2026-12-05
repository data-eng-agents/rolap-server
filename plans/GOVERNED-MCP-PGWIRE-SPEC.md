# Governed MCP, PG-Wire BI Endpoint & StarRocks Turnkey Bundle — Acceptance Spec

**Plan:** [`GOVERNED-MCP-PGWIRE-PLAN.md`](GOVERNED-MCP-PGWIRE-PLAN.md)
**ADR:** [`ADR-0024`](../docs/adr/0024-governed-mcp-pgwire-and-browser-pivot.md)

---

## 1. Acceptance Criteria

1. **`rolap-mcp` Protocol & Security Contract:**
   - JSON-RPC `initialize` returns protocol version + `tools` capability; `tools/list` returns exactly `list_cubes`, `describe_cube`, `query_cube`, and `drillthrough_cube` with JSON Schemas.
   - `describe_cube` respects `hidden: true` measures and exposes `folder` metadata.
   - `query_cube` compiles through `rolap-ir` (`ADR-0001`), applies caller role RLS predicates, enforces `rolap-governor` row caps, records a `QueryLogEntry`, and dispatches `EventType::McpToolCalled` through `EventDispatcher`.
   - Calling `query_cube` with unknown cube/measure/dimension returns structured JSON-RPC error `-32602` (`Invalid params`) without leaking internal table SQL on permission failure.
2. **`rolap-pgwire` Virtual Cube-as-Table Contract:**
   - `CubeSqlTranslator` translates `SELECT category, SUM(line_total) FROM sales.orders WHERE status = 'COMPLETED' GROUP BY category ORDER BY 2 DESC LIMIT 20` against cube metadata into an `OlapIr` / `RelPlan` with caller RLS injected (`ADR-0001`).
   - Unsupported arbitrary cross-table SQL outside cube scope returns a clean PostgreSQL `ErrorResponse` (`SQLSTATE 0A000`) rather than bypassing `rolap-ir`.
   - `pg_catalog` / `information_schema.tables` probes return defined cubes & catalogs so DBeaver/Grafana/Metabase discover cubes as read-only SQL views.
   - Execution dispatches `EventType::PgWireQueryExecuted` via `EventDispatcher`.
3. **Server Wiring & Studio Connectivity:**
   - `rolap-server` exposes `POST /mcp`, advertises `"mcp.tools"` in `CAPABILITIES`, and optionally binds PG-wire listener on `ROLAP_PGWIRE_BIND`.
   - Studio displays ready-to-copy MCP JSON config (`mcpServers`) and PostgreSQL connection string (`postgresql://...`).

---

## 2. Automated Verification Commands

```powershell
# Windows host Rust tests
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-mcp
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-pgwire
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-server
```

```bash
# Frontend & Studio E2E
npm --prefix crates/rolap-desktop/apps/desktop test
npm --prefix crates/rolap-desktop/apps/desktop run typecheck
npm --prefix crates/rolap-desktop/apps/desktop run build
npx --prefix crates/rolap-desktop/apps/desktop playwright test --config crates/rolap-desktop/apps/desktop/playwright.no-webserver.config.ts e2e/journeys/xmla.spec.ts
```
