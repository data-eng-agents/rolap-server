//! DuckDB SQL dialect rules (Phase 3 Step 3.2).
//!
//! Same `RelNode` in as ClickHouse, standard-SQL equivalents out:
//! `count(DISTINCT ...)`, `count(*)` for the row count. Divergence lives
//! here, never in IR forks. See `PLAN.md` Step 3.2 and `SPEC.md` §1.2.
//! CI/test-only backend (ADR-0002).

use rolap_connector::Capabilities;
use rolap_ir::{AggExpr, Aggregation};

use super::{quote_ref, SqlError};

/// Render one aggregate call in DuckDB SQL. DuckDB's `count(DISTINCT ...)`
/// is always exact, so no capability is consulted or recorded (unlike
/// ClickHouse's `uniqExact`/`uniq` split).
pub fn render_agg(
    agg: &AggExpr,
    _caps: &Capabilities,
    _used: &mut Vec<String>,
) -> Result<String, SqlError> {
    render_agg_in_ctes(agg, &[])
}

pub(crate) fn render_agg_in_ctes(
    agg: &AggExpr,
    cte_names: &[String],
) -> Result<String, SqlError> {
    match agg.aggregation {
        Aggregation::Sum => Ok(format!("sum({})", require_col(agg, cte_names)?)),
        Aggregation::Count => Ok(match col_of(agg, cte_names) {
            Some(c) => format!("count({c})"),
            // Standard SQL spells the row count `count(*)`.
            None => "count(*)".to_string(),
        }),
        Aggregation::CountDistinct => Ok(format!("count(DISTINCT {})", require_col(agg, cte_names)?)),
        Aggregation::Min => Ok(format!("min({})", require_col(agg, cte_names)?)),
        Aggregation::Max => Ok(format!("max({})", require_col(agg, cte_names)?)),
        Aggregation::Avg => Ok(format!("avg({})", require_col(agg, cte_names)?)),
    }
}

fn col_of(agg: &AggExpr, cte_names: &[String]) -> Option<String> {
    agg.column
        .as_ref()
        .map(|c| super::render_col_ref(super::Dialect::DuckDB, c, cte_names))
}

fn require_col(agg: &AggExpr, cte_names: &[String]) -> Result<String, SqlError> {
    col_of(agg, cte_names).ok_or_else(|| {
        SqlError::UnsupportedShape(format!(
            "{:?} without a column has no DuckDB form",
            agg.aggregation
        ))
    })
}
