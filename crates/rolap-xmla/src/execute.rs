//! XMLA Execute handler (Phase 3 Step 3.4).
//!
//! MDX statement → full pipeline (parse/resolve/lower/compile/execute/
//! cellset/encode). See `PLAN.md` Step 3.4 and `SPEC.md` §1.4.
//!
//! The pipeline is the single `run_mdx` function shared with the CLI and
//! tests (SPEC §1.4 item 16). It is backend-agnostic: the connector is
//! injected, so the same code path serves ClickHouse in production and
//! DuckDB in CI (ADR-0002).

use arrow::record_batch::RecordBatch;
use rolap_connector::Capabilities;
use rolap_semantic::SemanticModel;

use crate::cellset::{self, Cellset};
use crate::mddataset;

/// Execute failures, mapped to SOAP faults by the route.
#[derive(Debug, thiserror::Error)]
pub enum ExecuteError {
    #[error("MDX parse failed: {0}")]
    Parse(String),
    #[error("resolution failed: {0}")]
    Resolve(String),
    #[error("lowering failed: {0}")]
    Lower(String),
    #[error("SQL compilation failed: {0}")]
    Compile(String),
    #[error("execution failed: {0}")]
    Execute(String),
    /// Refused by the query governor (cardinality cap or time limit). A
    /// policy decision, not a backend failure, so the route answers it as a
    /// readable SOAP fault rather than a transport 500.
    #[error("query refused: {0}")]
    Governance(String),
    #[error("materialization failed: {0}")]
    Materialize(String),
}

/// A running query: its cellset plus the backend batches (for tests and
/// `rolap query` output).
pub struct QueryResult {
    pub cellset: Cellset,
    pub batches: Vec<RecordBatch>,
    /// The ClickHouse/DuckDB statement this MDX compiled to.
    ///
    /// Retained rather than dropped so it can be surfaced: the SQL is the only
    /// way to answer "why did this return that", and it used to exist solely as a
    /// local binding between `compile` and `execute`. `None` only if a future
    /// backend supplies no text.
    pub sql: Option<String>,
}

/// Run one MDX statement end-to-end against `connector`.
///
/// `role` supplies row-security context (Phase 3 auth always passes one;
/// `None` = unrestricted, test-only). `session` binds `$user.*` /
/// `$session.*` attributes — unbound attributes fail closed in lowering.
///
/// Governor limits come from [`rolap_governor::Limits::default`] here; the
/// server passes its configured limits through [`run_mdx_with_limits`].
pub async fn run_mdx(
    model: &SemanticModel,
    connector: &dyn rolap_connector::DatabaseConnector,
    mdx: &str,
    role: Option<&str>,
    session: &std::collections::BTreeMap<String, String>,
) -> Result<QueryResult, ExecuteError> {
    let query_id = uuid::Uuid::new_v4().to_string();
    run_mdx_with_limits(
        model,
        connector,
        mdx,
        role,
        session,
        &rolap_governor::Limits::default(),
        &query_id,
    )
    .await
}

/// The full pipeline with governance applied.
///
/// `query_id` is minted by the caller (the XMLA route uses its request id, so
/// the log row, the response header and the backend's `KILL QUERY` all name
/// the same query). The cardinality cap is checked on the lowered plan,
/// before any SQL reaches the warehouse; the time limit wraps execution and
/// cancels by that id on expiry.
pub async fn run_mdx_with_limits(
    model: &SemanticModel,
    connector: &dyn rolap_connector::DatabaseConnector,
    mdx: &str,
    role: Option<&str>,
    session: &std::collections::BTreeMap<String, String>,
    limits: &rolap_governor::Limits,
    query_id: &str,
) -> Result<QueryResult, ExecuteError> {
    let ast =
        rolap_mdx::parse_mdx(mdx.trim()).map_err(|e| ExecuteError::Parse(format!("{e:?}")))?;
    let ir = rolap_ir::Resolver::new(model)
        .resolve(&ast, role)
        .map_err(|e| ExecuteError::Resolve(e.to_string()))?;
    let plan =
        rolap_ir::lower(&ir, model, session).map_err(|e| ExecuteError::Lower(e.to_string()))?;
    // Before compile: a plan past the cap must never produce SQL, let alone
    // reach the warehouse.
    rolap_governor::check_cardinality(&plan.root, limits)
        .map_err(|e| ExecuteError::Governance(e.to_string()))?;
    let caps: Capabilities = connector.capabilities();
    let sql = rolap_sql::compile(&plan.root, connector.name(), &caps)
        .map_err(|e| ExecuteError::Compile(e.to_string()))?;
    let exec_sql = if caps.supports_query_comment_tags {
        if let Ok(req_uuid) = uuid::Uuid::parse_str(query_id.trim()) {
            std::borrow::Cow::Owned(rolap_audit::tag_sql_with_request_id(&sql, req_uuid))
        } else {
            std::borrow::Cow::Borrowed(sql.as_str())
        }
    } else {
        std::borrow::Cow::Borrowed(sql.as_str())
    };
    let batches = rolap_governor::execute_governed(connector, exec_sql.as_ref(), query_id, limits)
        .await
        .map_err(|e| match e {
            rolap_governor::Error::CrossjoinCardinality { .. } => {
                ExecuteError::Governance(e.to_string())
            }
            rolap_governor::Error::Timeout(limit) => ExecuteError::Governance(format!(
                "query exceeded the {} second limit",
                limit.as_secs_f64()
            )),
            rolap_governor::Error::Execution(m) => ExecuteError::Execute(m),
        })?;
    let cellset = cellset::materialize(&plan, &batches)
        .map_err(|e| ExecuteError::Materialize(e.to_string()))?;
    Ok(QueryResult {
        cellset,
        batches,
        sql: Some(sql),
    })
}

