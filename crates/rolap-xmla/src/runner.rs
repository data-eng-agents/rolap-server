//! Shared transport-neutral query runner (`AUD-P1-5`).
//!
//! Unifies execution target resolution (`resolve_execution_target`), backend
//! dialect tagging, in-flight query registration/cancellation tracking
//! (`InFlightRegistry` RAII guard), RBAC/RLS execution (`execute`), and
//! durable `query_log` auditing across XMLA, Control-Plane Semantic HTTP,
//! MCP, and PG-Wire.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use chrono::{DateTime, Utc};
use rolap_cache::CacheManager;
use rolap_connector::DatabaseConnector;
use rolap_ir::ExecutionPath;
use rolap_semantic::rbac::UserPrincipal;
use rolap_semantic::SemanticModel;
use uuid::Uuid;

use crate::audit::{self, ExecuteAudit};
use crate::execute::{self, CachedXmlaOutcome, ExecuteError, QueryResult, TabularResult};
use crate::routes::AppState;

/// Transport-agnostic execution inputs bound to an authenticated [`UserPrincipal`].
pub struct QueryRequest<'a> {
    pub model: &'a SemanticModel,
    pub catalog_name: &'a str,
    pub cube_hint: Option<&'a str>,
    pub mdx: &'a str,
    pub principal: &'a UserPrincipal,
    pub requested_role: Option<&'a str>,
    pub session: &'a BTreeMap<String, String>,
}

/// Successful query execution with correlated audit `request_id` and `backend`.
pub struct RunnerOutcome<T> {
    pub request_id: Uuid,
    pub backend: String,
    pub value: T,
}

/// Failed query execution paired with correlated audit `request_id` and `backend`.
pub struct RunnerError {
    pub request_id: Uuid,
    pub backend: String,
    pub error: ExecuteError,
}

/// Single shared execution harness used by XMLA, Semantic HTTP, MCP, and PG-Wire.
pub struct QueryRunner<'a> {
    app: &'a AppState,
    request_id: Uuid,
    started_at: DateTime<Utc>,
    started: Instant,
}

impl<'a> QueryRunner<'a> {
    pub fn new(app: &'a AppState) -> Self {
        Self {
            app,
            request_id: Uuid::new_v4(),
            started_at: Utc::now(),
            started: Instant::now(),
        }
    }

    pub fn with_request_id(mut self, request_id: Uuid) -> Self {
        self.request_id = request_id;
        self
    }

    pub fn request_id(&self) -> Uuid {
        self.request_id
    }

    pub fn query_id(&self) -> String {
        self.request_id.to_string()
    }

    /// Resolve connector and canonical dialect/backend label (`"duckdb"` on federation).
    pub fn resolve_target(
        &self,
        model: &SemanticModel,
        cube_hint: Option<&str>,
    ) -> (Arc<dyn DatabaseConnector + Send + Sync>, String) {
        let (connector, exec_path) = self.app.resolve_execution_target(model, cube_hint);
        let backend = match &exec_path {
            Some(ExecutionPath::DuckDbFederation { .. }) => "duckdb".to_string(),
            _ => connector.name().to_string(),
        };
        (connector, backend)
    }

    /// Execute a governed MDX `SELECT` query, track in-flight, and record `query_log`.
    pub async fn run_mdx(
        self,
        req: QueryRequest<'_>,
    ) -> Result<RunnerOutcome<QueryResult>, RunnerError> {
        let (connector, backend) = self.resolve_target(req.model, req.cube_hint);
        let cube_label = cube_label_for(req.cube_hint, req.mdx);
        let query_id = self.request_id.to_string();
        let guard = self.app.in_flight().register_with_connector(
            self.request_id,
            cube_label,
            Some(backend.clone()),
            req.mdx,
            connector.clone(),
        );
        let outcome = execute::run_mdx_for_principal(
            req.model,
            connector.as_ref(),
            req.mdx,
            req.principal,
            req.requested_role,
            req.session,
            self.app.limits(),
            &query_id,
        )
        .await;
        drop(guard);

        audit::record(ExecuteAudit {
            sink: self.app.query_log(),
            user_id: self.app.audit_user(),
            tenant_id: self.app.audit_tenant(),
            backend: Some(backend.clone()),
            request_id: self.request_id,
            mdx: req.mdx,
            started_at: self.started_at,
            started: self.started,
            outcome: outcome.as_ref(),
        })
        .await;

        match outcome {
            Ok(value) => Ok(RunnerOutcome {
                request_id: self.request_id,
                backend,
                value,
            }),
            Err(error) => Err(RunnerError {
                request_id: self.request_id,
                backend,
                error,
            }),
        }
    }

