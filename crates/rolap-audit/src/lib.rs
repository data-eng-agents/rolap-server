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

#[cfg(feature = "turso")]
mod turso_sink;

#[cfg(feature = "turso")]
pub use turso_sink::TursoSink;

#[cfg(feature = "postgres")]
pub use postgres_sink::PostgresSink;

#[cfg(feature = "postgres")]
mod postgres_sink {
    use super::*;
    use sqlx::PgPool;

    /// Multi-node HA sink — see the module docs for when this is the right
    /// choice over the default `TursoSink`. Expects the `query_log` table
    /// (and the control plane's `users`/`tenants` tables it references) to
    /// already exist; this crate does not own migrations — see
    /// `rolap migrate` in `docs/CLI.md`.
    pub struct PostgresSink {
        pool: PgPool,
    }

    impl PostgresSink {
        pub fn new(pool: PgPool) -> Self {
            Self { pool }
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
            .bind(serde_json::to_string(&entry.status).unwrap_or_default())
            .bind(&entry.error_message)
            .execute(&self.pool)
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            Ok(())
        }

        /// Reading is not implemented for Postgres yet.
        ///
        /// The table is created by `rolap migrate`, which this crate does not
        /// own, so its column types are not known here (`started_at` could be
        /// `timestamptz` or `text`). Guessing would compile and then fail at
        /// runtime against a real schema. Returning `Unsupported` makes the
        /// API answer 501 instead of pretending the log is empty.
        async fn query_page(&self, _filter: &QueryFilter) -> Result<QueryPage, Error> {
            Err(Error::Unsupported(
                "browsing the query log is implemented for the embedded Turso store only"
                    .to_string(),
            ))
        }

        async fn purge(&self, _cutoff: Option<DateTime<Utc>>) -> Result<usize, Error> {
            Err(Error::Unsupported(
                "purging the query log is implemented for the embedded Turso store only"
                    .to_string(),
            ))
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
