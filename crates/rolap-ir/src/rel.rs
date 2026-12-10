//! Relational IR types (Phase 3 Step 3.1).
//!
//! The physical plan derived from the OLAP IR — scans, joins, filters,
//! aggregation, sorting — ready for dialect-specific SQL generation by
//! `rolap-sql`. Backend-agnostic: no ClickHouse/DuckDB/Doris names here.
//! See `PLAN.md` Step 3.1 and `SPEC.md` §1.1.

use serde::{Deserialize, Serialize};

/// Join kind for [`RelNode::Join`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JoinKind {
    Inner,
    Left,
    /// Left outer join whose equality keys treat `(NULL, NULL)` as matching
    /// (used when aligning multi-measure CTEs on nullable dimension keys).
    LeftNullSafe,
}

/// A physical relational plan node (SPEC §1.1 item 1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RelNode {
    /// Base table scan: `SELECT * FROM <table>` (fact or dimension).
    Scan { table: String },
    /// ClickHouse `FINAL` deduplicating scan (`SELECT * FROM <table> FINAL`
    /// on ClickHouse; plain `<table>` on other dialects).
    ScanFinal { table: String },
    /// Join of two subplans on equality keys (qualified columns).
    Join {
        left: Box<RelNode>,
        right: Box<RelNode>,
        keys: Vec<(String, String)>,
        /// Defaults to `Inner`. `Left` means all rows from `left` are
        /// preserved; `right` columns are NULL when no match.
        kind: JoinKind,
    },
    /// Row filter (member-equality, slicer, or security predicate).
    Filter {
        source: Box<RelNode>,
        predicate: Expr,
    },
    /// Post-aggregate filter (`HAVING`) lowered from measure `Filter()` sets.
    Having {
        source: Box<RelNode>,
        predicate: Expr,
    },
    /// `GROUP BY` + aggregate measures.
    Aggregate {
        source: Box<RelNode>,
        group_by: Vec<String>,
        measures: Vec<AggExpr>,
    },
    /// Column projection (aliases for axis keys / measure outputs).
    Project {
        source: Box<RelNode>,
        columns: Vec<(String, Expr)>,
    },
    /// Deterministic ordering (Order/TopCount lowering).
    Sort {
        source: Box<RelNode>,
        keys: Vec<(String, SortDir)>,
    },
    /// Row limit (TopCount lowering).
    Limit { source: Box<RelNode>, n: u32 },
    /// UNION ALL of subplans (mixed-level set literals like subtotals).
    Union { inputs: Vec<RelNode> },
    /// `SELECT DISTINCT` wrapper over a `Project` node.
    Distinct { source: Box<RelNode> },
    /// Window ranking projection (`DENSE_RANK() OVER (...) AS rank_alias`) for
    /// per-entity semi-additive snapshot evaluation.
    Window {
        source: Box<RelNode>,
        columns: Vec<(String, Expr)>,
        rank_alias: String,
        partition_by: Vec<String>,
        order_by: Vec<(String, SortDir)>,
    },
    /// Common Table Expression DAG (`WITH cte AS (...), ... <body>`).
    With {
        ctes: Vec<(String, RelNode)>,
        body: Box<RelNode>,
    },
}

/// Calendar shift unit for [`Expr::DateAdd`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffsetUnit {
    Year,
    Quarter,
    Month,
    Week,
    Day,
}

/// Sort direction for [`RelNode::Sort`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortDir {
    Asc,
    Desc,
}

/// Time-part derivation for derived date/time hierarchy levels
/// (`rolap_semantic::TimePart`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelTimePart {
    Year,
    Quarter,
    Month,
    Day,
}

impl RelTimePart {
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Year => "@year",
            Self::Quarter => "@quarter",
            Self::Month => "@month",
            Self::Day => "@day",
        }
    }

    pub fn split_key(key: &str) -> (&str, Option<Self>) {
        if let Some(base) = key.strip_suffix("@year") {
            (base, Some(Self::Year))
        } else if let Some(base) = key.strip_suffix("@quarter") {
            (base, Some(Self::Quarter))
        } else if let Some(base) = key.strip_suffix("@month") {
            (base, Some(Self::Month))
        } else if let Some(base) = key.strip_suffix("@day") {
            (base, Some(Self::Day))
        } else {
            (key, None)
        }
    }
}

