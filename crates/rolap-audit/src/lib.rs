//! Query log types and pluggable sinks. See `docs/OBSERVABILITY.md` for the
//! full design rationale.
//!
//! Two sinks ship:
//! - **`TursoSink`** (default, feature `turso`): embedded, pure-Rust,
//!   single-file, no server process — the right default for a single-node
//!   Community install (`rolap init` just works, nothing else to stand up).
//! - **`PostgresSink`** (opt-in, feature `postgres`): for Business/
//!   Enterprise multi-node HA, where several `rolap-server` processes write
//!   `query_log` concurrently. An embedded, single-writer-per-file engine
//!   can't satisfy that without a hosted sync layer — Postgres is the
//!   documented upgrade path once you're running more than one node.
//!
//! This crate doesn't know about tracing spans or OTel export — that's
//! `rolap-xmla`/`rolap-server`'s job at composition time. This crate only
//! owns: what a logged query looks like, and where it goes.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub mod dispatcher;
pub mod manager;
pub mod tasks;
pub use dispatcher::{redact_basic_secrets, DispatcherStats, EventDispatcher};
pub use manager::{
    AuditSummary, CentralAuditManager, EventFilter, EventLogSink, EventPage, EventStatus,
    EventType, NoopEventSink, RetentionReport, SystemEvent,
};
pub use tasks::{
    DurableTask, DurableTaskSink, InMemoryTaskSink, TaskFilter, TaskPage, TaskStatus,
};

/// One row of the durable query log — see `docs/OBSERVABILITY.md §2.1` for
/// the matching schema (both sinks use the same shape).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryLogEntry {
    /// ULID/UUID generated once per request in `rolap-xmla`, threaded
    /// through every tracing span and injected as a SQL comment (see
    /// `docs/OBSERVABILITY.md §2.2`) so this row can be correlated with
    /// both internal traces and the backend's own query log.
    pub request_id: Uuid,
    pub user_id: Uuid,
    /// `None` in single-tenant deployments.
    pub tenant_id: Option<Uuid>,
    pub cube: String,
    pub mdx_text: String,
    /// `None` if the request never reached SQL compilation (e.g. it failed
    /// during MDX parse or semantic resolution).
    pub compiled_sql: Option<String>,
    pub backend: Option<String>,
    pub started_at: DateTime<Utc>,
    pub duration_ms: Option<i64>,
    pub row_count: Option<i64>,
    pub status: QueryStatus,
    pub error_message: Option<String>,
}

/// Mirrors `rolap-governor`'s possible outcomes for a query — see
/// `docs/OBSERVABILITY.md §3`. Kept as one enum here (rather than
/// duplicated ad hoc strings) so every sink agrees on the same vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueryStatus {
    Success,
    Error,
    Cancelled,
    GovernorRejected,
}

impl QueryStatus {
    /// The `snake_case` name, without JSON quotes.
    ///
    /// `serde_json::to_string` of a unit variant yields `"success"` *including
    /// quotes*, which is what older rows in `query_log.status` contain (see
    /// `TursoSink::record`). This helper exists for callers that need the bare
    /// name - API responses and query-string parsing - while the stored form
    /// stays exactly as it was so existing rows keep matching.
    pub fn as_str(self) -> &'static str {
        match self {
            QueryStatus::Success => "success",
            QueryStatus::Error => "error",
            QueryStatus::Cancelled => "cancelled",
            QueryStatus::GovernorRejected => "governor_rejected",
        }
    }

    /// Parse the `snake_case` name, as accepted by the control-plane API.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "success" => Some(QueryStatus::Success),
            "error" => Some(QueryStatus::Error),
            "cancelled" => Some(QueryStatus::Cancelled),
            "governor_rejected" => Some(QueryStatus::GovernorRejected),
            _ => None,
        }
    }
}

/// What to read from the query log.
///
/// Every field is independent; all present filters must match. Pagination is
/// offset-based over a newest-first order, which is what an operator wants when
/// diagnosing "what did the client just send".
#[derive(Debug, Clone, Default)]
pub struct QueryFilter {
    /// Case-insensitive substring of `mdx_text`, `compiled_sql`, `cube` or
    /// `error_message`.
    pub search: Option<String>,
    pub status: Option<QueryStatus>,
    /// Exact cube name.
    pub cube: Option<String>,
    /// Exact user.
    pub user_id: Option<Uuid>,
    /// Inclusive lower bound on `started_at`.
    pub from: Option<DateTime<Utc>>,
    /// Inclusive upper bound on `started_at`.
    pub to: Option<DateTime<Utc>>,
    /// 0-based page index.
    pub page: usize,
    pub page_size: usize,
}

/// One page of [`QueryLogEntry`] plus the total the filter matched.
///
/// `total` is the count *before* paging, so the UI can render "page 2 of 7"
/// without having to fetch everything.
#[derive(Debug, Clone, Serialize)]
pub struct QueryPage {
    pub entries: Vec<QueryLogEntry>,
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
}

