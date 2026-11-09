//! Embedded Turso sink: the default control-plane store (ADR-0003).
//!
//! # Concurrency
//!
//! The embedded file is opened **once** per process and shared through
//! `Database` (which wraps an `Arc`). Several *connections* to that one database
//! are cheap, and that is what this sink uses:
//!
//! - one dedicated **writer** connection, serialized by a mutex, and
//! - a small pool of **reader** connections.
//!
//! With `journal_mode=WAL` a reader is never blocked by the writer and never
//! sees a torn read, so `recent_for_user` can run concurrently with
//! `record` instead of queueing behind the writer's mutex.
//!
//! # Multi-process access
//!
//! Turso has an experimental `multiprocess_wal` mode for sharing one file
//! between several OS processes. It is **not** enabled here, for two reasons:
//!
//! 1. It is a no-op on Windows ("the flag is accepted but has no effect"), and
//!    Windows is a supported desktop target for this product.
//! 2. The pinned `turso` release predates the API entirely
//!    (`Builder::experimental_multiprocess_wal` does not exist), and this crate
//!    is built offline against a fixed lockfile.
//!
//! Multiple `rolap-server` processes against one embedded file remain the
//! documented `PostgresSink` upgrade path (see `docs/OBSERVABILITY.md`).
//!
//! # Pragmas
//!
//! Every connection — writer or reader — gets the same pragmas through
//! [`apply_connection_pragmas`], applied once at creation. They are centralized
//! so a new connection cannot silently miss one: `busy_timeout` in particular
//! is what turns a momentary write lock into a short wait instead of an
//! immediate "database is locked" error.

use std::collections::VecDeque;
use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio::sync::Mutex;
use turso::{Builder, Connection, Database};

use super::{Error, QueryFilter, QueryLogEntry, QueryLogSink, QueryPage, QueryStatus};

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

/// How long a busy database is waited on before giving up.
///
/// Without this, a writer holding the lock makes the next statement fail
/// immediately with SQLITE_BUSY. A few seconds covers a normal overlap.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Reader connections kept warm. Reads are the Management UI's path
/// ("My Query History") and must not contend with the write lock.
pub const READER_POOL_SIZE: usize = 4;

/// Apply the connection pragmas every connection needs.
///
/// Centralized on purpose: this is the single place that decides how a
/// connection behaves, so adding a connection elsewhere cannot forget one.
pub async fn apply_connection_pragmas(conn: &Connection) -> Result<(), Error> {
    // Per-connection: how long to wait for a lock rather than failing now.
    conn.busy_timeout(BUSY_TIMEOUT)
        .map_err(|e| Error::Sink(format!("PRAGMA busy_timeout: {e}")))?;

    // `journal_mode=WAL` RETURNS a row (the resulting mode), so it must be run
    // as a query and drained. Running it through `execute`/`execute_batch`
    // fails with "unexpected row during execution" — which is exactly the kind
    // of thing a centralized helper exists to get right once.
    let mut rows = conn
        .query("PRAGMA journal_mode=WAL", ())
        .await
        .map_err(|e| Error::Sink(format!("PRAGMA journal_mode=WAL: {e}")))?;
    while let Some(row) = rows
        .next()
        .await
        .map_err(|e| Error::Sink(format!("journal_mode row: {e}")))?
    {
        if let Ok(turso::Value::Text(mode)) = row.get_value(0) {
            if !mode.eq_ignore_ascii_case("wal") {
                return Err(Error::Sink(format!(
                    "journal_mode is '{mode}', expected WAL — readers could be \
                     blocked by a writer without it"
                )));
            }
        }
    }

    // These return no rows, so plain executes are fine. Kept separate rather
    // than batched for the same reason as above.
    conn.execute("PRAGMA synchronous=NORMAL", ())
        .await
        .map_err(|e| Error::Sink(format!("PRAGMA synchronous=NORMAL: {e}")))?;
    conn.execute("PRAGMA foreign_keys=ON", ())
        .await
        .map_err(|e| Error::Sink(format!("PRAGMA foreign_keys=ON: {e}")))?;

    Ok(())
}

