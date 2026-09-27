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
        RelNode::Project { source, .. } => count_union_branches(source),
        RelNode::Sort { source, .. } => count_union_branches(source),
        RelNode::Limit { source, .. } => count_union_branches(source),
        _ => 1,
    }
}

/// Execute SQL with a timeout. On timeout, the connector's `cancel` is
/// called best-effort (the query id is not tracked in v1).
pub async fn execute_with_timeout(
    connector: &dyn DatabaseConnector,
    sql: &str,
    limits: &Limits,
) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
    tokio::time::timeout(limits.max_execution_time, connector.execute(sql))
        .await
        .map_err(|_| {
            // Best-effort cancel; the query id is not tracked in v1.
            drop(connector.cancel(""));
            Error::Timeout(limits.max_execution_time)
        })?
        .map_err(|e| Error::Execution(e.to_string()))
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
}
