//! OLAP IR → Relational IR lowering (Phase 3 Step 3.1).
//!
//! Maps every OLAP IR node to a backend-agnostic physical plan (see
//! `PLAN.md` Step 3.1, `SPEC.md` §1.1):
//!
//! - `CubeScan` → `Scan` of the fact table.
//! - `MemberSet` → dimension joins (on `join` metadata) + member-equality
//!   filters on level columns + per-axis grouping. Mixed-level set literals
//!   (subtotals) become `Union` branches padded to a common schema.
//! - `Order`/`TopCount` → `Sort` (+ `Limit` for `TopCount`).
//! - `CalculatedMember` → scalar expression over already-lowered measure
//!   aliases (parsed by `rolap_mdx::expr`; inlined transitively, WITH first,
//!   then cube-level calculated measures, with a cycle guard).
//! - Security `Filter` → the **outermost** `Filter` node, directly below the
//!   `Aggregate` — ADR-0001 preserved structurally: a calculated member can
//!   never observe rows the predicate removed, because every row it sees
//!   passed the security filter first.
//!
//! Plan shape (root first):
//! `Limit? → Sort? → Project? → Aggregate → Filter(security)? →
//! Filter(axis+slicer)? → Join* → Scan(fact)`; `Union` replaces the top for
//! mixed-level axes, with one such chain per branch.
//!
//! Deliberate limitations (fail closed, never silently dropped):
//! - `Filter()` set function → [`LowerError::UnsupportedShape`] (no corpus
//!   seed uses it; `test-workspace/tests/mdx/` is the scope driver).
//! - `NON EMPTY` / `NonEmpty` sets lower as their inner set; empty-cell
//!   omission is cellset work (Step 3.4).
//! - Tuple children of one dimension lower as UNION (the resolver collapses
//!   set literals into `Tuple`); children spanning dimensions lower as a
//!   cross product (true tuple). A mixed-dimension *set literal* would take
//!   the cross path — out of v1 scope, no corpus case.
//! - Identical-grouping union branches merge via `OR` (assumes disjoint
//!   alternatives — true for distinct member values; exact-duplicate members
//!   would collapse, out of v1 scope).
//! - Member values parse as `f64` → `Num`, else `Str` (documented; revisit
//!   with typed level columns, Step 3.6).
//! - `BAsc`/`BDesc` map to `Asc`/`Desc` (break-hierarchy nuance ignored).

use std::collections::{BTreeMap, BTreeSet};

use rolap_mdx::ast::OrderDirection;
use rolap_semantic::rbac::{CmpOp, Literal, Operand, Predicate};
use rolap_semantic::{
    Aggregation as SemanticAggregation, Cube, Dimension, Level, Measure, SemanticModel,
};

use super::olap::{Axis, CalculatedMember, MemberRef, MemberSet, MemberSetKind, OlapIr};
use super::rel::{AggExpr, Aggregation, BinOp, Expr, RelNode, RelPlan, SortDir};

/// Lowering failures. Every variant names what could not be lowered and why
/// — lowering fails closed, never by silently dropping a predicate or set.
#[derive(Debug, thiserror::Error)]
pub enum LowerError {
    #[error("unknown cube '{0}'")]
    UnknownCube(String),
    #[error("unknown dimension '{0}'")]
    UnknownDimension(String),
    #[error("unknown level '{level}' in dimension '{dimension}'")]
    UnknownLevel { dimension: String, level: String },
    #[error("unknown measure '{0}'")]
    UnknownMeasure(String),
    #[error("unknown attribute '{0}'")]
    UnknownAttribute(String),
    #[error("ambiguous attribute '{0}' (matches more than one dimension column)")]
    AmbiguousAttribute(String),
    #[error("unknown member '{0}'")]
    UnknownMember(String),
    #[error("unresolved session attribute '{0}'")]
    UnresolvedSessionAttr(String),
    #[error("cyclic calculated member '{0}'")]
    CyclicCalculatedMember(String),
    #[error("sort measure '{0}' is not projected on any axis")]
    MissingSortMeasure(String),
    #[error("bad calculated-member expression: {0}")]
    BadExpression(String),
    #[error("unsupported query shape for lowering: {0}")]
    UnsupportedShape(String),
}

