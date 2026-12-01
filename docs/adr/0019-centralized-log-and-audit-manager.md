# ADR-0019: Centralized Log, Event, and Query Audit Manager

**Status:** Accepted
**Date:** 2026-12-01

## Context

Operational diagnostics (`rolap-logging` JSON files) and query history (`rolap-audit` `query_log` table) exist, but they are only partially unified:

- System, schema, datasource, cache, and cancellation actions (`SchemaReloaded`, `QueryCancelled`, `AuditPurged`, etc.) lack a durable `system_events` table and sink trait.
- `rolap_audit::tag_sql_with_request_id` exists in `rolap-audit` but is never injected before backend execution, breaking SQL-level correlation with ClickHouse `system.query_log`.
- `PostgresSink` returns `501` for `query_page`/`purge`, and in-flight queries cannot be cancelled on demand from the control plane/UI (only on governor timeout).
- Desktop and server observability views (`Index.vue`, `Logs.vue`, `Query.vue`) are only loosely linked rather than sharing a single correlated audit & log manager.

## Decision

Establish a **Centralized Log & Audit Manager** (`rolap_audit::CentralAuditManager` + `EventLogSink` + server-side `InFlightRegistry` + Studio `auditManager` client) as the single coordination point across `rolap-audit`, `rolap-logging`, `rolap-server`, and `OlapAssist Studio`:

1. Persist both **`query_log`** and **`system_events`** in the same control-plane store (`TursoSink` default, `PostgresSink` HA parity), keeping operational `rolap-logging` files strictly separate for crash/startup diagnosis.
2. Thread `request_id` end-to-end across HTTP headers (`x-rolap-request-id`), tracing spans, `query_log`, `system_events`, and opt-in/backend SQL comment tagging (`tag_sql_with_request_id`) without polluting the Studio UI's clean SQL display.
3. Track active queries in an in-flight registry so `/queries/{request_id}/cancel` cleanly cancels backend execution and records a `QueryStatus::Cancelled` audit + `QueryCancelled` system event.

## Consequences

- Every user action, schema mutation, cache flush, and query (from Excel, Power BI, CLI, or Studio) is auditable and cross-searchable by `request_id`.
- `Index.vue` Dashboard and `Logs.vue` gain live aggregated telemetry (`GET /logs/summary`, `GET /logs/events`, `GET /logs/queries`, `GET /logs/app`) over one authenticated contract.
- Requires keeping `CAPABILITIES` tests in `rolap-server/src/control.rs` synchronized as new audit/cancel routes ship, and ensuring secret redaction rules from `rolap-logging` never leak credentials into `system_events.details`.
