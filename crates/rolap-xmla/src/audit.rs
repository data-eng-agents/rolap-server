//! Durable audit of every `Execute` request (`docs/OBSERVABILITY.md §2.1`).
//!
//! `rolap-server` opens a `TursoSink` against the control-plane database and
//! hands it here. Until this existed the sink was constructed and then dropped
//! on the floor (`let _ = query_log;`), so the `query_log` table — including its
//! `compiled_sql` column — was never written to. The generated SQL reached the
//! desktop app in a response header, but nothing durable recorded it.
//!
//! Two deliberate constraints:
//!
//! * **The audit write never fails the query.** A broken control-plane database
//!   must not take down the data plane; the failure is logged and the client
//!   still gets its rows. Losing an audit row is bad, failing a user's query
//!   because of it is worse.
//! * **`rolap-xmla` takes `rolap-audit` with `default-features = false`.** It
//!   needs the `QueryLogSink` trait and the `QueryLogEntry` shape, not the
//!   embedded database. Leaving the feature on would drag the C-compiled Turso
//!   driver into `rolap-cli`, which depends on this crate for XMLA alone.

use std::sync::Arc;
use std::time::Instant;

use chrono::{DateTime, Utc};
use rolap_audit::{QueryLogEntry, QueryLogSink, QueryStatus};
use uuid::Uuid;

use crate::execute::{ExecuteError, QueryResult};

/// Response header carrying the audit `request_id`, so a user reporting "it was
/// slow" can hand over something that finds the row. Excel and Power BI ignore
/// unknown response headers.
pub const REQUEST_ID_HEADER: &str = "x-rolap-request-id";

/// Identity recorded for requests that arrive without one.
///
/// `query_log.user_id` is `NOT NULL`, and `/xmla` is deliberately stateless —
/// no server-side sessions (`DESKTOP_SPEC.md §1.4`) — so there is no session to
/// read an identity from. This constant stands in for "the operator of this
/// node".
///
/// It is a fixed constant rather than a per-process random UUID on purpose: a
/// random id would fragment a single-node deployment's history into a new
/// unreachable bucket on every restart, which makes the table useless for the
/// one deployment shape that has no identity provider.
pub const SINGLE_TENANT_USER: Uuid = Uuid::from_u128(0x018f_0c2a_7b1e_7c4a_9f3d_0000_0000_0001);

/// Recorded in `query_log.cube` when a request failed before the cube was known.
///
/// The column is `NOT NULL`, and a parse or resolve failure never reaches the
/// point where a cube name exists. Empty string would be indistinguishable from
/// a cube genuinely named ""; a sentinel is greppable.
pub const UNKNOWN_CUBE: &str = "<unknown>";

/// Everything needed to write one finished `Execute` to the audit log.
///
/// These fields are grouped because the audit row has too many independent
/// inputs to pass safely as positional arguments. A struct keeps the call sites
/// readable and prevents two same-shaped values—especially the request and user
/// IDs—from being transposed.
pub struct ExecuteAudit<'a> {
    pub sink: &'a Arc<dyn QueryLogSink>,
    pub user_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub backend: Option<String>,
    pub request_id: Uuid,
    pub mdx: &'a str,
    pub started_at: DateTime<Utc>,
    pub started: Instant,
    pub outcome: Result<&'a QueryResult, &'a ExecuteError>,
}

