//! ClickHouse SQL dialect rules (Phase 3 Step 3.2).
//!
//! Relational IR → ClickHouse SQL, consulting `Capabilities` (`uniqExact`
//! vs `uniq`, empty-`count()` form). Identifier quoting, literals, and
//! statement layout are shared (`super`); only the rules that actually
//! differ between backends live here. See `PLAN.md` Step 3.2 and `SPEC.md`
//! §1.2.

use rolap_connector::Capabilities;
use rolap_ir::{AggExpr, Aggregation};

use super::{mark_used, quote_ref, SqlError};

/// Render one aggregate call in ClickHouse SQL. `CountDistinct` consults
/// `exact_distinct_count` (`uniqExact` iff set, else `uniq`) and records
/// the capability used for `EXPLAIN`.
pub fn render_agg(
    agg: &AggExpr,
    caps: &Capabilities,
    used: &mut Vec<String>,
) -> Result<String, SqlError> {
    match agg.aggregation {
        Aggregation::Sum => Ok(format!("sum({})", require_col(agg)?)),
        Aggregation::Count => Ok(match col_of(agg) {
            Some(c) => format!("count({c})"),
            // ClickHouse spells the row count `count()`.
            None => "count()".to_string(),
        }),
        Aggregation::CountDistinct => {
            let c = require_col(agg)?;
            if caps.exact_distinct_count {
                mark_used(used, "exact_distinct_count");
                Ok(format!("uniqExact({c})"))
            } else {
                mark_used(used, "approx_aggregations");
                Ok(format!("uniq({c})"))
            }
        }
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
            "{:?} without a column has no ClickHouse form",
            agg.aggregation
        ))
    })
}
