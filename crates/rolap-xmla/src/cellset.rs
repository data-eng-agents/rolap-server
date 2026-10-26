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

use rolap_ir::{RelNode, RelPlan};

/// One axis member as it appears in a tuple.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub hierarchy: String,
    pub unique_name: String,
    pub caption: String,
    pub level_name: String,
    pub level_number: u32,
    /// eMondrian's expand/collapse hint. Excel reads it for pivot UI state
    /// only, never for values, so 0 is a safe default until the child-count
    /// rule is pinned (docs/PHASE3-T4-MDXDATASET-PARITY.md item 4).
    pub display_info: u32,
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
            display_info: 0,
        }
    }
}

/// Build the one member eMondrian emits for a hierarchy's columns in a row.
///
/// `path` is that hierarchy's level values for the row (skipping UNION-padded
/// NULLs, exactly as eMondrian renders a truncated path), `level` the MDX
/// level name the deepest populated column implements. `[Time]` +
/// `["1997", "Q1"]` + `Quarter` becomes `UName [Time].[1997].[Q1]`,
/// `Caption Q1`, `LName [Time].[Quarter]` and `LNum 2`.
fn member_from_path(hierarchy: &str, path: &[String], level: Option<&str>) -> Member {
    if path.is_empty() {
        // Union-padded row: the (All)-style subtotal label is a client concern.
        return Member::empty(hierarchy);
    }
    let hier = bracketed(hierarchy);
    let unique_name = format!("{}.[{}]", hier, path.join("].["));
    // The path length is the level the member sits at, so a padded row keeps
    // the shallower level rather than the column count.
    let level_number = path.len() as u32;
    Member {
        hierarchy: hier.clone(),
        unique_name,
        caption: path.last().cloned().unwrap_or_default(),
        level_name: match level {
            Some(l) => format!("{}.[{}]", hier, l),
            None => format!("{}.Level{}", hier, level_number.saturating_sub(1)),
        },
        level_number,
        display_info: 0,
    }
}

/// `[Hierarchy]`, from either `[Hierarchy]` or a bare `Hierarchy`.
fn bracketed(name: &str) -> String {
    if name.starts_with('[') && name.ends_with(']') {
        name.to_string()
    } else {
        format!("[{name}]")
    }
}

/// One axis: the hierarchies it spans + ordered tuples.
///
/// A plain axis (`{[Time].[1997].Children} ON ROWS`) spans one hierarchy, but
/// a crossjoin axis spans one per crossjoined set
/// (`CrossJoin({[Product].Members}, {[Time].Members})` → `[Product]` and
/// `[Time]`). eMondrian emits one `<HierarchyInfo>` per hierarchy, so this is
/// a list rather than the single name the pre-T4e shape assumed.
#[derive(Debug, Clone, PartialEq)]
pub struct Axis {
    pub name: String,
    pub hierarchies: Vec<String>,
    pub tuples: Vec<Vec<Member>>,
}

/// A materialized cellset: axes + row-major cells.
#[derive(Debug, Clone, PartialEq)]
pub struct Cellset {
    /// Cube name for MDDataSet `CubeName` (was hardcoded `Sales`).
    pub cube_name: String,
    pub axes: Vec<Axis>,
    /// Row-major over the axis cross product (axis 0 fastest), after
    /// `NON EMPTY` filtering. Each entry is one row's measure values.
    pub cells: Vec<Vec<Option<f64>>>,
    /// Parallel to each cell's measure values: the measure's Excel number
    /// format (`#,###`, `#,###.00`), or `None` for a calculated member.
    pub measure_formats: Vec<Option<String>>,
}

