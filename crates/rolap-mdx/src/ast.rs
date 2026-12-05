//! MDX Abstract Syntax Tree (AST) for v1 grammar.
//!
//! Grammar scope per `docs/SPEC.md` §4:
//! ```text
//! SELECT <axis_spec> [, <axis_spec>...] FROM <cube> [WHERE <slicer>]
//! Members, Children
//! CrossJoin, Filter, Order, TopCount, NonEmpty
//! WITH MEMBER (basic calculated measures)
//! NON EMPTY
//! ```

use serde::{Deserialize, Serialize};

use crate::error::Span;

/// Top-level MDX SELECT statement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectStatement {
    pub with_clause: Option<WithClause>,
    pub select: SelectBody,
}

/// Top-level `DRILLTHROUGH [MAXROWS N] SELECT ...` statement (ADR-0023).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrillthroughStatement {
    pub max_rows: Option<u32>,
    pub select: SelectStatement,
}

/// Either an MDX `SELECT` statement or a `DRILLTHROUGH` statement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MdxStatement {
    Select(SelectStatement),
    Drillthrough(DrillthroughStatement),
}

/// Optional WITH clause for calculated members/sets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WithClause {
    pub items: Vec<WithItem>,
}

/// Item in WITH clause.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum WithItem {
    /// WITH MEMBER [Cube].[Name] AS 'expression'
    Member {
        name: MemberName,
        expression: String,
        format_string: Option<String>,
        solve_order: Option<i32>,
    },
    /// WITH SET [Cube].[Name] AS 'expression'
    Set {
        name: MemberName,
        expression: String,
    },
}

/// Main SELECT body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectBody {
    pub axes: Vec<AxisSpec>,
    pub from: FromClause,
    pub where_clause: Option<WhereClause>,
    pub cell_properties: Option<CellProperties>,
}

/// Axis specification: NON EMPTY? expr ON COLUMNS|ROWS|...
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AxisSpec {
    pub non_empty: bool,
    pub set_expression: SetExpression,
    pub axis_name: AxisName,
    /// `DIMENSION PROPERTIES <p>[, <p>...]` of this axis, as sent.
    ///
    /// Excel asks for `PARENT_UNIQUE_NAME` on every axis it refreshes. The
    /// MDDataSet answer must then declare the property in `HierarchyInfo` and
    /// carry it on each member, or the client has no parent link for the
    /// member it just read.
    #[serde(default)]
    pub dimension_properties: Vec<String>,
}

/// Axis name: COLUMNS (0), ROWS (1), PAGE (2), CHAPTER (3), SECTIONS (4), or integer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AxisName {
    Columns,
    Rows,
    Page,
    Chapter,
    Sections,
    Number(u32),
}

impl AxisName {
    pub fn ordinal(&self) -> u32 {
        match self {
            AxisName::Columns => 0,
            AxisName::Rows => 1,
            AxisName::Page => 2,
            AxisName::Chapter => 3,
            AxisName::Sections => 4,
            AxisName::Number(n) => *n,
        }
    }
}

/// FROM clause - cube or subquery.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FromClause {
    Cube { name: String, span: Span },
    Subquery(Box<SelectStatement>),
}

/// WHERE clause (slicer axis).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WhereClause {
    pub set_expression: SetExpression,
}

/// CELL PROPERTIES clause.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CellProperties {
    pub properties: Vec<String>,
}

/// Member name with optional qualified path: [Dim].[Hier].[Level].[Member]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemberName {
    pub segments: Vec<String>,
}

impl MemberName {
    pub fn new(segments: Vec<String>) -> Self {
        Self { segments }
    }
}

