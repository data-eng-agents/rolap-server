//! OLAP IR and Relational IR: the semantic query core.
//!
//! `rolap-mdx`'s AST is resolved against `rolap-semantic`'s schema into the
//! **OLAP IR** below (still multidimensional in shape — cube scans, member
//! sets, calculated members). Role-based security predicates are injected
//! into the OLAP IR at this stage, *before* lowering to the **Relational
//! IR** that `rolap-sql` compiles into backend SQL.
//!
//! See `docs/ARCHITECTURE.md#33-rolap-ir--olap-ir--relational-ir-the-core`
//! for why this ordering matters (calculated members must not be able to
//! reconstruct row-security-restricted values by querying around a
//! predicate applied only at the SQL layer).

pub mod lower;
pub mod normalize;
pub mod olap;
pub mod rel;
pub mod resolver;
pub mod router;

pub use lower::{lower, LowerError};
pub use normalize::normalize_ir;

pub use olap::{
    Axis, CalculatedMember, MemberRef, MemberSet, MemberSetKind, OlapIr, ResolverError,
};
pub use rel::{
    AggExpr, Aggregation, AxisColumnMeta, BinOp, Expr, JoinKind, MeasureShorthandMeta, OffsetUnit,
    RelNode, RelPlan, RelTimePart, SlicerMember, SortDir,
};
pub use resolver::Resolver;
pub use router::{route_cube, ExecutionPath, RoutingPolicy};
