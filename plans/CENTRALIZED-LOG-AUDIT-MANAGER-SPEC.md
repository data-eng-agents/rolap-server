# Centralized Log & Audit Manager — Spec (Acceptance)

**Version:** 1.0 (2026-12-01)
**Applies to:** `rolap-audit`, `rolap-logging`, `rolap-xmla`, `rolap-server`, `rolap-desktop`
**Normative companion:** [`CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md`](CENTRALIZED-LOG-AUDIT-MANAGER-PLAN.md)
**ADR:** [`docs/adr/0019-centralized-log-and-audit-manager.md`](../docs/adr/0019-centralized-log-and-audit-manager.md)

---

## 1. `rolap-audit` (`CentralAuditManager` & `system_events`)

1. `rolap-audit` builds cleanly with `--no-default-features`, `--features turso`, and `--features postgres`.
2. `SystemEvent` records `event_id` (UUID v4), `created_at` (RFC 3339 UTC), `event_type`, optional `actor`, optional `target`, optional `request_id`, `status` (`ok` | `warn` | `error`), and redacted `detail`.
3. `TursoSink` creates `system_events` on initialization (`CREATE TABLE IF NOT EXISTS`) without breaking existing `query_log` databases, and supports filtered pagination (`event_type`, `status`, `search`, `from`, `to`, `page`, `page_size`) plus `summary()` aggregation (`total_queries`, `success_queries`, `error_queries`, `cancelled_queries`, `avg_duration_ms`, `total_events`).
4. `CentralAuditManager::prepare_backend_sql` prepends `/* rolap_request_id=<id> */` idempotently when SQL tagging is enabled and leaves SQL unchanged when disabled.

## 2. Control Plane & Cancellation

1. `AppState` tracks running queries in `InFlightRegistry`; entries are automatically removed on normal completion, error, or future drop.
2. `GET /queries/active` returns active `InFlightQuery` items behind standard control-plane auth.
3. `POST /queries/{request_id}/cancel` calls `connector.cancel(request_id)`, removes or marks the active entry cancelled, records a `QueryCancelled` `SystemEvent`, and returns `200` (or `404` if not running).
4. `GET /logs/events` validates query parameters (`400` on malformed filter/page) and returns paginated `EventPage` JSON.
5. `GET /logs/summary` returns `AuditSummary` + active query count + cache stats snapshot.
6. `/schema/reload`, `/schema/validate` (on error), `DELETE /logs/queries`, and cache invalidation emit corresponding `SystemEvent` entries.
7. `CAPABILITIES` in `control.rs` includes `logs.events`, `logs.summary`, and `queries.manage`, and `capabilities_are_unique_and_cover_routes` passes.

## 3. OlapAssist Studio Frontend

1. `Index.vue` displays live `serverInfo.version` (no hardcoded `0.1.0` when connected) and renders recent queries from `queryTabs.history` / server `query_history` (when connected), keeping Playwright journeys `J1.1`–`J1.3` green.
2. `Logs.vue` allows clicking any `request_id` in `Queries` or `Events` to jump cleanly to filtered `Server log` / `App log` rows, and hides the `Events` tab cleanly when `logs.events` capability is absent.
3. `src/lib/auditManager.ts` has passing `node --test` unit coverage for correlation queries, event formatting, and summary calculations.

## 4. Verification Gates

```powershell
# Rust
scripts/cargo.ps1 test -p rolap-audit
scripts/cargo.ps1 test -p rolap-audit --no-default-features
scripts/cargo.ps1 test -p rolap-xmla --lib
scripts/cargo.ps1 test -p rolap-server --lib
scripts/cargo.ps1 check --workspace --all-targets

# Frontend (runs in Linux container as well)
npm test --prefix crates/rolap-desktop/apps/desktop
npm run typecheck --prefix crates/rolap-desktop/apps/desktop
npm run build --prefix crates/rolap-desktop/apps/desktop
```

## 5. Explicit Non-Goals (P0)

1. Built-in distributed Jaeger/Tempo flamegraph viewer inside Studio (handled by external OTel collector + SigNoz/Grafana in P1).
2. Automatic scheduled DB vacuum/archival daemon (manual `DELETE /logs/queries` stays in P0; automated TTL retention moves to P1).
