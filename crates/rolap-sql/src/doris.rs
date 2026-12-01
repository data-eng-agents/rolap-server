//! Apache Doris SQL dialect rules (P1).
//!
//! Relational IR -> Apache Doris SQL (MySQL-family backtick quoting,
//! `COUNT(DISTINCT ...)` vs `APPROX_COUNT_DISTINCT(...)`, `count(*)`).

use rolap_connector::Capabilities;
use rolap_ir::{AggExpr, Aggregation};

use super::{mark_used, quote_ref_for, Dialect, SqlError};

/// Render one aggregate call in Apache Doris SQL.
pub fn render_agg(
    agg: &AggExpr,
    caps: &Capabilities,
    used: &mut Vec<String>,
) -> Result<String, SqlError> {
    match agg.aggregation {
        Aggregation::Sum => Ok(format!("sum({})", require_col(agg)?)),
        Aggregation::Count => Ok(match col_of(agg) {
            Some(c) => format!("count({c})"),
            None => "count(*)".to_string(),
        }),
        Aggregation::CountDistinct => {
            let c = require_col(agg)?;
            if caps.exact_distinct_count || !caps.approx_aggregations {
                mark_used(used, "exact_distinct_count");
                Ok(format!("count(DISTINCT {c})"))
            } else {
                mark_used(used, "approx_aggregations");
                Ok(format!("approx_count_distinct({c})"))
            }
        }
        Aggregation::Min => Ok(format!("min({})", require_col(agg)?)),
        Aggregation::Max => Ok(format!("max({})", require_col(agg)?)),
        Aggregation::Avg => Ok(format!("avg({})", require_col(agg)?)),
    }
}

fn col_of(agg: &AggExpr) -> Option<String> {
    agg.column
        .as_ref()
        .map(|c| quote_ref_for(Dialect::Doris, c))
}

fn require_col(agg: &AggExpr) -> Result<String, SqlError> {
    col_of(agg).ok_or_else(|| {
        SqlError::UnsupportedShape(format!(
            "{:?} without a column has no Doris form",
            agg.aggregation
        ))
    })
}
