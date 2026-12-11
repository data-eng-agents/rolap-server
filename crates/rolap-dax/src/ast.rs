//! DAX Query AST for XMLA Tabular Level 3 (`EVALUATE`, `DEFINE VAR/MEASURE`,
//! `SUMMARIZECOLUMNS`, `TOPN`, `FILTER`, `CALCULATETABLE`, `TREATAS`, `ROW`).

use serde::{Deserialize, Serialize};

/// Complete DAX statement (`DEFINE ... EVALUATE ... [ORDER BY ...]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DaxQuery {
    pub defines: Vec<DaxDefine>,
    pub evaluate: DaxTableExpr,
    pub order_by: Vec<OrderByItem>,
}

/// Top-level `DEFINE` declaration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DaxDefine {
    /// `VAR __name = <table_or_scalar_expr>`
    Var { name: String, value: DaxVarValue },
    /// `MEASURE 'CubeOrTable'[MeasureName] = <scalar_expr>`
    Measure {
        table: String,
        name: String,
        expr: DaxExpr,
    },
}

/// RHS of a `DEFINE VAR` binding (Power BI binds both tables and scalars to `VAR`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DaxVarValue {
    Table(DaxTableExpr),
    Expr(DaxExpr),
}

/// DAX `ORDER BY` item (`ASC` / `DESC`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderByItem {
    pub expr: DaxExpr,
    pub asc: bool,
}

/// Qualified column reference `'Table'[Column]` or `Table[Column]`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DaxColumnRef {
    pub table: String,
    pub column: String,
}

/// DAX table-valued expressions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DaxTableExpr {
    /// `SUMMARIZECOLUMNS('Dim'[Level], ..., <filter_table>, ..., "Alias", <expr>, ...)`
    SummarizeColumns {
        group_by: Vec<DaxColumnRef>,
        filters: Vec<DaxTableExpr>,
        projections: Vec<(String, DaxExpr)>,
    },
    /// `TOPN(<n>, <table>, <order_expr>[, <asc_or_desc>], ...)`
    TopN {
        count: u32,
        table: Box<DaxTableExpr>,
        order_by: Vec<OrderByItem>,
    },
    /// `FILTER(<table>, <condition>)`
    Filter {
        table: Box<DaxTableExpr>,
        condition: DaxExpr,
    },
    /// `CALCULATETABLE(<table>[, <filter1>, ...])`
    Calculatetable {
        table: Box<DaxTableExpr>,
        filters: Vec<DaxTableExpr>,
    },
    /// `TREATAS({v1, v2, ...}, 'Dim'[Level])`
    TreatAs {
        values: Vec<DaxExpr>,
        target: DaxColumnRef,
    },
    /// `KEEPFILTERS(<expr_or_table>)`
    KeepFilters {
        inner: Box<DaxTableExpr>,
    },
    /// Boolean filter expression lifted to a table filter (e.g. inside `CALCULATETABLE`
    /// or `SUMMARIZECOLUMNS` filter arguments).
    FilterPredicate(DaxExpr),
    /// `ROW("Alias", <expr>, ...)`
    Row {
        projections: Vec<(String, DaxExpr)>,
    },
    /// `ALL('Table')` or `VALUES('Table'[Column])` or `'Table'` reference
    TableRef(String),
    /// `VALUES('Dim'[Level])` or `ALL('Dim'[Level])`
    ColumnValues(DaxColumnRef),
    /// Reference to a `DEFINE VAR` table identifier
    VarRef(String),
    /// Row/value constructor `{ "A", "B" }`
    TableConstructor(Vec<DaxExpr>),
}

/// Scalar binary operators in DAX.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaxBinOp {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Neq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    And,
    Or,
}

/// Scalar DAX expressions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DaxExpr {
    ColumnRef(DaxColumnRef),
    MeasureRef(String),
    VarRef(String),
    Call {
        name: String,
        args: Vec<DaxExpr>,
    },
    Bin {
        left: Box<DaxExpr>,
        op: DaxBinOp,
        right: Box<DaxExpr>,
    },
    UnaryNot(Box<DaxExpr>),
    UnaryNeg(Box<DaxExpr>),
    In {
        lhs: Box<DaxExpr>,
        rhs: Vec<DaxExpr>,
    },
    Str(String),
    Num(f64),
    Bool(bool),
}
