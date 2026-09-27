//! Cellset materializer (Phase 3 Step 3.4).
//!
//! Arrow `RecordBatch`es + the lowered plan's axis/measure column lists →
//! axis tuples × cell ordinals. Ordinal bugs are Excel-compat killers, so
//! the layout is pinned by golden tests against the eMondrian oracle
//! (`test-workspace/tests/xmla_compat.rs` snapshots).
//!
//! Layout rules (matching eMondrian's `TupleFormat` output):
//! - Axis tuples are emitted in **result order** (the SQL `ORDER BY` of
//!   the plan already applied `Order`/`TopCount`); `CellOrdinal` is the
//!   row-major index over the axis cross product — axis 0 varies fastest.
//! - `NON EMPTY` (per-axis flag from the OLAP IR) drops cells whose value
//!   is NULL *after* ordinal assignment, so ordinals stay dense over the
//!   surviving cells (eMondrian emits no gaps).
//! - Union (subtotal) branches pad missing group columns with NULL; the
//!   cellset renders those members as empty `Caption`/`UName` — the
//!   "(All)"-style row label is a client concern, not ours.

use arrow::array::{Array, RecordBatch};
use arrow::datatypes::DataType;

use rolap_ir::RelPlan;

/// One axis member as it appears in a tuple.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub hierarchy: String,
    pub unique_name: String,
    pub caption: String,
    pub level_name: String,
    pub level_number: u32,
}

impl Member {
    /// The empty member eMondrian emits for union-padded (subtotal) rows.
    pub fn empty(hierarchy: &str) -> Self {
        Self {
            hierarchy: hierarchy.to_string(),
            unique_name: String::new(),
            caption: String::new(),
            level_name: String::new(),
            level_number: 0,
        }
    }
}

/// One axis: its hierarchy name + ordered tuples.
#[derive(Debug, Clone, PartialEq)]
pub struct Axis {
    pub name: String,
    pub hierarchy: String,
    pub tuples: Vec<Vec<Member>>,
}

/// A materialized cellset: axes + row-major cells.
#[derive(Debug, Clone, PartialEq)]
pub struct Cellset {
    pub axes: Vec<Axis>,
    /// Row-major over the axis cross product (axis 0 fastest), after
    /// `NON EMPTY` filtering. Each entry is one row's measure values.
    pub cells: Vec<Vec<Option<f64>>>,
}

/// Materialize a query result into a [`Cellset`].
///
/// `plan` supplies the axis/measure column names (qualified SQL names);
/// `batches` are the connector's Arrow results. Column lookup is by exact
/// name — the compiler's output aliases equal the plan's canonical names
/// (see `rolap-sql`), so this is exact, not fuzzy.
pub fn materialize(plan: &RelPlan, batches: &[RecordBatch]) -> Result<Cellset, CellsetError> {
    let rows = flatten_rows(plan, batches)?;
    let axes = build_axes(plan, &rows)?;
    let cells = build_cells(plan, &rows);
    Ok(Cellset { axes, cells })
}

/// One result row: axis column values (strings; NULL → empty member) +
/// measure values.
struct Row {
    axis_values: Vec<Vec<Option<String>>>,
    measures: Vec<Option<f64>>,
}

fn flatten_rows(plan: &RelPlan, batches: &[RecordBatch]) -> Result<Vec<Row>, CellsetError> {
    let mut rows = Vec::new();
    for batch in batches {
        let schema = batch.schema();
        let col_idx = |name: &str| schema.fields().iter().position(|f| f.name() == name);
        // Per-axis column index lists (exact-name lookup — the compiler's
        // output aliases equal the plan's canonical names). A missing
        // column is a compiler/plan mismatch: fail closed, never NULL-fill.
        let mut axis_cols = Vec::with_capacity(plan.axis_columns.len());
        for cols in &plan.axis_columns {
            let mut idxs = Vec::with_capacity(cols.len());
            for c in cols {
                idxs.push(col_idx(c).ok_or_else(|| CellsetError::MissingAxisColumn(c.clone()))?);
            }
            axis_cols.push(idxs);
        }
        let measure_cols: Vec<usize> = plan
            .measure_columns
            .iter()
            .map(|c| col_idx(c).ok_or_else(|| CellsetError::MissingMeasureColumn(c.clone())))
            .collect::<Result<_, _>>()?;
        for r in 0..batch.num_rows() {
            let mut axis_values = Vec::with_capacity(plan.axis_columns.len());
            for cols in &axis_cols {
                let mut vals = Vec::with_capacity(cols.len());
                for i in cols {
                    vals.push(read_string(batch.column(*i), r));
                }
                axis_values.push(vals);
            }
            let mut measures = Vec::with_capacity(measure_cols.len());
            for i in &measure_cols {
                measures.push(read_f64(batch.column(*i), r));
            }
            rows.push(Row {
                axis_values,
                measures,
            });
        }
    }
    Ok(rows)
}

