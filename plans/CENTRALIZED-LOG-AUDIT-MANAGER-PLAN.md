# Centralized Log & Audit Manager — Plan

**Status:** in progress (P0 active)
**ADR:** [`docs/adr/0019-centralized-log-and-audit-manager.md`](../docs/adr/0019-centralized-log-and-audit-manager.md)
**Scope:** `crates/rolap-audit`, `crates/rolap-logging`, `crates/rolap-xmla`, `crates/rolap-server`, `crates/rolap-desktop` (Tauri commands + `auditManager.ts`, `Index.vue`, `Logs.vue`).
**Companions:** [`CENTRALIZED-LOG-AUDIT-MANAGER-SPEC.md`](CENTRALIZED-LOG-AUDIT-MANAGER-SPEC.md), [`docs/OBSERVABILITY.md`](../docs/OBSERVABILITY.md).

---

## 1. Problem

Observability and operational auditing are currently split across three disconnected silos:
1. `query_log` (`rolap-audit`) only logs `Execute` queries; control-plane mutations (`schema/reload`, validation failures, purges, cancellations, cache clears) leave no structured audit trail in `rolap.db` or Postgres.
2. `tag_sql_with_request_id` exists in `rolap-audit` but is uncalled, breaking backend SQL log correlation (`ClickHouse system.query_log`, `DuckDB` profiling) with `query_log.request_id`.
3. Running XMLA queries cannot be listed or cancelled from the control plane (`POST /queries/{request_id}/cancel`), even though `DatabaseConnector::cancel` exists on `rolap-connector`.
4. `PostgresSink` returns `Not Implemented` on read/purge, leaving HA deployments blind on `/logs/queries`.
5. `OlapAssist Studio`'s Dashboard (`Index.vue`) shows hardcoded `Version 0.1.0` and a dead `"No queries executed yet"` card, and `Logs.vue` has no `request_id` cross-jump between `Queries`, `Events`, `Server log`, and `App log`.

## 2. Principle

> One `CentralAuditManager` owns the durable audit plane (`query_log` + `system_events`), correlated everywhere by `request_id` (UUID v4), never silently swallowing errors and never leaking secrets.

## 3. Constraints

1. `rolap-xmla` imports `rolap-audit` with `default-features = false`; core manager types and traits must compile with zero `turso`/`sqlx` dependencies.
2. `PostgresSink` query/event persistence changes must compile behind `--features postgres` cleanly.
3. All secret values remain masked via `rolap_logging::redact_secret` and `redact_connection_string`.
4. New control-plane routes in `crates/rolap-server/src/control.rs` must advertise matching capability strings in `CAPABILITIES` and degrade cleanly in `OlapAssist Studio` when talking to older servers.
5. Axum 0.8 path parameters use `{request_id}` syntax.

## 4. Phases

### P0 — Core Manager, System Events, In-Flight Cancellation & Live Studio Telemetry (`[~]`)
- **Phase A (`rolap-audit`):**
  - Add `EventType`, `SystemEvent`, `EventFilter`, `EventPage`, `AuditSummary`, `EventLogSink` trait + `NoopEventSink`.
  - Implement `CentralAuditManager` combining `Arc<dyn QueryLogSink>` + `Arc<dyn EventLogSink>` + `SqlTaggingConfig` (`tag_sql_with_request_id` policy).
  - Add `system_events` table + indexes and implement `EventLogSink` + `summary()` on `TursoSink`.
- **Phase B (`rolap-xmla` & `rolap-server`):**
  - Add `InFlightRegistry` (`Arc<RwLock<HashMap<String, InFlightQuery>>>`) on `AppState` with RAII/drop cleanup inside `execute_handler`.
  - Wire `CentralAuditManager` + `CacheManager` into `ControlState`.
  - Emit `SystemEvent` records on `/schema/validate` failures, `/schema/reload`, `DELETE /logs/queries`, `POST /queries/{request_id}/cancel`, and cache invalidation.
  - Add control-plane endpoints: `GET /logs/events`, `GET /logs/summary`, `GET /queries/active`, `POST /queries/{request_id}/cancel`.
  - Advertise capabilities `logs.events`, `logs.summary`, `queries.manage`.
- **Phase C (`rolap-desktop` & Studio UI):**
  - Add Tauri commands `get_audit_summary`, `list_system_events`, `list_active_queries`, `cancel_running_query`.
  - Add `src/lib/auditManager.ts` + unit tests for `request_id` cross-filtering, status badges, and summary correlation.
  - Upgrade `Index.vue` Dashboard to render live server version and recent queries (linking to `/logs` and `/query`) while staying compatible with offline/mock states.
  - Upgrade `Logs.vue` with `Events` tab (capability-gated) and `request_id` jump-to-log actions across tabs.

### P1 — SQL Request Tagging, Postgres HA Read/Purge Parity, Retention & OTel Export (`[~]`)
- Inject `/* rolap_request_id=<uuid> */` at execution time when supported while keeping UI-normalized SQL clean (`[x]` code written).
- Implement `query_page`, `purge`, `record_event`, `list_events`, `purge_events`, and `audit_summary` on `PostgresSink` (`[x]` code written).
- Add automatic startup retention enforcement (`CentralAuditManager::enforce_retention` + `audit_retention_days` / `ROLAP_AUDIT_RETENTION_DAYS`) (`[x]` code written).
- Add `ROLAP_OTEL_ENDPOINT` optional OTLP trace exporter bridge in `rolap-server` + `rolap-logging` (`[ ]` remaining).

### P1.5 — Durable Task Store, Periodic Retention & Compliance Export (`[ ]`)
- Add `durable_tasks` table (`TursoSink` + `PostgresSink` parity) with `task_id`, `task_type`, `status` (`queued` | `running` | `succeeded` | `failed` | `cancelled` | `stale_recovered`), `idempotency_key`, `request_id`, `progress_pct`, `checkpoint_json`, `lease_expires_at`, and startup crash-recovery sweep emitting `TaskRecovered` system events.
- Add `LakehouseMaintenance`, `ConnectionProbed`, `TaskQueued`, `TaskCompleted`, `TaskFailed`, `TaskCancelled`, and `TaskRecovered` variants to `EventType`.
- Expose `GET /tasks`, `GET /tasks/{task_id}`, `POST /tasks/{task_id}/cancel` (`capabilities: ["tasks.manage"]`), periodic background `audit_retention_purge` task, and `GET /logs/{queries,events}/export?format=csv|jsonl`.

## 5. Risks and mitigations

| Risk | Mitigation |
|---|---|
| `InFlightRegistry` leaks entries if a query panics or client drops | Guard struct removes `request_id` on `Drop` as well as normal completion |
| Older `rolap-server` lacks `logs.events` / `logs.summary` | Capability gating hides Events tab gracefully without failing Dashboard journeys |
| SQL comments alter compatibility suite golden SQL | Tagging applied only at backend connector execution boundary or behind toggle |
| Secret accidentally logged in `SystemEvent.detail` | Pass `detail` through `redact_secret` / `redact_connection_string` before persistence |

## 6. Rollback

Revert `crates/rolap-audit/src/manager.rs`, `system_events` endpoints in `rolap-server/src/control.rs`, and `auditManager.ts` / Dashboard updates. Existing `query_log` schema and `/logs/queries` contract remain untouched.
