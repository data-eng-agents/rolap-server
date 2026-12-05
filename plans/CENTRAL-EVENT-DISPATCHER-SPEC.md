# Central Event Dispatcher & Log Correlation — Specification

**PLAN:** [`CENTRAL-EVENT-DISPATCHER-PLAN.md`](CENTRAL-EVENT-DISPATCHER-PLAN.md)
**ADR:** [`ADR-0022`](../docs/adr/0022-central-event-dispatcher-and-log-correlation.md)

---

## 1. Functional Acceptance Criteria

### AC-1: `rolap-audit::EventDispatcher`
1. Calling `dispatcher.dispatch(event)` or `dispatcher.try_dispatch(event)`:
   - Immediately records the event into a bounded in-memory ring buffer (default capacity >= 256 events, newest queryable without DB round-trip).
   - Broadcasts a clone to all active `subscribe()` receivers (`tokio::sync::broadcast`).
   - Emits a structured `tracing` event carrying `event_id`, `event_type`, `status`, `actor`, `target`, and `request_id`.
   - Asynchronously persists the event to `CentralAuditManager` without blocking caller threads.
2. Saturation safety: when the persistence queue is full, `try_dispatch` never blocks or panics; `stats().dropped` increments accurately.
3. Secret redaction: sensitive key/value patterns (`password=...`, `token=...`, `api_key=...`) in `detail` are masked as `***` before ring-buffer storage or sink persistence.

### AC-2: `rolap-server` Streaming & Event Taxonomy
1. `EventType` supports serialization & round-trip parsing for:
   - Existing: `server_started`, `schema_validated`, `schema_validation_failed`, `schema_reloaded`, `catalog_registered`, `datasource_updated`, `query_cancelled`, `audit_purged`, `cache_invalidated`.
   - New: `drillthrough_executed`, `pivot_report_shared`, `pivot_report_exported`, `sql_view_imported`, `mcp_tool_called`, `pgwire_query_executed`, `lakehouse_maintenance`, `connection_probed`.
2. Authenticated `GET /logs/events/stream` returns `text/event-stream` emitting `event: system_event` JSON frames matching `SystemEvent` shape and enforces Basic Auth (`gate(&headers)`).
3. `CAPABILITIES` on `/server/info` accurately lists `"logs.events.stream"`.

### AC-3: Studio `eventDispatcher.ts` & `Logs.vue` Integration
1. `eventDispatcher` (`src/lib/eventDispatcher.ts`):
   - Assigns or preserves a UUID `requestId` / `eventId` and ISO-8601 timestamp.
   - Redacts passwords/tokens/secrets in `detail` and `meta` before storing in ring buffer or calling `log_frontend_event`.
   - Allows filtered subscriptions by `category`, `level`, or `eventType`.
   - Forwards `warn` and `error` events (and audited domain events like `sql_view_imported`, `pivot_report_exported`, `pivot_report_shared`) to Tauri `log_frontend_event` when in Tauri runtime without masking original caller errors.
2. `Logs.vue` `System events` tab supports filtering by `search`, `status`, and `eventType`, and clicking `Inspect in logs` filters the server app log directly by `request_id`.
3. `Logs.vue` also surfaces client-side dispatched domain/diagnostic events cleanly without polluting existing J8 assertions.

---

## 2. Verification Commands

### Rust (Windows host with MSVC)
```powershell
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-audit --lib
powershell -ExecutionPolicy Bypass -File scripts/cargo.ps1 test -p rolap-server --lib
```

### Frontend & E2E
```bash
npm --prefix crates/rolap-desktop/apps/desktop test
npm --prefix crates/rolap-desktop/apps/desktop run typecheck
npm --prefix crates/rolap-desktop/apps/desktop run build
cd crates/rolap-desktop/apps/desktop && npx playwright test e2e/journeys/logs.spec.ts --config playwright.no-webserver.config.ts
```