/// Lower an OLAP IR tree to a [`RelPlan`] against `model`, resolving
/// `$user.*`/`$session.*` attributes from `session`.
///
/// `session` maps the exact predicate token (e.g. `"$user.store_country"`)
/// to its value. Unbound attributes fail closed
/// ([`LowerError::UnresolvedSessionAttr`]) — an unfiltered plan is the one
/// outcome that must never happen by accident.
pub fn lower(
    olap: &OlapIr,
    model: &SemanticModel,
    session: &BTreeMap<String, String>,
) -> Result<RelPlan, LowerError> {
    let q = destructure(olap)?;
    let cube = model
        .cube(q.cube)
        .ok_or_else(|| LowerError::UnknownCube(q.cube.to_string()))?;
    let mut ctx = LowerCtx {
        cube,
        session,
        with_members: q
            .with_members
            .iter()
            .map(|m| (m.name.clone(), *m))
            .collect(),
        sort_specs: Vec::new(),
        limit: None,
    };

    // Axes in ordinal order (resolver preserves query order, but ordinal
    // indexing must not depend on it).
    let mut axes: Vec<&Axis> = q.axes;
    axes.sort_by_key(|a| a.name.ordinal());

    // Slicer contributes global filters only — never grouping (SPEC §1.1).
    // Multi-grain slicers (unions over levels) are out of v1 scope.
    let slicer_filters = match q.slicer {
        Some(s) => {
            let branches = merge_union(expand_set(s, &mut ctx)?);
            if branches.len() != 1 {
                return Err(LowerError::UnsupportedShape(
                    "multi-grain slicer (union over levels) is out of v1 scope".to_string(),
                ));
            }
            branches
                .into_iter()
                .next()
                .map(|b| b.filters)
                .unwrap_or_default()
        }
        None => Vec::new(),
    };

    // Per-axis branches + measure refs (axis order).
    let mut axes_branches: Vec<Vec<Branch>> = Vec::with_capacity(axes.len());
    let mut measure_refs: Vec<String> = Vec::new();
    for axis in &axes {
        axes_branches.push(merge_union(expand_set(&axis.set, &mut ctx)?));
        collect_measures(&axis.set, &mut measure_refs);
    }

    let resolved = resolve_measures(&measure_refs, &ctx)?;
    let measure_columns: Vec<String> = resolved.outputs.iter().map(|o| o.alias.clone()).collect();

    // Sort keys reference projected measure aliases (validated present).
    let mut sort_keys: Vec<(String, SortDir)> = Vec::new();
    for (unique_name, dir) in &ctx.sort_specs {
        let alias = last_segment(unique_name);
        if !measure_columns.contains(&alias) {
            return Err(LowerError::MissingSortMeasure(unique_name.clone()));
        }
        sort_keys.push((alias, *dir));
    }

    let axis_columns: Vec<Vec<String>> =
        axes_branches.iter().map(|b| union_group_cols(b)).collect();

    // Hierarchy (dimension) name per axis — from the axis sets' dimension.
    // Measures axes report "[Measures]" (eMondrian's hierarchy name).
    let axis_hierarchies: Vec<String> = axes
        .iter()
        .enumerate()
        .map(|(i, a)| {
            axis_hierarchy_name(&a.set).unwrap_or_else(|| {
                let cols = axis_columns.get(i).cloned().unwrap_or_default();
                if cols.is_empty() {
                    "[Measures]".to_string()
                } else {
                    cols.first().cloned().unwrap_or_default()
                }
            })
        })
        .collect();

    // Cross product of per-axis branches: every axis combination is a group.
    let mut combined = vec![Branch::empty()];
    for branches in &axes_branches {
        combined = cross_branches(combined, branches);
    }

    let security = q.security.map(|p| lower_predicate(p, &ctx)).transpose()?;

    let needed = needed_dims(cube, &combined, &slicer_filters, security.as_ref());
    let parts = PlanParts {
        slicer: slicer_filters,
        security,
        base: build_base(cube, &needed),
        aggregates: resolved.aggregates,
        outputs: resolved
            .outputs
            .iter()
            .map(|o| {
                (
                    o.alias.clone(),
                    o.expr
                        .clone()
                        .unwrap_or_else(|| Expr::Column(o.alias.clone())),
                )
            })
            .collect(),
    };

    let mut top = if combined.len() == 1 {
        build_branch(&combined[0], &parts, &Projection::Single)
    } else {
        let common = union_group_cols(&combined);
        RelNode::Union {
            inputs: combined
                .iter()
                .map(|b| {
                    build_branch(
                        b,
                        &parts,
                        &Projection::Padded {
                            common: common.clone(),
                        },
                    )
                })
                .collect(),
        }
    };
    if !sort_keys.is_empty() {
        top = RelNode::Sort {
            source: Box::new(top),
            keys: sort_keys,
        };
    }
    if let Some(n) = ctx.limit {
        top = RelNode::Limit {
            source: Box::new(top),
            n,
        };
    }

    Ok(RelPlan {
        root: top,
        cube_name: cube.name.clone(),
        axis_columns,
        axis_hierarchies,
        measure_columns,
        fact_table: cube.fact_table.clone(),
    })
}

// ── Query destructure ────────────────────────────────────────────────

struct Query<'a> {
    cube: &'a str,
    security: Option<&'a Predicate>,
    with_members: Vec<&'a CalculatedMember>,
    slicer: Option<&'a MemberSet>,
    axes: Vec<&'a Axis>,
}