/// Report the journal mode, so a caller can confirm WAL actually engaged.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn journal_mode(conn: &Connection) -> Result<String, Error> {
    let mut rows = conn
        .query("PRAGMA journal_mode", ())
        .await
        .map_err(|e| Error::Sink(format!("PRAGMA journal_mode query: {e}")))?;
    while let Some(row) = rows
        .next()
        .await
        .map_err(|e| Error::Sink(format!("journal_mode row: {e}")))?
    {
        // `Value` has no Display, so render the shapes we expect explicitly.
        if let Ok(v) = row.get_value(0) {
            return Ok(match v {
                turso::Value::Text(s) => s,
                turso::Value::Integer(i) => i.to_string(),
                turso::Value::Real(f) => f.to_string(),
                other => format!("{other:?}"),
            });
        }
    }
    Ok("unknown".to_string())
}

/// Default control-plane sink: a single embedded database file, no server
/// process. See the module docs for the concurrency model and for when to
/// reach for `PostgresSink` instead.
pub struct TursoSink {
    /// Kept alive so readers can mint new connections on demand.
    db: Database,
    /// Single writer; SQLite/Turso allows only one at a time anyway.
    writer: Mutex<Connection>,
    /// Warm reader connections.
    readers: Mutex<VecDeque<Connection>>,
    reader_pool_size: usize,
    path: String,
}

impl TursoSink {
    /// Opens (creating if needed) the embedded database at `path`,
    /// e.g. the default `rolap.db` that `ROLAP_DB_PATH` points at.
    pub async fn open(path: &str) -> Result<Self, Error> {
        if let Some(parent) = Path::new(path).parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let db = Builder::new_local(path)
            .build()
            .await
            .map_err(|e| Error::Sink(format!("open {path}: {e}")))?;

        // Writer: pragmas first, then the schema.
        let writer = db
            .connect()
            .map_err(|e| Error::Sink(format!("connect writer: {e}")))?;
        apply_connection_pragmas(&writer).await?;
        for statement in SCHEMA.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            writer
                .execute(statement, ())
                .await
                .map_err(|e| Error::Sink(format!("schema '{statement}': {e}")))?;
        }

        // Warm the reader pool, each with the same pragmas.
        let mut readers = VecDeque::new();
        for _ in 0..READER_POOL_SIZE {
            match db.connect() {
                Ok(c) => {
                    apply_connection_pragmas(&c).await?;
                    readers.push_back(c);
                }
                Err(e) => {
                    // A smaller pool still works; an empty one just means
                    // readers mint connections on demand.
                    tracing::debug!(error = %e, "could not pre-warm a reader connection");
                    break;
                }
            }
        }

        Ok(Self {
            db,
            writer: Mutex::new(writer),
            readers: Mutex::new(readers),
            reader_pool_size: READER_POOL_SIZE,
            path: path.to_string(),
        })
    }

    /// Where the database file lives.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Borrow a reader connection, minting one if the pool is empty.
    async fn checkout(&self) -> Result<Connection, Error> {
        if let Some(conn) = self.readers.lock().await.pop_front() {
            return Ok(conn);
        }
        let conn = self
            .db
            .connect()
            .map_err(|e| Error::Sink(format!("connect reader: {e}")))?;
        apply_connection_pragmas(&conn).await?;
        Ok(conn)
    }

    async fn checkin(&self, conn: Connection) {
        let mut pool = self.readers.lock().await;
        if pool.len() < self.reader_pool_size {
            pool.push_back(conn);
        }
    }
}

#[async_trait]
impl QueryLogSink for TursoSink {
    async fn record(&self, entry: &QueryLogEntry) -> Result<(), Error> {
        // Writes take the dedicated writer connection. A reader never waits
        // on this mutex, and vice versa, because WAL allows them to proceed
        // against the same file.
        let conn = self.writer.lock().await;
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
        .map_err(|e| Error::Sink(format!("record: {e}")))?;
        Ok(())
    }

    async fn recent_for_user(
        &self,
        user_id: uuid::Uuid,
        limit: u32,
    ) -> Result<Vec<QueryLogEntry>, Error> {
        let conn = self.checkout().await?;
        let result = self.query_recent(&conn, user_id, limit).await;
        // Always hand the connection back, even on error.
        self.checkin(conn).await;
        result
    }

