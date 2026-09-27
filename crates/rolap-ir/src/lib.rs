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

pub mod normalize;
pub mod olap;
pub mod resolver;

/// A node in the OLAP IR: the multidimensional query as the client meant
/// it, prior to relational lowering.
///
/// This is a placeholder enum sketching the shape described in the
/// architecture doc; fields and variants will be fleshed out during
/// Phase 1/2 of the roadmap.
#[derive(Debug, Clone)]
pub enum OlapNode {
    /// Scan of a single cube, the root of most query trees.
    CubeScan {
        /// Name of the cube being scanned.
        cube: String,
    },
    /// A resolved set of dimension members (e.g. `[Time].[2024].Children`).
    MemberSet {
        /// Dotted path to the hierarchy/level this set is drawn from.
        hierarchy: String,
    },
    /// A `WITH MEMBER`-defined calculated measure or member.
    CalculatedMember {
        /// The member's name as referenced in MDX.
        name: String,
    },
    /// A `TopCount`/`TopK`-style restriction over a set.
    TopK {
        /// Number of members to keep.
        n: u32,
    },
    /// A row-security predicate injected by the semantic layer's role
    /// evaluation, applied before this node is lowered to Relational IR.
    SecurityFilter {
        /// Human-readable description of the predicate, for `EXPLAIN MDX`.
        description: String,
    },
}

/// A node in the Relational IR: the optimized physical plan, ready for
/// dialect-specific SQL generation by `rolap-sql`.
#[derive(Debug, Clone)]
pub enum RelNode {
    /// A join between two relational sub-plans.
    Join {
        /// Join condition, as a placeholder string pending a real
        /// expression type.
        on: String,
    },
    /// An aggregation over a relational sub-plan.
    Aggregate {
        /// Group-by columns.
        group_by: Vec<String>,
    },
    /// A filter predicate over a relational sub-plan.
    Filter {
        /// Predicate, as a placeholder string pending a real expression
        /// type.
        predicate: String,
    },
}

/// Lowers an OLAP IR tree to a Relational IR tree.
///
/// TODO: real implementation. This is the "optimizer" referenced in
/// `docs/ARCHITECTURE.md` — grain resolution, join planning against
/// `rolap-semantic`'s relationship metadata, and predicate pushdown all
/// happen here.
pub fn lower(_olap: &OlapNode) -> Result<RelNode, Error> {
    Err(Error::NotImplemented("OLAP IR -> Relational IR lowering"))
}

/// Errors from OLAP IR construction or lowering.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Catch-all until this crate has a real implementation.
    #[error("not yet implemented: {0}")]
    NotImplemented(&'static str),
}