impl QueryPage {
    /// A page that says "nothing matched", preserving the request's paging.
    ///
    /// This is the default for sinks with nothing durable to read, so a caller
    /// never has to special-case a missing store.
    pub fn empty(filter: &QueryFilter) -> Self {
        Self {
            entries: Vec::new(),
            total: 0,
            page: filter.page,
            page_size: filter.page_size,
        }
    }
}

/// Where a `QueryLogEntry` goes once a request finishes. Implementations
/// should not block the request path on slow log writes — buffer/batch
/// internally if needed rather than making the caller await a slow sink.
#[async_trait]
pub trait QueryLogSink: Send + Sync {
    async fn record(&self, entry: &QueryLogEntry) -> Result<(), Error>;

    /// Return the most recent entries for one user, newest first — backs
    /// the Management UI's "My Query History" panel
    /// (`docs/OBSERVABILITY.md §2.1`) and `rolap query history`
    /// (`docs/CLI.md`). Default sinks (e.g. `NoopSink`) can leave this
    /// unimplemented since there's nothing durable to read back.
    async fn recent_for_user(
        &self,
        user_id: Uuid,
        limit: u32,
    ) -> Result<Vec<QueryLogEntry>, Error> {
        let _ = (user_id, limit);
        Ok(Vec::new())
    }

    /// One filtered page, newest first. Default: nothing durable to read.
    async fn query_page(&self, filter: &QueryFilter) -> Result<QueryPage, Error> {
        Ok(QueryPage::empty(filter))
    }

    /// Delete rows with `started_at < cutoff` (`None` = every row) and return
    /// how many were deleted. Default: nothing to delete.
    async fn purge(&self, cutoff: Option<DateTime<Utc>>) -> Result<usize, Error> {
        let _ = cutoff;
        Ok(0)
    }
}

/// Errors from a `QueryLogSink`. Logging failures should never fail the
/// query itself — callers should log-and-continue on `Error`, not propagate
/// it into the query response path.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("sink error: {0}")]
    Sink(String),
    /// The store cannot serve this operation at all.
    ///
    /// The control-plane API maps this to `501 Not Implemented`, so a client
    /// gets a truthful answer instead of an empty page that looks like
    /// "no queries were ever recorded".
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("conflict: {0}")]
    Conflict(String),
}

/// Stored pivot report definition (query metadata ONLY, zero cached rows —
/// re-evaluated under the opening user's RLS role per ADR-0001).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredPivotReport {
    pub id: String,
    pub name: String,
    pub catalog: Option<String>,
    pub cube: String,
    pub role: Option<String>,
    pub config_json: String,
    pub created_at: DateTime<Utc>,
}

/// Durable persistence sink for shared Pivot report definitions.
#[async_trait]
pub trait SharedReportSink: Send + Sync {
    async fn save_report(&self, report: &StoredPivotReport) -> Result<(), Error>;
    async fn get_report(&self, id: &str) -> Result<Option<StoredPivotReport>, Error>;
    async fn list_reports(&self) -> Result<Vec<StoredPivotReport>, Error>;
}

/// Fallback sink for local dev without any control-plane store configured.
/// Emits a `tracing` event at `debug` level so nothing is silently lost
/// from view — it just isn't durably stored or queryable by the UI.
pub struct NoopSink;

#[async_trait]
impl QueryLogSink for NoopSink {
    async fn record(&self, entry: &QueryLogEntry) -> Result<(), Error> {
        tracing::debug!(request_id = %entry.request_id, status = ?entry.status, "query_log (noop sink, not persisted)");
        Ok(())
    }
}

#[async_trait]
impl SharedReportSink for NoopSink {
    async fn save_report(&self, report: &StoredPivotReport) -> Result<(), Error> {
        tracing::debug!(id = %report.id, "shared_reports (noop sink, not persisted)");
        Ok(())
    }

    async fn get_report(&self, _id: &str) -> Result<Option<StoredPivotReport>, Error> {
        Ok(None)
    }

    async fn list_reports(&self) -> Result<Vec<StoredPivotReport>, Error> {
        Ok(Vec::new())
    }
}

/// Durable anti-reuse ledger row preventing repeated 14-day free trial claims
/// across emails, license keys, or restarts on the same server/installation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialClaimEntry {
    pub fingerprint_hash: String,
    pub email_hash: String,
    pub trial_key_hash: String,
    pub started_at: i64,
    pub expires_at: i64,
}

/// Durable sink tracking permanent 14-day trial claims.
#[async_trait]
pub trait TrialLedgerSink: Send + Sync {
    async fn has_claimed_trial(
        &self,
        fingerprint_hash: &str,
        email_hash: &str,
        trial_key_hash: Option<&str>,
    ) -> Result<bool, Error>;

    async fn record_trial_claim(&self, entry: &TrialClaimEntry) -> Result<(), Error>;
}

