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
//! - Union (subtotal) branches pad missing *lower-level* columns with NULL;
//!   the member keeps the shallower path it actually reaches. A whole
//!   hierarchy with no value on a row is that hierarchy's `(All)` member —
//!   never a blank one, because a blank tuple member is a NULL in the
//!   non-nullable `LEVEL_UNIQUE_NAME` store column and MSOLAP rejects the
//!   whole cellset ("the schema of the store declared that a column never
//!   contain null values, but a null value was specified").

use std::collections::HashMap;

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
    /// `PARENT_UNIQUE_NAME` when the client asked for it on this axis and the
    /// member has a parent. `None` for the `(All)` member (it has none) and
    /// for an axis that did not request the property.
    pub parent_unique_name: Option<String>,
}

impl Member {
    /// A blank member — never produced by [`member_from_path`]; kept for the
    /// encoder (a client can ask for a member the answer legitimately omits,
    /// e.g. a property on the `(All)` member).
    ///
    /// The hierarchy is bracketed here because a tuple member is matched to
    /// `HierarchyInfo` by this attribute: an unbracketed `Time` does not bind
    /// to `HierarchyInfo name="[Time]"`, and MSOLAP then reads the member as
    /// null just as it would an empty `UName`.
    pub fn empty(hierarchy: &str) -> Self {
        Self {
            hierarchy: bracketed(hierarchy),
            unique_name: String::new(),
            caption: String::new(),
            level_name: String::new(),
            level_number: 0,
            display_info: 0,
            parent_unique_name: None,
        }
    }