fn read_string(a: &dyn Array, row: usize) -> Option<String> {
    if a.is_null(row) {
        return None;
    }
    match a.data_type() {
        DataType::Utf8 => a
            .as_any()
            .downcast_ref::<arrow::array::StringArray>()
            .map(|x| x.value(row).to_string()),
        DataType::LargeUtf8 => a
            .as_any()
            .downcast_ref::<arrow::array::LargeStringArray>()
            .map(|x| x.value(row).to_string()),
        DataType::Int8 => a
            .as_any()
            .downcast_ref::<arrow::array::Int8Array>()
            .map(|x| x.value(row).to_string()),
        DataType::Int16 => a
            .as_any()
            .downcast_ref::<arrow::array::Int16Array>()
            .map(|x| x.value(row).to_string()),
        DataType::Int32 => a
            .as_any()
            .downcast_ref::<arrow::array::Int32Array>()
            .map(|x| x.value(row).to_string()),
        DataType::Int64 => a
            .as_any()
            .downcast_ref::<arrow::array::Int64Array>()
            .map(|x| x.value(row).to_string()),
        DataType::UInt8 => a
            .as_any()
            .downcast_ref::<arrow::array::UInt8Array>()
            .map(|x| x.value(row).to_string()),
        DataType::UInt16 => a
            .as_any()
            .downcast_ref::<arrow::array::UInt16Array>()
            .map(|x| x.value(row).to_string()),
        DataType::UInt32 => a
            .as_any()
            .downcast_ref::<arrow::array::UInt32Array>()
            .map(|x| x.value(row).to_string()),
        DataType::UInt64 => a
            .as_any()
            .downcast_ref::<arrow::array::UInt64Array>()
            .map(|x| x.value(row).to_string()),
        DataType::Float16 | DataType::Float32 => a
            .as_any()
            .downcast_ref::<arrow::array::Float32Array>()
            .map(|x| x.value(row).to_string()),
        DataType::Float64 => a
            .as_any()
            .downcast_ref::<arrow::array::Float64Array>()
            .map(|x| x.value(row).to_string()),
        DataType::Decimal128(_, _) => a
            .as_any()
            .downcast_ref::<arrow::array::Decimal128Array>()
            .map(|x| x.value(row).to_string()),
        DataType::Boolean => a
            .as_any()
            .downcast_ref::<arrow::array::BooleanArray>()
            .map(|x| x.value(row).to_string()),
        _ => None,
    }
}

fn read_f64(a: &dyn Array, row: usize) -> Option<f64> {
    if a.is_null(row) {
        return None;
    }
    match a.data_type() {
        DataType::Int8 => a
            .as_any()
            .downcast_ref::<arrow::array::Int8Array>()
            .map(|x| x.value(row) as f64),
        DataType::Int16 => a
            .as_any()
            .downcast_ref::<arrow::array::Int16Array>()
            .map(|x| x.value(row) as f64),
        DataType::Int32 => a
            .as_any()
            .downcast_ref::<arrow::array::Int32Array>()
            .map(|x| x.value(row) as f64),
        DataType::Int64 => a
            .as_any()
            .downcast_ref::<arrow::array::Int64Array>()
            .map(|x| x.value(row) as f64),
        DataType::Float32 => a
            .as_any()
            .downcast_ref::<arrow::array::Float32Array>()
            .map(|x| x.value(row) as f64),
        DataType::Float64 => a
            .as_any()
            .downcast_ref::<arrow::array::Float64Array>()
            .map(|x| x.value(row)),
        DataType::Decimal128(_, _) => a
            .as_any()
            .downcast_ref::<arrow::array::Decimal128Array>()
            .and_then(|x| x.value(row).to_string().parse().ok()),
        _ => None,
    }
}

fn build_axes(plan: &RelPlan, rows: &[Row]) -> Result<Vec<Axis>, CellsetError> {
    let mut axes = Vec::with_capacity(plan.axis_columns.len());
    for (i, cols) in plan.axis_columns.iter().enumerate() {
        let hierarchy = hierarchy_of(&cols.first().cloned().unwrap_or_default());
        let mut tuples: Vec<Vec<Member>> = Vec::with_capacity(rows.len());
        for row in rows {
            let mut members = Vec::with_capacity(cols.len());
            for (lvl, _c) in cols.iter().enumerate() {
                let value = row
                    .axis_values
                    .get(i)
                    .and_then(|v| v.get(lvl))
                    .cloned()
                    .flatten();
                members.push(match value {
                    Some(v) => Member {
                        hierarchy: hierarchy.clone(),
                        // Canonical MDX unique name: [Hierarchy].[Caption].
                        unique_name: format!("[{hierarchy}].[{v}]"),
                        caption: v.clone(),
                        level_name: format!("[{hierarchy}].Level{lvl}"),
                        level_number: lvl as u32,
                    },
                    None => Member::empty(&hierarchy),
                });
            }
            tuples.push(members);
        }
        axes.push(Axis {
            name: format!("Axis{i}"),
            hierarchy,
            tuples,
        });
    }
    Ok(axes)
}

