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
}

/// Errors from a `QueryLogSink`. Logging failures should never fail the
/// query itself — callers should log-and-continue on `Error`, not propagate
/// it into the query response path.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("sink error: {0}")]
    Sink(String),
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
pub use turso_sink::TursoSink;

#[cfg(feature = "turso")]
mod turso_sink {
    use super::*;
    use ::turso::{Builder, Connection};
    use tokio::sync::Mutex;

    const SCHEMA: &str = r#"
        CREATE TABLE IF NOT EXISTS query_log (
            request_id      TEXT PRIMARY KEY,
            user_id         TEXT NOT NULL,
            tenant_id       TEXT,
            cube            TEXT NOT NULL,
            mdx_text        TEXT NOT NULL,
            compiled_sql    TEXT,
            backend         TEXT,
            started_at      TEXT NOT NULL,
            duration_ms     INTEGER,
            row_count       INTEGER,
            status          TEXT NOT NULL,
            error_message   TEXT
        );
        CREATE INDEX IF NOT EXISTS query_log_user_started_idx
            ON query_log (user_id, started_at DESC);
    "#;

    /// Default control-plane sink: a single embedded database file, no
    /// server process. `turso::Connection` enforces one shared `Database`
    /// object per file at the process level, which is exactly the
    /// single-node assumption this sink is meant for — see the module docs
    /// for when to reach for `PostgresSink` instead.
    pub struct TursoSink {
        conn: Mutex<Connection>,
    }

    impl TursoSink {
        /// Opens (creating if needed) the embedded database at `path`,
        /// e.g. the default `~/.rolap/rolap.db` `rolap init` scaffolds.
        pub async fn open(path: &str) -> Result<Self, Error> {
            let db = Builder::new_local(path)
                .build()
                .await
                .map_err(|e| Error::Sink(e.to_string()))?;
            let conn = db.connect().map_err(|e| Error::Sink(e.to_string()))?;

            for statement in SCHEMA.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                conn.execute(statement, ())
                    .await
                    .map_err(|e| Error::Sink(e.to_string()))?;
            }

            Ok(Self {
                conn: Mutex::new(conn),
            })
        }
    }

    #[async_trait]
    impl QueryLogSink for TursoSink {
        async fn record(&self, entry: &QueryLogEntry) -> Result<(), Error> {
            let conn = self.conn.lock().await;
            conn.execute(
                "INSERT INTO query_log \
                    (request_id, user_id, tenant_id, cube, mdx_text, compiled_sql, \
                     backend, started_at, duration_ms, row_count, status, error_message) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                (
                    entry.request_id.to_string(),
                    entry.user_id.to_string(),
                    entry.tenant_id.map(|t| t.to_string()),
                    entry.cube.clone(),
                    entry.mdx_text.clone(),
                    entry.compiled_sql.clone(),
                    entry.backend.clone(),
                    entry.started_at.to_rfc3339(),
                    entry.duration_ms,
                    entry.row_count,
                    serde_json::to_string(&entry.status).unwrap_or_default(),
                    entry.error_message.clone(),
                ),
            )
            .await
            .map_err(|e| Error::Sink(e.to_string()))?;
            Ok(())
        }

        // TODO: implement recent_for_user once the row -> QueryLogEntry
        // deserialization helper is written (straightforward: SELECT ...
        // WHERE user_id = ?1 ORDER BY started_at DESC LIMIT ?2, then map
        // turso::Row -> QueryLogEntry column by column).
    }
}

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
    }
}

/// Wraps `sql` with a leading comment carrying `request_id`, so the
/// backend's own query log (e.g. ClickHouse's `system.query_log`) can be
/// joined back to this crate's `query_log` table — see
/// `docs/OBSERVABILITY.md §2.2`.
pub fn tag_sql_with_request_id(sql: &str, request_id: Uuid) -> String {
    format!("/* rolap_request_id={request_id} */\n{sql}")
}