/// Materialize a query result into a [`Cellset`].
///
/// `plan` supplies the axis/measure column names (qualified SQL names);
/// `batches` are the connector's Arrow results. Column lookup is by exact
/// name — the compiler's output aliases equal the plan's canonical names
/// (see `rolap-sql`), so this is exact, not fuzzy.
pub fn materialize(plan: &RelPlan, batches: &[RecordBatch]) -> Result<Cellset, CellsetError> {
    let mut rows = flatten_rows(plan, batches)?;
    // Sort by axis values (axis0 first) so axis0 varies fastest — the
    // row-major cell ordinal layout depends on this. NULLs sort first
    // (matching SQL ASC behavior).
    //
    // Unless the plan orders its own rows: a top-level `Sort` becomes the
    // query's `ORDER BY`, and that order *is* the axis order (`TopCount`,
    // `Order(...)`). Re-sorting by axis values would silently undo it — a
    // TopCount would come back in member order with the right members.
    if !plan_orders_rows(plan) {
        rows.sort_by(|a, b| {
            let a_key: Vec<&Option<String>> = a.axis_values.iter().flatten().collect();
            let b_key: Vec<&Option<String>> = b.axis_values.iter().flatten().collect();
            a_key.cmp(&b_key)
        });
    }
    let axes = build_axes(plan, &rows)?;
    let cells = build_cells(plan, &rows);
    Ok(Cellset {
        cube_name: plan.cube_name.clone(),
        axes,
        cells,
        measure_formats: plan.measure_formats.clone(),
    })
}

/// Does the plan order its own rows? `rolap-sql::compile_top` folds a
/// top-level `Sort` (and the `Limit` around it) into `ORDER BY`/`LIMIT`.
fn plan_orders_rows(plan: &RelPlan) -> bool {
    let mut node = &plan.root;
    loop {
        match node {
            RelNode::Sort { .. } => return true,
            RelNode::Limit { source, .. } => node = source,
            _ => return false,
        }
    }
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
        // clickhouse-arrow returns ClickHouse `String` columns as Arrow
        // `Binary` by default (not `Utf8`) — see ADR-0010 context and the
        // driver's "Utf8 -> Binary" normalization. Without these arms every
        // string dimension member reads as NULL (empty Caption/UName).
        DataType::Binary => a
            .as_any()
            .downcast_ref::<arrow::array::BinaryArray>()
            .map(|x| String::from_utf8_lossy(x.value(row)).to_string()),
        DataType::LargeBinary => a
            .as_any()
            .downcast_ref::<arrow::array::LargeBinaryArray>()
            .map(|x| String::from_utf8_lossy(x.value(row)).to_string()),
        DataType::Utf8View => a
            .as_any()
            .downcast_ref::<arrow::array::StringViewArray>()
            .map(|x| x.value(row).to_string()),
        DataType::BinaryView => a
            .as_any()
            .downcast_ref::<arrow::array::BinaryViewArray>()
            .map(|x| String::from_utf8_lossy(x.value(row)).to_string()),
        DataType::Dictionary(_, _) => read_dict_string(a, row),
        _ => None,
    }
}

/// Dictionary-encoded strings (ClickHouse `Enum`/`LowCardinality` round-trip
/// as Arrow `Dictionary` through clickhouse-arrow).
fn read_dict_string(a: &dyn Array, row: usize) -> Option<String> {
    use arrow::array::DictionaryArray;
    use arrow::datatypes::{
        Int16Type, Int32Type, Int64Type, Int8Type, UInt16Type, UInt32Type, UInt64Type, UInt8Type,
    };
    macro_rules! try_key {
        ($K:ty) => {
            if let Some(d) = a.as_any().downcast_ref::<DictionaryArray<$K>>() {
                if d.is_null(row) {
                    return None;
                }
                let key = d.keys().value(row) as usize;
                let values = d.values();
                if key >= values.len() {
                    return None;
                }
                return read_string(values.as_ref(), key);
            }
        };
    }
    try_key!(Int8Type);
    try_key!(Int16Type);
    try_key!(Int32Type);
    try_key!(Int64Type);
    try_key!(UInt8Type);
    try_key!(UInt16Type);
    try_key!(UInt32Type);
    try_key!(UInt64Type);
    None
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
        DataType::Decimal128(_, scale) => {
            let scale = *scale as i32;
            let divisor = 10f64.powi(scale);
            a.as_any()
                .downcast_ref::<arrow::array::Decimal128Array>()
                .and_then(|x| x.value(row).to_string().parse::<f64>().ok())
                .map(|v| v / divisor)
        }
        _ => None,
    }
}