/// A scalar expression over columns and literals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Expr {
    /// Qualified column reference, e.g. `foodmart.sales_fact_1997.unit_sales`.
    Column(String),
    /// Calendar extraction applied to a date/timestamp expression.
    TimePart {
        part: RelTimePart,
        expr: Box<Expr>,
    },
    /// String literal.
    Str(String),
    /// Numeric literal (integer or decimal).
    Num(f64),
    /// SQL `NULL` (UNION padding for subtotal branches that group at a
    /// coarser grain — see `lower.rs`).
    Null,
    /// Literal list for `IN` predicates (rbac `IN` lowering).
    List(Vec<Expr>),
    /// Boolean literal.
    Bool(bool),
    /// Binary operation: `l op r`.
    Binary {
        left: Box<Expr>,
        op: BinOp,
        right: Box<Expr>,
    },
    /// Parenthesized sub-expression (rendering aid).
    Paren(Box<Expr>),
    /// `IS NOT NULL` predicate for non-empty semi-additive filtering.
    IsNotNull(Box<Expr>),
    /// Calendar interval shift (`DateAdd(amount, unit, expr)`).
    DateAdd {
        amount: i32,
        unit: OffsetUnit,
        expr: Box<Expr>,
    },
    /// Analytic SQL window expression (`YTD`/`QTD`/`MTD`, `ParallelPeriod`, `PctOfTotal`).
    WindowAgg {
        func: WindowFunc,
        arg: Box<Expr>,
        partition_by: Vec<String>,
        order_by: Vec<(String, SortDir)>,
    },
}

/// Analytic SQL window function kind for [`Expr::WindowAgg`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowFunc {
    /// Cumulative `SUM(arg) OVER (PARTITION BY ... ORDER BY ... ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW)`.
    RunningSum,
    /// `LAG(arg, offset) OVER (PARTITION BY ... ORDER BY ...)`.
    Lag { offset: u32 },
    /// `(arg * 1.0) / NULLIF(SUM(arg) OVER (PARTITION BY ...), 0)`.
    ShareOfTotal,
}

/// Binary operators supported by the relational IR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    And,
    Or,
    In,
}

/// An aggregate measure call: aggregation over a column.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AggExpr {
    /// Output alias (the measure name, possibly axis-qualified).
    pub alias: String,
    pub aggregation: Aggregation,
    /// Source column (qualified); `None` for `count(*)`.
    pub column: Option<String>,
}

/// Closed set of SQL-relevant aggregations (mirrors
/// `rolap_semantic::Aggregation`, kept local so `rolap-ir` types are
/// self-contained for serialization).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aggregation {
    Sum,
    Count,
    CountDistinct,
    Min,
    Max,
    Avg,
}

/// One axis column's MDX identity: the hierarchy it belongs to and the
/// level (as the schema names it) that implements the column.
///
/// The cellset needs both to build the eMondrian member shape — a single
/// `<Member>` per hierarchy carrying the *full* member path
/// (`[Time].[1997].[Q1]`), not one per level column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AxisColumnMeta {
    pub hierarchy: String,
    pub level_name: String,
}

/// One member of the query's slicer (the `WHERE` clause).
///
/// The MDDataSet answer reports it on the SlicerAxis: eMondrian declares
/// the member's hierarchy in `AxesInfo` and emits one tuple carrying it.
/// Without it the client's slicer is invisible in the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlicerMember {
    /// Hierarchy (dimension) the member belongs to, bracketed (`[Product]`).
    pub hierarchy: String,
    /// Member unique name (`[Product].[Brand A]`).
    pub unique_name: String,
    /// Member caption (`Brand A`).
    pub caption: String,
    /// Level unique name (`[Product].[Brand]`).
    pub level_name: String,
    /// Level number, 1-based; `0` for the `(All)` member.
    pub level_number: u32,
}

/// Declarative shorthand metadata carried from `rolap_semantic::Measure`
/// through `RelPlan` for query explanation, window/CTE expansion, and audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeasureShorthandMeta {
    pub alias: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_dimensions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semi_additive: Option<String>,
}