    async fn query_page(&self, filter: &QueryFilter) -> Result<QueryPage, Error> {
        let conn = self.checkout().await?;
        let result = self.query_page_on(&conn, filter).await;
        self.checkin(conn).await;
        result
    }

    async fn purge(&self, cutoff: Option<DateTime<Utc>>) -> Result<usize, Error> {
        // Deletes go through the single writer connection, like `record`.
        let cutoff = cutoff.map(|d| d.to_rfc3339()).unwrap_or_default();
        let conn = self.writer.lock().await;
        let deleted = conn
            .execute(
                "DELETE FROM query_log WHERE (?1 = '' OR started_at < ?1)",
                (cutoff,),
            )
            .await
            .map_err(|e| Error::Sink(format!("purge: {e}")))?;
        Ok(deleted as usize)
    }
}

impl TursoSink {
    async fn query_recent(
        &self,
        conn: &Connection,
        user_id: uuid::Uuid,
        limit: u32,
    ) -> Result<Vec<QueryLogEntry>, Error> {
        let mut rows = conn
            .query(
                "SELECT request_id, user_id, tenant_id, cube, mdx_text, compiled_sql, \
                        backend, started_at, duration_ms, row_count, status, error_message \
                 FROM query_log WHERE user_id = ?1 ORDER BY started_at DESC LIMIT ?2",
                (user_id.to_string(), limit as i64),
            )
            .await
            .map_err(|e| Error::Sink(format!("recent_for_user: {e}")))?;

        let mut out = Vec::new();
        while let Some(row) = rows
            .next()
            .await
            .map_err(|e| Error::Sink(format!("row: {e}")))?
        {
            out.push(row_to_entry(&row));
        }
        Ok(out)
    }
}

impl TursoSink {
    /// The `WHERE` clause shared by the page, the count and the purge.
    ///
    /// Every parameter is "empty string disables it", so the statement text is
    /// constant and the bind list has a fixed arity. A shared clause is
    /// deliberate: a page and its `COUNT(*)` that disagree about what matched
    /// is exactly the bug that makes a UI show "page 1 of 3" and then render
    /// nothing.
    ///
    /// `?2` compares the *stored* status, which `record` writes as
    /// `serde_json::to_string` - i.e. with quotes (`"success"`). Existing rows
    /// keep matching without a migration.
    const WHERE: &'static str = " (?1 = '' OR (
                lower(mdx_text) LIKE ?1 ESCAPE '\\'
             OR lower(coalesce(compiled_sql, '')) LIKE ?1 ESCAPE '\\'
             OR lower(cube) LIKE ?1 ESCAPE '\\'
             OR lower(coalesce(error_message, '')) LIKE ?1 ESCAPE '\\'))
           AND (?2 = '' OR status = ?2)
           AND (?3 = '' OR cube = ?3)
           AND (?4 = '' OR user_id = ?4)
           AND (?5 = '' OR started_at >= ?5)
           AND (?6 = '' OR started_at <= ?6) ";

    /// Bind values for [`Self::WHERE`], in parameter order.
    fn filter_bindings(filter: &QueryFilter) -> (String, String, String, String, String, String) {
        let search = filter
            .search
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                // `%`/`_` are LIKE wildcards; a search for "100%" must not
                // silently match everything.
                let escaped = s
                    .to_lowercase()
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_");
                format!("%{escaped}%")
            })
            .unwrap_or_default();
        (
            search,
            filter
                .status
                .map(|s| serde_json::to_string(&s).unwrap_or_default())
                .unwrap_or_default(),
            filter.cube.clone().unwrap_or_default(),
            filter.user_id.map(|u| u.to_string()).unwrap_or_default(),
            filter.from.map(|d| d.to_rfc3339()).unwrap_or_default(),
            filter.to.map(|d| d.to_rfc3339()).unwrap_or_default(),
        )
    }

    async fn query_page_on(
        &self,
        conn: &Connection,
        filter: &QueryFilter,
    ) -> Result<QueryPage, Error> {
        let (search, status, cube, user, from, to) = Self::filter_bindings(filter);
        let page_size = filter.page_size.max(1);
        let offset = filter.page.saturating_mul(page_size);

        let mut total_rows = conn
            .query(
                &format!("SELECT COUNT(*) FROM query_log WHERE {}", Self::WHERE),
                (
                    search.clone(),
                    status.clone(),
                    cube.clone(),
                    user.clone(),
                    from.clone(),
                    to.clone(),
                ),
            )
            .await
            .map_err(|e| Error::Sink(format!("count query_page: {e}")))?;
        let total: usize = match total_rows
            .next()
            .await
            .map_err(|e| Error::Sink(format!("count row: {e}")))?
        {
            Some(row) => match row.get_value(0) {
                Ok(turso::Value::Integer(n)) => n.max(0) as usize,
                Ok(turso::Value::Real(f)) => f.max(0.0) as usize,
                Ok(turso::Value::Text(s)) => s.parse().unwrap_or(0),
                _ => 0,
            },
            None => 0,
        };

        let mut rows = conn
            .query(
                &format!(
                    "SELECT request_id, user_id, tenant_id, cube, mdx_text, compiled_sql, \
                            backend, started_at, duration_ms, row_count, status, error_message \
                     FROM query_log WHERE {} \
                     ORDER BY started_at DESC, request_id DESC LIMIT ?7 OFFSET ?8",
                    Self::WHERE
                ),
                (
                    search,
                    status,
                    cube,
                    user,
                    from,
                    to,
                    page_size as i64,
                    offset as i64,
                ),
            )
            .await
            .map_err(|e| Error::Sink(format!("query_page: {e}")))?;

        let mut entries = Vec::new();
        while let Some(row) = rows
            .next()
            .await
            .map_err(|e| Error::Sink(format!("row: {e}")))?
        {
            entries.push(row_to_entry(&row));
        }

        Ok(QueryPage {
            entries,
            total,
            page: filter.page,
            page_size,
        })
    }
}