/// Unwrap the resolver's fixed nesting (any order) into its layers. Anything
/// else — duplicate layers, missing cube — is an unsupported shape.
fn destructure(ir: &OlapIr) -> Result<Query<'_>, LowerError> {
    let mut q = Query {
        cube: "",
        security: None,
        with_members: Vec::new(),
        slicer: None,
        axes: Vec::new(),
    };
    let mut node = ir;
    loop {
        match node {
            OlapIr::Filter { source, predicate } => {
                if q.security.is_some() {
                    return Err(LowerError::UnsupportedShape(
                        "nested security filters".to_string(),
                    ));
                }
                q.security = Some(predicate);
                node = source;
            }
            OlapIr::With { members, body } => {
                q.with_members.extend(members);
                node = body;
            }
            OlapIr::Slice { source, slicer } => {
                if q.slicer.is_some() {
                    return Err(LowerError::UnsupportedShape("multiple slicers".to_string()));
                }
                q.slicer = Some(slicer);
                node = source;
            }
            OlapIr::Project { source, axes } => {
                if !q.axes.is_empty() {
                    return Err(LowerError::UnsupportedShape(
                        "nested axis projects".to_string(),
                    ));
                }
                q.axes.extend(axes.iter());
                node = source;
            }
            OlapIr::CubeScan { cube, .. } => {
                q.cube = cube;
                break;
            }
        }
    }
    if q.cube.is_empty() {
        return Err(LowerError::UnsupportedShape(
            "missing cube scan".to_string(),
        ));
    }
    Ok(q)
}

struct LowerCtx<'a> {
    cube: &'a Cube,
    session: &'a BTreeMap<String, String>,
    with_members: BTreeMap<String, &'a CalculatedMember>,
    sort_specs: Vec<(String, SortDir)>,
    limit: Option<u32>,
}

// ── Branches ─────────────────────────────────────────────────────────

/// One conjunctive group-by alternative: member equalities + group columns.
#[derive(Debug, Clone)]
struct Branch {
    filters: Vec<Expr>,
    group_cols: Vec<String>,
}

impl Branch {
    fn empty() -> Self {
        Self {
            filters: Vec::new(),
            group_cols: Vec::new(),
        }
    }
}

/// The hierarchy (dimension) name an axis set belongs to, if it declares
/// one. Explicit sets carry it on the member; function sets on the set.
fn axis_hierarchy_name(set: &MemberSet) -> Option<String> {
    if let Some(m) = &set.member {
        if let Some(d) = &m.dimension {
            if !d.eq_ignore_ascii_case("measures") {
                return Some(d.clone());
            }
        }
    }
    set.dimension
        .as_ref()
        .filter(|d| !d.eq_ignore_ascii_case("measures"))
        .cloned()
        .or_else(|| {
            // Members/Children sets carry the dimension on the set itself.
            set.children
                .first()
                .and_then(|c| c.dimension.clone())
                .filter(|d| !d.eq_ignore_ascii_case("measures"))
        })
}

/// Cartesian product of branch lists (axes, crossjoins, tuples).
fn cross_branches(left: Vec<Branch>, right: &[Branch]) -> Vec<Branch> {
    let mut out = Vec::with_capacity(left.len() * right.len().max(1));
    for a in &left {
        for b in right {
            let mut group_cols = a.group_cols.clone();
            for c in &b.group_cols {
                if !group_cols.contains(c) {
                    group_cols.push(c.clone());
                }
            }
            let mut filters = a.filters.clone();
            filters.extend(b.filters.iter().cloned());
            out.push(Branch {
                filters,
                group_cols,
            });
        }
    }
    out
}

/// Union semantics: branches with identical grouping merge via `OR` of their
/// conjunctions (first-seen group order is kept for determinism). A branch
/// with no filters covers all rows, so any merged group containing one
/// stays unfiltered.
fn merge_union(branches: Vec<Branch>) -> Vec<Branch> {
    let mut order: Vec<Vec<String>> = Vec::new();
    let mut groups: BTreeMap<Vec<String>, Vec<Vec<Expr>>> = BTreeMap::new();
    for b in branches {
        groups
            .entry(b.group_cols.clone())
            .or_insert_with(|| {
                order.push(b.group_cols.clone());
                Vec::new()
            })
            .push(b.filters);
    }
    order
        .into_iter()
        .map(|g| {
            let lists = groups.remove(&g).unwrap_or_default();
            let filters = if lists.len() == 1 {
                lists.into_iter().next().unwrap_or_default()
            } else if lists.iter().any(|f| f.is_empty()) {
                Vec::new()
            } else {
                let mut ors = lists.into_iter().map(and_all).peekable();
                let mut acc = ors.next().expect("union of non-empty filter lists");
                for e in ors {
                    acc = Expr::Binary {
                        left: Box::new(acc),
                        op: BinOp::Or,
                        right: Box::new(e),
                    };
                }
                vec![acc]
            };
            Branch {
                filters,
                group_cols: g,
            }
        })
        .collect()
}

fn and_all(filters: Vec<Expr>) -> Expr {
    let mut it = filters.into_iter();
    let mut acc = it.next().expect("and_all of non-empty filters");
    for e in it {
        acc = Expr::Binary {
            left: Box::new(acc),
            op: BinOp::And,
            right: Box::new(e),
        };
    }
    acc
}

fn and_all_opt(filters: &[Expr]) -> Option<Expr> {
    if filters.is_empty() {
        None
    } else {
        Some(and_all(filters.to_vec()))
    }
}

/// Ordered union of group columns across branches (first-seen order).
fn union_group_cols(branches: &[Branch]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for b in branches {
        for c in &b.group_cols {
            if !out.contains(c) {
                out.push(c.clone());
            }
        }
    }
    out
}

// ── Member sets → branches ───────────────────────────────────────────

fn is_measures(m: &MemberRef) -> bool {
    m.dimension
        .as_deref()
        .is_some_and(|d| d.eq_ignore_ascii_case("measures"))
}