/// A fully lowered relational plan plus its metadata: which cube, which
/// axes (qualified output columns in axis order), and measures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelPlan {
    pub root: RelNode,
    /// Cube this plan queries (for MDDataSet `CubeName` + EXPLAIN/debug).
    pub cube_name: String,
    /// Output columns per axis (axis 0 = columns), in tuple order.
    pub axis_columns: Vec<Vec<String>>,
    /// Per axis, the **branches** the axis is a union of, in MDX order, with
    /// each branch's own group columns (a subset of `axis_columns`).
    ///
    /// `{[Time].[1997].Children, [Time].[1997]}` is two branches — the quarters
    /// and the year — and the row order must follow that list: the year's row
    /// is the *last* tuple. Without it the cellset can only sort by column
    /// value, which puts a branch's NULLs first (the year row precedes its own
    /// quarters) and reorders every mixed-level union against the oracle.
    pub axis_branch_columns: Vec<Vec<Vec<String>>>,
    /// Parallel to `axis_columns`: each column's hierarchy + level name.
    /// Empty for measures axes (which carry no group columns).
    pub axis_column_meta: Vec<Vec<AxisColumnMeta>>,
    /// Hierarchy (dimension) name per axis, for MDDataSet encoding.
    pub axis_hierarchies: Vec<String>,
    /// Position of the `[Measures]` hierarchy in each axis's tuple member
    /// list, when that axis names measures.
    ///
    /// `CrossJoin({[Time].[All Times]}, {[Measures].[Unit Sales]})` is a
    /// tuple of a hierarchy **and** the measures hierarchy: the MDDataSet
    /// answer emits one `<Member Hierarchy="[Measures]">` per tuple, next
    /// to the hierarchy member, and declares `[Measures]` in that axis's
    /// `HierarchyInfo`. `None` means the axis carries no measures, so the
    /// measure applies globally (slicer or cube default).
    ///
    /// The position is the member index in the tuple, counting only the
    /// legs that are hierarchies before it (`CrossJoin(Measures, A)` → 0,
    /// `CrossJoin(A, Measures)` → 1).
    #[serde(default)]
    pub axis_measure_position: Vec<Option<usize>>,
    /// Members of the query's slicer (`WHERE`), in the order the client
    /// wrote them. The MDDataSet answer declares them on the SlicerAxis.
    #[serde(default)]
    pub slicer_members: Vec<SlicerMember>,
    /// `DIMENSION PROPERTIES` requested per axis, as sent by the client.
    /// The MDDataSet answer declares each of these in `HierarchyInfo` and
    /// carries it on every member of that axis.
    #[serde(default)]
    pub axis_properties: Vec<Vec<String>>,
    /// Measure output aliases in projection order.
    pub measure_columns: Vec<String>,
    /// `CELL PROPERTIES` the client asked for, as sent. The MDDataSet answer
    /// declares exactly these in `CellInfo` (in the asked order) and
    /// materializes the ones that have a value. Empty means the client sent no
    /// `CELL PROPERTIES` clause, which Mondrian answers with `VALUE` +
    /// `FORMATTED_VALUE`.
    #[serde(default)]
    pub cell_properties: Vec<String>,
    /// Parallel to `measure_columns`: the measure's Excel number format
    /// (`#,###`, `#,###.00`), when the schema declares one. `None` for a
    /// query-time calculated member and for a measure the schema does not
    /// name — MDDataSet then uses Mondrian's default `#,###.00`.
    #[serde(default)]
    pub measure_formats: Vec<Option<String>>,
    /// Fact table (for EXPLAIN/debug).
    pub fact_table: String,
    /// True when the plan came from a `DRILLTHROUGH` statement.
    #[serde(default)]
    pub is_drillthrough: bool,
    /// Declarative shorthand metadata (`offset`, `exclude_dimensions`,
    /// `semi_additive`, `folder`, `hidden`) attached to referenced measures.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measure_shorthands: Vec<MeasureShorthandMeta>,
    /// Physical table chosen when aggregate/MV routing rewrites `fact_table`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_table: Option<String>,
}

impl RelPlan {
    /// Flatten the plan into a deterministic string (snapshot-friendly).
    /// Mirrors `normalize_ir` discipline: stable, no addresses.
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("cube: {}\n", self.cube_name));
        out.push_str(&format!("fact: {}\n", self.fact_table));
        for (i, axis) in self.axis_columns.iter().enumerate() {
            if axis.is_empty() {
                out.push_str(&format!("axis[{i}]: (none)\n"));
            } else {
                let labeled: Vec<String> = axis
                    .iter()
                    .zip(
                        self.axis_column_meta
                            .get(i)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]),
                    )
                    .map(|(c, m)| format!("{c} as [{}].[{}]", m.hierarchy, m.level_name))
                    .collect();
                let text = if labeled.len() == axis.len() {
                    labeled.join(", ")
                } else {
                    axis.join(", ")
                };
                out.push_str(&format!("axis[{i}]: {text}\n"));
            }
        }
        for (i, h) in self.axis_hierarchies.iter().enumerate() {
            out.push_str(&format!("hierarchy[{i}]: {}\n", h));
        }
        for (i, p) in self.axis_measure_position.iter().enumerate() {
            if let Some(p) = p {
                out.push_str(&format!("axis[{i}]: measures at member {p}\n"));
            }
        }
        for m in &self.slicer_members {
            out.push_str(&format!("slicer: {} ({})\n", m.unique_name, m.level_name));
        }
        out.push_str(&format!("measures: {}\n", self.measure_columns.join(", ")));
        out.push_str(&render_node(&self.root, 0));
        out
    }
}