/// Map one `turso` row back to a [`QueryLogEntry`].
///
/// Values arrive as JSON-ish scalars, so each field is parsed defensively: a
/// log reader that drops a row beats one that panics.
fn row_to_entry(row: &turso::Row) -> QueryLogEntry {
    use turso::Value;

    let text = |i: usize| -> Option<String> {
        match row.get_value(i) {
            Ok(Value::Text(s)) => Some(s),
            Ok(Value::Integer(i)) => Some(i.to_string()),
            Ok(Value::Real(f)) => Some(f.to_string()),
            _ => None,
        }
    };
    let int = |i: usize| -> Option<i64> {
        match row.get_value(i) {
            Ok(Value::Integer(n)) => Some(n),
            Ok(Value::Real(f)) => Some(f as i64),
            Ok(Value::Text(s)) => s.parse().ok(),
            _ => None,
        }
    };

    QueryLogEntry {
        request_id: text(0)
            .and_then(|s| uuid::Uuid::parse_str(&s).ok())
            .unwrap_or_else(uuid::Uuid::nil),
        user_id: text(1)
            .and_then(|s| uuid::Uuid::parse_str(&s).ok())
            .unwrap_or_else(uuid::Uuid::nil),
        tenant_id: text(2).and_then(|s| uuid::Uuid::parse_str(&s).ok()),
        cube: text(3).unwrap_or_default(),
        mdx_text: text(4).unwrap_or_default(),
        compiled_sql: text(5),
        backend: text(6),
        started_at: text(7)
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
            .map(|d| d.with_timezone(&chrono::Utc))
            .unwrap_or_else(chrono::Utc::now),
        duration_ms: int(8),
        row_count: int(9),
        status: text(10)
            .and_then(|s| serde_json::from_str::<QueryStatus>(&s).ok())
            .unwrap_or(QueryStatus::Error),
        error_message: text(11),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{QueryFilter, QueryPage};
    use chrono::Utc;
    use uuid::Uuid;

    fn scratch(name: &str) -> String {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "rolap-audit-test-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        p.to_string_lossy().to_string()
    }

    fn entry(user: Uuid, cube: &str) -> QueryLogEntry {
        QueryLogEntry {
            request_id: Uuid::new_v4(),
            user_id: user,
            tenant_id: None,
            cube: cube.to_string(),
            mdx_text: "SELECT {} ON COLUMNS FROM [Sales]".to_string(),
            compiled_sql: Some("SELECT 1".to_string()),
            backend: Some("clickhouse".to_string()),
            started_at: Utc::now(),
            duration_ms: Some(7),
            row_count: Some(42),
            status: QueryStatus::Success,
            error_message: None,
        }
    }

    /// An entry `hours_ago` before now, so ordering is unambiguous.
    fn timed(user: Uuid, cube: &str, hours_ago: i64) -> QueryLogEntry {
        let mut e = entry(user, cube);
        e.started_at = Utc::now() - chrono::Duration::hours(hours_ago);
        e
    }

    #[tokio::test]
    async fn wal_is_engaged_so_readers_never_see_a_write_lock() {
        let path = scratch("wal");
        let sink = TursoSink::open(&path).await.expect("open");
        let conn = sink.writer.lock().await;
        let mode = journal_mode(&conn).await.expect("journal_mode");
        assert!(
            mode.eq_ignore_ascii_case("wal"),
            "expected WAL, got {mode} — without it a reader can be blocked by a writer"
        );
        drop(conn);
        let _ = std::fs::remove_dir_all(&path);
    }

    #[tokio::test]
    async fn reader_pool_is_prewarmed_and_never_exceeds_its_size() {
        let path = scratch("pool");
        let sink = TursoSink::open(&path).await.expect("open");
        let warm = sink.readers.lock().await.len();
        assert!(warm > 0, "readers should be pre-warmed at open");
        assert!(warm <= READER_POOL_SIZE, "pool must stay bounded");

        // Checking a connection out takes it from the pool; checking it back
        // restores the pool to the size it had.
        let c = sink.checkout().await.expect("checkout");
        assert_eq!(sink.readers.lock().await.len(), warm - 1);
        sink.checkin(c).await;
        assert_eq!(sink.readers.lock().await.len(), warm);

        // An empty pool still yields a usable connection.
        sink.readers.lock().await.clear();
        let c = sink.checkout().await.expect("checkout on empty pool");
        sink.checkin(c).await;
        assert_eq!(sink.readers.lock().await.len(), 1);
        let _ = std::fs::remove_dir_all(&path);
    }

    #[tokio::test]
    async fn recent_for_user_round_trips_newest_first() {
        let path = scratch("recent");
        let sink = TursoSink::open(&path).await.expect("open");
        let user = Uuid::new_v4();

        let mut older = entry(user, "Sales");
        older.started_at = Utc::now() - chrono::Duration::hours(1);
        let mut newer = entry(user, "Inventory");
        newer.started_at = Utc::now();

        sink.record(&older).await.expect("record older");
        sink.record(&newer).await.expect("record newer");

        let rows = sink.recent_for_user(user, 10).await.expect("read back");
        assert_eq!(rows.len(), 2, "both entries should come back");
        assert_eq!(rows[0].cube, "Inventory", "newest first");
        assert_eq!(rows[0].row_count, Some(42));
        assert_eq!(rows[0].status, QueryStatus::Success);
        assert_eq!(rows[1].cube, "Sales");

        // A different user must not see these.
        let other = sink
            .recent_for_user(Uuid::new_v4(), 10)
            .await
            .expect("other");
        assert!(other.is_empty(), "history must be scoped per user");
        let _ = std::fs::remove_dir_all(&path);
    }

    /// The reported symptom: reads failing with a lock error while writes are
    /// in flight. Writers and readers now use separate connections, so this
    /// must complete without a single "database is locked".
    #[tokio::test]
    async fn concurrent_reads_and_writes_do_not_produce_lock_errors() {
        let path = scratch("concurrent");
        let sink = std::sync::Arc::new(TursoSink::open(&path).await.expect("open"));
        let user = Uuid::new_v4();

        let mut handles = Vec::new();
        for i in 0..4 {
            let sink = sink.clone();
            handles.push(tokio::spawn(async move {
                for n in 0..10 {
                    let mut e = entry(user, &format!("Cube{i}"));
                    e.request_id = Uuid::new_v4();
                    e.started_at = Utc::now() + chrono::Duration::milliseconds(n);
                    sink.record(&e)
                        .await
                        .expect("record must not fail on a lock");
                }
            }));
        }
        for _ in 0..4 {
            let sink = sink.clone();
            handles.push(tokio::spawn(async move {
                for _ in 0..10 {
                    // A read must not have to wait on the writer's mutex.
                    let rows = sink
                        .recent_for_user(user, 5)
                        .await
                        .expect("read must not fail on a lock");
                    assert!(rows.len() <= 5);
                }
            }));
        }
        for h in handles {
            h.await.expect("task panicked");
        }
        let _ = std::fs::remove_dir_all(&path);
    }

    #[tokio::test]
    async fn query_page_orders_newest_first_and_pages() {
        let path = scratch("page");
        let sink = TursoSink::open(&path).await.expect("open");
        let user = Uuid::new_v4();
        let oldest = timed(user, "Sales", 2);
        let middle = timed(user, "Inventory", 1);
        let newest = timed(user, "Sales", 0);
        for e in [&oldest, &middle, &newest] {
            sink.record(e).await.expect("record");
        }

        let filter = QueryFilter {
            page: 0,
            page_size: 2,
            ..Default::default()
        };
        let first = sink.query_page(&filter).await.expect("page 0");
        assert_eq!(first.total, 3, "total counts before paging");
        assert_eq!(first.entries.len(), 2);
        assert_eq!(
            first.entries[0].request_id, newest.request_id,
            "newest first"
        );
        assert_eq!(first.entries[1].request_id, middle.request_id);

        let second = sink
            .query_page(&QueryFilter {
                page: 1,
                page_size: 2,
                ..Default::default()
            })
            .await
            .expect("page 1");
        assert_eq!(second.total, 3);
        assert_eq!(second.entries.len(), 1);
        assert_eq!(second.entries[0].request_id, oldest.request_id);
        let _ = std::fs::remove_dir_all(&path);
    }

    #[tokio::test]
    async fn query_page_beyond_the_last_page_is_empty_but_keeps_the_total() {
        let path = scratch("beyond");
        let sink = TursoSink::open(&path).await.expect("open");
        let user = Uuid::new_v4();
        sink.record(&timed(user, "Sales", 1)).await.expect("record");

        let page = sink
            .query_page(&QueryFilter {
                page: 9,
                page_size: 2,
                ..Default::default()
            })
            .await
            .expect("page 9");
        assert!(page.entries.is_empty(), "past the end, no rows");
        assert_eq!(page.total, 1, "but the UI still learns the true total");
        let _ = std::fs::remove_dir_all(&path);
    }

    #[tokio::test]
    async fn query_page_filters_compose() {
        let path = scratch("filters");
        let sink = TursoSink::open(&path).await.expect("open");
        let user = Uuid::new_v4();

        let mut oldest = timed(user, "Sales", 2);
        oldest.mdx_text = "SELECT [Measures].[Unit Sales] ON COLUMNS FROM [Sales]".into();
        oldest.compiled_sql = Some("SELECT sum(unit_sales) FROM sales_fact".into());

        let mut middle = timed(user, "Inventory", 1);
        middle.status = QueryStatus::Error;
        middle.mdx_text = "SELECT [Measures].[Units] ON COLUMNS FROM [Inventory]".into();
        middle.compiled_sql = None;
        middle.error_message = Some("unknown member 'Nope'".into());

        let mut newest = timed(user, "Sales", 0);
        newest.mdx_text = "SELECT [Product].[Brand].Members ON COLUMNS FROM [Sales]".into();
        newest.compiled_sql = Some("SELECT brand FROM product_dim".into());

        for e in [&oldest, &middle, &newest] {
            sink.record(e).await.expect("record");
        }

        let ids = |page: QueryPage| {
            page.entries
                .into_iter()
                .map(|e| e.request_id)
                .collect::<Vec<_>>()
        };

        // Search reaches compiled_sql even when the MDX does not contain it.
        let by_sql = sink
            .query_page(&QueryFilter {
                search: Some("sum(unit_sales)".into()),
                page_size: 50,
                ..Default::default()
            })
            .await
            .expect("search sql");
        assert_eq!(ids(by_sql), vec![oldest.request_id]);

        // Case-insensitive across MDX and SQL.
        let by_brand = sink
            .query_page(&QueryFilter {
                search: Some("BRAND".into()),
                page_size: 50,
                ..Default::default()
            })
            .await
            .expect("search brand");
        assert_eq!(ids(by_brand), vec![newest.request_id]);

        // ... and error_message.
        let by_error = sink
            .query_page(&QueryFilter {
                search: Some("unknown member".into()),
                page_size: 50,
                ..Default::default()
            })
            .await
            .expect("search error");
        assert_eq!(ids(by_error), vec![middle.request_id]);

        // A cube search matches both Sales rows, never the Inventory one.
        let by_cube_search = sink
            .query_page(&QueryFilter {
                search: Some("sales".into()),
                page_size: 50,
                ..Default::default()
            })
            .await
            .expect("search cube");
        assert_eq!(by_cube_search.total, 2, "both Sales rows");

        let status = sink
            .query_page(&QueryFilter {
                status: Some(QueryStatus::Error),
                page_size: 50,
                ..Default::default()
            })
            .await
            .expect("status");
        assert_eq!(ids(status), vec![middle.request_id]);

        let cube = sink
            .query_page(&QueryFilter {
                cube: Some("Sales".into()),
                page_size: 50,
                ..Default::default()
            })
            .await
            .expect("cube");
        assert_eq!(cube.total, 2, "exact cube match");

        // Inclusive time bounds: from just before the middle row, and to just
        // after it, each keep two of the three.
        let from = sink
            .query_page(&QueryFilter {
                from: Some(middle.started_at - chrono::Duration::minutes(5)),
                page_size: 50,
                ..Default::default()
            })
            .await
            .expect("from");
        assert_eq!(from.total, 2, "middle and newest");

        let to = sink
            .query_page(&QueryFilter {
                to: Some(middle.started_at + chrono::Duration::minutes(5)),
                page_size: 50,
                ..Default::default()
            })
            .await
            .expect("to");
        assert_eq!(to.total, 2, "oldest and middle");

        // Another user sees nothing.
        let other = sink
            .query_page(&QueryFilter {
                user_id: Some(Uuid::new_v4()),
                page_size: 50,
                ..Default::default()
            })
            .await
            .expect("other user");
        assert_eq!(other.total, 0);
        let _ = std::fs::remove_dir_all(&path);
    }

    #[tokio::test]
    async fn purge_is_exclusive_and_idempotent() {
        let path = scratch("purge");
        let sink = TursoSink::open(&path).await.expect("open");
        let user = Uuid::new_v4();
        let base = Utc::now();
        let cutoff = base - chrono::Duration::days(30);

        let mut long_ago = entry(user, "Sales");
        long_ago.started_at = base - chrono::Duration::days(40);
        let mut at_cutoff = entry(user, "Sales");
        at_cutoff.started_at = cutoff;
        let mut recent = entry(user, "Sales");
        recent.started_at = base - chrono::Duration::days(1);
        for e in [&long_ago, &at_cutoff, &recent] {
            sink.record(e).await.expect("record");
        }

        let deleted = sink.purge(Some(cutoff)).await.expect("purge");
        assert_eq!(deleted, 1, "only the row strictly older than the cutoff");

        let left = sink
            .query_page(&QueryFilter {
                page_size: 50,
                ..Default::default()
            })
            .await
            .expect("after purge");
        assert_eq!(left.total, 2, "the boundary row is kept");
        assert_eq!(sink.purge(Some(cutoff)).await.expect("again"), 0);

        assert_eq!(sink.purge(None).await.expect("purge all"), 2);
        let empty = sink
            .query_page(&QueryFilter {
                page_size: 50,
                ..Default::default()
            })
            .await
            .expect("empty");
        assert_eq!(empty.total, 0);
        let _ = std::fs::remove_dir_all(&path);
    }
}