fn expand_set(set: &MemberSet, ctx: &mut LowerCtx) -> Result<Vec<Branch>, LowerError> {
    match set.kind {
        MemberSetKind::Explicit => {
            let m = set.member.as_ref().ok_or_else(|| {
                LowerError::UnsupportedShape("Explicit set without member".to_string())
            })?;
            if is_measures(m) {
                // Measures contribute output columns, not grouping — the
                // measure list is collected separately (collect_measures).
                Ok(vec![Branch::empty()])
            } else {
                let dimension = m.dimension.as_ref().ok_or_else(|| {
                    LowerError::UnsupportedShape("member without dimension".to_string())
                })?;
                // The OLAP IR member ref carries no hierarchy (the resolver
                // drops it); single-hierarchy resolution applies.
                let (dim, levels) = dimension_levels(ctx.cube, dimension, None)?;
                let (group_cols, filters) = member_path(dim, levels, &m.unique_name)?;
                Ok(vec![Branch {
                    filters,
                    group_cols,
                }])
            }
        }
        MemberSetKind::Members => {
            let dimension = set.dimension.as_ref().ok_or_else(|| {
                LowerError::UnsupportedShape("Members set without dimension".to_string())
            })?;
            let level_name = set.level.as_ref().ok_or_else(|| {
                LowerError::UnsupportedShape("Members set without level".to_string())
            })?;
            let (dim, levels) = dimension_levels(ctx.cube, dimension, set.hierarchy.as_deref())?;
            let idx = levels
                .iter()
                .position(|l| l.name == *level_name)
                .ok_or_else(|| LowerError::UnknownLevel {
                    dimension: dimension.clone(),
                    level: level_name.clone(),
                })?;
            Ok(vec![Branch {
                filters: Vec::new(),
                group_cols: levels[..=idx]
                    .iter()
                    .map(|l| qual(dim, &l.column))
                    .collect(),
            }])
        }
        MemberSetKind::Children => {
            let m = set.member.as_ref().ok_or_else(|| {
                LowerError::UnsupportedShape("Children set without member".to_string())
            })?;
            let dimension = set
                .dimension
                .as_ref()
                .or(m.dimension.as_ref())
                .ok_or_else(|| {
                    LowerError::UnsupportedShape("Children set without dimension".to_string())
                })?;
            let (dim, levels) = dimension_levels(ctx.cube, dimension, set.hierarchy.as_deref())?;
            let (mut group_cols, filters) = member_path(dim, levels, &m.unique_name)?;
            let child = levels
                .get(group_value_depth(&m.unique_name, levels))
                .ok_or_else(|| LowerError::UnknownLevel {
                    dimension: dimension.clone(),
                    level: format!("child of {}", m.unique_name),
                })?;
            group_cols.push(qual(dim, &child.column));
            Ok(vec![Branch {
                filters,
                group_cols,
            }])
        }
        MemberSetKind::CrossJoin => {
            let mut acc = vec![Branch::empty()];
            for child in &set.children {
                let next = expand_set(child, ctx)?;
                acc = cross_branches(acc, &next);
            }
            Ok(acc)
        }
        MemberSetKind::Tuple => {
            let mut expanded: Vec<Vec<Branch>> = Vec::with_capacity(set.children.len());
            for child in &set.children {
                expanded.push(expand_set(child, ctx)?);
            }
            // Single-dimension children are resolver-collapsed set literals
            // → UNION; spanning dimensions is a true tuple → cross product.
            let dims: Vec<Option<String>> = set.children.iter().map(child_dim).collect();
            let uniform = !dims.is_empty() && dims.iter().all(|d| d.is_some() && *d == dims[0]);
            if uniform {
                Ok(merge_union(expanded.into_iter().flatten().collect()))
            } else {
                let mut acc = vec![Branch::empty()];
                for branches in &expanded {
                    acc = cross_branches(acc, branches);
                }
                Ok(acc)
            }
        }
        MemberSetKind::Drilldown => {
            let inner = single_child(set)?;
            let dimension = set.dimension.as_ref().ok_or_else(|| {
                LowerError::UnsupportedShape("DrilldownLevel without dimension".to_string())
            })?;
            let target = set.level.as_ref().ok_or_else(|| {
                LowerError::UnsupportedShape("DrilldownLevel without level".to_string())
            })?;
            let (dim, levels) = dimension_levels(ctx.cube, dimension, set.hierarchy.as_deref())?;
            let target_idx = levels
                .iter()
                .position(|l| l.name == *target)
                .ok_or_else(|| LowerError::UnknownLevel {
                    dimension: dimension.clone(),
                    level: target.clone(),
                })?;
            let mut branches = expand_set(inner, ctx)?;
            let own_cols: BTreeSet<String> = levels.iter().map(|l| qual(dim, &l.column)).collect();
            for b in &mut branches {
                if !b.group_cols.iter().any(|c| own_cols.contains(c)) {
                    return Err(LowerError::UnsupportedShape(format!(
                        "DrilldownLevel inner set does not contain dimension '{dimension}'"
                    )));
                }
                for l in &levels[..=target_idx] {
                    let c = qual(dim, &l.column);
                    if !b.group_cols.contains(&c) {
                        b.group_cols.push(c);
                    }
                }
            }
            Ok(branches)
        }
        MemberSetKind::Order => {
            let inner = single_child(set)?;
            let measure = set.measure.as_ref().ok_or_else(|| {
                LowerError::UnsupportedShape("Order without measure expression".to_string())
            })?;
            ctx.sort_specs
                .push((measure.clone(), sort_dir(set.order_dir)));
            expand_set(inner, ctx)
        }
        MemberSetKind::TopCount => {
            let inner = single_child(set)?;
            let measure = set.measure.as_ref().ok_or_else(|| {
                LowerError::UnsupportedShape("TopCount without measure expression".to_string())
            })?;
            // TopCount returns the highest values first.
            ctx.sort_specs.push((measure.clone(), SortDir::Desc));
            if let Some(n) = set.top_n {
                ctx.limit = Some(ctx.limit.map_or(n, |cur| cur.min(n)));
            }
            expand_set(inner, ctx)
        }
        MemberSetKind::NonEmpty => {
            // Cellset concern (Step 3.4): lowering keeps the inner grouping.
            let inner = single_child(set)?;
            expand_set(inner, ctx)
        }
        MemberSetKind::Filter => Err(LowerError::UnsupportedShape(
            "Filter() set function is out of v1 lowering scope".to_string(),
        )),
    }
}

