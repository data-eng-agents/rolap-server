//! Query governance: resource pools, execution timeouts, crossjoin cardinality limits, cancellation tokens.
//!
//! See `docs/ARCHITECTURE.md` for how this crate fits into the overall
//! system, and `docs/SPEC.md` for the v1 scope this crate is responsible
//! for implementing.
//!
//! v1 governance minimum (SPEC §1.5 item 18, ARCHITECTURE risk table):
//! - **Max crossjoin cardinality** — checked at lowering (the cross product
//!   of per-axis branch counts). A pathological crossjoin is rejected before
//!   it ever reaches the warehouse.
//! - **Max execution time** — wraps connector execution in a timeout.
//! - **Cancellation** — plumbed through `execute`/`cancel` (the connector's
//!   `cancel` method is called on timeout).
//!
//! Resource pools are Phase 5.

use std::time::Duration;

use rolap_connector::DatabaseConnector;
use rolap_ir::RelNode;

/// Governance failures.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("crossjoin cardinality {actual} exceeds limit {limit}")]
    CrossjoinCardinality { actual: u64, limit: u64 },
    #[error("query execution timed out after {0:?}")]
    Timeout(Duration),
    #[error("query execution failed: {0}")]
    Execution(String),
}

/// Governance limits for one query.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Max crossjoin cardinality (number of union branches in the plan).
    pub max_crossjoin_cardinality: u64,
    /// Max wall-clock execution time.
    pub max_execution_time: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_crossjoin_cardinality: 1_000_000,
            max_execution_time: Duration::from_secs(30),
        }
    }
}

/// Check a plan's estimated cardinality against the limit.
///
/// The estimate is the number of union branches (each branch is one
/// cross product of axis members). This catches the pathological case: a
/// crossjoin of large member sets produces a huge branch count at lowering
/// time, before any SQL is generated.
pub fn check_cardinality(root: &RelNode, limits: &Limits) -> Result<(), Error> {
    let estimated = count_union_branches(root);
    if estimated > limits.max_crossjoin_cardinality {
        return Err(Error::CrossjoinCardinality {
            actual: estimated,
            limit: limits.max_crossjoin_cardinality,
        });
    }
    Ok(())
}

/// Count union branches in a plan (recursing through Project/Sort/Limit).
fn count_union_branches(node: &RelNode) -> u64 {
    match node {
        RelNode::Union { inputs } => inputs.len() as u64,
        RelNode::With { body, .. } => count_union_branches(body),
        RelNode::Project { source, .. }
        | RelNode::Having { source, .. }
        | RelNode::Sort { source, .. }
        | RelNode::Limit { source, .. }
        | RelNode::Distinct { source }
        | RelNode::Window { source, .. } => count_union_branches(source),
        _ => 1,
    }
}

