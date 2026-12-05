# Central Event Dispatcher & Log Correlation — Plan

**ADR:** [`ADR-0022`](../docs/adr/0022-central-event-dispatcher-and-log-correlation.md) · [`ADR-0019`](../docs/adr/0019-centralized-log-and-audit-manager.md)
**SPEC:** [`CENTRAL-EVENT-DISPATCHER-SPEC.md`](CENTRAL-EVENT-DISPATCHER-SPEC.md)
**Owner areas:** `rolap-audit`, `rolap-logging`, `rolap-server`, `rolap-desktop`
**Status:** In Progress

---

## 1. Objective & Scope

Unify operational event publication, durable audit storage (`system_events`), structured file logging (`rolap-logging`), and real-time Studio observability behind a single **Central Event Dispatcher** (`EventDispatcher` on the Rust backend and `eventDispatcher.ts` in OlapAssist Studio).

### In Scope
- **`rolap-audit::dispatcher::EventDispatcher`:**
  - Bounded `tokio::sync::mpsc` / async dispatch channel + `tokio::sync::broadcast::Sender<SystemEvent>` live fan-out + bounded in-memory recent-event ring buffer.
  - Non-blocking `try_dispatch(event)` and `dispatch(event)` APIs that scrub secrets via basic redaction hooks before queuing.
  - Background worker persisting dispatched `SystemEvent`s into `CentralAuditManager` and emitting correlated `tracing` log records (`event_id`, `request_id`, `event_type`, `actor`, `target`, `status`).
  - Expanded `EventType` taxonomy covering new tracks: `DrillthroughExecuted`, `PivotReportShared`, `PivotReportExported`, `SqlViewImported`, `McpToolCalled`, `PgWireQueryExecuted`, `LakehouseMaintenance`, `ConnectionProbed`.
- **`rolap-server` control-plane integration:**
  - Hold `Arc<EventDispatcher>` on `ControlState` alongside `CentralAuditManager`.
  - Expose `GET /logs/events/stream` (SSE live event feed with optional `event_type` & `status` filter) + `CAPABILITIES` entry `"logs.events.stream"`.
  - Dispatch typed events from XMLA, Drillthrough, Schema Reload/Validate, Semantic Query, Pivot Reports, MCP, and PG-wire handlers.
- **`OlapAssist Studio` frontend dispatcher & log correlation:**
  - `src/lib/eventDispatcher.ts`: centralized client event bus with bounded ring buffer, secret scrubbing, domain event helpers, `dispatchEvent()`, and automatic forwarding of warnings/errors + key domain events to Tauri `log_frontend_event`.
  - Enhanced `Logs.vue`: live event-type filtering on `System events`, client diagnostic event stream inspect/filter, and one-click `request_id` jump across `Queries`, `System events`, and `Server App log`.

### Out of Scope
- Replacing `rolap-logging` daily rotating JSONL files (files remain separate per `AGENTS.md` § Centralized logging).
- Multi-tenant external Kafka/NATS message brokers (Postgres/Turso + in-process broadcast suffice for v2).

---

## 2. Implementation Phases

### Phase E1 — `rolap-audit::EventDispatcher` Core
1. Add `crates/rolap-audit/src/dispatcher.rs` exporting `EventDispatcher`, `DispatcherStats`, and `EventSubscription`.
2. Extend `EventType` in `crates/rolap-audit/src/manager.rs` with new domain variants + unit tests.
3. Implement non-blocking ring buffer + `broadcast::channel(512)` + background async flush worker (`EventDispatcher::spawn(audit)`), plus synchronous test helper (`EventDispatcher::in_memory()`).

### Phase E2 — `rolap-server` Control Plane Wiring
1. Add `dispatcher: Arc<EventDispatcher>` to `ControlState` and wire background worker lifecycle in `runtime.rs`.
2. Add `GET /logs/events/stream` SSE handler + `GET /logs/events/recent` fast snapshot endpoint.
3. Refactor `control.rs` handlers (`validate_schema`, `reload_schema`, `cancel_active_query`, `cache_invalidate`, `semantic_query`) to emit through `state.dispatcher`.

### Phase E3 — Studio `eventDispatcher.ts` + `Logs.vue` + E2E
1. Implement `crates/rolap-desktop/apps/desktop/src/lib/eventDispatcher.ts` and unit tests (`eventDispatcher.test.ts`).
2. Wire `main.ts`, `tauri.ts`, `CubeWizard.vue`, `Query.vue`, `PivotMatrix.vue`, and `Logs.vue` into `eventDispatcher`.
3. Add `event_type` dropdown & live stream toggle in `Logs.vue` `System events` tab + `e2e/journeys/logs.spec.ts` assertions.

---

## 3. Risks & Mitigations

| Risk | Mitigation |
|---|---|
| Slow audit sink blocks XMLA/MDX query latency | `try_dispatch()` enqueues to bounded buffer and returns immediately; full queue drops oldest telemetry with `WARN` counter rather than blocking queries. |
| Secrets leak through `SystemEvent.detail` | Pass all `detail` strings through `rolap_logging::redact_secret` / frontend pattern sanitizer before broadcast or persistence. |
| Shutdown drops trailing events | Graceful drain on `CancellationToken` flushes queued events before server exit. |