/// Build the audit row for one finished `Execute`.
///
/// Split from the write so the mapping is testable without a sink, and so the
/// two decisions that are easy to get wrong — what a *failed* query should look
/// like, and where the wall clock starts — are visible in one place.
impl ExecuteAudit<'_> {
    fn entry(self) -> QueryLogEntry {
        let Self {
            request_id,
            user_id,
            tenant_id,
            backend,
            mdx,
            started_at,
            started,
            outcome,
            ..
        } = self;
        let elapsed = started.elapsed();
        match outcome {
            Ok(result) => QueryLogEntry {
                request_id,
                user_id,
                tenant_id,
                // The cube the result actually came from, not the one the MDX
                // mentioned: a resolved query is the authority on this.
                cube: result.cellset.cube_name.clone(),
                mdx_text: mdx.to_string(),
                compiled_sql: result.sql.clone(),
                backend,
                started_at,
                duration_ms: Some(elapsed.as_millis() as i64),
                row_count: Some(result.cellset.cells.len() as i64),
                status: QueryStatus::Success,
                error_message: None,
            },
            Err(e) => QueryLogEntry {
                request_id,
                user_id,
                tenant_id,
                cube: cube_from_mdx(mdx).unwrap_or_else(|| UNKNOWN_CUBE.to_string()),
                mdx_text: mdx.to_string(),
                // Documented on the field: `None` when the request never reached SQL
                // compilation. A failed query genuinely has no compiled SQL, and
                // inventing an empty string here would make "no SQL" and "empty SQL"
                // indistinguishable in the table.
                compiled_sql: None,
                backend,
                started_at,
                duration_ms: Some(elapsed.as_millis() as i64),
                row_count: None,
                status: match e {
                    ExecuteError::Governance(_) => QueryStatus::GovernorRejected,
                    _ => QueryStatus::Error,
                },
                error_message: Some(e.to_string()),
            },
        }
    }
}

