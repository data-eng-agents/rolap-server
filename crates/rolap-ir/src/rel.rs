//! Relational IR types (Phase 3 Step 3.1).
//!
//! The physical plan derived from the OLAP IR — scans, joins, filters,
//! aggregation, sorting — ready for dialect-specific SQL generation by
//! `rolap-sql`. Backend-agnostic: no ClickHouse/DuckDB/Doris names here.
//! See `PLAN.md` Step 3.1 and `SPEC.md` §1.1.

use serde::{Deserialize, Serialize};

/// A physical relational plan node (SPEC §1.1 item 1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RelNode {
    /// Base table scan: `SELECT * FROM <table>` (fact or dimension).
    Scan { table: String },
    /// Inner join of two subplans on equality keys (qualified columns).
    Join {
        left: Box<RelNode>,
        right: Box<RelNode>,
        keys: Vec<(String, String)>,
    },
    /// Row filter (member-equality, slicer, or security predicate).
    Filter {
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
}

/// Sort direction for [`RelNode::Sort`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortDir {
    Asc,
    Desc,
}

/// A scalar expression over columns and literals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Expr {
    /// Qualified column reference, e.g. `foodmart.sales_fact_1997.unit_sales`.
    Column(String),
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

/// A fully lowered relational plan plus its metadata: which cube, which
/// axes (qualified output columns in axis order), and measures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelPlan {
    pub root: RelNode,
    /// Cube this plan queries (for MDDataSet `CubeName` + EXPLAIN/debug).
    pub cube_name: String,
    /// Output columns per axis (axis 0 = columns), in tuple order.
    pub axis_columns: Vec<Vec<String>>,
    /// Hierarchy (dimension) name per axis, for MDDataSet encoding.
    pub axis_hierarchies: Vec<String>,
    /// Measure output aliases in projection order.
    pub measure_columns: Vec<String>,
    /// Fact table (for EXPLAIN/debug).
    pub fact_table: String,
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
                out.push_str(&format!("axis[{i}]: {}\n", axis.join(", ")));
            }
        }
        for (i, h) in self.axis_hierarchies.iter().enumerate() {
            out.push_str(&format!("hierarchy[{i}]: {}\n", h));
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
        RelNode::Join { left, right, keys } => {
            let k = keys
                .iter()
                .map(|(l, r)| format!("{l}={r}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{pad}Join on {k}\n{}{}",
                render_node(left, depth + 1),
                render_node(right, depth + 1)
            )
        }
        RelNode::Filter { source, predicate } => format!(
            "{pad}Filter {}\n{}",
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
    }
}

fn render_expr(e: &Expr) -> String {
    match e {
        Expr::Column(c) => c.clone(),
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
    }
}