fn single_child(set: &MemberSet) -> Result<&MemberSet, LowerError> {
    set.children.first().ok_or_else(|| {
        LowerError::UnsupportedShape(format!("{:?} set without inner set", set.kind))
    })
}

/// The dimension a set child belongs to, if it is single-dimension.
fn child_dim(set: &MemberSet) -> Option<String> {
    match &set.member {
        Some(m) => m.dimension.clone(),
        None => set.dimension.clone(),
    }
}

fn sort_dir(dir: Option<OrderDirection>) -> SortDir {
    match dir {
        Some(OrderDirection::Desc) | Some(OrderDirection::BDesc) => SortDir::Desc,
        // Asc, BAsc (break-hierarchy nuance ignored for v1), or absent
        // (MDX default is ascending).
        _ => SortDir::Asc,
    }
}

// ── Model lookups ────────────────────────────────────────────────────

/// Levels of a dimension's hierarchy (first when unqualified and unique).
fn dimension_levels<'a>(
    cube: &'a Cube,
    dimension: &str,
    hierarchy: Option<&str>,
) -> Result<(&'a Dimension, &'a [Level]), LowerError> {
    let dim = cube
        .dimension(dimension)
        .ok_or_else(|| LowerError::UnknownDimension(dimension.to_string()))?;
    let hier = match hierarchy {
        Some(h) => dim
            .hierarchies
            .iter()
            .find(|x| x.name == h)
            .ok_or_else(|| LowerError::UnknownLevel {
                dimension: dimension.to_string(),
                level: h.to_string(),
            })?,
        None => match dim.hierarchies.as_slice() {
            [only] => only,
            [] => {
                return Err(LowerError::UnknownDimension(format!(
                    "{dimension} (no hierarchies)"
                )));
            }
            _ => {
                return Err(LowerError::UnsupportedShape(format!(
                    "dimension '{dimension}' has multiple hierarchies; qualify one"
                )));
            }
        },
    };
    Ok((dim, &hier.levels))
}

fn qual(dim: &Dimension, column: &str) -> String {
    format!("{}.{column}", dim.table)
}