fn build_axes(plan: &RelPlan, rows: &[Row]) -> Result<Vec<Axis>, CellsetError> {
    let mut axes = Vec::with_capacity(plan.axis_columns.len());
    for (i, cols) in plan.axis_columns.iter().enumerate() {
        let hierarchy = plan.axis_hierarchies.get(i).cloned().unwrap_or_default();
        // Per-column MDX identity; absent when a caller builds a plan by
        // hand (tests) or the plan predates the metadata.
        let meta = plan
            .axis_column_meta
            .get(i)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        // One `<HierarchyInfo>` per hierarchy on the axis, in tuple order.
        // A crossjoin contributes several; dedup keeps a hierarchy's
        // contiguous level columns from declaring it twice.
        let mut hierarchies: Vec<String> = Vec::new();
        for m in meta {
            if !hierarchies.contains(&m.hierarchy) {
                hierarchies.push(m.hierarchy.clone());
            }
        }
        if hierarchies.is_empty() {
            // Measures axes (and hand-built plans) carry it per axis.
            hierarchies.push(hierarchy.clone());
        }
        // Measures axes carry no group columns (measures contribute output
        // columns, not grouping — see lower.rs `expand_set` Explicit). They
        // still need one tuple per measure or the axis renders empty
        // (eMondrian emits `[Measures].[Unit Sales]` members here).
        if cols.is_empty() {
            // lower.rs reports the measures hierarchy bracketed
            // ("[Measures]"); member names need it bare.
            let bare = hierarchy.trim_start_matches('[').trim_end_matches(']');
            let tuples = plan
                .measure_columns
                .iter()
                .map(|alias| {
                    vec![Member {
                        hierarchy: hierarchy.clone(),
                        unique_name: format!("[{bare}].[{alias}]"),
                        caption: alias.clone(),
                        level_name: format!("[{bare}].[MeasuresLevel]"),
                        level_number: 0,
                        display_info: 0,
                    }]
                })
                .collect();
            axes.push(Axis {
                name: format!("Axis{i}"),
                hierarchies,
                tuples,
            });
            continue;
        }
        let mut tuples: Vec<Vec<Member>> = Vec::with_capacity(rows.len());
        for row in rows {
            // One member per hierarchy: the columns of a hierarchy are
            // contiguous (lower.rs appends level columns per dimension in
            // order), so consecutive runs of the same hierarchy collapse
            // into one member carrying the whole path — eMondrian's shape.
            let mut members: Vec<Member> = Vec::new();
            let mut path: Vec<String> = Vec::new();
            let mut current: Option<String> = None;
            let mut level: Option<String> = None;
            for lvl in 0..cols.len() {
                let col_meta = meta.get(lvl);
                let hier = col_meta
                    .map(|m| m.hierarchy.clone())
                    .unwrap_or_else(|| hierarchy.clone());
                if current.as_deref() != Some(hier.as_str()) {
                    if let Some(prev) = current.take() {
                        members.push(member_from_path(&prev, &path, level.as_deref()));
                    }
                    path.clear();
                    level = None;
                    current = Some(hier);
                }
                let value = row
                    .axis_values
                    .get(i)
                    .and_then(|v| v.get(lvl))
                    .cloned()
                    .flatten();
                if let Some(v) = value {
                    path.push(v);
                    // Only a populated column extends the member's level; a
                    // union-padded NULL leaves the path at its true depth.
                    if let Some(m) = col_meta {
                        level = Some(m.level_name.clone());
                    }
                }
            }
            if let Some(prev) = current.take() {
                members.push(member_from_path(&prev, &path, level.as_deref()));
            }
            // Deduplicate consecutive tuples (rows are sorted, so identical
            // tuples are adjacent). Each axis lists each distinct tuple once.
            if tuples.last() != Some(&members) {
                tuples.push(members);
            }
        }
        axes.push(Axis {
            name: format!("Axis{i}"),
            hierarchies,
            tuples,
        });
    }
    Ok(axes)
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
            cube_name: "Sales".to_string(),
            axis_columns: axis.clone(),
            axis_column_meta: axis
                .iter()
                .map(|cols| {
                    cols.iter()
                        .map(|c| rolap_ir::AxisColumnMeta {
                            hierarchy: c.rsplit('.').nth(1).unwrap_or("t").to_string(),
                            level_name: c.rsplit('.').next().unwrap_or(c).to_string(),
                        })
                        .collect()
                })
                .collect(),
            axis_hierarchies: vec!["t".to_string()],
            measure_formats: vec![None; measures.len()],
            measure_columns: measures,
            fact_table: "t".to_string(),
        }
    }

    #[test]
    fn one_member_per_hierarchy_carries_the_full_path() {
        // eMondrian emits ONE member per hierarchy per tuple, with the whole
        // path ([Time].[1997].[Q1]), not one member per level column. This is
        // the shape Excel's pivot cache reads for row/column labels.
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
        let mut p = plan(
            vec![vec!["db.t.the_year".into(), "db.t.quarter".into()]],
            vec!["db.f.unit_sales".into()],
        );
        // As lower.rs now reports it: hierarchy Time, levels Year then Quarter.
        p.axis_column_meta = vec![vec![
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Time]".to_string(),
                level_name: "Year".to_string(),
            },
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Time]".to_string(),
                level_name: "Quarter".to_string(),
            },
        ]];
        p.axis_hierarchies = vec!["[Time]".to_string()];
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(cs.axes.len(), 1);
        let tuple0 = &cs.axes[0].tuples[0];
        assert_eq!(tuple0.len(), 1, "one member per hierarchy, not per level");
        let m = &tuple0[0];
        assert_eq!(m.hierarchy, "[Time]");
        assert_eq!(m.unique_name, "[Time].[1997].[Q1]");
        assert_eq!(m.caption, "Q1");
        assert_eq!(m.level_name, "[Time].[Quarter]");
        assert_eq!(m.level_number, 2);
        // Cells still follow the row order.
        assert_eq!(cs.cells, vec![vec![Some(16.0)], vec![Some(15.0)]]);
    }

    #[test]
    fn multiple_hierarchies_stay_separate_members() {
        // CrossJoin keeps product and time as sibling members in one tuple.
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.the_year", DataType::Utf8, true),
            Field::new("db.t.quarter", DataType::Utf8, true),
            Field::new("db.p.product_family", DataType::Utf8, true),
            Field::new("db.f.unit_sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec!["1997"])),
                Arc::new(StringArray::from(vec!["Q1"])),
                Arc::new(StringArray::from(vec!["Drink"])),
                Arc::new(Float64Array::from(vec![16.0])),
            ],
        )
        .unwrap();
        let mut p = plan(
            vec![vec![
                "db.t.the_year".into(),
                "db.t.quarter".into(),
                "db.p.product_family".into(),
            ]],
            vec!["db.f.unit_sales".into()],
        );
        p.axis_column_meta = vec![vec![
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Time]".to_string(),
                level_name: "Year".to_string(),
            },
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Time]".to_string(),
                level_name: "Quarter".to_string(),
            },
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Product]".to_string(),
                level_name: "Product Family".to_string(),
            },
        ]];
        let cs = materialize(&p, &[batch]).unwrap();
        let tuple = &cs.axes[0].tuples[0];
        assert_eq!(tuple.len(), 2, "two hierarchies → two members");
        assert_eq!(tuple[0].unique_name, "[Time].[1997].[Q1]");
        assert_eq!(tuple[1].unique_name, "[Product].[Drink]");
        assert_eq!(tuple[1].level_name, "[Product].[Product Family]");
        assert_eq!(tuple[1].level_number, 1);
        // The axis itself has to name both, in tuple order — MDDataSet
        // declares one `<HierarchyInfo>` per hierarchy on an axis, and a
        // one-name-per-axis shape mislabels the crossjoined columns.
        assert_eq!(
            cs.axes[0].hierarchies,
            vec!["[Time]".to_string(), "[Product]".to_string()]
        );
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
        let mut p = plan(
            vec![vec!["db.t.the_year".into(), "db.t.quarter".into()]],
            vec!["db.f.unit_sales".into()],
        );
        // Year then Quarter, one hierarchy.
        p.axis_column_meta = vec![vec![
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Time]".to_string(),
                level_name: "Year".to_string(),
            },
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Time]".to_string(),
                level_name: "Quarter".to_string(),
            },
        ]];
        p.axis_hierarchies = vec!["[Time]".to_string()];
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(cs.axes.len(), 1);
        assert_eq!(cs.axes[0].tuples.len(), 2);
        assert_eq!(cs.axes[0].tuples[0][0].caption, "Q1");
        assert_eq!(cs.axes[0].tuples[1][0].caption, "Q2");
        assert_eq!(cs.axes[0].tuples[0][0].unique_name, "[Time].[1997].[Q1]");
        assert_eq!(cs.cells, vec![vec![Some(16.0)], vec![Some(15.0)]]);
    }

    #[test]
    fn an_ordered_plan_keeps_the_query_order_instead_of_re_sorting() {
        // `TopCount(..., 2, [Measures].[Store Sales])` lowers to
        // Limit → Sort(Store Sales DESC) → Aggregate, and rolap-sql turns
        // that into ORDER BY ... DESC LIMIT 2. Re-sorting the rows by axis
        // values here would hand back the *alphabetical* members with the
        // right measures — a TopCount that is not a top anything.
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.p.product_name", DataType::Utf8, true),
            Field::new("db.f.store_sales", DataType::Float64, true),
        ]));
        // Rows arrive in ORDER BY store_sales DESC order.
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec!["TV", "Berries"])),
                Arc::new(Float64Array::from(vec![1499.97, 49.9])),
            ],
        )
        .unwrap();
        let mut p = plan(
            vec![vec!["db.p.product_name".into()]],
            vec!["db.f.store_sales".into()],
        );
        p.root = RelNode::Limit {
            n: 2,
            source: Box::new(RelNode::Sort {
                source: Box::new(p.root.clone()),
                keys: vec![("Store Sales".to_string(), rolap_ir::SortDir::Desc)],
            }),
        };
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(
            cs.axes[0]
                .tuples
                .iter()
                .map(|t| t[0].caption.as_str())
                .collect::<Vec<_>>(),
            vec!["TV", "Berries"],
            "the query's ORDER BY must survive materialization"
        );
        assert_eq!(cs.cells, vec![vec![Some(1499.97)], vec![Some(49.9)]]);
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
                Arc::new(StringArray::from(vec!["1997", "1997"])),
                Arc::new(StringArray::from(vec![None, Some("Q1")])),
                Arc::new(Float64Array::from(vec![15.0, 16.0])),
            ],
        )
        .unwrap();
        let mut p = plan(
            vec![vec!["db.t.the_year".into(), "db.t.quarter".into()]],
            vec!["db.f.unit_sales".into()],
        );
        p.axis_column_meta = vec![vec![
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Time]".to_string(),
                level_name: "Year".to_string(),
            },
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Time]".to_string(),
                level_name: "Quarter".to_string(),
            },
        ]];
        p.axis_hierarchies = vec!["[Time]".to_string()];
        let cs = materialize(&p, &[batch]).unwrap();
        // A NULL sorts before a value, so the year-only (union-padded
        // subtotal) row comes first: the path truncates at the level it
        // actually reaches instead of guessing the quarter level.
        assert_eq!(cs.axes[0].tuples[0][0].caption, "1997");
        assert_eq!(cs.axes[0].tuples[0][0].unique_name, "[Time].[1997]");
        assert_eq!(cs.axes[0].tuples[0][0].level_number, 1);
        assert_eq!(cs.axes[0].tuples[0][0].level_name, "[Time].[Year]");
        // The next row has the whole path and the deepest level.
        assert_eq!(cs.axes[0].tuples[1][0].caption, "Q1");
        assert_eq!(cs.axes[0].tuples[1][0].unique_name, "[Time].[1997].[Q1]");
        assert_eq!(cs.axes[0].tuples[1][0].level_number, 2);
        assert_eq!(cs.axes[0].tuples[1][0].level_name, "[Time].[Quarter]");
    }

    #[test]
    fn decimal_measure_respects_scale() {
        use arrow::array::Decimal128Array;
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.the_year", DataType::Utf8, true),
            Field::new("db.f.unit_sales", DataType::Decimal128(38, 2), true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec!["1997"])),
                Arc::new(
                    Decimal128Array::from(vec![1600])
                        .with_precision_and_scale(38, 2)
                        .unwrap(),
                ),
            ],
        )
        .unwrap();
        let p = plan(
            vec![vec!["db.t.the_year".into()]],
            vec!["db.f.unit_sales".into()],
        );
        let cs = materialize(&p, &[batch]).unwrap();
        // Raw 1600 at scale 2 = 16.00, not 1600.
        assert_eq!(cs.cells, vec![vec![Some(16.0)]]);
    }

    #[test]
    fn two_axes_deduplicate_tuples() {
        // 1 measure × 2 quarters: Axis0 should have 1 tuple, Axis1 should
        // have 2. Rows arrive unsorted (Q2 before Q1).
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.the_year", DataType::Utf8, true),
            Field::new("db.t.quarter", DataType::Utf8, true),
            Field::new("db.f.unit_sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec!["1997", "1997"])),
                Arc::new(StringArray::from(vec!["Q2", "Q1"])),
                Arc::new(Float64Array::from(vec![15.0, 16.0])),
            ],
        )
        .unwrap();
        let p = plan(
            vec![vec!["db.t.the_year".into()], vec!["db.t.quarter".into()]],
            vec!["db.f.unit_sales".into()],
        );
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(cs.axes.len(), 2);
        assert_eq!(
            cs.axes[0].tuples.len(),
            1,
            "Axis0 should deduplicate to 1 tuple"
        );
        assert_eq!(cs.axes[1].tuples.len(), 2, "Axis1 should have 2 tuples");
        // Sorted: Q1 before Q2.
        assert_eq!(cs.axes[1].tuples[0][0].caption, "Q1");
        assert_eq!(cs.axes[1].tuples[1][0].caption, "Q2");
        // Cells follow sorted row order.
        assert_eq!(cs.cells, vec![vec![Some(16.0)], vec![Some(15.0)]]);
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
    fn binary_string_columns_read_as_members() {
        // clickhouse-arrow returns ClickHouse `String` as Arrow `Binary`
        // by default. Without the Binary arms every string dimension
        // member reads as NULL (empty Caption/UName).
        use arrow::array::BinaryArray;
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.quarter", DataType::Binary, true),
            Field::new("db.f.unit_sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(BinaryArray::from_opt_vec(vec![
                    Some(b"Q1".as_slice()),
                    Some(b"Q2".as_slice()),
                ])),
                Arc::new(Float64Array::from(vec![16.0, 15.0])),
            ],
        )
        .unwrap();
        let p = plan(
            vec![vec!["db.t.quarter".into()]],
            vec!["db.f.unit_sales".into()],
        );
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(cs.axes[0].tuples.len(), 2);
        assert_eq!(cs.axes[0].tuples[0][0].caption, "Q1");
        assert_eq!(cs.axes[0].tuples[1][0].caption, "Q2");
        assert_eq!(
            cs.axes[0].tuples[0][0].unique_name, "[t].[Q1]",
            "unique name derives from hierarchy + caption"
        );
    }

    #[test]
    fn measures_axis_synthesizes_one_tuple_per_measure() {
        // Axis0 (measures) has no group columns; it must still emit one
        // member tuple per measure instead of a single empty tuple.
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.quarter", DataType::Utf8, true),
            Field::new("Unit Sales", DataType::Float64, true),
            Field::new("Store Sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec!["Q1", "Q2"])),
                Arc::new(Float64Array::from(vec![16.0, 15.0])),
                Arc::new(Float64Array::from(vec![29.0, 27.0])),
            ],
        )
        .unwrap();
        let mut p = plan(
            vec![vec![], vec!["db.t.quarter".into()]],
            vec!["Unit Sales".into(), "Store Sales".into()],
        );
        p.axis_hierarchies = vec!["[Measures]".to_string(), "t".to_string()];
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(cs.axes.len(), 2);
        assert_eq!(cs.axes[0].tuples.len(), 2, "one tuple per measure");
        assert_eq!(cs.axes[0].tuples[0][0].caption, "Unit Sales");
        assert_eq!(
            cs.axes[0].tuples[0][0].unique_name,
            "[Measures].[Unit Sales]"
        );
        assert_eq!(cs.axes[0].tuples[1][0].caption, "Store Sales");
        assert_eq!(cs.axes[1].tuples.len(), 2);
        assert_eq!(cs.axes[1].tuples[0][0].caption, "Q1");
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