/// Execute SQL under the wall-clock limit, cancelling the backend query by
/// `query_id` when it expires.
///
/// The cancel is best-effort and its failure never replaces the timeout: a
/// backend that cannot kill (DuckDB is embedded) still has to report the
/// timeout, not "not implemented".
pub async fn execute_governed(
    connector: &dyn DatabaseConnector,
    sql: &str,
    query_id: &str,
    limits: &Limits,
) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
    match tokio::time::timeout(
        limits.max_execution_time,
        connector.execute_with_id(sql, query_id),
    )
    .await
    {
        Ok(result) => result.map_err(|e| Error::Execution(e.to_string())),
        Err(_elapsed) => {
            if let Err(e) = connector.cancel(query_id).await {
                tracing::warn!(
                    query_id = %query_id,
                    error = %e,
                    "cancel after governor timeout failed; the query may still run server-side"
                );
            }
            Err(Error::Timeout(limits.max_execution_time))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rolap_ir::{AggExpr, Aggregation};

    fn plan_with_branches(n: usize) -> RelNode {
        let branch = || RelNode::Project {
            source: Box::new(RelNode::Aggregate {
                source: Box::new(RelNode::Scan {
                    table: "t".to_string(),
                }),
                group_by: vec!["t.a".to_string()],
                measures: vec![AggExpr {
                    alias: "M".to_string(),
                    aggregation: Aggregation::Sum,
                    column: Some("t.m".to_string()),
                }],
            }),
            columns: vec![("t.a".to_string(), rolap_ir::Expr::Column("t.a".to_string()))],
        };
        if n == 1 {
            branch()
        } else {
            RelNode::Union {
                inputs: (0..n).map(|_| branch()).collect(),
            }
        }
    }

    #[test]
    fn small_plan_passes() {
        let plan = plan_with_branches(10);
        let limits = Limits::default();
        assert!(check_cardinality(&plan, &limits).is_ok());
    }

    #[test]
    fn adversarial_crossjoin_is_rejected() {
        let plan = plan_with_branches(2_000_000);
        let limits = Limits::default();
        let err = check_cardinality(&plan, &limits).unwrap_err();
        assert!(matches!(err, Error::CrossjoinCardinality { .. }));
    }

    #[test]
    fn custom_limit_is_respected() {
        let plan = plan_with_branches(100);
        let limits = Limits {
            max_crossjoin_cardinality: 50,
            max_execution_time: Duration::from_secs(1),
        };
        let err = check_cardinality(&plan, &limits).unwrap_err();
        assert!(matches!(
            err,
            Error::CrossjoinCardinality {
                actual: 100,
                limit: 50
            }
        ));
    }

    #[test]
    fn single_branch_plan_has_cardinality_1() {
        let plan = plan_with_branches(1);
        assert_eq!(count_union_branches(&plan), 1);
    }

    // ── Execution time + cancellation ──────────────────────────────────
    //
    // The governor's other half is time, and time is only observable when the
    // query id reaches `cancel`: a timeout that kills nothing leaves the
    // warehouse running the query the user was told had failed.

    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeConnector {
        delay: Duration,
        executes: AtomicUsize,
        cancelled: tokio::sync::Mutex<Vec<String>>,
        cancel_fails: bool,
    }

    impl FakeConnector {
        fn new(delay: Duration) -> Self {
            Self {
                delay,
                executes: AtomicUsize::new(0),
                cancelled: tokio::sync::Mutex::new(Vec::new()),
                cancel_fails: false,
            }
        }
    }

    #[async_trait::async_trait]
    impl DatabaseConnector for FakeConnector {
        async fn execute(
            &self,
            _sql: &str,
        ) -> Result<Vec<arrow::record_batch::RecordBatch>, rolap_connector::Error> {
            self.executes.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(self.delay).await;
            Ok(Vec::new())
        }

        fn capabilities(&self) -> rolap_connector::Capabilities {
            rolap_connector::Capabilities::default()
        }

        async fn cancel(&self, query_id: &str) -> Result<(), rolap_connector::Error> {
            self.cancelled.lock().await.push(query_id.to_string());
            if self.cancel_fails {
                return Err(rolap_connector::Error::NotImplemented("fake cancel"));
            }
            Ok(())
        }
    }

    fn tight_timeout() -> Limits {
        Limits {
            max_crossjoin_cardinality: 1_000_000,
            max_execution_time: Duration::from_millis(30),
        }
    }

    #[tokio::test]
    async fn timeout_cancels_the_query_it_started() {
        let connector = FakeConnector::new(Duration::from_secs(30));
        let limits = tight_timeout();
        let err = execute_governed(&connector, "SELECT 1", "QID-42", &limits)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Timeout(_)), "{err:?}");
        assert_eq!(
            *connector.cancelled.lock().await,
            vec!["QID-42".to_string()],
            "cancel must target the query id this execution used, not an empty string"
        );
        assert_eq!(connector.executes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_query_inside_the_limit_is_not_cancelled() {
        let connector = FakeConnector::new(Duration::ZERO);
        let limits = tight_timeout();
        execute_governed(&connector, "SELECT 1", "QID-1", &limits)
            .await
            .expect("fast query must succeed");
        assert!(connector.cancelled.lock().await.is_empty());
    }

    #[tokio::test]
    async fn a_failing_cancel_still_reports_the_timeout() {
        // Embedded backends cannot cancel at all; that must not turn a
        // timeout into "not implemented" or, worse, a success.
        let mut connector = FakeConnector::new(Duration::from_secs(30));
        connector.cancel_fails = true;
        let err = execute_governed(&connector, "SELECT 1", "QID-9", &tight_timeout())
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Timeout(_)), "{err:?}");
    }
}