#[async_trait]
impl TrialLedgerSink for NoopSink {
    async fn has_claimed_trial(
        &self,
        _fingerprint_hash: &str,
        _email_hash: &str,
        _trial_key_hash: Option<&str>,
    ) -> Result<bool, Error> {
        Ok(false)
    }

    async fn record_trial_claim(&self, _entry: &TrialClaimEntry) -> Result<(), Error> {
        Ok(())
    }
}

#[cfg(feature = "turso")]
mod turso_sink;

#[cfg(feature = "turso")]
pub use turso_sink::TursoSink;

#[cfg(feature = "postgres")]
pub use postgres_sink::PostgresSink;

#[cfg(feature = "postgres")]
mod postgres_sink {
    use super::*;
    use sqlx::{PgPool, Postgres, QueryBuilder, Row};

    /// Multi-node HA sink — see the module docs for when this is the right
    /// choice over the default `TursoSink`. Expects `query_log` and
    /// `system_events` tables to exist via `rolap migrate`.
    pub struct PostgresSink {
        pool: PgPool,
    }

    impl PostgresSink {
        pub fn new(pool: PgPool) -> Self {
            Self { pool }
        }
    }

    fn decode_query_row(row: &sqlx::postgres::PgRow) -> Result<QueryLogEntry, Error> {
        let map_err = |e: sqlx::Error| Error::Sink(e.to_string());
        let raw_status: String = row.try_get("status").map_err(map_err)?;
        let status = QueryStatus::parse(raw_status.trim().trim_matches('"'))
            .unwrap_or(QueryStatus::Error);
        Ok(QueryLogEntry {
            request_id: row.try_get("request_id").map_err(map_err)?,
            user_id: row.try_get("user_id").map_err(map_err)?,
            tenant_id: row.try_get("tenant_id").map_err(map_err)?,
            cube: row.try_get("cube").map_err(map_err)?,
            mdx_text: row.try_get("mdx_text").map_err(map_err)?,
            compiled_sql: row.try_get("compiled_sql").map_err(map_err)?,
            backend: row.try_get("backend").map_err(map_err)?,
            started_at: row.try_get("started_at").map_err(map_err)?,
            duration_ms: row.try_get("duration_ms").map_err(map_err)?,
            row_count: row.try_get("row_count").map_err(map_err)?,
            status,
            error_message: row.try_get("error_message").map_err(map_err)?,
        })
    }