/// Set expression - the core recursive type for all set operations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SetExpression {
    /// [Dimension].[Hierarchy].[Level].MEMBERS
    Members {
        dimension: String,
        hierarchy: Option<String>,
        level: Option<String>,
    },
    /// [Dimension].[Hierarchy].[Level].CHILDREN
    Children {
        dimension: String,
        hierarchy: Option<String>,
        level: Option<String>,
        member: MemberReference,
    },
    /// CROSSJOIN(set1, set2, ...)
    CrossJoin(Vec<SetExpression>),
    /// FILTER(set, predicate)
    Filter {
        set: Box<SetExpression>,
        predicate: FilterPredicate,
    },
    /// ORDER(set, expression, ASC|DESC|BASC|BDESC)
    Order {
        set: Box<SetExpression>,
        expression: String,
        direction: OrderDirection,
        numeric: bool,
    },
    /// TOPCOUNT(set, n, measure)
    TopCount {
        set: Box<SetExpression>,
        count: u32,
        measure: String,
    },
    /// DRILLDOWNLEVEL(set[, level]) — corpus-driven (drilldown-*.mdx,
    /// `04-functions/hierarchize-addcalculatedmembers.mdx`); not in the
    /// SPEC §4 function list, supported because the corpus uses it
    /// (corpus-driven scope per docs/TESTING.md §2).
    ///
    /// `level: None` is the single-argument form Excel sends when a field is
    /// dropped on an axis (`DrilldownLevel({[Product].[All Products]})`): drill
    /// one level below each member's own level.
    DrilldownLevel {
        set: Box<SetExpression>,
        level: Option<MemberReference>,
    },
    /// A set function this engine treats as the identity of its argument:
    /// `HIERARCHIZE(set)` (orders a set; every set we build is already in
    /// hierarchical order) and `ADDCALCULATEDMEMBERS(set)` (adds a
    /// hierarchy's calculated members; this engine has none).
    ///
    /// Excel wraps every axis set in both, so rejecting them rejects every
    /// PivotTable refresh: `SELECT NON EMPTY
    /// Hierarchize(AddCalculatedMembers({DrilldownLevel({[Product].[All
    /// Products]})})) ...`. The wrapper name is kept so `Display` and the IR
    /// round-trip the query the client actually sent.
    Identity {
        function: String,
        set: Box<SetExpression>,
    },
    /// NONEMPTY(set, measure?)
    NonEmpty {
        set: Box<SetExpression>,
        measure: Option<String>,
    },
    /// Explicit member reference: [Dim].[Hier].[Member]
    Member(MemberReference),
    /// Tuple: (member1, member2, ...) — may mix plain and calculated refs.
    Tuple(Vec<TupleMember>),
    /// Set literal: { expr1, expr2, ... }
    SetLiteral(Vec<SetExpression>),
    /// Named set reference: [Cube].[SetName]
    NamedSet(String),
    /// Calculated member reference
    CalculatedMember(String),
}

/// Member reference: [Dimension].[Hierarchy].[Level].[Member] or just [Member].
/// Carries its source `Span` so the resolver can report `UnknownMember`
/// at the right position (SPEC §1.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemberReference {
    pub unique_name: String,
    pub dimension: Option<String>,
    pub hierarchy: Option<String>,
    pub level: Option<String>,
    pub name: String,
    pub span: Span,
}

impl MemberReference {
    pub fn new(unique_name: String) -> Self {
        Self {
            unique_name,
            dimension: None,
            hierarchy: None,
            level: None,
            name: String::new(),
            span: Span::new(0, 0, 0, 0),
        }
    }
}

/// One element of an MDX tuple: a plain member or a calculated reference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TupleMember {
    Member(MemberReference),
    Calculated(String),
}

/// Order direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderDirection {
    Asc,
    Desc,
    BAsc,
    BDesc,
}

/// Filter predicate (simplified - full predicate AST in rolap-ir/rbac).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterPredicate {
    pub expression: String,
}

// ── Canonical Display (round-trip: parse → Display → parse ≡) ─────────

use std::fmt;

fn bracketed(name: &str, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "[{name}]")
}

impl fmt::Display for SelectStatement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(with) = &self.with_clause {
            write!(f, "{with} ")?;
        }
        write!(f, "{}", self.select)
    }
}

impl fmt::Display for DrillthroughStatement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DRILLTHROUGH ")?;
        if let Some(n) = self.max_rows {
            write!(f, "MAXROWS {n} ")?;
        }
        write!(f, "{}", self.select)
    }
}

impl fmt::Display for MdxStatement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MdxStatement::Select(s) => write!(f, "{s}"),
            MdxStatement::Drillthrough(d) => write!(f, "{d}"),
        }
    }
}

impl fmt::Display for WithClause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WITH ")?;
        for (i, item) in self.items.iter().enumerate() {
            if i > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{item}")?;
        }
        Ok(())
    }
}

impl fmt::Display for WithItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WithItem::Member {
                name,
                expression,
                format_string,
                solve_order,
            } => {
                write!(f, "MEMBER {name} AS {expression}")?;
                if let Some(fmt_str) = format_string {
                    write!(f, ", FORMAT_STRING = '{fmt_str}'")?;
                }
                if let Some(n) = solve_order {
                    write!(f, ", SOLVE_ORDER = {n}")?;
                }
                Ok(())
            }
            WithItem::Set { name, expression } => {
                write!(f, "SET {name} AS {expression}")
            }
        }
    }
}

impl fmt::Display for SelectBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SELECT ")?;
        for (i, axis) in self.axes.iter().enumerate() {
            if i > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{axis}")?;
        }
        write!(f, " FROM {}", self.from)?;
        if let Some(w) = &self.where_clause {
            write!(f, " {w}")?;
        }
        if let Some(c) = &self.cell_properties {
            write!(f, " {c}")?;
        }
        Ok(())
    }
}

impl fmt::Display for AxisSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.non_empty {
            write!(f, "NON EMPTY ")?;
        }
        write!(f, "{}", self.set_expression)?;
        if !self.dimension_properties.is_empty() {
            write!(
                f,
                " DIMENSION PROPERTIES {}",
                self.dimension_properties.join(", ")
            )?;
        }
        write!(f, " ON {}", self.axis_name)
    }
}

impl fmt::Display for AxisName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AxisName::Columns => write!(f, "COLUMNS"),
            AxisName::Rows => write!(f, "ROWS"),
            AxisName::Page => write!(f, "PAGE"),
            AxisName::Chapter => write!(f, "CHAPTER"),
            AxisName::Sections => write!(f, "SECTIONS"),
            AxisName::Number(n) => write!(f, "{n}"),
        }
    }
}

