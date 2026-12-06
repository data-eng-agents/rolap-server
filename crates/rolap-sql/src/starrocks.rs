//! StarRocks SQL dialect rules (P1).
//!
//! Relational IR -> StarRocks SQL (MySQL-family backtick quoting,
//! `COUNT(DISTINCT ...)` vs `approx_count_distinct(...)`, `count(*)`).

use rolap_connector::Capabilities;
use rolap_ir::{AggExpr, Aggregation};

use super::{mark_used, quote_ref_for, Dialect, SqlError};

/// Render one aggregate call in StarRocks SQL.
pub fn render_agg(
    agg: &AggExpr,
    caps: &Capabilities,
    used: &mut Vec<String>,
) -> Result<String, SqlError> {
    render_agg_in_ctes(agg, caps, used, &[])
}

pub(crate) fn render_agg_in_ctes(
    agg: &AggExpr,
    caps: &Capabilities,
    used: &mut Vec<String>,
    cte_names: &[String],
) -> Result<String, SqlError> {
    match agg.aggregation {
        Aggregation::Sum => Ok(format!("sum({})", require_col(agg, cte_names)?)),
        Aggregation::Count => Ok(match col_of(agg, cte_names) {
            Some(c) => format!("count({c})"),
            None => "count(*)".to_string(),
        }),
        Aggregation::CountDistinct => {
            let c = require_col(agg, cte_names)?;
            if caps.exact_distinct_count || !caps.approx_aggregations {
                mark_used(used, "exact_distinct_count");
                Ok(format!("count(DISTINCT {c})"))
            } else {
                mark_used(used, "approx_aggregations");
                Ok(format!("approx_count_distinct({c})"))
            }
        }
        Aggregation::Min => Ok(format!("min({})", require_col(agg, cte_names)?)),
        Aggregation::Max => Ok(format!("max({})", require_col(agg, cte_names)?)),
        Aggregation::Avg => Ok(format!("avg({})", require_col(agg, cte_names)?)),
    }
}

fn col_of(agg: &AggExpr, cte_names: &[String]) -> Option<String> {
    agg.column
        .as_ref()
        .map(|c| super::render_col_ref(Dialect::StarRocks, c, cte_names))
}

fn require_col(agg: &AggExpr, cte_names: &[String]) -> Result<String, SqlError> {
    col_of(agg, cte_names).ok_or_else(|| {
        SqlError::UnsupportedShape(format!(
            "{:?} without a column has no StarRocks form",
            agg.aggregation
        ))
    })
}
