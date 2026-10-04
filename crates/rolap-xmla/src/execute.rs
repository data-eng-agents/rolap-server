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
pub async fn run_mdx(
    model: &SemanticModel,
    connector: &dyn rolap_connector::DatabaseConnector,
    mdx: &str,
    role: Option<&str>,
    session: &std::collections::BTreeMap<String, String>,
) -> Result<QueryResult, ExecuteError> {
    let ast =
        rolap_mdx::parse_mdx(mdx.trim()).map_err(|e| ExecuteError::Parse(format!("{e:?}")))?;
    let ir = rolap_ir::Resolver::new(model)
        .resolve(&ast, role)
        .map_err(|e| ExecuteError::Resolve(e.to_string()))?;
    let plan =
        rolap_ir::lower(&ir, model, session).map_err(|e| ExecuteError::Lower(e.to_string()))?;
    let caps: Capabilities = connector.capabilities();
    let sql = rolap_sql::compile(&plan.root, connector.name(), &caps)
        .map_err(|e| ExecuteError::Compile(e.to_string()))?;
    let batches = connector
        .execute(&sql)
        .await
        .map_err(|e| ExecuteError::Execute(e.to_string()))?;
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
}