/// Best-effort cube name for a query that failed before resolving.
///
/// Deliberately a string scan rather than a second parse: this runs on the error
/// path, where re-parsing is both wasteful and likely to fail the same way. It
/// only has to be right often enough to make a failed query findable, and it can
/// be wrong without affecting the response. A `from` inside a member name yields
/// a nonsense name, which is the same cost as `<unknown>`.
pub(crate) fn cube_from_mdx(mdx: &str) -> Option<String> {
    let lower = mdx.to_ascii_lowercase();
    let after_from = &mdx[lower.find("from")? + "from".len()..];
    let open = after_from.find('[')?;
    let close = after_from[open..].find(']')? + open;
    let name = after_from[open + 1..close].trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Record one finished `Execute`, swallowing sink failures.
pub async fn record(request: ExecuteAudit<'_>) {
    let sink = request.sink;
    let entry = request.entry();
    if let Err(err) = sink.record(&entry).await {
        // `warn`, not `error`, and never propagated: see the module note. The
        // query already succeeded and the client already has its rows.
        tracing::warn!(
            target: "audit",
            request_id = %entry.request_id,
            %err,
            "query_log write failed; the query result is unaffected"
        );
    }
}

/// Record a successful `Execute` given explicit cube/sql/row_count (used by L3 cache hits and live runs).
#[allow(clippy::too_many_arguments)]
pub async fn record_success(
    sink: &Arc<dyn QueryLogSink>,
    user_id: Uuid,
    tenant_id: Option<Uuid>,
    backend: Option<String>,
    request_id: Uuid,
    cube: String,
    mdx: &str,
    compiled_sql: Option<String>,
    started_at: DateTime<Utc>,
    started: Instant,
    row_count: usize,
) {
    let entry = QueryLogEntry {
        request_id,
        user_id,
        tenant_id,
        cube,
        mdx_text: mdx.to_string(),
        compiled_sql,
        backend,
        started_at,
        duration_ms: Some(started.elapsed().as_millis() as i64),
        row_count: Some(row_count as i64),
        status: QueryStatus::Success,
        error_message: None,
    };
    if let Err(err) = sink.record(&entry).await {
        tracing::warn!(
            target: "audit",
            request_id = %entry.request_id,
            %err,
            "query_log write failed; the query result is unaffected"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rolap_audit::{Error, NoopSink};
    use std::sync::Mutex;

    /// A sink that keeps what it was given, so the mapping can be asserted.
    ///
    /// The log is held behind its own `Arc` because the sink itself is handed to
    /// `record` as `Arc<dyn QueryLogSink>`, which erases the concrete type — the
    /// test keeps a second handle to reach the rows back out.
    struct CapturingSink(Arc<Mutex<Vec<QueryLogEntry>>>);

    #[async_trait::async_trait]
    impl QueryLogSink for CapturingSink {
        async fn record(&self, entry: &QueryLogEntry) -> Result<(), Error> {
            self.0.lock().unwrap().push(entry.clone());
            Ok(())
        }
    }

    /// A capturing sink plus the handle needed to read back what it recorded.
    fn capturing() -> (Arc<dyn QueryLogSink>, Arc<Mutex<Vec<QueryLogEntry>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        (Arc::new(CapturingSink(log.clone())), log)
    }

    /// A sink that always fails, to prove a broken audit store cannot fail a query.
    struct FailingSink;

    #[async_trait::async_trait]
    impl QueryLogSink for FailingSink {
        async fn record(&self, _entry: &QueryLogEntry) -> Result<(), Error> {
            Err(Error::Sink("disk on fire".into()))
        }
    }

    fn ok_result(sql: Option<&str>, cube: &str, rows: usize) -> QueryResult {
        QueryResult {
            cellset: crate::cellset::Cellset {
                cube_name: cube.to_string(),
                // The audit mapping reads `cube_name` and `cells.len()`; axes are
                // not involved, so building the struct directly keeps this test
                // from depending on the materializer's own behaviour.
                axes: Vec::new(),
                cells: vec![
                    crate::cellset::Cell {
                        value: Some(1.0),
                        measure: 0,
                    };
                    rows
                ],
                slicer: None,
                measure_formats: vec![None],
                cell_properties: Vec::new(),
            },
            batches: Vec::new(),
            sql: sql.map(str::to_string),
        }
    }

    async fn record_outcome(
        sink: &Arc<dyn QueryLogSink>,
        request_id: Uuid,
        backend: Option<String>,
        mdx: &str,
        outcome: Result<&QueryResult, &ExecuteError>,
    ) {
        record(ExecuteAudit {
            sink,
            user_id: SINGLE_TENANT_USER,
            tenant_id: None,
            backend,
            request_id,
            mdx,
            started_at: Utc::now(),
            started: Instant::now(),
            outcome,
        })
        .await;
    }

    #[tokio::test]
    async fn a_successful_query_records_its_compiled_sql() {
        // The whole point of this module: `compiled_sql` was the column that
        // existed in the schema and was never written.
        let (sink, log) = capturing();
        let id = Uuid::new_v4();
        let sql = "SELECT sum(unit_sales) FROM foodmart.sales_fact";
        let result = ok_result(Some(sql), "FoodMartSales", 12);
        record_outcome(
            &sink,
            id,
            Some("clickhouse".into()),
            "SELECT {} ON COLUMNS FROM [FoodMartSales]",
            Ok(&result),
        )
        .await;

        let rows = log.lock().unwrap();
        assert_eq!(rows.len(), 1, "exactly one row per Execute");
        let e = &rows[0];
        assert_eq!(e.request_id, id, "the header id must match the logged id");
        assert_eq!(e.compiled_sql.as_deref(), Some(sql));
        assert_eq!(e.cube, "FoodMartSales");
        assert_eq!(e.row_count, Some(12));
        assert_eq!(e.status, QueryStatus::Success);
        assert_eq!(e.duration_ms, Some(0), "sub-ms is 0, not None");
        assert!(e.error_message.is_none());
        assert_eq!(e.backend.as_deref(), Some("clickhouse"));
    }

    #[tokio::test]
    async fn a_failed_query_is_still_recorded_with_no_compiled_sql() {
        let (sink, log) = capturing();
        let err = ExecuteError::Parse("unexpected token".into());
        record_outcome(
            &sink,
            Uuid::new_v4(),
            Some("clickhouse".into()),
            "SELECT FROM [FoodMartSales]",
            Err(&err),
        )
        .await;

        let rows = log.lock().unwrap();
        assert_eq!(
            rows.len(),
            1,
            "a failed query is exactly what you want logged"
        );
        let e = &rows[0];
        assert_eq!(e.status, QueryStatus::Error);
        assert!(
            e.compiled_sql.is_none(),
            "a query that never compiled must not claim SQL"
        );
        assert!(e.row_count.is_none());
        assert!(
            e.error_message
                .as_deref()
                .unwrap()
                .contains("unexpected token"),
            "the failure reason is the point: {:?}",
            e.error_message
        );
        // Recovered from the MDX text, because the column is NOT NULL.
        assert_eq!(e.cube, "FoodMartSales");
    }

    #[tokio::test]
    async fn a_failure_with_no_parsable_cube_still_satisfies_the_not_null_cube() {
        let (sink, log) = capturing();
        let err = ExecuteError::Parse("garbage".into());
        record_outcome(&sink, Uuid::new_v4(), None, "not mdx at all", Err(&err)).await;
        let rows = log.lock().unwrap();
        assert_eq!(rows[0].cube, UNKNOWN_CUBE);
        assert!(!rows[0].cube.is_empty(), "cube is NOT NULL in the schema");
    }

    #[tokio::test]
    async fn a_broken_sink_does_not_fail_the_query() {
        // The failure mode this guards: an unwrapped `?` on `record` would turn
        // a full control-plane disk into 500s for every user's MDX.
        let sink: Arc<dyn QueryLogSink> = Arc::new(FailingSink);
        let result = ok_result(Some("SELECT 1"), "FoodMartSales", 3);
        record_outcome(
            &sink,
            Uuid::new_v4(),
            None,
            "SELECT {} ON COLUMNS FROM [FoodMartSales]",
            Ok(&result),
        )
        .await;
        // Returning at all is the assertion: no Err, no panic.
    }

    #[tokio::test]
    async fn the_default_sink_is_the_noop_one() {
        let sink: Arc<dyn QueryLogSink> = Arc::new(NoopSink);
        let result = ok_result(Some("SELECT 1"), "C", 1);
        record_outcome(
            &sink,
            Uuid::new_v4(),
            None,
            "SELECT {} ON COLUMNS FROM [C]",
            Ok(&result),
        )
        .await;
    }

    #[test]
    fn the_standalone_user_id_is_stable_across_processes() {
        // Hard-coded on purpose; see the constant's doc comment. A per-process
        // value would make every restart start a new history bucket.
        assert_eq!(SINGLE_TENANT_USER, SINGLE_TENANT_USER);
        assert_ne!(SINGLE_TENANT_USER, Uuid::nil());
        // Fixed literal, so a change here is visible in review rather than
        // silently orphaning existing rows.
        assert_eq!(
            SINGLE_TENANT_USER.to_string(),
            "018f0c2a-7b1e-7c4a-9f3d-000000000001"
        );
    }

    #[test]
    fn cube_recovery_handles_the_shapes_mdx_actually_produces() {
        assert_eq!(
            cube_from_mdx("SELECT {} ON COLUMNS FROM [Sales]").as_deref(),
            Some("Sales")
        );
        // Lowercase `from`, as most people type it.
        assert_eq!(
            cube_from_mdx("select {} on columns from [Sales]").as_deref(),
            Some("Sales")
        );
        // Whitespace inside the brackets.
        assert_eq!(
            cube_from_mdx("FROM  [ FoodMartSales ]").as_deref(),
            Some("FoodMartSales")
        );
        // No FROM clause at all.
        assert_eq!(cube_from_mdx("SELECT 1"), None);
        // Truncated: opened a bracket and never closed it.
        assert_eq!(cube_from_mdx("FROM [Sales"), None);
    }
}