/// Split `[A].[B]` into segments.
fn split_segments(unique_name: &str) -> Vec<String> {
    unique_name
        .split('.')
        .map(|s| s.trim().trim_matches(|c| c == '[' || c == ']').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Last bracket segment (`[Measures].[Store Sales]` → `Store Sales`).
fn last_segment(unique_name: &str) -> String {
    split_segments(unique_name).pop().unwrap_or_default()
}

/// Map a dimension member to its level path: qualified columns plus equality
/// filters. Level-name segments are hierarchy markers
/// (`[Store].[Store Country].[USA]` assigns `USA` to level 0), as are
/// hierarchy names; anything else fills the next level in sequence (one
/// hierarchy per dimension is assumed — see `dimension_levels`).
fn member_path(
    dim: &Dimension,
    levels: &[Level],
    unique_name: &str,
) -> Result<(Vec<String>, Vec<Expr>), LowerError> {
    let segs = split_segments(unique_name);
    let mut values: Vec<String> = Vec::new();
    for s in segs.iter().skip(1) {
        if levels.iter().any(|l| l.name == *s) {
            continue;
        }
        if dim.hierarchies.iter().any(|h| h.name == *s) {
            continue;
        }
        values.push(s.clone());
    }
    if values.is_empty() || values.len() > levels.len() {
        return Err(LowerError::UnknownMember(unique_name.to_string()));
    }
    let mut cols = Vec::with_capacity(values.len());
    let mut filters = Vec::with_capacity(values.len());
    for (i, v) in values.iter().enumerate() {
        let col = qual(dim, &levels[i].column);
        filters.push(Expr::Binary {
            left: Box::new(Expr::Column(col.clone())),
            op: BinOp::Eq,
            right: Box::new(str_or_num(v)),
        });
        cols.push(col);
    }
    Ok((cols, filters))
}

/// How many level values a member path assigns (drives `Children`).
fn group_value_depth(unique_name: &str, levels: &[Level]) -> usize {
    let segs = split_segments(unique_name);
    segs.iter()
        .skip(1)
        .filter(|s| !levels.iter().any(|l| l.name == **s))
        .count()
}

/// Numeric-looking literals become `Num`, everything else `Str`.
fn str_or_num(v: &str) -> Expr {
    match v.parse::<f64>() {
        Ok(n) if n.is_finite() => Expr::Num(n),
        _ => Expr::Str(v.to_string()),
    }
}

// ── Security predicates ──────────────────────────────────────────────

/// Resolve a predicate attribute to its qualified dimension column. The
/// search spans the whole cube (the OLAP IR no longer carries the role's
/// dimension); ambiguous matches fail closed.
fn resolve_attr(cube: &Cube, name: &str) -> Result<String, LowerError> {
    let mut hits = Vec::new();
    for dim in &cube.dimensions {
        for h in &dim.hierarchies {
            for l in &h.levels {
                if l.column == name {
                    hits.push(qual(dim, &l.column));
                }
            }
        }
    }
    match hits.as_slice() {
        [] => Err(LowerError::UnknownAttribute(name.to_string())),
        [only] => Ok(only.clone()),
        _ => Err(LowerError::AmbiguousAttribute(name.to_string())),
    }
}

fn lower_predicate(pred: &Predicate, ctx: &LowerCtx) -> Result<Expr, LowerError> {
    match pred {
        Predicate::And(parts) => {
            let mut exprs = Vec::with_capacity(parts.len());
            for p in parts {
                exprs.push(lower_predicate(p, ctx)?);
            }
            Ok(and_all(exprs))
        }
        Predicate::Comparison { left, op, right } => Ok(Expr::Binary {
            left: Box::new(lower_operand(left, ctx)?),
            op: map_cmp(*op),
            right: Box::new(lower_operand(right, ctx)?),
        }),
        Predicate::LitBool(b) => Ok(Expr::Bool(*b)),
    }
}

fn lower_operand(op: &Operand, ctx: &LowerCtx) -> Result<Expr, LowerError> {
    match op {
        Operand::Attr(a) => Ok(Expr::Column(resolve_attr(ctx.cube, a)?)),
        Operand::Session(s) => ctx
            .session
            .get(s)
            .map(|v| str_or_num(v))
            .ok_or_else(|| LowerError::UnresolvedSessionAttr(s.clone())),
        Operand::Lit(l) => Ok(lower_literal(l)),
        Operand::List(items) => Ok(Expr::List(items.iter().map(lower_literal).collect())),
    }
}

fn lower_literal(l: &Literal) -> Expr {
    match l {
        Literal::Str(s) => Expr::Str(s.clone()),
        Literal::Num(n) => Expr::Num(*n),
        Literal::Bool(b) => Expr::Bool(*b),
    }
}

fn map_cmp(op: CmpOp) -> BinOp {
    match op {
        CmpOp::Eq => BinOp::Eq,
        CmpOp::NotEq => BinOp::NotEq,
        CmpOp::Lt => BinOp::Lt,
        CmpOp::LtEq => BinOp::LtEq,
        CmpOp::Gt => BinOp::Gt,
        CmpOp::GtEq => BinOp::GtEq,
        CmpOp::In => BinOp::In,
    }
}

// ── Measures (plain + calculated) ────────────────────────────────────

/// Axis measure refs in first-seen order (deduped).
fn collect_measures(set: &MemberSet, out: &mut Vec<String>) {
    if set.kind == MemberSetKind::Explicit {
        if let Some(m) = &set.member {
            if is_measures(m) && !out.contains(&m.unique_name) {
                out.push(m.unique_name.clone());
            }
        }
        return;
    }
    for child in &set.children {
        collect_measures(child, out);
    }
}

struct MeasureOut {
    alias: String,
    /// `None` for plain measures (aggregate passthrough).
    expr: Option<Expr>,
}

struct ResolvedMeasures {
    aggregates: Vec<AggExpr>,
    outputs: Vec<MeasureOut>,
}

fn resolve_measures(refs: &[String], ctx: &LowerCtx) -> Result<ResolvedMeasures, LowerError> {
    let mut aggregates: Vec<AggExpr> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut outputs = Vec::with_capacity(refs.len());
    for r in refs {
        outputs.push(resolve_measure_ref(
            r,
            ctx,
            &mut Vec::new(),
            &mut aggregates,
            &mut seen,
        )?);
    }
    Ok(ResolvedMeasures {
        aggregates,
        outputs,
    })
}

/// Resolve one measure ref (WITH shadows cube-level; calculated inlines
/// transitively with a cycle guard; plain registers an aggregate).
fn resolve_measure_ref(
    unique_name: &str,
    ctx: &LowerCtx,
    stack: &mut Vec<String>,
    aggregates: &mut Vec<AggExpr>,
    seen: &mut BTreeSet<String>,
) -> Result<MeasureOut, LowerError> {
    let alias = last_segment(unique_name);
    let expr_text: Option<String> = if let Some(w) = ctx.with_members.get(unique_name) {
        Some(w.expression.clone())
    } else {
        match ctx.cube.measure(&alias) {
            Some(m) if m.calculated => m.expression.clone(),
            Some(_) => None,
            None => return Err(LowerError::UnknownMeasure(unique_name.to_string())),
        }
    };
    match expr_text {
        None => {
            let m = ctx
                .cube
                .measure(&alias)
                .ok_or_else(|| LowerError::UnknownMeasure(unique_name.to_string()))?;
            register_plain(ctx.cube, m, aggregates, seen);
            Ok(MeasureOut { alias, expr: None })
        }
        Some(text) => {
            if stack.contains(&unique_name.to_string()) {
                return Err(LowerError::CyclicCalculatedMember(unique_name.to_string()));
            }
            // A calculated measure without an expression is a schema bug —
            // fail closed rather than projecting NULLs.
            if text.trim().is_empty() {
                return Err(LowerError::UnknownMeasure(format!(
                    "calculated measure '{alias}' has no expression"
                )));
            }
            stack.push(unique_name.to_string());
            let ast = rolap_mdx::expr::parse(&text)
                .map_err(|e| LowerError::BadExpression(format!("{unique_name}: {e}")))?;
            let expr = build_calc_expr(&ast, ctx, stack, aggregates, seen)?;
            stack.pop();
            Ok(MeasureOut {
                alias,
                expr: Some(expr),
            })
        }
    }
}

fn build_calc_expr(
    ast: &rolap_mdx::expr::Expr,
    ctx: &LowerCtx,
    stack: &mut Vec<String>,
    aggregates: &mut Vec<AggExpr>,
    seen: &mut BTreeSet<String>,
) -> Result<Expr, LowerError> {
    match ast {
        rolap_mdx::expr::Expr::Num(n) => Ok(Expr::Num(*n)),
        rolap_mdx::expr::Expr::Member { unique_name, .. } => {
            let out = resolve_measure_ref(unique_name, ctx, stack, aggregates, seen)?;
            match out.expr {
                // Plain measure → the aggregate alias (Project sits above
                // Aggregate, so the alias is in scope).
                None => Ok(Expr::Column(out.alias)),
                // Nested calculated → splice, parenthesized to preserve
                // precedence against the outer operator.
                Some(e) => Ok(Expr::Paren(Box::new(e))),
            }
        }
        rolap_mdx::expr::Expr::Bin { left, op, right } => Ok(Expr::Binary {
            left: Box::new(build_calc_expr(left, ctx, stack, aggregates, seen)?),
            op: match op {
                rolap_mdx::expr::BinOp::Add => BinOp::Add,
                rolap_mdx::expr::BinOp::Sub => BinOp::Sub,
                rolap_mdx::expr::BinOp::Mul => BinOp::Mul,
                rolap_mdx::expr::BinOp::Div => BinOp::Div,
            },
            right: Box::new(build_calc_expr(right, ctx, stack, aggregates, seen)?),
        }),
    }
}

fn register_plain(
    cube: &Cube,
    m: &Measure,
    aggregates: &mut Vec<AggExpr>,
    seen: &mut BTreeSet<String>,
) {
    if !seen.insert(m.name.clone()) {
        return;
    }
    // Plain measures always validate with column + aggregation (loader
    // rule), so `unwrap_or_default`-style fallbacks stay local.
    let column = m
        .column
        .as_ref()
        .map(|c| format!("{}.{c}", cube.fact_table));
    let aggregation = m
        .aggregation
        .map(map_aggregation)
        .unwrap_or(Aggregation::Sum);
    aggregates.push(AggExpr {
        alias: m.name.clone(),
        aggregation,
        column,
    });
}

fn map_aggregation(a: SemanticAggregation) -> Aggregation {
    match a {
        SemanticAggregation::Sum => Aggregation::Sum,
        SemanticAggregation::Count => Aggregation::Count,
        SemanticAggregation::CountDistinct => Aggregation::CountDistinct,
        SemanticAggregation::Min => Aggregation::Min,
        SemanticAggregation::Max => Aggregation::Max,
        SemanticAggregation::Avg => Aggregation::Avg,
    }
}

// ── Joins ────────────────────────────────────────────────────────────

/// Columns referenced anywhere below the aggregation, as string slices.
fn expr_columns(e: &Expr) -> Vec<&str> {
    match e {
        Expr::Column(c) => vec![c.as_str()],
        Expr::Binary { left, right, .. } => {
            let mut out = expr_columns(left);
            out.extend(expr_columns(right));
            out
        }
        Expr::Paren(inner) => expr_columns(inner),
        Expr::List(items) => items.iter().flat_map(expr_columns).collect(),
        Expr::Str(_) | Expr::Num(_) | Expr::Null | Expr::Bool(_) => Vec::new(),
    }
}

/// Dimensions referenced by any branch, slicer, or security predicate — in
/// cube declaration order (deterministic join chain).
fn needed_dims<'a>(
    cube: &'a Cube,
    combined: &[Branch],
    slicer: &[Expr],
    security: Option<&Expr>,
) -> Vec<&'a Dimension> {
    let mut cols: Vec<&str> = Vec::new();
    for b in combined {
        cols.extend(b.group_cols.iter().map(String::as_str));
        cols.extend(b.filters.iter().flat_map(expr_columns));
    }
    cols.extend(slicer.iter().flat_map(expr_columns));
    if let Some(s) = security {
        cols.extend(expr_columns(s));
    }
    cube.dimensions
        .iter()
        .filter(|d| {
            let prefix = format!("{}.", d.table);
            cols.iter().any(|c| c.starts_with(&prefix))
        })
        .collect()
}