fn render_node(node: &RelNode, depth: usize) -> String {
    let pad = "  ".repeat(depth);
    match node {
        RelNode::Scan { table } => format!("{pad}Scan {table}\n"),
        RelNode::ScanFinal { table } => format!("{pad}Scan {table} FINAL\n"),
        RelNode::Join {
            left,
            right,
            keys,
            kind,
        } => {
            let k = keys
                .iter()
                .map(|(l, r)| format!("{l}={r}"))
                .collect::<Vec<_>>()
                .join(", ");
            let kind_str = match kind {
                JoinKind::Inner => "Inner",
                JoinKind::Left => "Left",
                JoinKind::LeftNullSafe => "LeftNullSafe",
            };
            format!(
                "{pad}{kind_str} Join on {k}\n{}{}",
                render_node(left, depth + 1),
                render_node(right, depth + 1)
            )
        }
        RelNode::Filter { source, predicate } => format!(
            "{pad}Filter {}\n{}",
            render_expr(predicate),
            render_node(source, depth + 1)
        ),
        RelNode::Having { source, predicate } => format!(
            "{pad}Having {}\n{}",
            render_expr(predicate),
            render_node(source, depth + 1)
        ),
        RelNode::Aggregate {
            source,
            group_by,
            measures,
        } => {
            let gb = group_by.join(", ");
            let ms = measures
                .iter()
                .map(|m| {
                    let col = m.column.clone().unwrap_or_else(|| "*".to_string());
                    format!("{:?}({}) AS {}", m.aggregation, col, m.alias)
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{pad}Aggregate by [{gb}] measures [{ms}]\n{}",
                render_node(source, depth + 1)
            )
        }
        RelNode::Project { source, columns } => {
            let cs = columns
                .iter()
                .map(|(a, e)| format!("{} AS {a}", render_expr(e)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{pad}Project [{cs}]\n{}", render_node(source, depth + 1))
        }
        RelNode::Sort { source, keys } => {
            let ks = keys
                .iter()
                .map(|(c, d)| format!("{c} {d:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{pad}Sort [{ks}]\n{}", render_node(source, depth + 1))
        }
        RelNode::Limit { source, n } => {
            format!("{pad}Limit {n}\n{}", render_node(source, depth + 1))
        }
        RelNode::Union { inputs } => {
            let mut out = format!("{pad}Union\n");
            for i in inputs {
                out.push_str(&render_node(i, depth + 1));
            }
            out
        }
        RelNode::Distinct { source } => {
            format!("{pad}Distinct\n{}", render_node(source, depth + 1))
        }
        RelNode::Window {
            source,
            columns,
            rank_alias,
            partition_by,
            order_by,
        } => {
            let cs = columns
                .iter()
                .map(|(a, e)| format!("{} AS {a}", render_expr(e)))
                .collect::<Vec<_>>()
                .join(", ");
            let pb = partition_by.join(", ");
            let ob = order_by
                .iter()
                .map(|(c, d)| format!("{c} {d:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{pad}Window [{cs}, DENSE_RANK() OVER (PARTITION BY [{pb}] ORDER BY [{ob}]) AS {rank_alias}]\n{}",
                render_node(source, depth + 1)
            )
        }
        RelNode::With { ctes, body } => {
            let mut out = format!("{pad}With\n");
            for (name, sub) in ctes {
                out.push_str(&format!("{pad}  CTE {name}:\n{}", render_node(sub, depth + 2)));
            }
            out.push_str(&render_node(body, depth + 1));
            out
        }
    }
}

fn render_expr(e: &Expr) -> String {
    match e {
        Expr::Column(c) => c.clone(),
        Expr::TimePart { part, expr } => format!("{part:?}({})", render_expr(expr)),
        Expr::Str(s) => format!("'{s}'"),
        Expr::Num(n) => format!("{n}"),
        Expr::Null => "NULL".to_string(),
        Expr::List(items) => {
            let inner = items.iter().map(render_expr).collect::<Vec<_>>().join(", ");
            format!("({inner})")
        }
        Expr::Bool(b) => format!("{b}"),
        Expr::Binary { left, op, right } => {
            if *op == BinOp::In {
                // `IN` takes a list, not a parenthesized binary operand.
                format!("({} IN {})", render_expr(left), render_expr(right))
            } else {
                format!("({} {:?} {})", render_expr(left), op, render_expr(right))
            }
        }
        Expr::Paren(inner) => format!("({})", render_expr(inner)),
        Expr::IsNotNull(inner) => format!("({} IS NOT NULL)", render_expr(inner)),
        Expr::DateAdd { amount, unit, expr } => {
            format!("DateAdd({amount} {unit:?}, {})", render_expr(expr))
        }
        Expr::WindowAgg {
            func,
            arg,
            partition_by,
            order_by,
        } => format!(
            "WindowAgg({func:?}, {}, part=[{}], order=[{}])",
            render_expr(arg),
            partition_by.join(", "),
            order_by
                .iter()
                .map(|(c, d)| format!("{c} {d:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}