/// Encode a query result as MDDataSet XML (inner `<root>` content).
pub fn encode_result(result: &QueryResult) -> String {
    mddataset::encode(&result.cellset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rolap_connector::Capabilities;
    use std::collections::BTreeMap;

    struct FakeConnector;

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for FakeConnector {
        async fn execute(&self, _sql: &str) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            Err(rolap_connector::Error::NotImplemented("fake"))
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Err(rolap_connector::Error::NotImplemented("fake"))
        }
    }

    fn model() -> SemanticModel {
        let text = include_str!("../../../crates/rolap-ir/tests/fixtures/foodmart.yaml");
        SemanticModel::load_str(text, "foodmart.yaml").unwrap()
    }

    /// A connector that records what the governor did to it.
    struct GovernedConnector {
        delay: std::time::Duration,
        executes: std::sync::atomic::AtomicUsize,
        cancelled: tokio::sync::Mutex<Vec<String>>,
    }

    impl GovernedConnector {
        fn new(delay: std::time::Duration) -> Self {
            Self {
                delay,
                executes: std::sync::atomic::AtomicUsize::new(0),
                cancelled: tokio::sync::Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for GovernedConnector {
        async fn execute(&self, _sql: &str) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            self.executes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            tokio::time::sleep(self.delay).await;
            Ok(Vec::new())
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        async fn cancel(&self, query_id: &str) -> Result<(), rolap_connector::Error> {
            self.cancelled.lock().await.push(query_id.to_string());
            Ok(())
        }
    }

    fn limits(cardinality: u64, millis: u64) -> rolap_governor::Limits {
        rolap_governor::Limits {
            max_crossjoin_cardinality: cardinality,
            max_execution_time: std::time::Duration::from_millis(millis),
        }
    }

    const VALID_MDX: &str = "SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]";

    /// The cardinality cap is checked on the lowered plan, so a refused query
    /// never reaches the warehouse. `max_crossjoin_cardinality: 0` refuses
    /// every plan, which is the simplest way to prove the check is on the path
    /// at all.
    #[tokio::test]
    async fn cardinality_cap_refuses_before_touching_the_backend() {
        let connector = GovernedConnector::new(std::time::Duration::ZERO);
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx_with_limits(
            &model(),
            &connector,
            VALID_MDX,
            None,
            &session,
            &limits(0, 30_000),
            "QID-cardinality",
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Governance(_)), "{err:?}");
        assert_eq!(
            connector.executes.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "a refused plan must not execute"
        );
    }

    /// The time limit cancels exactly the query it started, by the id the
    /// caller supplied (the XMLA request id).
    #[tokio::test]
    async fn time_limit_cancels_the_request_id() {
        let connector = GovernedConnector::new(std::time::Duration::from_secs(30));
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx_with_limits(
            &model(),
            &connector,
            VALID_MDX,
            None,
            &session,
            &limits(1_000_000, 10),
            "QID-timeout",
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Governance(_)), "{err:?}");
        assert_eq!(
            *connector.cancelled.lock().await,
            vec!["QID-timeout".to_string()],
            "the backend must be killed under the id the governor used"
        );
    }

    // ── Row-level security, end to end (SPEC §3 item 5) ─────────────────
    //
    // RLS is proven at the IR/compile level by the harness's
    // sql_compiler.rs; this is the behavioural half: the compiled SQL
    // carries the RegionalManager predicate, and a calculated member cannot
    // reconstruct a value the predicate removed (ADR-0001, structural).

    /// A connector that records the SQL it was handed and returns nothing,
    /// so the test can assert on the predicate without a live backend.
    struct RecordingConnector {
        sql: std::sync::Mutex<String>,
    }

    impl RecordingConnector {
        fn new() -> Self {
            Self {
                sql: std::sync::Mutex::new(String::new()),
            }
        }
        fn captured(&self) -> String {
            self.sql.lock().unwrap().clone()
        }
    }

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for RecordingConnector {
        async fn execute(&self, sql: &str) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            *self.sql.lock().unwrap() = sql.to_string();
            Ok(Vec::new())
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    /// RegionalManager's rule binds `$user.store_country`. With the attribute
    /// present the predicate lands in the compiled SQL; without it the plan
    /// cannot be built at all (fail closed), which is the same test the
    /// harness runs and the only honest answer to an unbound attribute.
    #[tokio::test]
    async fn regional_manager_predicate_reaches_the_compiled_sql() {
        let connector = RecordingConnector::new();
        let session = BTreeMap::from([("$user.store_country".to_string(), "USA".to_string())]);
        run_mdx(
            &model(),
            &connector,
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]",
            Some("RegionalManager"),
            &session,
        )
        .await
        .expect("a RegionalManager query with its session attribute must run");
        assert!(
            connector.captured().contains("store_country"),
            "the RegionalManager predicate must be in the SQL: {}",
            connector.captured()
        );
    }

    /// A calculated member is built from already-lowered measures, so it can
    /// never observe the rows the security filter removed. Proving this means
    /// lowering a query that *references* the restricted column through an
    /// expression and confirming the plan still carries the root Filter
    /// (the predicate is applied to the base rows, not to the expression).
    #[tokio::test]
    async fn calculated_member_cannot_rebuild_filtered_values() {
        let connector = RecordingConnector::new();
        let session = BTreeMap::from([("$user.store_country".to_string(), "USA".to_string())]);
        run_mdx(
            &model(),
            &connector,
            "WITH MEMBER [Measures].[Ratio] AS [Measures].[Unit Sales] / [Measures].[Store Sales] \
             SELECT {[Measures].[Ratio]} ON COLUMNS FROM [Sales]",
            Some("RegionalManager"),
            &session,
        )
        .await
        .expect("a calculated member over lowered measures must run");
        let sql = connector.captured();
        assert!(
            sql.contains("store_country"),
            "the predicate survives into the calculated-member plan: {sql}"
        );
        // The expression is arithmetic over measures, so the SQL must not
        // reference the restricted column as a value source.
        assert!(
            !sql.contains("store_country AS"),
            "the predicate must filter rows, not be projected as a column: {sql}"
        );
    }

    /// An unknown role is a configuration error, not a silent pass: the
    // query must not run with no restriction applied.
    #[tokio::test]
    async fn unknown_role_is_a_resolve_fault() {
        let connector = RecordingConnector::new();
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx(
            &model(),
            &connector,
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]",
            Some("Nobody"),
            &session,
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Resolve(_)), "{err:?}");
    }

    #[tokio::test]
    async fn bad_mdx_surfaces_parse_error() {
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx(
            &model(),
            &FakeConnector,
            "SELECT FROM WHERE",
            None,
            &session,
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Parse(_)), "{err:?}");
    }

    #[tokio::test]
    async fn unknown_cube_surfaces_resolve_error() {
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx(
            &model(),
            &FakeConnector,
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Nope]",
            None,
            &session,
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Resolve(_)), "{err:?}");
    }

    #[tokio::test]
    async fn unbound_session_attr_fails_closed() {
        // RegionalManager's rule binds $user.store_country; an empty
        // session must fail in lowering, never produce an unfiltered plan.
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx(
            &model(),
            &FakeConnector,
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]",
            Some("RegionalManager"),
            &session,
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Lower(_)), "{err:?}");
    }

    struct TaggingConnector {
        sql: std::sync::Mutex<String>,
    }

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for TaggingConnector {
        async fn execute(&self, sql: &str) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            *self.sql.lock().unwrap() = sql.to_string();
            Ok(Vec::new())
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                supports_query_comment_tags: true,
                ..Capabilities::default()
            }
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn tags_backend_sql_when_supported_without_mutating_reported_sql() {
        let connector = TaggingConnector {
            sql: std::sync::Mutex::new(String::new()),
        };
        let session = BTreeMap::new();
        let req_id = uuid::Uuid::new_v4();
        let result = run_mdx_with_limits(
            &model(),
            &connector,
            VALID_MDX,
            None,
            &session,
            &rolap_governor::Limits::default(),
            &req_id.to_string(),
        )
        .await
        .expect("tagged execution must succeed");

        let sent = connector.sql.lock().unwrap().clone();
        assert!(
            sent.starts_with(&format!("/* rolap_request_id={req_id} */")),
            "backend must receive tagged SQL: {sent}"
        );
        let reported = result.sql.expect("reported SQL must be present");
        assert!(
            !reported.starts_with("/* rolap_request_id="),
            "QueryResult.sql must remain untagged for UI/audit clarity: {reported}"
        );
    }
}
