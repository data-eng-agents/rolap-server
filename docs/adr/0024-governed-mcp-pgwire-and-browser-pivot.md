# ADR-0024: Governed MCP Server, PostgreSQL Wire Endpoint, and Zero-Install Browser Pivot

**Status:** Accepted
**Date:** 2026-12-04

## Context

Today `OlapAssist` serves classic Excel PivotTables via XMLA (`/xmla`) and Power Query via `POST /semantic/query`. Auditing `XLTable-Features.md` revealed three high-leverage surfaces where modern teams run into friction:

1. **Non-Windows / Zero-Install BI Exploration:** macOS and Linux users lack Microsoft's `MSOLAP` OLE DB driver and cannot run classic XMLA PivotTables natively. They need an immediate 4-zone Pivot Builder (`Filters`, `Columns`, `Rows`, `Values`) directly in Studio / Web, shareable via saved report links and exportable to `.xlsx` or Excel `.odc`.
2. **AI / Copilot Integration (MCP):** Engineering and analyst teams increasingly connect Claude Desktop, Cursor, or internal agents via the Model Context Protocol (`MCP`). Letting LLMs run raw warehouse SQL bypasses semantic definitions, RLS (`ADR-0001`), and query governors.
3. **SQL BI Tools (DBeaver, Apache Superset, Metabase, Tableau):** Many BI tools speak PostgreSQL wire protocol natively rather than XMLA/MDX.

We considered implementing separate SQL passthrough or bypassing `rolap-ir` for MCP and PG-wire. That was rejected because every execution path that skips `rolap-ir` creates an un-audited RLS/fan-out bypass.

## Decision

Expose three additional client protocols that all compile strictly through **`rolap-semantic` → `rolap-ir` → `rolap-sql`** and share `InFlightRegistry`, `rolap-governor`, `CentralAuditManager`, and `EventDispatcher`:

1. **Zero-Install Browser Pivot + Share Links + `.xlsx`/`.odc` Export:** Add an interactive Pivot Matrix workspace in Studio (`Query.vue`) and saved report endpoints (`POST/GET /pivot/reports`) where shared links store only layout/filter selection (never cached data) and re-execute under the opening user's role/RLS. Export clean OOXML `.xlsx` workbooks and Excel `.odc` XMLA descriptors.
2. **Governed MCP Endpoint (`crates/rolap-mcp` + `POST /mcp` JSON-RPC):** Expose four semantic tools (`list_cubes`, `describe_cube`, `query_cube`, `drillthrough_cube`) over authenticated JSON-RPC/stdio, strictly rejecting raw SQL, enforcing `rolap-governor` limits, and dispatching `EventType::McpToolCalled` events.
3. **PostgreSQL Wire Protocol Virtual SQL (`crates/rolap-pgwire`):** Expose each semantic cube as a virtual SQL relation (`SELECT "Product.Brand", SUM("Unit Sales") FROM "Sales" GROUP BY "Product.Brand"`), translate parsed `sqlparser` ASTs into `OlapIr`/`RelPlan` (applying `ADR-0001` RLS), and dispatch `EventType::PgWireQueryExecuted`.

## Consequences

- Every client — Excel XMLA, Browser Pivot, Power Query HTTP, AI agents (MCP), and SQL BI tools (PG-wire) — observes one consistent semantic truth, one RBAC boundary, and one audit log.
- `Cargo.toml` gains two focused crates (`rolap-mcp` and `rolap-pgwire`) that depend only on `rolap-semantic`, `rolap-ir`, `rolap-sql`, `rolap-connector`, `rolap-governor`, and `rolap-audit`.
- Shareable report links enforce fail-closed authentication and role evaluation on load so confidential rows can never leak through a URL.