    /// Execute an XMLA `SELECT` query with L0/L2/L3 caching, in-flight guard, and `query_log`.
    pub async fn run_mdx_xmla_cached(
        self,
        req: QueryRequest<'_>,
        cache: Option<&CacheManager>,
    ) -> Result<RunnerOutcome<CachedXmlaOutcome>, RunnerError> {
        let (connector, backend) = self.resolve_target(req.model, req.cube_hint);
        let cube_label = cube_label_for(req.cube_hint, req.mdx);
        let query_id = self.request_id.to_string();
        let guard = self.app.in_flight().register_with_connector(
            self.request_id,
            cube_label,
            Some(backend.clone()),
            req.mdx,
            connector.clone(),
        );
        let outcome = execute::run_mdx_for_principal_with_cache(
            req.model,
            req.catalog_name,
            connector.as_ref(),
            req.mdx,
            req.principal,
            req.requested_role,
            req.session,
            self.app.limits(),
            &query_id,
            cache,
        )
        .await;
        drop(guard);

        match outcome {
            Ok(res) => {
                audit::record_success(
                    self.app.query_log(),
                    self.app.audit_user(),
                    self.app.audit_tenant(),
                    Some(backend.clone()),
                    self.request_id,
                    res.cube_name.clone(),
                    req.mdx,
                    res.sql.clone(),
                    self.started_at,
                    self.started,
                    res.row_count,
                )
                .await;
                Ok(RunnerOutcome {
                    request_id: self.request_id,
                    backend,
                    value: res,
                })
            }
            Err(error) => {
                self.record_error(Some(backend.clone()), req.mdx, &error)
                    .await;
                Err(RunnerError {
                    request_id: self.request_id,
                    backend,
                    error,
                })
            }
        }
    }

    /// Execute a governed `DRILLTHROUGH` query, track in-flight, and record `query_log`.
    pub async fn run_drillthrough(
        self,
        req: QueryRequest<'_>,
    ) -> Result<RunnerOutcome<TabularResult>, RunnerError> {
        let (connector, backend) = self.resolve_target(req.model, req.cube_hint);
        let cube_label = cube_label_for(req.cube_hint, req.mdx);
        let query_id = self.request_id.to_string();
        let guard = self.app.in_flight().register_with_connector(
            self.request_id,
            cube_label,
            Some(backend.clone()),
            req.mdx,
            connector.clone(),
        );
        let outcome = execute::run_drillthrough_for_principal(
            req.model,
            connector.as_ref(),
            req.mdx,
            req.principal,
            req.requested_role,
            req.session,
            self.app.limits(),
            &query_id,
        )
        .await;
        drop(guard);

        match outcome {
            Ok(tab) => {
                audit::record_success(
                    self.app.query_log(),
                    self.app.audit_user(),
                    self.app.audit_tenant(),
                    Some(backend.clone()),
                    self.request_id,
                    tab.cube.clone(),
                    req.mdx,
                    tab.sql.clone(),
                    self.started_at,
                    self.started,
                    tab.row_count,
                )
                .await;
                Ok(RunnerOutcome {
                    request_id: self.request_id,
                    backend,
                    value: tab,
                })
            }
            Err(error) => {
                self.record_error(Some(backend.clone()), req.mdx, &error)
                    .await;
                Err(RunnerError {
                    request_id: self.request_id,
                    backend,
                    error,
                })
            }
        }
    }

    /// Execute a governed Tabular DAX query, track in-flight, and record `query_log`.
    pub async fn run_dax_tabular(
        self,
        req: QueryRequest<'_>,
    ) -> Result<RunnerOutcome<TabularResult>, RunnerError> {
        let (connector, backend) = self.resolve_target(req.model, req.cube_hint);
        let cube_label = cube_label_for(req.cube_hint, req.mdx);
        let query_id = self.request_id.to_string();
        let guard = self.app.in_flight().register_with_connector(
            self.request_id,
            cube_label,
            Some(backend.clone()),
            req.mdx,
            connector.clone(),
        );
        let outcome = execute::run_dax_for_principal(
            req.model,
            connector.as_ref(),
            req.mdx,
            req.principal,
            req.requested_role,
            req.cube_hint,
            req.session,
            self.app.limits(),
            &query_id,
        )
        .await;
        drop(guard);

        match outcome {
            Ok(tab) => {
                audit::record_success(
                    self.app.query_log(),
                    self.app.audit_user(),
                    self.app.audit_tenant(),
                    Some(backend.clone()),
                    self.request_id,
                    tab.cube.clone(),
                    req.mdx,
                    tab.sql.clone(),
                    self.started_at,
                    self.started,
                    tab.row_count,
                )
                .await;
                Ok(RunnerOutcome {
                    request_id: self.request_id,
                    backend,
                    value: tab,
                })
            }
            Err(error) => {
                self.record_error(Some(backend.clone()), req.mdx, &error)
                    .await;
                Err(RunnerError {
                    request_id: self.request_id,
                    backend,
                    error,
                })
            }
        }
    }

    /// Record an L3 cached hit directly into `query_log`.
    pub async fn record_cache_hit(
        &self,
        backend: Option<String>,
        cube: String,
        mdx: &str,
        sql: Option<String>,
        row_count: usize,
    ) {
        audit::record_success(
            self.app.query_log(),
            self.app.audit_user(),
            self.app.audit_tenant(),
            backend,
            self.request_id,
            cube,
            mdx,
            sql,
            self.started_at,
            self.started,
            row_count,
        )
        .await;
    }

