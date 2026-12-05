//! OLAP IR types (Phase 2 Step 2.2).
//!
//! The multidimensional query as the client meant it — zero backend
//! knowledge. See `PLAN.md` Step 2.2 and `SPEC.md` §1.4.

use serde::{Deserialize, Serialize};

use rolap_mdx::ast::{AxisName, OrderDirection};
use rolap_mdx::error::Span;

/// A resolved member reference: dimension-qualified unique name plus the
/// source span for error reporting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRef {
    pub unique_name: String,
    pub dimension: Option<String>,
    pub name: String,
    pub span: Span,
}

/// One axis of a resolved query (rows/columns/... with its set).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Axis {
    pub name: AxisName,
    pub set: MemberSet,
    pub non_empty: bool,
    /// `DIMENSION PROPERTIES` the client asked for on this axis. Carried
    /// through to the MDDataSet answer: a property the client requested and
    /// the answer omits is a member with no parent link.
    #[serde(default)]
    pub dimension_properties: Vec<String>,
}

/// Which set operation a [`MemberSet`] represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemberSetKind {
    Members,
    Children,
    CrossJoin,
    Filter,
    Order,
    TopCount,
    NonEmpty,
    Explicit,
    Tuple,
    Drilldown,
}

/// A resolved set of dimension members.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemberSet {
    pub kind: MemberSetKind,
    pub dimension: Option<String>,
    pub hierarchy: Option<String>,
    pub level: Option<String>,
    pub member: Option<MemberRef>,
    #[serde(default)]
    pub children: Vec<MemberSet>,
    pub top_n: Option<u32>,
    pub measure: Option<String>,
    pub order_dir: Option<OrderDirection>,
    pub filter_expr: Option<String>,
}

/// A `WITH MEMBER`-defined calculated member (expression stored opaquely;
/// parsed in a later phase).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalculatedMember {
    pub name: String,
    pub expression: String,
    pub format_string: Option<String>,
}

/// The OLAP IR: multidimensional query tree with security predicates
/// already injected (ADR-0001).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum OlapIr {
    CubeScan {
        cube: String,
        role: Option<String>,
    },
    Slice {
        source: Box<OlapIr>,
        slicer: MemberSet,
    },
    Project {
        source: Box<OlapIr>,
        axes: Vec<Axis>,
        /// `CELL PROPERTIES` as the client sent them (empty = none sent).
        cell_properties: Vec<String>,
    },
    Filter {
        source: Box<OlapIr>,
        predicate: rolap_semantic::rbac::Predicate,
    },
    With {
        members: Vec<CalculatedMember>,
        body: Box<OlapIr>,
    },
    /// Unaggregated row-level `DRILLTHROUGH [MAXROWS N]` query (ADR-0023).
    Drillthrough {
        source: Box<OlapIr>,
        max_rows: Option<u32>,
    },
}

/// Errors from semantic resolution. Every variant carries the AST [`Span`]
/// that caused it (SPEC §1.3).
#[derive(Debug, Clone, thiserror::Error, Serialize, Deserialize)]
pub enum ResolverError {
    #[error("unknown cube '{name}' at {span:?}")]
    UnknownCube { name: String, span: Span },
    #[error("unknown member '{name}' at {span:?}")]
    UnknownMember { name: String, span: Span },
    #[error("unknown function '{name}' at {span:?}")]
    UnknownFunction { name: String, span: Span },
    #[error("type mismatch: expected {expected}, found {found} at {span:?}")]
    TypeMismatch {
        expected: String,
        found: String,
        span: Span,
    },
    #[error("access denied for role '{role}' at {span:?}")]
    AccessDenied { role: String, span: Span },
    #[error("function '{function}' expects {expected} argument(s), found {found} at {span:?}")]
    InvalidArgCount {
        function: String,
        expected: usize,
        found: usize,
        span: Span,
    },
    #[error("invalid predicate '{message}' at {span:?}")]
    InvalidPredicate { message: String, span: Span },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ir_types_group_by_kind() {
        let set = MemberSet {
            kind: MemberSetKind::CrossJoin,
            dimension: None,
            hierarchy: None,
            level: None,
            member: None,
            children: vec![
                MemberSet {
                    kind: MemberSetKind::Explicit,
                    dimension: Some("Measures".to_string()),
                    hierarchy: None,
                    level: None,
                    member: Some(MemberRef {
                        unique_name: "[Measures].[Unit Sales]".to_string(),
                        dimension: Some("Measures".to_string()),
                        name: "Unit Sales".to_string(),
                        span: Span::new(0, 0, 0, 0),
                    }),
                    children: vec![],
                    top_n: None,
                    measure: None,
                    order_dir: None,
                    filter_expr: None,
                },
                MemberSet {
                    kind: MemberSetKind::Children,
                    dimension: Some("Time".to_string()),
                    hierarchy: None,
                    level: None,
                    member: Some(MemberRef {
                        unique_name: "[Time].[1997]".to_string(),
                        dimension: Some("Time".to_string()),
                        name: "1997".to_string(),
                        span: Span::new(0, 0, 0, 0),
                    }),
                    children: vec![],
                    top_n: None,
                    measure: None,
                    order_dir: None,
                    filter_expr: None,
                },
            ],
            top_n: None,
            measure: None,
            order_dir: None,
            filter_expr: None,
        };
        assert_eq!(set.children.len(), 2);
        assert_eq!(set.kind, MemberSetKind::CrossJoin);
    }

    #[test]
    fn resolver_errors_carry_spans() {
        let err = ResolverError::UnknownCube {
            name: "Nope".to_string(),
            span: Span::new(7, 14, 0, 0),
        };
        let msg = err.to_string();
        assert!(msg.contains("Nope"));
    }
}