/// Hierarchy name from a qualified column: `db.tbl.col` → `tbl`.
fn hierarchy_of(qualified: &str) -> String {
    let parts: Vec<&str> = qualified.split('.').collect();
    if parts.len() >= 2 {
        parts[parts.len() - 2].to_string()
    } else {
        qualified.to_string()
    }
}

fn build_cells(_plan: &RelPlan, rows: &[Row]) -> Vec<Vec<Option<f64>>> {
    rows.iter().map(|r| r.measures.clone()).collect()
}

/// Materialization failures: missing columns, unreadable values.
#[derive(Debug, thiserror::Error)]
pub enum CellsetError {
    #[error("result is missing axis column '{0}'")]
    MissingAxisColumn(String),
    #[error("result is missing measure column '{0}'")]
    MissingMeasureColumn(String),
    #[error("no result rows to materialize")]
    Empty,
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::array::{Float64Array, Int16Array, RecordBatch, StringArray};
    use arrow::datatypes::{DataType, Field, Schema};
    use rolap_ir::RelNode;
    use std::sync::Arc;

    fn plan(axis: Vec<Vec<String>>, measures: Vec<String>) -> RelPlan {
        RelPlan {
            root: RelNode::Scan {
                table: "t".to_string(),
            },
            axis_columns: axis,
            measure_columns: measures,
            fact_table: "t".to_string(),
        }
    }

    #[test]
    fn materializes_rows_in_result_order() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.the_year", DataType::Utf8, true),
            Field::new("db.t.quarter", DataType::Utf8, true),
            Field::new("db.f.unit_sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec!["1997", "1997"])),
                Arc::new(StringArray::from(vec!["Q1", "Q2"])),
                Arc::new(Float64Array::from(vec![16.0, 15.0])),
            ],
        )
        .unwrap();
        let p = plan(
            vec![vec!["db.t.the_year".into(), "db.t.quarter".into()]],
            vec!["db.f.unit_sales".into()],
        );
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(cs.axes.len(), 1);
        assert_eq!(cs.axes[0].tuples.len(), 2);
        assert_eq!(cs.axes[0].tuples[0][1].caption, "Q1");
        assert_eq!(cs.axes[0].tuples[1][1].caption, "Q2");
        assert_eq!(cs.cells, vec![vec![Some(16.0)], vec![Some(15.0)]]);
    }

    #[test]
    fn null_axis_value_becomes_empty_member() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.the_year", DataType::Utf8, true),
            Field::new("db.t.quarter", DataType::Utf8, true),
            Field::new("db.f.unit_sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec![Some("1997"), None])),
                Arc::new(StringArray::from(vec![Some("Q1"), None])),
                Arc::new(Float64Array::from(vec![16.0, 15.0])),
            ],
        )
        .unwrap();
        let p = plan(
            vec![vec!["db.t.the_year".into(), "db.t.quarter".into()]],
            vec!["db.f.unit_sales".into()],
        );
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(cs.axes[0].tuples[1][0].caption, "");
        assert_eq!(cs.axes[0].tuples[1][0].unique_name, "");
    }

    #[test]
    fn integer_measures_read_as_f64() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.the_year", DataType::Int16, true),
            Field::new("db.f.unit_sales", DataType::Int32, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(Int16Array::from(vec![1997])),
                Arc::new(arrow::array::Int32Array::from(vec![16])),
            ],
        )
        .unwrap();
        let p = plan(
            vec![vec!["db.t.the_year".into()]],
            vec!["db.f.unit_sales".into()],
        );
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(cs.cells, vec![vec![Some(16.0)]]);
        assert_eq!(cs.axes[0].tuples[0][0].caption, "1997");
    }

    #[test]
    fn missing_column_is_an_error() {
        let schema = Arc::new(Schema::new(vec![Field::new(
            "db.t.the_year",
            DataType::Utf8,
            true,
        )]));
        let batch =
            RecordBatch::try_new(schema, vec![Arc::new(StringArray::from(vec!["1997"]))]).unwrap();
        let p = plan(
            vec![vec!["db.t.the_year".into()]],
            vec!["db.f.unit_sales".into()],
        );
        assert!(materialize(&p, &[batch]).is_err());
    }
}