fn build_base(cube: &Cube, needed: &[&Dimension]) -> RelNode {
    let mut node = RelNode::Scan {
        table: cube.fact_table.clone(),
    };
    for d in needed {
        node = RelNode::Join {
            left: Box::new(node),
            right: Box::new(RelNode::Scan {
                table: d.table.clone(),
            }),
            keys: vec![(
                format!("{}.{}", cube.fact_table, d.join.fact_column),
                format!("{}.{}", d.table, d.join.dim_column),
            )],
        };
    }
    node
}

// ── Branch → tree ────────────────────────────────────────────────────

struct PlanParts {
    slicer: Vec<Expr>,
    security: Option<Expr>,
    base: RelNode,
    aggregates: Vec<AggExpr>,
    /// Measure outputs in axis order: alias + expression.
    outputs: Vec<(String, Expr)>,
}

enum Projection {
    /// Single branch: group passthrough + measure outputs (only when a
    /// calculated member forces a `Project` node).
    Single,
    /// Union branch: pad to the common group schema with `NULL`.
    Padded { common: Vec<String> },
}

fn build_branch(branch: &Branch, parts: &PlanParts, projection: &Projection) -> RelNode {
    let mut node = parts.base.clone();
    let mut axis_filters = parts.slicer.clone();
    axis_filters.extend(branch.filters.iter().cloned());
    if let Some(f) = and_all_opt(&axis_filters) {
        node = RelNode::Filter {
            source: Box::new(node),
            predicate: f,
        };
    }
    // ADR-0001 through lowering: security is the outermost filter, directly
    // below the aggregation every calculated member is computed from.
    if let Some(sec) = &parts.security {
        node = RelNode::Filter {
            source: Box::new(node),
            predicate: sec.clone(),
        };
    }
    node = RelNode::Aggregate {
        source: Box::new(node),
        group_by: branch.group_cols.clone(),
        measures: parts.aggregates.clone(),
    };
    let has_calc = parts
        .outputs
        .iter()
        .any(|(_, e)| !matches!(e, Expr::Column(_)));
    // Union branches always project (schema padding); single branches only
    // when a calculated member needs computing — a passthrough-only project
    // would be a no-op node.
    let project = match projection {
        Projection::Padded { .. } => true,
        Projection::Single => has_calc,
    };
    if project {
        let mut columns: Vec<(String, Expr)> = match projection {
            Projection::Single => branch
                .group_cols
                .iter()
                .map(|c| (c.clone(), Expr::Column(c.clone())))
                .collect(),
            Projection::Padded { common } => common
                .iter()
                .map(|c| {
                    if branch.group_cols.contains(c) {
                        (c.clone(), Expr::Column(c.clone()))
                    } else {
                        (c.clone(), Expr::Null)
                    }
                })
                .collect(),
        };
        columns.extend(parts.outputs.iter().cloned());
        node = RelNode::Project {
            source: Box::new(node),
            columns,
        };
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_segment_takes_final_bracket() {
        assert_eq!(last_segment("[Measures].[Store Sales]"), "Store Sales");
        assert_eq!(last_segment("[Time].[1997].[Q1]"), "Q1");
    }

    #[test]
    fn str_or_num_heuristics() {
        assert!(matches!(str_or_num("1997"), Expr::Num(_)));
        assert!(matches!(str_or_num("Q1"), Expr::Str(_)));
        assert!(matches!(str_or_num("USA"), Expr::Str(_)));
    }

    #[test]
    fn and_all_folds_left() {
        let e = and_all(vec![Expr::Bool(true), Expr::Bool(false)]);
        assert!(matches!(e, Expr::Binary { op: BinOp::And, .. }));
        assert!(and_all_opt(&[]).is_none());
    }

    #[test]
    fn merge_union_ors_same_groups() {
        let a = Branch {
            filters: vec![Expr::Bool(true)],
            group_cols: vec!["t.year".to_string()],
        };
        let b = Branch {
            filters: vec![Expr::Bool(false)],
            group_cols: vec!["t.year".to_string()],
        };
        let c = Branch {
            filters: vec![],
            group_cols: vec!["t.year".to_string(), "t.q".to_string()],
        };
        let merged = merge_union(vec![a, b, c]);
        assert_eq!(merged.len(), 2);
        assert!(matches!(
            merged[0].filters.as_slice(),
            [Expr::Binary { op: BinOp::Or, .. }]
        ));
        assert!(merged[1].filters.is_empty());
    }

    #[test]
    fn unfiltered_branch_wins_merge() {
        let a = Branch {
            filters: vec![Expr::Bool(true)],
            group_cols: vec!["t.year".to_string()],
        };
        let b = Branch {
            filters: vec![],
            group_cols: vec!["t.year".to_string()],
        };
        let merged = merge_union(vec![a, b]);
        assert_eq!(merged.len(), 1);
        assert!(merged[0].filters.is_empty());
    }
}