impl fmt::Display for FromClause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FromClause::Cube { name, .. } => bracketed(name, f),
            FromClause::Subquery(q) => write!(f, "( {q} )"),
        }
    }
}

impl fmt::Display for WhereClause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WHERE {}", self.set_expression)
    }
}

impl fmt::Display for CellProperties {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CELL PROPERTIES ")?;
        for (i, p) in self.properties.iter().enumerate() {
            if i > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{p}")?;
        }
        Ok(())
    }
}

impl fmt::Display for MemberName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, s) in self.segments.iter().enumerate() {
            if i > 0 {
                write!(f, ".")?;
            }
            bracketed(s, f)?;
        }
        Ok(())
    }
}

impl fmt::Display for MemberReference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.unique_name)
    }
}

impl fmt::Display for TupleMember {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TupleMember::Member(m) => write!(f, "{m}"),
            TupleMember::Calculated(name) => write!(f, "{name}"),
        }
    }
}

impl fmt::Display for OrderDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OrderDirection::Asc => write!(f, "ASC"),
            OrderDirection::Desc => write!(f, "DESC"),
            OrderDirection::BAsc => write!(f, "BASC"),
            OrderDirection::BDesc => write!(f, "BDESC"),
        }
    }
}

impl fmt::Display for SetExpression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SetExpression::Members {
                dimension,
                hierarchy,
                level,
            } => {
                bracketed(dimension, f)?;
                if let Some(h) = hierarchy {
                    write!(f, ".")?;
                    bracketed(h, f)?;
                }
                if let Some(l) = level {
                    write!(f, ".")?;
                    bracketed(l, f)?;
                }
                write!(f, ".MEMBERS")
            }
            SetExpression::Children { member, .. } => write!(f, "{member}.Children"),
            SetExpression::CrossJoin(sets) => {
                write!(f, "CrossJoin(")?;
                for (i, s) in sets.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{s}")?;
                }
                write!(f, ")")
            }
            SetExpression::Filter { set, predicate } => {
                write!(f, "Filter({set}, {})", predicate.expression)
            }
            SetExpression::Order {
                set,
                expression,
                direction,
                ..
            } => write!(f, "Order({set}, {expression}, {direction})"),
            SetExpression::TopCount {
                set,
                count,
                measure,
            } => {
                write!(f, "TopCount({set}, {count}, {measure})")
            }
            SetExpression::DrilldownLevel { set, level } => {
                write!(f, "DrilldownLevel({set}")?;
                if let Some(l) = level {
                    write!(f, ", {l}")?;
                }
                write!(f, ")")
            }
            SetExpression::Identity { function, set } => write!(f, "{function}({set})"),
            SetExpression::NonEmpty { set, measure } => {
                write!(f, "NonEmpty({set}")?;
                if let Some(m) = measure {
                    write!(f, ", {m}")?;
                }
                write!(f, ")")
            }
            SetExpression::Member(m) => write!(f, "{m}"),
            SetExpression::Tuple(members) => {
                write!(f, "(")?;
                for (i, m) in members.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{m}")?;
                }
                write!(f, ")")
            }
            SetExpression::SetLiteral(sets) => {
                write!(f, "{{")?;
                for (i, s) in sets.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{s}")?;
                }
                write!(f, "}}")
            }
            SetExpression::NamedSet(name) => write!(f, "{name}"),
            SetExpression::CalculatedMember(name) => write!(f, "{name}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_axis_name_ordinal() {
        assert_eq!(AxisName::Columns.ordinal(), 0);
        assert_eq!(AxisName::Rows.ordinal(), 1);
        assert_eq!(AxisName::Page.ordinal(), 2);
        assert_eq!(AxisName::Number(5).ordinal(), 5);
    }

    #[test]
    fn test_member_name() {
        let m = MemberName::new(vec![
            "Time".to_string(),
            "1997".to_string(),
            "Q1".to_string(),
        ]);
        assert_eq!(m.to_string(), "[Time].[1997].[Q1]");
    }

    #[test]
    fn test_tuple_mixes_plain_and_calculated() {
        let t = SetExpression::Tuple(vec![
            TupleMember::Member(MemberReference::new("[Time].[1997]".to_string())),
            TupleMember::Calculated("[Measures].[Profit]".to_string()),
        ]);
        match t {
            SetExpression::Tuple(members) => assert_eq!(members.len(), 2),
            _ => panic!("expected Tuple"),
        }
    }

    #[test]
    fn test_member_carries_unique_name() {
        let m = MemberReference {
            unique_name: "[Time].[1997].[Q1]".to_string(),
            dimension: Some("Time".to_string()),
            hierarchy: None,
            level: Some("Quarter".to_string()),
            name: "Q1".to_string(),
            span: crate::error::Span::new(10, 28, 0, 0),
        };
        assert_eq!(m.unique_name, "[Time].[1997].[Q1]");
    }
}
