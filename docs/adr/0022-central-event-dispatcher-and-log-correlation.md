# ADR-0022: Central Event Dispatcher and Log Correlation

**Status:** Accepted
**Date:** 2026-12-04

## Context

`ADR-0019` introduced `CentralAuditManager` to unify `QueryLogSink` and `EventLogSink` over `TursoSink` and `PostgresSink`. However, producers across `rolap-server` (`control.rs`, `xmla`, upcoming MCP, PG-wire, Browser Pivot, and Iceberg maintenance routes) and `rolap-desktop` (`Studio`) still emit diagnostics in two fragmented ways:

1. Some actions write directly to `tracing` logs (`rolap-logging`) while others await `audit.emit_event(...)` synchronously on the HTTP request critical path.
2. Live UI surfaces (`Index.vue`, `Logs.vue`) have no unified in-process event bus or typed live-stream / delta feed to react immediately to control-plane, schema, query, MCP, or PG-wire events without polling full pages repeatedly.
3. Frontend domain actions (such as importing a SQL `SELECT` view, exporting `.xlsx`/`.odc`, or sharing a pivot report) previously logged only failures via `tauri.ts` or scattered `toast` calls, leaving diagnostic gaps between `app.log` and `system_events`.

The alternative was adding ad-hoc `tracing::info!` calls and direct database writes inside each new feature module (`rolap-mcp`, `rolap-pgwire`, `CubeWizard`). That makes correlation by `request_id` fragile and forces every module to couple directly to SQL persistence and error suppression.

## Decision

Introduce a non-blocking **`EventDispatcher`** in `rolap-audit` (and a matching frontend dispatcher in `rolap-desktop`) as the single publish/subscribe hub for operational `SystemEvent`s:

- Producers publish `SystemEvent`s synchronously (`try_dispatch`) or asynchronously (`dispatch`), attaching `request_id`, `actor`, `target`, and redacted `detail`.
- `EventDispatcher` fans each event out to: (a) an in-memory bounded ring buffer + `tokio::sync::broadcast` stream (`GET /logs/events/stream` SSE + filtered live query), (b) a background async persistence worker writing to `CentralAuditManager`, and (c) structured `tracing` (`rolap-logging`) events carrying identical `event_id` and `request_id` fields so `system_events` and log lines never disagree.
- On the desktop side, `src/lib/eventDispatcher.ts` unifies client-side event tracking, secret-safe context forwarding to `log_frontend_event`, and a bounded diagnostic buffer inspected/filtered in Studio.

## Consequences

- Every subsystem (XMLA, Drillthrough, Schema/Cube Wizard, Browser Pivot sharing, MCP tools, PG-wire BI SQL, Lakehouse maintenance) publishes structured telemetry with zero synchronous persistence blocking on the hot query path.
- `rolap-server` gains a continuous background worker task for durable event flushing and shutdown drain.
- Operational `rolap-logging` files remain separate from durable audit tables (`AGENTS.md` § Centralized logging), while sharing `request_id` and `event_id` join keys for one-click log correlation.