    /// The `(All)` member of `dimension` (`[Product].[All Products]`).
    ///
    /// A row whose path for this hierarchy is empty *because the set groups
    /// nothing on it* is the dimension's `(All)` member, not a blank label:
    /// `DrilldownLevel({[Product].[All Products]})` returns the parent tuple
    /// first and its children after, and Excel reads the first tuple as the
    /// hierarchy's root.
    pub fn all(dimension: &str) -> Self {
        let hier = bracketed(dimension);
        let caption = rolap_semantic::all_member_caption(dimension);
        Self {
            hierarchy: hier.clone(),
            unique_name: format!("{hier}.[{caption}]"),
            caption,
            level_name: format!("{hier}.[(All)]"),
            level_number: 0,
            display_info: 0,
            parent_unique_name: None,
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
///
/// An **empty** path is the hierarchy's `(All)` member, on any axis: a row
/// that groups nothing on a hierarchy is its root, so
/// `CrossJoin(DrilldownLevel(Product), DrilldownLevel(Time))` emits both
/// `[Product].[All Products]` and `[Time].[All Times]` (the eMondrian oracle
/// does exactly that). Emitting a blank member instead — which is what
/// happened whenever a *second* hierarchy joined the axis — put an empty
/// string in `LEVEL_UNIQUE_NAME`/`MEMBER_UNIQUE_NAME`, both declared
/// non-nullable, and MSOLAP dropped the connection with "a column never
/// contain null values, but a null value was specified".
fn member_from_path(hierarchy: &str, path: &[String], level: Option<&str>) -> Member {
    if path.is_empty() {
        return Member::all(hierarchy.trim_matches(|c| c == '[' || c == ']'));
    }
    let hier = bracketed(hierarchy);
    let unique_name = format!("{}.[{}]", hier, path.join("].["));
    // The path length is the level the member sits at, so a padded row keeps
    // the shallower level rather than the column count.
    let level_number = path.len() as u32;
    // A member's parent is the same path one level shorter. A top-level
    // member's parent is the hierarchy's `(All)` member — eMondrian emits
    // `PARENT_UNIQUE_NAME [Product].[All Products]` on every level-1 member
    // (verified against the 2026-11-07 oracle capture). The `(All)` member
    // itself carries no parent and is emitted without the element.
    let parent_unique_name = if path.len() > 1 {
        Some(format!("{}.[{}]", hier, path[..path.len() - 1].join("].[")))
    } else {
        let dimension = hierarchy.trim_matches(|c| c == '[' || c == ']');
        Some(format!(
            "{hier}.[{}]",
            rolap_semantic::all_member_caption(dimension)
        ))
    };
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
        parent_unique_name,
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
    /// `DIMENSION PROPERTIES` the client asked for on this axis (upper case,
    /// as sent). The MDDataSet encoder emits exactly these per member.
    pub properties: Vec<String>,
}

/// One cell of the dense cell space.
///
/// A cell is addressed by its ordinal only: the ordinal is the mixed-radix
/// index over the axis tuples (axis 0 fastest), so the cell carries the value
/// and the measure it came from — the measure index is what selects the
/// number format, and it is not always 0 (a two-measure axis has one measure
/// per tuple).
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// `None` = empty cell (no `<Value>` in the MDDataSet).
    pub value: Option<f64>,
    /// Index into [`Cellset::measure_formats`].
    pub measure: usize,
}

/// A materialized cellset: axes + dense cells.
#[derive(Debug, Clone, PartialEq)]
pub struct Cellset {
    /// Cube name for MDDataSet `CubeName` (was hardcoded `Sales`).
    pub cube_name: String,
    pub axes: Vec<Axis>,
    /// Dense cells in ordinal order: axis 0 varies fastest, then axis 1, …
    /// (the MDDataSet `CellOrdinal` contract). Every tuple combination has an
    /// entry; a combination the query did not return is an empty cell, so the
    /// ordinal of a later cell never shifts.
    pub cells: Vec<Cell>,
    /// The `WHERE` clause as the SlicerAxis, when the client sent one.
    pub slicer: Option<Axis>,
    /// Parallel to each cell's measure values: the measure's Excel number
    /// format (`#,###`, `#,###.00`), or `None` for a calculated member.
    pub measure_formats: Vec<Option<String>>,
    /// `CELL PROPERTIES` the client asked for, as sent. Empty means Mondrian's
    /// own default (`VALUE`, `FORMATTED_VALUE`) — see `mddataset` for why the
    /// requested list is what gets declared.
    pub cell_properties: Vec<String>,
}

/// Materialize a query result into a [`Cellset`].
///
/// `plan` supplies the axis/measure column names (qualified SQL names);
/// `batches` are the connector's Arrow results. Column lookup is by exact
/// name — the compiler's output aliases equal the plan's canonical names
/// (see `rolap-sql`), so this is exact, not fuzzy.
pub fn materialize(plan: &RelPlan, batches: &[RecordBatch]) -> Result<Cellset, CellsetError> {
    let mut rows = flatten_rows(plan, batches)?;
    // Sort so each axis's tuples come out in the order the MDX names them.
    // Cell ordinals do NOT depend on this order — they are computed from the
    // tuple indexes below — but tuple order does, and it is what the client
    // renders. `row_sort_key` explains why this is a *structural* key
    // (branches first, then members, per hierarchy) rather than a sort over
    // the column values: a union of sets at two levels has the year's row
    // last, and a crossjoin of drilled hierarchies nests the last hierarchy
    // fastest.
    if !plan_orders_rows(plan) {
        rows.sort_by_cached_key(|row| row_sort_key(plan, row));
    }
    let axes = build_axes(plan, &rows)?;
    let cells = build_cells(plan, &rows, &axes);
    let slicer = build_slicer(plan);
    Ok(Cellset {
        cube_name: plan.cube_name.clone(),
        axes: axes.into_iter().map(|b| b.axis).collect(),
        cells,
        slicer,
        measure_formats: plan.measure_formats.clone(),
        cell_properties: plan.cell_properties.clone(),
    })
}

/// A row's sort key: how each hierarchy on each axis is ordered, in tuple
/// order.
///
/// Per hierarchy the key is (branch index, that hierarchy's column values):
/// the branches in MDX order, then the members inside a branch. Concatenating
/// the hierarchies' keys with the **last hierarchy varying fastest** gives
/// eMondrian's tuple order:
///
/// - `{[Time].[1997].Children, [Time].[1997]}` — one hierarchy, two branches
///   (quarters, then the year): the year's row is the axis's **last** tuple.
/// - `CrossJoin(DrilldownLevel(Product), DrilldownLevel(Time))` — the product
///   hierarchy's members (`(All)`, then the families) each carrying every time
///   member (`(All)`, then the years): for each product, every time.
///
/// Sorting on the raw column values instead cannot express either: NULLs sort
/// first, which puts a branch's parent before its own children, and sorting on
/// the axis's whole branch list groups the axis by branch instead of nesting.
fn row_sort_key(plan: &RelPlan, row: &Row) -> Vec<(usize, Vec<String>)> {
    let mut key = Vec::new();
    for (axis, columns) in plan.axis_columns.iter().enumerate() {
        let values = row.axis_values.get(axis).cloned().unwrap_or_default();
        let branches = plan
            .axis_branch_columns
            .get(axis)
            .cloned()
            .unwrap_or_default();
        // The axis's columns, grouped into hierarchies in column order. A
        // hierarchy's columns are contiguous (lower.rs emits them that way),
        // and a tuple carries one member per hierarchy.
        let mut segments: Vec<Vec<usize>> = Vec::new();
        for idx in 0..columns.len() {
            let hierarchy = plan
                .axis_column_meta
                .get(axis)
                .and_then(|m| m.get(idx))
                .map(|m| m.hierarchy.clone())
                .unwrap_or_default();
            let split = match segments.last_mut() {
                Some(last) => {
                    let prev = plan
                        .axis_column_meta
                        .get(axis)
                        .and_then(|m| m.get(last[0]))
                        .map(|m| m.hierarchy.clone())
                        .unwrap_or_default();
                    prev != hierarchy
                }
                None => true,
            };
            if split {
                segments.push(vec![idx]);
            } else {
                segments.last_mut().expect("just pushed").push(idx);
            }
        }
        for segment in &segments {
            let names: Vec<&String> = segment.iter().map(|i| &columns[*i]).collect();
            // This hierarchy's branches, in the order the axis lists them.
            let mut signatures: Vec<Vec<String>> = Vec::new();
            for b in &branches {
                let restricted: Vec<String> = names
                    .iter()
                    .filter(|c| b.contains(*c))
                    .map(|c| (*c).clone())
                    .collect();
                if !signatures.contains(&restricted) {
                    signatures.push(restricted);
                }
            }
            if signatures.is_empty() {
                signatures.push(Vec::new());
            }
            let owned: Vec<String> = names.iter().map(|c| (*c).clone()).collect();
            let present: Vec<String> = segment
                .iter()
                .map(|i| values.get(*i).cloned().flatten().unwrap_or_default())
                .collect();
            let index = signatures
                .iter()
                .position(|signature| {
                    owned.iter().zip(present.iter()).all(|(name, value)| {
                        let groups = signature.iter().any(|s| s == name);
                        // A grouped column is present; anything else is NULL.
                        (groups && !value.is_empty()) || (!groups && value.is_empty())
                    })
                })
                .unwrap_or(0);
            key.push((index, present));
        }
    }
    key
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
        DataType::Date32 | DataType::Date64 | DataType::Timestamp(_, _) => {
            arrow::util::display::array_value_to_string(a, row).ok()
        }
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

/// Convert one Arrow cell into a JSON value for tabular endpoints
/// (`DRILLTHROUGH`, PG-Wire, MCP).
pub fn array_cell_to_json(a: &dyn Array, row: usize) -> serde_json::Value {
    if a.is_null(row) {
        return serde_json::Value::Null;
    }
    match a.data_type() {
        DataType::Boolean => a
            .as_any()
            .downcast_ref::<arrow::array::BooleanArray>()
            .map(|x| serde_json::Value::Bool(x.value(row)))
            .unwrap_or(serde_json::Value::Null),
        DataType::Int8
        | DataType::Int16
        | DataType::Int32
        | DataType::Int64
        | DataType::UInt8
        | DataType::UInt16
        | DataType::UInt32
        | DataType::UInt64 => {
            if let Some(n) = read_string(a, row).and_then(|s| s.parse::<i64>().ok()) {
                serde_json::Value::Number(n.into())
            } else {
                read_string(a, row)
                    .map(serde_json::Value::String)
                    .unwrap_or(serde_json::Value::Null)
            }
        }
        DataType::Float16 | DataType::Float32 | DataType::Float64 | DataType::Decimal128(_, _) => {
            if let Some(f) = read_f64(a, row) {
                serde_json::Number::from_f64(f)
                    .map(serde_json::Value::Number)
                    .unwrap_or(serde_json::Value::Null)
            } else {
                serde_json::Value::Null
            }
        }
        _ => read_string(a, row)
            .map(serde_json::Value::String)
            .unwrap_or(serde_json::Value::Null),
    }
}

/// One axis plus the row→tuple index maps [`build_cells`] needs.
struct BuiltAxis {
    axis: Axis,
    /// Axis column values (one row's grouping key) → index in the axis's
    /// distinct *hierarchy* tuples (before measures expansion).
    hierarchy_index: HashMap<Vec<Option<String>>, usize>,
    /// Hierarchy tuple index → tuple index in `axis.tuples`, one entry per
    /// measure. A single entry when the axis carries no measures.
    tuple_index: Vec<Vec<usize>>,
}

fn build_axes(plan: &RelPlan, rows: &[Row]) -> Result<Vec<BuiltAxis>, CellsetError> {
    let mut built = Vec::with_capacity(plan.axis_columns.len());
    for (i, cols) in plan.axis_columns.iter().enumerate() {
        let hierarchy = plan.axis_hierarchies.get(i).cloned().unwrap_or_default();
        // Per-column MDX identity; absent when a caller builds a plan by
        // hand (tests) or the plan predates the metadata.
        let meta = plan
            .axis_column_meta
            .get(i)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let measure_position = plan.axis_measure_position.get(i).copied().flatten();
        // One `<HierarchyInfo>` per hierarchy on the axis, in tuple order.
        // A crossjoin contributes several; dedup keeps a hierarchy's
        // contiguous level columns from declaring it twice.
        let mut hierarchies: Vec<String> = Vec::new();
        for m in meta {
            if !hierarchies.contains(&m.hierarchy) {
                hierarchies.push(m.hierarchy.clone());
            }
        }

        // A measures-only axis (`{[Measures].[A], [Measures].[B]} ON COLUMNS`)
        // has no group columns: one tuple per measure.
        if cols.is_empty() {
            if hierarchies.is_empty() {
                // Measures axes (and hand-built plans) carry it per axis.
                hierarchies.push(hierarchy.clone());
            }
            // lower.rs reports the measures hierarchy bracketed
            // ("[Measures]"); member names need it bare.
            let bare = hierarchy.trim_start_matches('[').trim_end_matches(']');
            let tuples: Vec<Vec<Member>> = plan
                .measure_columns
                .iter()
                .map(|alias| vec![measure_member(bare, alias)])
                .collect();
            built.push(BuiltAxis {
                axis: Axis {
                    name: format!("Axis{i}"),
                    hierarchies,
                    tuples,
                    properties: plan.axis_properties.get(i).cloned().unwrap_or_default(),
                },
                hierarchy_index: HashMap::from([(Vec::new(), 0)]),
                // One hierarchy tuple (the empty one) whose tuple index varies
                // by measure: `[[0, 1, …]]`. `tuple_index` is keyed by
                // *hierarchy* tuple, so the per-measure indexes belong in a
                // single entry. One entry per measure instead made
                // `build_cells` read `[0]` for every measure, collapsing all
                // of them onto ordinal 0 — the last measure then overwrote the
                // others and Excel showed one populated Values column.
                tuple_index: vec![(0..plan.measure_columns.len()).collect()],
            });
            continue;
        }

        // Distinct hierarchy tuples, in result order. Not "drop consecutive
        // duplicates": with two axes every row repeats the *other* axis's
        // tuple, so identical tuples are not adjacent and the axis would list
        // each member once per row of the other axis (6 products became 12
        // row tuples, and the cell count no longer matched the tuple space).
        //
        // A row that groups nothing on a hierarchy is that hierarchy's
        // `(All)` member — on *any* axis, including a crossjoin of two
        // drilled hierarchies. `members_from_row` decides that per hierarchy;
        // the axis count must not, because `CrossJoin(DrilldownLevel(Product),
        // DrilldownLevel(Time))` legitimately has two `(All)` rows.
        let mut hierarchy_tuples: Vec<Vec<Member>> = Vec::new();
        let mut hierarchy_index: HashMap<Vec<Option<String>>, usize> = HashMap::new();
        for row in rows {
            let values = row.axis_values.get(i).cloned().unwrap_or_default();
            if hierarchy_index.contains_key(&values) {
                continue;
            }
            let members = members_from_row(&values, meta, &hierarchy);
            hierarchy_index.insert(values, hierarchy_tuples.len());
            hierarchy_tuples.push(members);
        }

        let (tuples, tuple_index, hierarchies) = match measure_position {
            None => {
                let tuple_index = (0..hierarchy_tuples.len()).map(|h| vec![h]).collect();
                (hierarchy_tuples, tuple_index, hierarchies)
            }
            Some(position) => {
                // The measures hierarchy is a member of every tuple on this
                // axis, declared after the hierarchy legs before it.
                let position = position.min(hierarchies.len());
                let mut hierarchies = hierarchies;
                hierarchies.insert(position, "[Measures]".to_string());
                let (tuples, tuple_index) =
                    expand_measures(&hierarchy_tuples, position, &plan.measure_columns);
                (tuples, tuple_index, hierarchies)
            }
        };

        built.push(BuiltAxis {
            axis: Axis {
                name: format!("Axis{i}"),
                hierarchies,
                tuples,
                properties: plan.axis_properties.get(i).cloned().unwrap_or_default(),
            },
            hierarchy_index,
            tuple_index,
        });
    }
    Ok(built)
}

/// Build the axis's one member per hierarchy from a row's axis values.
///
/// The columns of a hierarchy are contiguous (lower.rs appends level columns
/// per dimension in order), so consecutive runs of the same hierarchy collapse
/// into one member carrying the whole path — eMondrian's shape.
fn members_from_row(
    values: &[Option<String>],
    meta: &[rolap_ir::AxisColumnMeta],
    hierarchy: &str,
) -> Vec<Member> {
    let mut members: Vec<Member> = Vec::new();
    let mut path: Vec<String> = Vec::new();
    let mut current: Option<String> = None;
    let mut level: Option<String> = None;
    for (lvl, value) in values.iter().enumerate() {
        let col_meta = meta.get(lvl);
        let hier = col_meta
            .map(|m| m.hierarchy.clone())
            .unwrap_or_else(|| hierarchy.to_string());
        if current.as_deref() != Some(hier.as_str()) {
            if let Some(prev) = current.take() {
                members.push(member_from_path(&prev, &path, level.as_deref()));
            }
            path.clear();
            level = None;
            current = Some(hier);
        }
        if let Some(v) = value {
            path.push(v.clone());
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
    members
}

/// A measure as a tuple member (`[Measures].[Unit Sales]`), the shape
/// eMondrian emits on a measures axis and on a crossjoin leg.
fn measure_member(hierarchy: &str, alias: &str) -> Member {
    Member {
        hierarchy: format!("[{hierarchy}]"),
        unique_name: format!("[{hierarchy}].[{alias}]"),
        caption: alias.to_string(),
        level_name: format!("[{hierarchy}].[MeasuresLevel]"),
        level_number: 0,
        display_info: 0,
        parent_unique_name: None,
    }
}

/// Insert the measures member into every hierarchy tuple, in MDX CrossJoin
/// order.
///
/// `CrossJoin(A, Measures)` varies measures fastest (for each A tuple, every
/// measure); `CrossJoin(Measures, A)` varies measures slowest. In general the
/// measures leg sits at `position`, so tuples sharing the first `position`
/// members form one group, and within a group the measure varies before the
/// remaining members.
fn expand_measures(
    hierarchy_tuples: &[Vec<Member>],
    position: usize,
    measures: &[String],
) -> (Vec<Vec<Member>>, Vec<Vec<usize>>) {
    let position = position.min(hierarchy_tuples.first().map(Vec::len).unwrap_or(0));
    let mut tuples = Vec::with_capacity(hierarchy_tuples.len() * measures.len());
    let mut tuple_index = vec![vec![0usize; measures.len()]; hierarchy_tuples.len()];
    let mut start = 0;
    while start < hierarchy_tuples.len() {
        let mut end = start + 1;
        while end < hierarchy_tuples.len()
            && hierarchy_tuples[end][..position] == hierarchy_tuples[start][..position]
        {
            end += 1;
        }
        for (mi, alias) in measures.iter().enumerate() {
            for h in start..end {
                let mut members = hierarchy_tuples[h].clone();
                members.insert(position, measure_member("Measures", alias));
                tuple_index[h][mi] = tuples.len();
                tuples.push(members);
            }
        }
        start = end;
    }
    (tuples, tuple_index)
}

/// The `WHERE` clause as the SlicerAxis.
///
/// eMondrian declares the slicer's hierarchy in `AxesInfo` and emits one
/// tuple carrying the member; with no `WHERE` it declares an empty
/// `SlicerAxis` and no `<Axis name="SlicerAxis">` element at all.
fn build_slicer(plan: &RelPlan) -> Option<Axis> {
    if plan.slicer_members.is_empty() {
        return None;
    }
    let mut hierarchies: Vec<String> = Vec::new();
    let mut members: Vec<Member> = Vec::new();
    for m in &plan.slicer_members {
        if !hierarchies.contains(&m.hierarchy) {
            hierarchies.push(m.hierarchy.clone());
        }
        members.push(Member {
            hierarchy: m.hierarchy.clone(),
            // eMondrian's SlicerAxis names a member by hierarchy **plus the
            // member**, without the level segments an axis tuple carries:
            // `WHERE [Store].[Store Country].[USA]` is reported as
            // `[Store].[USA]`, and a `WHERE` measure as `[Measures].[Store
            // Sales]`. Both are the same shape — the level is already in
            // `LName`. Writing the axis-tuple form here gives the client a
            // slicer member whose `LEVEL_UNIQUE_NAME` and `MEMBER_UNIQUE_NAME`
            // cannot both be right, which is a null in a store column for
            // MSOLAP (see `where-country-usa` in the corpus).
            unique_name: format!("{}.[{}]", bracketed(&m.hierarchy), m.caption),
            caption: m.caption.clone(),
            level_name: m.level_name.clone(),
            level_number: m.level_number,
            display_info: 0,
            parent_unique_name: None,
        });
    }
    Some(Axis {
        name: "SlicerAxis".to_string(),
        hierarchies,
        tuples: vec![members],
        properties: Vec::new(),
    })
}

/// Place each row's measure values at their cell ordinal.
///
/// The ordinal is the mixed-radix index over the axis tuples with axis 0
/// varying fastest (the MDDataSet `CellOrdinal` contract). Row order from the
/// SQL result is irrelevant: two axes sorted axis0-first are *axis0-slowest*,
/// the exact opposite, and assigning ordinals by row order transposes the
/// cellset. A tuple combination the result did not return stays an empty
/// cell, so later ordinals never shift.
fn build_cells(plan: &RelPlan, rows: &[Row], axes: &[BuiltAxis]) -> Vec<Cell> {
    let measures = plan.measure_columns.len().max(1);
    let mut strides = Vec::with_capacity(axes.len());
    let mut total = 1usize;
    for b in axes {
        strides.push(total);
        total *= b.axis.tuples.len();
    }
    let mut cells = vec![
        Cell {
            value: None,
            measure: 0,
        };
        total
    ];
    for row in rows {
        let mut hierarchy = Vec::with_capacity(axes.len());
        let mut complete = true;
        for (i, b) in axes.iter().enumerate() {
            match row
                .axis_values
                .get(i)
                .and_then(|v| b.hierarchy_index.get(v))
            {
                Some(h) => hierarchy.push(*h),
                None => {
                    complete = false;
                    break;
                }
            }
        }
        if !complete {
            continue;
        }
        for mi in 0..measures {
            let mut ordinal = 0usize;
            for (i, b) in axes.iter().enumerate() {
                let indexes = &b.tuple_index[hierarchy[i]];
                let tuple = if indexes.len() == 1 {
                    indexes[0]
                } else {
                    indexes[mi.min(indexes.len() - 1)]
                };
                ordinal += tuple * strides[i];
            }
            cells[ordinal] = Cell {
                value: row.measures.get(mi).copied().flatten(),
                measure: mi,
            };
        }
    }
    cells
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
            axis_branch_columns: axis.iter().map(|cols| vec![cols.clone()]).collect(),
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
            axis_measure_position: vec![None; axis.len()],
            slicer_members: Vec::new(),
            axis_properties: vec![vec![]; axis.len()],
            measure_formats: vec![None; measures.len()],
            cell_properties: Vec::new(),
            measure_columns: measures,
            fact_table: "t".to_string(),
            is_drillthrough: false,
            measure_shorthands: Vec::new(),
            effective_table: None,
        }
    }

    /// The cell values in ordinal order — the shape every cell assertion is
    /// about. The measure index is separate (it only selects a format).
    fn values(cs: &Cellset) -> Vec<Option<f64>> {
        cs.cells.iter().map(|c| c.value).collect()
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
        assert_eq!(values(&cs), vec![Some(16.0), Some(15.0)]);
    }

    /// `DrilldownLevel({[Product].[All Products]})` returns the parent tuple
    /// first — a row whose Product column is NULL because the set groups
    /// nothing on it — followed by the level-1 children. The first tuple has to
    /// be the hierarchy's `(All)` member (not a blank label), and each child has
    /// to carry `PARENT_UNIQUE_NAME = [Product].[All Products]`, which is what
    /// the 2026-11-07 eMondrian capture shows.
    #[test]
    fn a_null_first_column_is_the_all_member_and_children_name_their_parent() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.p.brand", DataType::Utf8, true),
            Field::new("db.f.unit_sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec![None, Some("Brand A")])),
                Arc::new(Float64Array::from(vec![21.0, 11.0])),
            ],
        )
        .unwrap();
        let mut p = plan(
            vec![vec!["db.p.brand".into()]],
            vec!["db.f.unit_sales".into()],
        );
        p.axis_column_meta = vec![vec![rolap_ir::AxisColumnMeta {
            hierarchy: "[Product]".to_string(),
            level_name: "Brand".to_string(),
        }]];
        p.axis_hierarchies = vec!["[Product]".to_string()];
        p.axis_properties = vec![vec!["PARENT_UNIQUE_NAME".to_string()]];
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(cs.axes[0].tuples.len(), 2);
        let all = &cs.axes[0].tuples[0][0];
        assert_eq!(all.unique_name, "[Product].[All Products]");
        assert_eq!(all.caption, "All Products");
        assert_eq!(all.level_name, "[Product].[(All)]");
        assert_eq!(all.level_number, 0);
        assert_eq!(
            all.parent_unique_name, None,
            "the (All) member has no parent"
        );
        let child = &cs.axes[0].tuples[1][0];
        assert_eq!(child.unique_name, "[Product].[Brand A]");
        assert_eq!(child.level_number, 1);
        assert_eq!(
            child.parent_unique_name.as_deref(),
            Some("[Product].[All Products]")
        );
        // The request reached the axis, so the encoder can declare it.
        assert_eq!(
            cs.axes[0].properties,
            vec!["PARENT_UNIQUE_NAME".to_string()]
        );
    }

    /// `{[Time].[1997].Children, [Time].[1997]}` — a union of sets at two
    /// levels. The branches are [quarter], [the_year] in MDX order, and the
    /// **row order must follow that**: quarters first, the year last.
    ///
    /// The row order used to come from a global sort over the padded values,
    /// which put the year first: its Quarter is NULL and NULL sorts first. The
    /// eMondrian oracle (`06-subtotals/subtotal-by-year.mdx`) reports the year
    /// as the last tuple, so the branch list is the sort key and the values
    /// only order rows *within* a branch.
    #[test]
    fn a_mixed_level_union_orders_by_branch_then_value() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.quarter", DataType::Utf8, true),
            Field::new("db.t.the_year", DataType::Utf8, true),
            Field::new("db.f.unit_sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                // The quarters' branch groups both columns (a Quarter member's
                // path runs Year → Quarter); the year's branch groups only the
                // year, which is the second branch in MDX order.
                Arc::new(StringArray::from(vec![Some("Q1"), Some("Q2"), None])),
                Arc::new(StringArray::from(vec![
                    Some("1997"),
                    Some("1997"),
                    Some("1997"),
                ])),
                Arc::new(Float64Array::from(vec![16.0, 15.0, 31.0])),
            ],
        )
        .unwrap();
        let mut p = plan(
            vec![vec!["db.t.the_year".into(), "db.t.quarter".into()]],
            vec!["db.f.unit_sales".into()],
        );
        p.axis_branch_columns = vec![vec![
            vec!["db.t.the_year".into(), "db.t.quarter".into()],
            vec!["db.t.the_year".into()],
        ]];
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
        let names: Vec<&str> = cs.axes[0]
            .tuples
            .iter()
            .map(|t| t[0].unique_name.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["[Time].[1997].[Q1]", "[Time].[1997].[Q2]", "[Time].[1997]"],
            "branch order first, value order inside a branch"
        );
        // The cell ordinals follow the tuple order.
        assert_eq!(values(&cs), vec![Some(16.0), Some(15.0), Some(31.0)]);
    }

    /// The Excel pivot-cache crossjoin: `CrossJoin(DrilldownLevel(
    /// {[Product].[All Products]}), DrilldownLevel({[Time].[All Times]}))`.
    /// Each drilled hierarchy is a union of `(All)` and its children, so the
    /// axis has two branches and the answer must nest the way eMondrian lists
    /// it — for each Product member, every Time member — not branch-by-branch:
    ///
    /// ```text
    /// (All Products, All Times)   (All Products, 1997)
    /// (Drink, All Times)          (Drink, 1997)
    /// (Food, All Times)           (Food, 1997)
    /// ```
    ///
    /// `02-dimensions/crossjoin-two-drilldowns.mdx` compares exactly this, and
    /// the branch-first sort ordered it `(Drink, All Times), (Food, All Times),
    /// (Non-Consumable, All Times), (Drink, 1997), …` instead.
    #[test]
    fn two_drilled_hierarchies_nest_the_last_axis_fastest() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.p.product_family", DataType::Utf8, true),
            Field::new("db.t.the_year", DataType::Utf8, true),
            Field::new("db.f.unit_sales", DataType::Float64, true),
        ]));
        // Row order as `Union` emits it: axis 0's `(All)` branch first (its
        // Time rows), then the family branch (each family crossed with Time).
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec![
                    None,
                    None,
                    Some("Drink"),
                    Some("Drink"),
                    Some("Food"),
                    Some("Food"),
                ])),
                Arc::new(StringArray::from(vec![
                    None,
                    Some("1997"),
                    None,
                    Some("1997"),
                    None,
                    Some("1997"),
                ])),
                Arc::new(Float64Array::from(vec![31.0, 31.0, 3.0, 3.0, 20.0, 20.0])),
            ],
        )
        .unwrap();
        let mut p = plan(
            vec![vec!["db.p.product_family".into(), "db.t.the_year".into()]],
            vec!["db.f.unit_sales".into()],
        );
        p.axis_branch_columns = vec![vec![
            vec![],
            vec!["db.p.product_family".into()],
            vec!["db.t.the_year".into()],
            vec!["db.p.product_family".into(), "db.t.the_year".into()],
        ]];
        p.axis_column_meta = vec![vec![
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Product]".to_string(),
                level_name: "Product Family".to_string(),
            },
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Time]".to_string(),
                level_name: "Year".to_string(),
            },
        ]];
        p.axis_hierarchies = vec!["[Product]".to_string()];
        let cs = materialize(&p, &[batch]).unwrap();
        let tuples: Vec<(String, String)> = cs.axes[0]
            .tuples
            .iter()
            .map(|t| (t[0].unique_name.clone(), t[1].unique_name.clone()))
            .collect();
        assert_eq!(
            tuples,
            vec![
                (
                    "[Product].[All Products]".to_string(),
                    "[Time].[All Times]".to_string()
                ),
                (
                    "[Product].[All Products]".to_string(),
                    "[Time].[1997]".to_string()
                ),
                (
                    "[Product].[Drink]".to_string(),
                    "[Time].[All Times]".to_string()
                ),
                ("[Product].[Drink]".to_string(), "[Time].[1997]".to_string()),
                (
                    "[Product].[Food]".to_string(),
                    "[Time].[All Times]".to_string()
                ),
                ("[Product].[Food]".to_string(), "[Time].[1997]".to_string()),
            ],
            "the last hierarchy varies fastest inside each branch of the earlier one"
        );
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

    /// The second hierarchy is where a crossjoin stops being safe: with one
    /// drilled hierarchy the empty path was already `(All)`, but the moment a
    /// second joined the axis the empty path became a *blank* member.
    ///
    /// Reported live: dragging `Year` next to `Brand` in an Excel pivot sends
    /// `CrossJoin(Hierarchize(…Product…), Hierarchize(…Time…))` and MSOLAP
    /// answered "Errors in the rowset store: the schema of the store declared
    /// that a column never contain null values, but a null value was
    /// specified". The server had answered 200 with `<UName></UName>`,
    /// `<Caption></Caption>`, `<LName></LName>` for both `(All)` rows and
    /// `Hierarchy="Time"` unbracketed — a null in three declared columns and
    /// a member that binds to no `<HierarchyInfo>`.
    #[test]
    fn every_all_member_of_a_crossjoin_is_named_not_blank() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.p.brand", DataType::Utf8, true),
            Field::new("db.t.the_year", DataType::Utf8, true),
            Field::new("db.f.unit_sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec![
                    None,
                    Some("Brand A"),
                    None,
                    Some("Brand A"),
                ])),
                Arc::new(StringArray::from(vec![
                    None,
                    None,
                    Some("1997"),
                    Some("1997"),
                ])),
                Arc::new(Float64Array::from(vec![21.0, 11.0, 10.0, 6.0])),
            ],
        )
        .unwrap();
        let mut p = plan(
            vec![vec!["db.p.brand".into(), "db.t.the_year".into()]],
            vec!["db.f.unit_sales".into()],
        );
        p.axis_column_meta = vec![vec![
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Product]".to_string(),
                level_name: "Brand".to_string(),
            },
            rolap_ir::AxisColumnMeta {
                hierarchy: "[Time]".to_string(),
                level_name: "Year".to_string(),
            },
        ]];
        p.axis_hierarchies = vec!["[Product]".to_string()];
        let cs = materialize(&p, &[batch]).unwrap();

        assert_eq!(cs.axes[0].tuples.len(), 4);
        assert_eq!(cs.cells.len(), 4);
        let all = &cs.axes[0].tuples[0];
        assert_eq!(all[0].unique_name, "[Product].[All Products]");
        assert_eq!(all[1].unique_name, "[Time].[All Times]");

        // Every member of every tuple must be a *named* member of a declared
        // hierarchy: no blank unique name, no blank level, bracketed hierarchy.
        for (t, tuple) in cs.axes[0].tuples.iter().enumerate() {
            assert_eq!(tuple.len(), 2, "tuple {t} carries one member per hierarchy");
            for m in tuple {
                assert!(
                    !m.unique_name.is_empty(),
                    "tuple {t}: blank UName is a NULL in a non-nullable column"
                );
                assert!(!m.level_name.is_empty(), "tuple {t}: blank LName");
                assert!(
                    m.hierarchy.starts_with('[') && m.hierarchy.ends_with(']'),
                    "tuple {t}: {:?} does not bind to any <HierarchyInfo>",
                    m.hierarchy
                );
            }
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
        assert_eq!(values(&cs), vec![Some(16.0), Some(15.0)]);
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
        assert_eq!(values(&cs), vec![Some(1499.97), Some(49.9)]);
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
        assert_eq!(values(&cs), vec![Some(16.0)]);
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
        assert_eq!(values(&cs), vec![Some(16.0), Some(15.0)]);
    }

    #[test]
    fn measures_on_an_axis_are_tuple_members() {
        // Excel's second-measure statement:
        // `CrossJoin(Hierarchize(…Time…), {[Measures].[Unit Sales],
        // [Measures].[Store Sales]}) ON COLUMNS`. The measures hierarchy is a
        // tuple member, not a cell multiplier: two time tuples × two measures
        // = four column tuples, each carrying Time + Measures, and four
        // cells. Folding measures into the cells instead left a 2×N tuple
        // space with half as many cells, which crashed Excel.
        // Measure columns carry the *display* name, exactly as `lower()`
        // projects them (`resolved.outputs[].alias`): the SQL compiler aliases
        // the output to it, so the Arrow field name and the tuple member name
        // are the same string.
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.the_year", DataType::Utf8, true),
            Field::new("Unit Sales", DataType::Float64, true),
            Field::new("Store Sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec![None, Some("1997")])),
                Arc::new(Float64Array::from(vec![10.0, 20.0])),
                Arc::new(Float64Array::from(vec![100.0, 200.0])),
            ],
        )
        .unwrap();
        let mut p = plan(
            vec![vec!["db.t.the_year".into()]],
            vec!["Unit Sales".into(), "Store Sales".into()],
        );
        p.axis_column_meta = vec![vec![rolap_ir::AxisColumnMeta {
            hierarchy: "[Time]".to_string(),
            level_name: "Year".to_string(),
        }]];
        p.axis_hierarchies = vec!["[Time]".to_string()];
        p.axis_measure_position = vec![Some(1)];
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(
            cs.axes[0].hierarchies,
            vec!["[Time]".to_string(), "[Measures]".to_string()],
            "the axis declares the measures hierarchy after Time"
        );
        let tuples = &cs.axes[0].tuples;
        assert_eq!(tuples.len(), 4, "2 time tuples x 2 measures");
        assert_eq!(tuples[0].len(), 2, "each tuple carries Time + Measures");
        assert_eq!(tuples[0][0].unique_name, "[Time].[All Times]");
        assert_eq!(tuples[0][1].unique_name, "[Measures].[Unit Sales]");
        assert_eq!(tuples[1][1].unique_name, "[Measures].[Store Sales]");
        assert_eq!(tuples[2][0].unique_name, "[Time].[1997]");
        assert_eq!(tuples[2][1].unique_name, "[Measures].[Unit Sales]");
        // Ordinal order: for each time tuple, every measure.
        assert_eq!(
            values(&cs),
            vec![Some(10.0), Some(100.0), Some(20.0), Some(200.0)]
        );
        assert_eq!(
            cs.cells.iter().map(|c| c.measure).collect::<Vec<_>>(),
            vec![0, 1, 0, 1],
            "each cell names the measure whose format applies"
        );
    }

    #[test]
    fn two_axes_place_cells_with_axis_zero_fastest() {
        // Axis0 = year (2 tuples), Axis1 = brand (2 tuples). Rows arrive
        // sorted axis0-first — (1997,A), (1997,B), (1998,A), (1998,B) — which
        // is the *opposite* of the MDDataSet ordinal contract. Assigning
        // ordinals in row order transposed the cellset: Excel showed values
        // under the wrong labels.
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.the_year", DataType::Utf8, true),
            Field::new("db.p.brand", DataType::Utf8, true),
            Field::new("db.f.unit_sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec!["1997", "1997", "1998", "1998"])),
                Arc::new(StringArray::from(vec!["A", "B", "A", "B"])),
                Arc::new(Float64Array::from(vec![1.0, 2.0, 3.0, 4.0])),
            ],
        )
        .unwrap();
        let p = plan(
            vec![vec!["db.t.the_year".into()], vec!["db.p.brand".into()]],
            vec!["db.f.unit_sales".into()],
        );
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(cs.axes[0].tuples.len(), 2, "Axis0 lists each year once");
        assert_eq!(
            cs.axes[1].tuples.len(),
            2,
            "Axis1 lists each brand once, not once per year"
        );
        // (1997,A)=0, (1998,A)=1, (1997,B)=2, (1998,B)=3.
        assert_eq!(
            values(&cs),
            vec![Some(1.0), Some(3.0), Some(2.0), Some(4.0)]
        );
    }

    #[test]
    fn slicer_member_becomes_the_slicer_axis() {
        // `WHERE ([Measures].[Unit Sales])` — eMondrian declares the slicer's
        // hierarchy in AxesInfo and emits one SlicerAxis tuple. Without it the
        // client's slicer is invisible in the answer.
        let schema = Arc::new(Schema::new(vec![
            Field::new("db.t.the_year", DataType::Utf8, true),
            Field::new("db.f.unit_sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec!["1997"])),
                Arc::new(Float64Array::from(vec![16.0])),
            ],
        )
        .unwrap();
        let mut p = plan(
            vec![vec!["db.t.the_year".into()]],
            vec!["db.f.unit_sales".into()],
        );
        p.slicer_members = vec![rolap_ir::SlicerMember {
            hierarchy: "[Measures]".to_string(),
            unique_name: "[Measures].[Unit Sales]".to_string(),
            caption: "Unit Sales".to_string(),
            level_name: "[Measures].[MeasuresLevel]".to_string(),
            level_number: 0,
        }];
        let cs = materialize(&p, &[batch]).unwrap();
        let slicer = cs.slicer.expect("a WHERE clause becomes the SlicerAxis");
        assert_eq!(slicer.name, "SlicerAxis");
        assert_eq!(slicer.hierarchies, vec!["[Measures]".to_string()]);
        assert_eq!(slicer.tuples.len(), 1);
        assert_eq!(slicer.tuples[0][0].unique_name, "[Measures].[Unit Sales]");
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
        assert_eq!(values(&cs), vec![Some(16.0)]);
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

    /// Regression: a measures-only axis — `{[Measures].[Store Sales],
    /// [Measures].[Unit Sales], [Measures].[Avg Store Sales]} ON COLUMNS`,
    /// which is exactly what Excel sends for a Values field — must give each
    /// measure its own cell.
    ///
    /// A measures axis has no group columns, so every row maps to the same
    /// *hierarchy* tuple (the empty one); the measure index is the only thing
    /// that distinguishes the axis tuples. Building `tuple_index` as one entry
    /// per measure (`[[0], [1], [2]]`) instead of one entry per hierarchy
    /// tuple whose values are the measure tuple indexes (`[[0, 1, 2]]`) made
    /// `build_cells` read `tuple_index[0]` — a single `[0]` — for every
    /// measure, so all three wrote ordinal 0 and the last one won. Reported
    /// live: Excel showed the *Avg Store Sales* numbers under **Store Sales**
    /// and left the other two Values columns empty.
    #[test]
    fn measures_only_axis_gives_each_measure_its_own_cell() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("Store Sales", DataType::Float64, true),
            Field::new("Unit Sales", DataType::Float64, true),
            Field::new("Avg Store Sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(Float64Array::from(vec![1658.69])),
                Arc::new(Float64Array::from(vec![31.0])),
                Arc::new(Float64Array::from(vec![829.345])),
            ],
        )
        .unwrap();
        let mut p = plan(
            vec![vec![]],
            vec![
                "Store Sales".into(),
                "Unit Sales".into(),
                "Avg Store Sales".into(),
            ],
        );
        p.axis_hierarchies = vec!["[Measures]".to_string()];
        let cs = materialize(&p, &[batch]).unwrap();
        assert_eq!(cs.axes[0].tuples.len(), 3, "one tuple per measure");
        assert_eq!(
            cs.cells.iter().map(|c| c.value).collect::<Vec<_>>(),
            vec![Some(1658.69), Some(31.0), Some(829.345)],
            "each measure's value lands in its own cell, not all in ordinal 0"
        );
        assert_eq!(
            cs.cells.iter().map(|c| c.measure).collect::<Vec<_>>(),
            vec![0, 1, 2],
            "each cell names the measure whose format applies"
        );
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
