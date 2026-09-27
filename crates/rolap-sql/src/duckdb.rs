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
    match agg.aggregation {
        Aggregation::Sum => Ok(format!("sum({})", require_col(agg)?)),
        Aggregation::Count => Ok(match col_of(agg) {
            Some(c) => format!("count({c})"),
            // Standard SQL spells the row count `count(*)`.
            None => "count(*)".to_string(),
        }),
        Aggregation::CountDistinct => Ok(format!("count(DISTINCT {})", require_col(agg)?)),
        Aggregation::Min => Ok(format!("min({})", require_col(agg)?)),
        Aggregation::Max => Ok(format!("max({})", require_col(agg)?)),
        Aggregation::Avg => Ok(format!("avg({})", require_col(agg)?)),
    }
}

fn col_of(agg: &AggExpr) -> Option<String> {
    agg.column.as_ref().map(|c| quote_ref(c))
}

fn require_col(agg: &AggExpr) -> Result<String, SqlError> {
    col_of(agg).ok_or_else(|| {
        SqlError::UnsupportedShape(format!(
            "{:?} without a column has no DuckDB form",
            agg.aggregation
        ))
    })
}