    /// Record a pre-execution or execution failure directly into `query_log`.
    pub async fn record_error(
        &self,
        backend: Option<String>,
        mdx: &str,
        error: &ExecuteError,
    ) {
        let err_outcome: Result<&QueryResult, &ExecuteError> = Err(error);
        audit::record(ExecuteAudit {
            sink: self.app.query_log(),
            user_id: self.app.audit_user(),
            tenant_id: self.app.audit_tenant(),
            backend,
            request_id: self.request_id,
            mdx,
            started_at: self.started_at,
            started: self.started,
            outcome: err_outcome,
        })
        .await;
    }
}

fn cube_label_for(cube_hint: Option<&str>, mdx: &str) -> String {
    cube_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| audit::cube_from_mdx(mdx))
        .unwrap_or_else(|| audit::UNKNOWN_CUBE.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::array::{Float64Array, StringArray};
    use arrow::datatypes::{DataType, Field, Schema};
    use arrow::record_batch::RecordBatch;
    use rolap_audit::{QueryLogEntry, QueryLogSink, QueryStatus};
    use rolap_connector::Capabilities;
    use std::sync::Mutex;

    struct StubConnector {
        batches: Vec<RecordBatch>,
    }

    #[async_trait::async_trait]
    impl DatabaseConnector for StubConnector {
        async fn execute(
            &self,
            _sql: &str,
        ) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            Ok(self.batches.clone())
        }

        fn capabilities(&self) -> Capabilities {
            Capabilities {
                dialect_id: "clickhouse",
                ..Capabilities::default()
            }
        }

        fn name(&self) -> &'static str {
            "clickhouse"
        }

        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    struct CapturingSink(Arc<Mutex<Vec<QueryLogEntry>>>);

    #[async_trait::async_trait]
    impl QueryLogSink for CapturingSink {
        async fn record(&self, entry: &QueryLogEntry) -> Result<(), rolap_audit::Error> {
            self.0.lock().unwrap().push(entry.clone());
            Ok(())
        }
    }

    const SAMPLE_YAML: &str = r#"
cube:
  name: Sales
  datasource: ch
  fact_table: sales_fact
  grain: one row per order line
  measures:
    - name: Unit Sales
      column: unit_sales
      aggregation: sum
  dimensions:
    - name: Store
      hierarchies:
        - name: Store
          levels:
            - name: Country
              column: country
  roles:
    - name: USOnly
      row_security:
        dimension: Store
        predicate: "country = 'USA'"
"#;

    fn sample_batch() -> RecordBatch {
        let schema = Arc::new(Schema::new(vec![
            Field::new("country", DataType::Utf8, true),
            Field::new("unit_sales", DataType::Float64, true),
        ]));
        RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec!["USA"])),
                Arc::new(Float64Array::from(vec![42.0])),
            ],
        )
        .unwrap()
    }

    #[tokio::test]
    async fn runner_tracks_in_flight_enforces_rls_and_audits_success_and_failure() {
        let model = SemanticModel::load_str(SAMPLE_YAML, "sales.yaml").unwrap();
        let conn: Arc<dyn DatabaseConnector + Send + Sync> = Arc::new(StubConnector {
            batches: vec![sample_batch()],
        });
        let entries = Arc::new(Mutex::new(Vec::new()));
        let sink: Arc<dyn QueryLogSink> = Arc::new(CapturingSink(entries.clone()));
        let app = AppState::new(Arc::new(model.clone()), conn).with_query_log(sink);
        let session = BTreeMap::new();

        // 1. Authorized execution logs SQL and clears in-flight registry.
        let alice = UserPrincipal::restricted("alice", vec!["USOnly".to_string()], None);
        let ok = QueryRunner::new(&app)
            .run_mdx(QueryRequest {
                model: &model,
                catalog_name: "FoodMart",
                cube_hint: Some("Sales"),
                mdx: "SELECT {[Measures].[Unit Sales]} ON COLUMNS, {[Store].[Country].Members} ON ROWS FROM [Sales]",
                principal: &alice,
                requested_role: Some("USOnly"),
                session: &session,
            })
            .await
            .expect("authorized query succeeds");
        assert_eq!(ok.backend, "clickhouse");
        assert_eq!(app.in_flight().count(), 0);
        assert!(ok.value.sql.as_deref().unwrap_or("").contains("USA"));

        // 2. Omitted role on RLS cube fails closed and still records Error audit row.
        let err = QueryRunner::new(&app)
            .run_drillthrough(QueryRequest {
                model: &model,
                catalog_name: "FoodMart",
                cube_hint: Some("Sales"),
                mdx: "DRILLTHROUGH MAXROWS 50 SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]",
                principal: &alice,
                requested_role: None,
                session: &session,
            })
            .await
            .err()
            .expect("omitted role must fail closed");
        assert_eq!(err.backend, "clickhouse");
        assert_eq!(app.in_flight().count(), 0);

        let recorded = entries.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].status, QueryStatus::Success);
        assert_eq!(recorded[0].cube, "Sales");
        assert_eq!(recorded[1].status, QueryStatus::Error);
        assert!(recorded[1].compiled_sql.is_none());
    }
}