    fn push_query_filters<'a>(qb: &mut QueryBuilder<'a, Postgres>, filter: &'a QueryFilter) {
        let mut has_where = false;
        let mut sep = |qb: &mut QueryBuilder<'a, Postgres>| {
            if has_where {
                qb.push(" AND ");
            } else {
                qb.push(" WHERE ");
                has_where = true;
            }
        };

        if let Some(search) = &filter.search {
            sep(qb);
            let pattern = format!("%{search}%");
            qb.push("(");
            qb.push("mdx_text ILIKE ").push_bind(pattern.clone());
            qb.push(" OR COALESCE(compiled_sql, '') ILIKE ").push_bind(pattern.clone());
            qb.push(" OR cube ILIKE ").push_bind(pattern.clone());
            qb.push(" OR COALESCE(error_message, '') ILIKE ").push_bind(pattern);
            qb.push(")");
        }
        if let Some(status) = filter.status {
            sep(qb);
            let bare = status.as_str().to_string();
            let quoted = serde_json::to_string(&status).unwrap_or_else(|_| bare.clone());
            qb.push("(status = ").push_bind(bare);
            qb.push(" OR status = ").push_bind(quoted);
            qb.push(")");
        }
        if let Some(cube) = &filter.cube {
            sep(qb);
            qb.push("cube = ").push_bind(cube.clone());
        }
        if let Some(user_id) = filter.user_id {
            sep(qb);
            qb.push("user_id = ").push_bind(user_id);
        }
        if let Some(from) = filter.from {
            sep(qb);
            qb.push("started_at >= ").push_bind(from);
        }
        if let Some(to) = filter.to {
            sep(qb);
            qb.push("started_at <= ").push_bind(to);
        }
    }

    #[async_trait]
    impl QueryLogSink for PostgresSink {
        async fn record(&self, entry: &QueryLogEntry) -> Result<(), Error> {
            sqlx::query(
                r#"
                INSERT INTO query_log
                    (request_id, user_id, tenant_id, cube, mdx_text, compiled_sql,
                     backend, started_at, duration_ms, row_count, status, error_message)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
                "#,
            )
            .bind(entry.request_id)
            .bind(entry.user_id)
            .bind(entry.tenant_id)
            .bind(&entry.cube)
            .bind(&entry.mdx_text)
            .bind(&entry.compiled_sql)
            .bind(&entry.backend)
            .bind(entry.started_at)
            .bind(entry.duration_ms)
            .bind(entry.row_count)
            .bind(entry.status.as_str())
            .bind(&entry.error_message)
            .execute(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            Ok(())
        }

        async fn recent_for_user(
            &self,
            user_id: Uuid,
            limit: u32,
        ) -> Result<Vec<QueryLogEntry>, Error> {
            let rows = sqlx::query(
                r#"
                SELECT request_id, user_id, tenant_id, cube, mdx_text, compiled_sql,
                       backend, started_at, duration_ms, row_count, status, error_message
                FROM query_log
                WHERE user_id = $1
                ORDER BY started_at DESC
                LIMIT $2
                "#,
            )
            .bind(user_id)
            .bind(i64::from(limit))
            .fetch_all(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            rows.iter().map(decode_query_row).collect()
        }

        async fn query_page(&self, filter: &QueryFilter) -> Result<QueryPage, Error> {
            let page_size = filter.page_size.max(1);
            let offset = filter.page.saturating_mul(page_size) as i64;

            let mut count_qb = QueryBuilder::new("SELECT COUNT(*)::BIGINT AS total FROM query_log");
            push_query_filters(&mut count_qb, filter);
            let count_row = count_qb
                .build()
                .fetch_one(&self.pool)
                .await
                .map_err(|e| Error::Sink(e.to_string()))?;
            let total: i64 = count_row
                .try_get("total")
                .map_err(|e| Error::Sink(e.to_string()))?;

            let mut data_qb = QueryBuilder::new(
                "SELECT request_id, user_id, tenant_id, cube, mdx_text, compiled_sql, \
                 backend, started_at, duration_ms, row_count, status, error_message \
                 FROM query_log",
            );
            push_query_filters(&mut data_qb, filter);
            data_qb.push(" ORDER BY started_at DESC LIMIT ");
            data_qb.push_bind(page_size as i64);
            data_qb.push(" OFFSET ");
            data_qb.push_bind(offset);

            let rows = data_qb
                .build()
                .fetch_all(&self.pool)
                .await
                .map_err(|e| Error::Sink(e.to_string()))?;
            let entries = rows
                .iter()
                .map(decode_query_row)
                .collect::<Result<Vec<_>, _>>()?;

            Ok(QueryPage {
                entries,
                total: total.max(0) as usize,
                page: filter.page,
                page_size,
            })
        }

        async fn purge(&self, cutoff: Option<DateTime<Utc>>) -> Result<usize, Error> {
            let res = match cutoff {
                Some(ts) => {
                    sqlx::query("DELETE FROM query_log WHERE started_at < $1")
                        .bind(ts)
                        .execute(&self.pool)
                        .await
                }
                None => sqlx::query("DELETE FROM query_log").execute(&self.pool).await,
            }
            .map_err(|e| Error::Sink(e.to_string()))?;
            Ok(res.rows_affected() as usize)
        }
    }

    fn decode_event_row(row: &sqlx::postgres::PgRow) -> Result<SystemEvent, Error> {
        let map_err = |e: sqlx::Error| Error::Sink(e.to_string());
        let raw_type: String = row.try_get("event_type").map_err(map_err)?;
        let raw_status: String = row.try_get("status").map_err(map_err)?;
        Ok(SystemEvent {
            event_id: row.try_get("event_id").map_err(map_err)?,
            created_at: row.try_get("created_at").map_err(map_err)?,
            event_type: EventType::parse(&raw_type),
            status: EventStatus::parse(&raw_status).unwrap_or(EventStatus::Ok),
            actor: row.try_get("actor").map_err(map_err)?,
            target: row.try_get("target").map_err(map_err)?,
            request_id: row.try_get("request_id").map_err(map_err)?,
            detail: row.try_get("detail").map_err(map_err)?,
        })
    }

    fn push_event_filters<'a>(qb: &mut QueryBuilder<'a, Postgres>, filter: &'a EventFilter) {
        let mut has_where = false;
        let mut sep = |qb: &mut QueryBuilder<'a, Postgres>| {
            if has_where {
                qb.push(" AND ");
            } else {
                qb.push(" WHERE ");
                has_where = true;
            }
        };

        if let Some(search) = &filter.search {
            sep(qb);
            let pattern = format!("%{search}%");
            qb.push("(");
            qb.push("event_type ILIKE ").push_bind(pattern.clone());
            qb.push(" OR COALESCE(actor, '') ILIKE ").push_bind(pattern.clone());
            qb.push(" OR COALESCE(target, '') ILIKE ").push_bind(pattern.clone());
            qb.push(" OR COALESCE(detail, '') ILIKE ").push_bind(pattern);
            qb.push(")");
        }
        if let Some(et) = &filter.event_type {
            sep(qb);
            qb.push("event_type = ").push_bind(et.clone());
        }
        if let Some(status) = filter.status {
            sep(qb);
            qb.push("status = ").push_bind(status.as_str().to_string());
        }
        if let Some(req) = filter.request_id {
            sep(qb);
            qb.push("request_id = ").push_bind(req);
        }
        if let Some(from) = filter.from {
            sep(qb);
            qb.push("created_at >= ").push_bind(from);
        }
        if let Some(to) = filter.to {
            sep(qb);
            qb.push("created_at <= ").push_bind(to);
        }
    }

    #[async_trait]
    impl EventLogSink for PostgresSink {
        async fn record_event(&self, event: &SystemEvent) -> Result<(), Error> {
            sqlx::query(
                r#"
                INSERT INTO system_events
                    (event_id, created_at, event_type, status, actor, target, request_id, detail)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                "#,
            )
            .bind(event.event_id)
            .bind(event.created_at)
            .bind(event.event_type.as_str())
            .bind(event.status.as_str())
            .bind(&event.actor)
            .bind(&event.target)
            .bind(event.request_id)
            .bind(&event.detail)
            .execute(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            Ok(())
        }

        async fn list_events(&self, filter: &EventFilter) -> Result<EventPage, Error> {
            let page_size = filter.page_size.max(1);
            let offset = filter.page.saturating_mul(page_size) as i64;

            let mut count_qb =
                QueryBuilder::new("SELECT COUNT(*)::BIGINT AS total FROM system_events");
            push_event_filters(&mut count_qb, filter);
            let count_row = count_qb
                .build()
                .fetch_one(&self.pool)
                .await
                .map_err(|e| Error::Sink(e.to_string()))?;
            let total: i64 = count_row
                .try_get("total")
                .map_err(|e| Error::Sink(e.to_string()))?;

            let mut data_qb = QueryBuilder::new(
                "SELECT event_id, created_at, event_type, status, actor, target, request_id, detail \
                 FROM system_events",
            );
            push_event_filters(&mut data_qb, filter);
            data_qb.push(" ORDER BY created_at DESC LIMIT ");
            data_qb.push_bind(page_size as i64);
            data_qb.push(" OFFSET ");
            data_qb.push_bind(offset);

            let rows = data_qb
                .build()
                .fetch_all(&self.pool)
                .await
                .map_err(|e| Error::Sink(e.to_string()))?;
            let entries = rows
                .iter()
                .map(decode_event_row)
                .collect::<Result<Vec<_>, _>>()?;

            Ok(EventPage {
                entries,
                total: total.max(0) as usize,
                page: filter.page,
                page_size,
            })
        }

        async fn purge_events(&self, cutoff: Option<DateTime<Utc>>) -> Result<usize, Error> {
            let res = match cutoff {
                Some(ts) => {
                    sqlx::query("DELETE FROM system_events WHERE created_at < $1")
                        .bind(ts)
                        .execute(&self.pool)
                        .await
                }
                None => sqlx::query("DELETE FROM system_events").execute(&self.pool).await,
            }
            .map_err(|e| Error::Sink(e.to_string()))?;
            Ok(res.rows_affected() as usize)
        }

        async fn audit_summary(&self) -> Result<AuditSummary, Error> {
            let map_err = |e: sqlx::Error| Error::Sink(e.to_string());
            let qrow = sqlx::query(
                r#"
                SELECT
                    COUNT(*)::BIGINT AS total_queries,
                    COUNT(*) FILTER (WHERE TRIM(BOTH '"' FROM status) = 'success')::BIGINT AS success_queries,
                    COUNT(*) FILTER (WHERE TRIM(BOTH '"' FROM status) = 'error')::BIGINT AS error_queries,
                    COUNT(*) FILTER (WHERE TRIM(BOTH '"' FROM status) = 'cancelled')::BIGINT AS cancelled_queries,
                    COUNT(*) FILTER (WHERE TRIM(BOTH '"' FROM status) = 'governor_rejected')::BIGINT AS governor_rejected_queries,
                    AVG(duration_ms)::DOUBLE PRECISION AS avg_duration_ms,
                    MAX(started_at) AS last_query_at
                FROM query_log
                "#,
            )
            .fetch_one(&self.pool)
            .await
            .map_err(map_err)?;

            let erow = sqlx::query(
                r#"
                SELECT
                    COUNT(*)::BIGINT AS total_events,
                    COUNT(*) FILTER (WHERE status = 'error')::BIGINT AS error_events,
                    MAX(created_at) AS last_event_at
                FROM system_events
                "#,
            )
            .fetch_one(&self.pool)
            .await
            .map_err(map_err)?;

            Ok(AuditSummary {
                total_queries: qrow.try_get::<i64, _>("total_queries").map_err(map_err)?.max(0) as usize,
                success_queries: qrow.try_get::<i64, _>("success_queries").map_err(map_err)?.max(0) as usize,
                error_queries: qrow.try_get::<i64, _>("error_queries").map_err(map_err)?.max(0) as usize,
                cancelled_queries: qrow.try_get::<i64, _>("cancelled_queries").map_err(map_err)?.max(0) as usize,
                governor_rejected_queries: qrow
                    .try_get::<i64, _>("governor_rejected_queries")
                    .map_err(map_err)?
                    .max(0) as usize,
                avg_duration_ms: qrow.try_get("avg_duration_ms").map_err(map_err)?,
                total_events: erow.try_get::<i64, _>("total_events").map_err(map_err)?.max(0) as usize,
                error_events: erow.try_get::<i64, _>("error_events").map_err(map_err)?.max(0) as usize,
                last_query_at: qrow.try_get("last_query_at").map_err(map_err)?,
                last_event_at: erow.try_get("last_event_at").map_err(map_err)?,
            })
        }
    }

    fn decode_report_row(row: &sqlx::postgres::PgRow) -> Result<StoredPivotReport, Error> {
        let map_err = |e: sqlx::Error| Error::Sink(e.to_string());
        Ok(StoredPivotReport {
            id: row.try_get("id").map_err(map_err)?,
            name: row.try_get("name").map_err(map_err)?,
            catalog: row.try_get("catalog").map_err(map_err)?,
            cube: row.try_get("cube").map_err(map_err)?,
            role: row.try_get("role").map_err(map_err)?,
            config_json: row.try_get("config_json").map_err(map_err)?,
            created_at: row.try_get("created_at").map_err(map_err)?,
        })
    }

    #[async_trait]
    impl SharedReportSink for PostgresSink {
        async fn save_report(&self, report: &StoredPivotReport) -> Result<(), Error> {
            sqlx::query(
                r#"
                INSERT INTO shared_reports
                    (id, name, catalog, cube, role, config_json, created_at)
                VALUES ($1, $2, $3, $4, $5, $6, $7)
                ON CONFLICT (id) DO UPDATE SET
                    name = EXCLUDED.name,
                    catalog = EXCLUDED.catalog,
                    cube = EXCLUDED.cube,
                    role = EXCLUDED.role,
                    config_json = EXCLUDED.config_json
                "#,
            )
            .bind(&report.id)
            .bind(&report.name)
            .bind(&report.catalog)
            .bind(&report.cube)
            .bind(&report.role)
            .bind(&report.config_json)
            .bind(report.created_at)
            .execute(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            Ok(())
        }

        async fn get_report(&self, id: &str) -> Result<Option<StoredPivotReport>, Error> {
            let row = sqlx::query(
                r#"
                SELECT id, name, catalog, cube, role, config_json, created_at
                FROM shared_reports
                WHERE id = $1
                "#,
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            row.as_ref().map(decode_report_row).transpose()
        }

        async fn list_reports(&self) -> Result<Vec<StoredPivotReport>, Error> {
            let rows = sqlx::query(
                r#"
                SELECT id, name, catalog, cube, role, config_json, created_at
                FROM shared_reports
                ORDER BY created_at DESC, id DESC
                "#,
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            rows.iter().map(decode_report_row).collect()
        }
    }

    fn decode_task_row(row: &sqlx::postgres::PgRow) -> Result<DurableTask, Error> {
        let map_err = |e: sqlx::Error| Error::Sink(e.to_string());
        let raw_status: String = row.try_get("status").map_err(map_err)?;
        let progress_i32: i32 = row.try_get("progress_pct").map_err(map_err)?;
        Ok(DurableTask {
            task_id: row.try_get("task_id").map_err(map_err)?,
            task_type: row.try_get("task_type").map_err(map_err)?,
            status: TaskStatus::parse(&raw_status).unwrap_or(TaskStatus::Failed),
            idempotency_key: row.try_get("idempotency_key").map_err(map_err)?,
            request_id: row.try_get("request_id").map_err(map_err)?,
            actor: row.try_get("actor").map_err(map_err)?,
            target: row.try_get("target").map_err(map_err)?,
            progress_pct: progress_i32.clamp(0, 100) as u8,
            checkpoint_json: row.try_get("checkpoint_json").map_err(map_err)?,
            error_message: row.try_get("error_message").map_err(map_err)?,
            created_at: row.try_get("created_at").map_err(map_err)?,
            updated_at: row.try_get("updated_at").map_err(map_err)?,
            lease_expires_at: row.try_get("lease_expires_at").map_err(map_err)?,
        })
    }

    #[async_trait]
    impl DurableTaskSink for PostgresSink {
        async fn submit_task(&self, task: &DurableTask) -> Result<DurableTask, Error> {
            let map_err = |e: sqlx::Error| Error::Sink(e.to_string());
            if let Some(key) = task.idempotency_key.as_deref().filter(|k| !k.is_empty()) {
                let existing = sqlx::query(
                    r#"
                    SELECT task_id FROM durable_tasks
                    WHERE idempotency_key = $1 AND status IN ('queued', 'running')
                    LIMIT 1
                    "#,
                )
                .bind(key)
                .fetch_optional(&self.pool)
                .await
                .map_err(map_err)?;
                if let Some(row) = existing {
                    let existing_id: Uuid = row.try_get("task_id").map_err(map_err)?;
                    return Err(Error::Conflict(format!(
                        "an active task ({existing_id}) already holds idempotency key '{key}'"
                    )));
                }
            }
            sqlx::query(
                r#"
                INSERT INTO durable_tasks
                    (task_id, task_type, status, idempotency_key, request_id, actor, target,
                     progress_pct, checkpoint_json, error_message, created_at, updated_at, lease_expires_at)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
                "#,
            )
            .bind(task.task_id)
            .bind(&task.task_type)
            .bind(task.status.as_str())
            .bind(&task.idempotency_key)
            .bind(task.request_id)
            .bind(&task.actor)
            .bind(&task.target)
            .bind(i32::from(task.progress_pct.min(100)))
            .bind(&task.checkpoint_json)
            .bind(&task.error_message)
            .bind(task.created_at)
            .bind(task.updated_at)
            .bind(task.lease_expires_at)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
            Ok(task.clone())
        }

        async fn update_task(
            &self,
            task_id: Uuid,
            status: TaskStatus,
            progress_pct: u8,
            checkpoint_json: Option<&str>,
            error_message: Option<&str>,
            lease_expires_at: Option<DateTime<Utc>>,
        ) -> Result<bool, Error> {
            let res = sqlx::query(
                r#"
                UPDATE durable_tasks
                SET status = $2,
                    progress_pct = $3,
                    checkpoint_json = COALESCE($4, checkpoint_json),
                    error_message = COALESCE($5, error_message),
                    lease_expires_at = $6,
                    updated_at = $7
                WHERE task_id = $1 AND (status IN ('queued', 'running') OR status = $2)
                "#,
            )
            .bind(task_id)
            .bind(status.as_str())
            .bind(i32::from(progress_pct.min(100)))
            .bind(checkpoint_json)
            .bind(error_message)
            .bind(lease_expires_at)
            .bind(Utc::now())
            .execute(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            Ok(res.rows_affected() > 0)
        }

        async fn get_task(&self, task_id: Uuid) -> Result<Option<DurableTask>, Error> {
            let row = sqlx::query(
                r#"
                SELECT task_id, task_type, status, idempotency_key, request_id, actor, target,
                       progress_pct, checkpoint_json, error_message, created_at, updated_at, lease_expires_at
                FROM durable_tasks WHERE task_id = $1
                "#,
            )
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            row.as_ref().map(decode_task_row).transpose()
        }

        async fn list_tasks(&self, filter: &TaskFilter) -> Result<TaskPage, Error> {
            let page_size = filter.page_size.max(1);
            let offset = filter.page.saturating_mul(page_size) as i64;
            let status_str = filter.status.map(|s| s.as_str().to_string());
            let type_str = filter
                .task_type
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);

            let count_row = sqlx::query(
                r#"
                SELECT COUNT(*)::BIGINT AS total FROM durable_tasks
                WHERE ($1::TEXT IS NULL OR status = $1)
                  AND ($2::TEXT IS NULL OR task_type = $2)
                "#,
            )
            .bind(&status_str)
            .bind(&type_str)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            let total: i64 = count_row
                .try_get("total")
                .map_err(|e| Error::Sink(e.to_string()))?;

            let rows = sqlx::query(
                r#"
                SELECT task_id, task_type, status, idempotency_key, request_id, actor, target,
                       progress_pct, checkpoint_json, error_message, created_at, updated_at, lease_expires_at
                FROM durable_tasks
                WHERE ($1::TEXT IS NULL OR status = $1)
                  AND ($2::TEXT IS NULL OR task_type = $2)
                ORDER BY created_at DESC, task_id DESC
                LIMIT $3 OFFSET $4
                "#,
            )
            .bind(&status_str)
            .bind(&type_str)
            .bind(page_size as i64)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            let entries = rows
                .iter()
                .map(decode_task_row)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(TaskPage {
                entries,
                total: total.max(0) as usize,
                page: filter.page,
                page_size,
            })
        }

        async fn cancel_task(&self, task_id: Uuid, reason: Option<&str>) -> Result<bool, Error> {
            let msg = reason.unwrap_or("cancelled via control plane");
            let res = sqlx::query(
                r#"
                UPDATE durable_tasks
                SET status = 'cancelled',
                    error_message = $2,
                    lease_expires_at = NULL,
                    updated_at = $3
                WHERE task_id = $1 AND status IN ('queued', 'running')
                "#,
            )
            .bind(task_id)
            .bind(msg)
            .bind(Utc::now())
            .execute(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            Ok(res.rows_affected() > 0)
        }

        async fn recover_stale_tasks(
            &self,
            now: Option<DateTime<Utc>>,
        ) -> Result<Vec<DurableTask>, Error> {
            let map_err = |e: sqlx::Error| Error::Sink(e.to_string());
            let ts = Utc::now();
            let rows = match now {
                None => {
                    sqlx::query(
                        r#"
                        UPDATE durable_tasks
                        SET status = 'stale_recovered',
                            error_message = 'recovered after server restart or lease expiration',
                            lease_expires_at = NULL,
                            updated_at = $1
                        WHERE status IN ('queued', 'running')
                        RETURNING task_id, task_type, status, idempotency_key, request_id, actor, target,
                                  progress_pct, checkpoint_json, error_message, created_at, updated_at, lease_expires_at
                        "#,
                    )
                    .bind(ts)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(map_err)?
                }
                Some(cutoff) => {
                    sqlx::query(
                        r#"
                        UPDATE durable_tasks
                        SET status = 'stale_recovered',
                            error_message = 'recovered after server restart or lease expiration',
                            lease_expires_at = NULL,
                            updated_at = $1
                        WHERE status IN ('queued', 'running')
                          AND lease_expires_at IS NOT NULL
                          AND lease_expires_at <= $2
                        RETURNING task_id, task_type, status, idempotency_key, request_id, actor, target,
                                  progress_pct, checkpoint_json, error_message, created_at, updated_at, lease_expires_at
                        "#,
                    )
                    .bind(ts)
                    .bind(cutoff)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(map_err)?
                }
            };
            rows.iter().map(decode_task_row).collect()
        }
    }

    #[async_trait]
    impl TrialLedgerSink for PostgresSink {
        async fn has_claimed_trial(
            &self,
            fingerprint_hash: &str,
            email_hash: &str,
            trial_key_hash: Option<&str>,
        ) -> Result<bool, Error> {
            let map_err = |e: sqlx::Error| Error::Sink(e.to_string());
            let key = trial_key_hash.unwrap_or("");
            let row = sqlx::query(
                r#"
                SELECT 1 AS found FROM license_trial_ledger
                WHERE fingerprint_hash = $1
                   OR ($2 <> '' AND email_hash = $2)
                   OR ($3 <> '' AND trial_key_hash = $3)
                LIMIT 1
                "#,
            )
            .bind(fingerprint_hash)
            .bind(email_hash)
            .bind(key)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
            Ok(row.is_some())
        }

        async fn record_trial_claim(&self, entry: &TrialClaimEntry) -> Result<(), Error> {
            let map_err = |e: sqlx::Error| Error::Sink(e.to_string());
            let mut tx = self.pool.begin().await.map_err(map_err)?;
            let existing = sqlx::query(
                r#"
                SELECT 1 AS found FROM license_trial_ledger
                WHERE fingerprint_hash = $1
                   OR ($2 <> '' AND email_hash = $2)
                   OR ($3 <> '' AND trial_key_hash = $3)
                LIMIT 1
                "#,
            )
            .bind(&entry.fingerprint_hash)
            .bind(&entry.email_hash)
            .bind(&entry.trial_key_hash)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_err)?;

            if existing.is_some() {
                return Err(Error::Conflict(
                    "14-day free trial has already been claimed on this installation or email"
                        .to_string(),
                ));
            }

            let res = sqlx::query(
                r#"
                INSERT INTO license_trial_ledger
                    (fingerprint_hash, email_hash, trial_key_hash, started_at, expires_at)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT (fingerprint_hash) DO NOTHING
                "#,
            )
            .bind(&entry.fingerprint_hash)
            .bind(&entry.email_hash)
            .bind(&entry.trial_key_hash)
            .bind(entry.started_at)
            .bind(entry.expires_at)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;

            if res.rows_affected() == 0 {
                return Err(Error::Conflict(
                    "14-day free trial has already been claimed on this installation or email"
                        .to_string(),
                ));
            }
            tx.commit().await.map_err(map_err)?;
            Ok(())
        }
    }
}

/// Wraps `sql` with a leading comment carrying `request_id`, so the
/// backend's own query log (e.g. ClickHouse's `system.query_log`) can be
/// joined back to this crate's `query_log` table — see
/// `docs/OBSERVABILITY.md §2.2`.
pub fn tag_sql_with_request_id(sql: &str, request_id: Uuid) -> String {
    format!("/* rolap_request_id={request_id} */\n{sql}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn noop_sink_reads_and_purges_nothing() {
        let sink = NoopSink;
        let page = sink
            .query_page(&QueryFilter {
                page: 2,
                page_size: 10,
                ..Default::default()
            })
            .await
            .expect("query_page");
        assert!(page.entries.is_empty());
        assert_eq!(page.total, 0);
        assert_eq!(page.page, 2, "paging is echoed even when nothing is stored");
        assert_eq!(page.page_size, 10);
        assert_eq!(sink.purge(None).await.expect("purge"), 0);
    }

    #[tokio::test]
    async fn status_names_round_trip_through_the_api_spelling() {
        for status in [
            QueryStatus::Success,
            QueryStatus::Error,
            QueryStatus::Cancelled,
            QueryStatus::GovernorRejected,
        ] {
            assert_eq!(QueryStatus::parse(status.as_str()), Some(status));
        }
        assert_eq!(QueryStatus::parse("exploded"), None);
        assert_eq!(QueryStatus::parse("Success"), None, "case is exact");
    }
}
