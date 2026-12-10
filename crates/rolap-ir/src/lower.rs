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
    Aggregation as SemanticAggregation, Cube, Dimension, Level, Measure, SemanticModel, TimePart,
};

use super::olap::{Axis, CalculatedMember, MemberRef, MemberSet, MemberSetKind, OlapIr};
use super::rel::{
    AggExpr, Aggregation, AxisColumnMeta, BinOp, Expr, JoinKind, MeasureShorthandMeta, OffsetUnit,
    RelNode, RelPlan, RelTimePart, SlicerMember, SortDir, WindowFunc,
};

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
        having_specs: Vec::new(),
        axis_group_cols: Vec::new(),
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
    // A measure in the slicer (`WHERE ([Measures].[Unit Sales])`) selects the
    // measure the query evaluates. Excel sends exactly that shape on a
    // pivot-cache refresh (the measure is on the slicer, not on an axis), and
    // ignoring it would answer every cell with the cube's default measure
    // instead of the one the client asked for.
    if let Some(s) = q.slicer {
        collect_measures(s, &mut measure_refs);
    }

    // MDX evaluates a query that names no measure against the cube's default
    // measure. Excel sends exactly that shape on a pivot-cache refresh (the
    // corpus case `04-functions/hierarchize-addcalculatedmembers.mdx`:
    // `DrilldownLevel({[Product].[All Products]})` ON COLUMNS, nothing on a
    // measures axis), and without this every cell comes back empty.
    let mut measure_refs: Vec<String> = measure_refs;
    if measure_refs.is_empty() {
        if let Some(default) = cube.default_measure() {
            measure_refs.push(format!("[Measures].[{}]", default.name));
        }
    }

    for branches in &axes_branches {
        for c in union_group_cols(branches) {
            if !ctx.axis_group_cols.contains(&c) {
                ctx.axis_group_cols.push(c);
            }
        }
    }

    let mut resolved = resolve_measures(&measure_refs, &ctx)?;
    let mut having_predicates = resolve_having_predicates(&ctx.having_specs, &ctx, &mut resolved)?;
    let measure_columns: Vec<String> = resolved.outputs.iter().map(|o| o.alias.clone()).collect();
    let measure_formats: Vec<Option<String>> =
        resolved.outputs.iter().map(|o| o.format.clone()).collect();

    // Sort keys reference projected measure aliases (validated present).
    let mut sort_keys: Vec<(String, SortDir)> = Vec::new();
    for (unique_name, dir) in &ctx.sort_specs {
        let alias = last_segment(unique_name);
        if !measure_columns.contains(&alias) {
            return Err(LowerError::MissingSortMeasure(unique_name.clone()));
        }
        sort_keys.push((alias, *dir));
    }

    let mut axis_columns: Vec<Vec<String>> =
        axes_branches.iter().map(|b| union_group_cols(b)).collect();

    // Per axis, the branches in **MDX order** with each branch's own group
    // columns. `{[Time].[1997].Children, [Time].[1997]}` is two branches and
    // its year row must be the axis's *last* tuple; `merge_union` already
    // deduped each axis's branches by signature, so first-seen order here is
    // the order the rows come back in.
    let mut axis_branch_columns: Vec<Vec<Vec<String>>> = axes_branches
        .iter()
        .map(|branches| {
            let mut seen: Vec<Vec<String>> = Vec::new();
            for b in branches {
                if !seen.contains(&b.group_cols) {
                    seen.push(b.group_cols.clone());
                }
            }
            seen
        })
        .collect();

    // Each axis column's MDX identity (hierarchy + level name), so the
    // cellset can emit one eMondrian-shaped member per hierarchy.
    let axis_column_meta: Vec<Vec<AxisColumnMeta>> = axis_columns
        .iter()
        .map(|cols| cols.iter().map(|c| column_meta(cube, c)).collect())
        .collect();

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

    // Where the `[Measures]` hierarchy sits in each axis's tuple, when the
    // axis names measures. `CrossJoin({[Time].[All Times]},
    // {[Measures].[Unit Sales]})` is a two-member tuple: the cellset must
    // emit the measures member, not fold it into the cells (that mismatch is
    // what crashed Excel on a second measure).
    let axis_measure_position: Vec<Option<usize>> =
        axes.iter().map(|a| measure_leg_position(&a.set)).collect();

    // Slicer members (`WHERE`), reported on the MDDataSet SlicerAxis.
    let slicer_members = match q.slicer {
        Some(s) => collect_slicer_members(s, &ctx)?,
        None => Vec::new(),
    };

    // Cross product of per-axis branches: every axis combination is a group.
    let mut combined = vec![Branch::empty()];
    for branches in &axes_branches {
        combined = cross_branches(combined, branches);
    }

    let mut security = q.security.map(|p| lower_predicate(p, &ctx)).transpose()?;
    let mut slicer_filters = slicer_filters;
    let has_window_outputs = resolved
        .outputs
        .iter()
        .filter_map(|o| o.expr.as_ref())
        .any(expr_has_window_agg);

    let needed = needed_dims(cube, &combined, &slicer_filters, security.as_ref());
    let agg_tbl = select_aggregate_table(
        cube,
        &combined,
        &slicer_filters,
        security.as_ref(),
        &resolved.aggregates,
        &having_predicates,
        q.drillthrough_max_rows.is_some(),
        has_window_outputs,
        &needed,
    );
    let effective_table = agg_tbl.map(|a| a.table.clone());
    let base = if let Some(agg) = agg_tbl {
        rewrite_plan_for_aggregate_table(
            cube,
            agg,
            &mut combined,
            &mut slicer_filters,
            &mut security,
            &mut having_predicates,
            &mut resolved.aggregates,
            &mut axis_columns,
            &mut axis_branch_columns,
        );
        RelNode::Scan {
            table: agg.table.clone(),
        }
    } else {
        build_base(cube, &needed)
    };
    let mut all_measure_aliases: Vec<String> = measure_refs.iter().map(|r| last_segment(r)).collect();
    for agg in &resolved.aggregates {
        if !all_measure_aliases.contains(&agg.alias) {
            all_measure_aliases.push(agg.alias.clone());
        }
    }
    let measure_shorthands = collect_measure_shorthands_by_alias(cube, &all_measure_aliases);

    if let Some(max_rows) = q.drillthrough_max_rows {
        if measure_shorthands.iter().any(|s| {
            s.offset.is_some() || s.offset_key.is_some() || s.semi_additive.is_some()
        }) {
            return Err(LowerError::UnsupportedShape(
                "DRILLTHROUGH is not supported for semi_additive or period-offset measures"
                    .to_string(),
            ));
        }
        let mut node = base;
        let mut coord_filters = slicer_filters;
        if let Some(branch_pred) = combine_branch_filters(&combined) {
            coord_filters.push(branch_pred);
        }
        if let Some(f) = and_all_opt(&coord_filters) {
            node = RelNode::Filter {
                source: Box::new(node),
                predicate: f,
            };
        }
        if let Some(sec) = &security {
            node = RelNode::Filter {
                source: Box::new(node),
                predicate: sec.clone(),
            };
        }

        let mut detail_columns: Vec<(String, Expr)> = Vec::new();
        let mut projected_names: Vec<String> = Vec::new();
        let mut seen_aliases: BTreeSet<String> = BTreeSet::new();

        for cols in &axis_columns {
            for c in cols {
                let meta = column_meta(cube, c);
                let alias = if meta.level_name == *c {
                    c.rsplit('.').next().unwrap_or(c).to_string()
                } else {
                    format!("{}.{}", meta.hierarchy, meta.level_name)
                };
                if seen_aliases.insert(alias.clone()) {
                    let (base_col, part) = RelTimePart::split_key(c);
                    let expr = match part {
                        Some(p) => Expr::TimePart {
                            part: p,
                            expr: Box::new(Expr::Column(base_col.to_string())),
                        },
                        None => Expr::Column(c.clone()),
                    };
                    detail_columns.push((alias.clone(), expr));
                    projected_names.push(alias);
                }
            }
        }

        if detail_columns.is_empty() {
            for dim in cube.dimensions.iter().take(3) {
                if let Some(lvl) = dim.hierarchies.first().and_then(|h| h.levels.first()) {
                    let alias = format!("{}.{}", dim.name, lvl.name);
                    if seen_aliases.insert(alias.clone()) {
                        detail_columns.push((alias.clone(), level_expr(dim, &cube.fact_table, lvl)));
                        projected_names.push(alias);
                    }
                }
            }
        }

        for r in &measure_refs {
            let mname = last_segment(r);
            if let Some(m) = cube.measure(&mname) {
                if !m.calculated {
                    if let Some(col) = &m.column {
                        let alias = m.name.clone();
                        if seen_aliases.insert(alias.clone()) {
                            detail_columns.push((
                                alias.clone(),
                                Expr::Column(format!("{}.{col}", cube.fact_table)),
                            ));
                            projected_names.push(alias);
                        }
                    }
                }
            }
        }

        if detail_columns.is_empty() {
            detail_columns.push((
                "fact_row".to_string(),
                Expr::Str("row".to_string()),
            ));
            projected_names.push("fact_row".to_string());
        }

        let top = RelNode::Limit {
            source: Box::new(RelNode::Project {
                source: Box::new(node),
                columns: detail_columns,
            }),
            n: max_rows.clamp(1, 10_000),
        };

        return Ok(RelPlan {
            root: top,
            cube_name: cube.name.clone(),
            axis_columns,
            axis_branch_columns,
            axis_column_meta,
            axis_hierarchies,
            axis_measure_position,
            slicer_members,
            axis_properties: axes
                .iter()
                .map(|a| a.dimension_properties.clone())
                .collect(),
            cell_properties: q.cell_properties.to_vec(),
            measure_formats,
            measure_columns: projected_names,
            fact_table: cube.fact_table.clone(),
            is_drillthrough: true,
            measure_shorthands,
            effective_table: None,
        });
    }

    let mut combined = combined;
    let active_bridges: Vec<&Dimension> = if effective_table.is_some() {
        Vec::new()
    } else {
        needed
            .iter()
            .copied()
            .filter(|d| d.bridge.as_ref().and_then(|b| b.weight_column.as_ref()).is_some())
            .collect()
    };

    let parts = PlanParts {
        cube,
        slicer: slicer_filters,
        security,
        havings: having_predicates,
        base,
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
        weighted_bridges: active_bridges,
    };

    let mut top = if needs_cte_shorthand_lowering(&parts) {
        build_shorthand_plan(&combined, &parts)?
    } else if has_window_outputs && combined.len() == 1 {
        build_window_cte_plan(&combined[0], &parts)?
    } else {
        apply_shared_exclusions(cube, &parts.aggregates, &mut combined);
        if combined.len() == 1 {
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
        axis_branch_columns,
        axis_column_meta,
        axis_hierarchies,
        axis_measure_position,
        slicer_members,
        axis_properties: axes
            .iter()
            .map(|a| a.dimension_properties.clone())
            .collect(),
        cell_properties: q.cell_properties.to_vec(),
        measure_formats,
        measure_columns,
        fact_table: cube.fact_table.clone(),
        is_drillthrough: false,
        measure_shorthands,
        effective_table,
    })
}

// ── Query destructure ────────────────────────────────────────────────

struct Query<'a> {
    cube: &'a str,
    security: Option<&'a Predicate>,
    with_members: Vec<&'a CalculatedMember>,
    slicer: Option<&'a MemberSet>,
    axes: Vec<&'a Axis>,
    /// `CELL PROPERTIES` as the client sent them (empty = none sent).
    cell_properties: &'a [String],
    drillthrough_max_rows: Option<u32>,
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
        cell_properties: &[],
        drillthrough_max_rows: None,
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
            OlapIr::Drillthrough { source, max_rows } => {
                if q.drillthrough_max_rows.is_some() {
                    return Err(LowerError::UnsupportedShape(
                        "nested DRILLTHROUGH nodes".to_string(),
                    ));
                }
                q.drillthrough_max_rows = Some(max_rows.unwrap_or(1_000).clamp(1, 10_000));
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
            OlapIr::Project {
                source,
                axes,
                cell_properties,
            } => {
                if !q.axes.is_empty() {
                    return Err(LowerError::UnsupportedShape(
                        "nested axis projects".to_string(),
                    ));
                }
                q.axes.extend(axes.iter());
                q.cell_properties = cell_properties;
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

fn collect_measure_shorthands_by_alias(
    cube: &Cube,
    aliases: &[String],
) -> Vec<MeasureShorthandMeta> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for alias in aliases {
        let Some(m) = cube.measure(alias) else {
            continue;
        };
        if !seen.insert(m.name.clone()) {
            continue;
        }
        if m.folder.is_none()
            && !m.hidden
            && m.offset.is_none()
            && m.offset_key.is_none()
            && m.exclude_dimensions.is_empty()
            && m.semi_additive.is_none()
        {
            continue;
        }
        let semi = m.semi_additive.map(|s| match s {
            rolap_semantic::SemiAdditiveMode::LastNonEmpty => "last_non_empty".to_string(),
            rolap_semantic::SemiAdditiveMode::LastPeriodDay => "last_period_day".to_string(),
            rolap_semantic::SemiAdditiveMode::FirstNonEmpty => "first_non_empty".to_string(),
        });
        out.push(MeasureShorthandMeta {
            alias: m.name.clone(),
            folder: m.folder.clone(),
            hidden: m.hidden,
            offset: m.offset.clone(),
            offset_key: m.offset_key.clone(),
            exclude_dimensions: m.exclude_dimensions.clone(),
            semi_additive: semi,
        });
    }
    out
}

fn combine_branch_filters(branches: &[Branch]) -> Option<Expr> {
    if branches.is_empty() || branches.iter().any(|b| b.filters.is_empty()) {
        return None;
    }
    let mut ors = branches.iter().map(|b| and_all(b.filters.clone()));
    let mut acc = ors.next()?;
    for expr in ors {
        acc = Expr::Binary {
            left: Box::new(acc),
            op: BinOp::Or,
            right: Box::new(expr),
        };
    }
    Some(acc)
}

fn col_is_excluded(cube: &Cube, col: &str, excluded: &[String]) -> bool {
    if excluded.is_empty() {
        return false;
    }
    let meta = column_meta(cube, col);
    excluded.iter().any(|ex| {
        let t = ex.trim();
        t.eq_ignore_ascii_case(&meta.hierarchy)
            || t.eq_ignore_ascii_case(&format!("{}.{}", meta.hierarchy, meta.level_name))
    })
}

fn effective_group_cols_for(cube: &Cube, group_cols: &[String], excluded: &[String]) -> Vec<String> {
    if excluded.is_empty() {
        return group_cols.to_vec();
    }
    group_cols
        .iter()
        .filter(|col| !col_is_excluded(cube, col, excluded))
        .cloned()
        .collect()
}

fn apply_shared_exclusions(
    cube: &Cube,
    aggregates: &[AggExpr],
    branches: &mut [Branch],
) {
    let Some(first) = aggregates.first().and_then(|a| cube.measure(&a.alias)) else {
        return;
    };
    if first.exclude_dimensions.is_empty() {
        return;
    }
    let excluded = &first.exclude_dimensions;
    for b in branches.iter_mut() {
        b.group_cols = effective_group_cols_for(cube, &b.group_cols, excluded);
    }
}

fn needs_cte_shorthand_lowering(parts: &PlanParts<'_>) -> bool {
    let mut measures = Vec::new();
    for agg in &parts.aggregates {
        if let Some(m) = parts.cube.measure(&agg.alias) {
            measures.push(m);
        }
    }
    if measures.iter().any(|m| {
        m.semi_additive.is_some()
            || m.offset.is_some()
            || m.offset_key.is_some()
            || !m.exclude_dimensions.is_empty()
    }) {
        return true;
    }
    false
}

#[derive(Debug, Clone)]
struct HavingSpec {
    lhs: String,
    op: BinOp,
    rhs_raw: String,
}

struct LowerCtx<'a> {
    cube: &'a Cube,
    session: &'a BTreeMap<String, String>,
    with_members: BTreeMap<String, &'a CalculatedMember>,
    sort_specs: Vec<(String, SortDir)>,
    limit: Option<u32>,
    having_specs: Vec<HavingSpec>,
    axis_group_cols: Vec<String>,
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

/// Group columns for an axis (or for a union's padded projection), in **MDX
/// order**.
///
/// The order must come from the widest branch, not from the first branch that
/// happens to group anything. A drilled hierarchy contributes an `(All)`
/// branch that groups nothing on it, so with
/// `CrossJoin(DrilldownLevel(Product), DrilldownLevel(Time))` the branches
/// arrive as `[]`, `[time]`, `[product]`, `[product, time]`: taking first-seen
/// columns across branches put `[Time]` before `[Product]` and the whole axis
/// — `HierarchyInfo` and every tuple — came out reversed against the MDX and
/// the eMondrian oracle. The widest branch is the only one that knows the
/// relative order of every hierarchy the axis groups; columns that only a
/// narrower branch groups are appended after it.
fn union_group_cols(branches: &[Branch]) -> Vec<String> {
    let widest = branches
        .iter()
        .max_by_key(|b| b.group_cols.len())
        .map(|b| b.group_cols.clone())
        .unwrap_or_default();
    let mut out = widest;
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
                let (group_cols, filters) =
                    member_path(dim, &ctx.cube.fact_table, levels, &m.unique_name)?;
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
                    .map(|l| qual_level(dim, &ctx.cube.fact_table, l))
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
            let (mut group_cols, filters) =
                member_path(dim, &ctx.cube.fact_table, levels, &m.unique_name)?;
            let child = levels
                .get(group_value_depth(dim, levels, &m.unique_name))
                .ok_or_else(|| LowerError::UnknownLevel {
                    dimension: dimension.clone(),
                    level: format!("child of {}", m.unique_name),
                })?;
            group_cols.push(qual_level(dim, &ctx.cube.fact_table, child));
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
            let own_cols: BTreeSet<String> = levels
                .iter()
                .map(|l| qual_level(dim, &ctx.cube.fact_table, l))
                .collect();
            for b in &mut branches {
                let groups_other_dims = b.group_cols.iter().any(|c| !own_cols.contains(c));
                if groups_other_dims && !b.group_cols.iter().any(|c| own_cols.contains(c)) {
                    return Err(LowerError::UnsupportedShape(format!(
                        "DrilldownLevel inner set does not contain dimension '{dimension}'"
                    )));
                }
                let deepest_own = b
                    .group_cols
                    .iter()
                    .filter_map(|c| {
                        levels
                            .iter()
                            .position(|l| qual_level(dim, &ctx.cube.fact_table, l) == *c)
                    })
                    .max();
                let drill_from: Vec<usize> = match deepest_own {
                    None => (0..=target_idx).collect(),
                    Some(idx) if idx == target_idx => vec![target_idx + 1],
                    Some(_) => Vec::new(),
                };
                for idx in drill_from {
                    if let Some(level) = levels.get(idx) {
                        let c = qual_level(dim, &ctx.cube.fact_table, level);
                        if !b.group_cols.contains(&c) {
                            b.group_cols.push(c);
                        }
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
        MemberSetKind::Filter => {
            let inner = single_child(set)?;
            let mut branches = expand_set(inner, ctx)?;
            let raw = set.filter_expr.as_deref().ok_or_else(|| {
                LowerError::UnsupportedShape("Filter() set missing condition expression".to_string())
            })?;
            let clauses = split_filter_and_clauses(raw)?;
            for clause in clauses {
                let (lhs, op, rhs) = parse_filter_clause(&clause)?;
                if lhs.to_ascii_lowercase().starts_with("[measures].") {
                    ctx.having_specs.push(HavingSpec {
                        lhs,
                        op,
                        rhs_raw: rhs,
                    });
                } else {
                    let dim_col = resolve_filter_dim_expr(ctx.cube, &lhs)?;
                    let val_expr = parse_filter_rhs_literal(&rhs);
                    let pred = Expr::Binary {
                        left: Box::new(dim_col),
                        op,
                        right: Box::new(val_expr),
                    };
                    for b in &mut branches {
                        b.filters.push(pred.clone());
                    }
                }
            }
            Ok(branches)
        }
    }
}

fn single_child(set: &MemberSet) -> Result<&MemberSet, LowerError> {
    set.children.first().ok_or_else(|| {
        LowerError::UnsupportedShape(format!("{:?} set without inner set", set.kind))
    })
}

/// The dimension a set child belongs to, if it is single-dimension.
///
/// A set literal resolves to a `Tuple` that carries no dimension of its own,
/// so the answer is derived from its children — all of them must agree, or the
/// set spans several dimensions and is a true tuple (cross product) rather than
/// a union. `DrilldownLevel({[Product].[All Products]})` depends on this: its
/// inner set literal is a `Tuple` whose only dimension comes from the member
/// inside it, and reading it as a multi-dimension tuple silently drops the
/// `(All)` row that Excel renders as the hierarchy root.
fn child_dim(set: &MemberSet) -> Option<String> {
    if let Some(d) = set.dimension.as_deref() {
        return Some(d.to_string());
    }
    if let Some(d) = set.member.as_ref().and_then(|m| m.dimension.clone()) {
        return Some(d);
    }
    let mut found: Option<String> = None;
    for child in &set.children {
        match child_dim(child) {
            Some(d) => match &found {
                Some(prev) if *prev != d => return None,
                Some(_) => {}
                None => found = Some(d),
            },
            None => return None,
        }
    }
    found
}

/// One leg of an axis's tuple: a hierarchy, or the measures pseudo-hierarchy.
///
/// `CrossJoin(A, B)` contributes one leg per child; a measures set is a leg of
/// its own because MDX treats `[Measures]` as a hierarchy that can appear in a
/// tuple (`CrossJoin({[Time].[All Times]}, {[Measures].[Unit Sales]})`).
enum Leg {
    Hierarchy,
    Measures,
}

/// Is this set a set of measures (`{[Measures].[A], [Measures].[B]}`)?
///
/// The resolver represents a set literal as a `Tuple` of `Explicit` children,
/// so a two-measure set is a `Tuple`, not a single `Explicit` member.
fn set_is_measures(set: &MemberSet) -> bool {
    match set.kind {
        MemberSetKind::Explicit => set.member.as_ref().is_some_and(is_measures),
        MemberSetKind::Tuple => {
            !set.children.is_empty() && set.children.iter().all(set_is_measures)
        }
        _ => false,
    }
}

/// The legs an axis's set contributes, in tuple order.
///
/// Mirrors [`expand_set`]: a crossjoin is a product of its children's legs; a
/// tuple over one dimension is a union (one leg), while one spanning
/// dimensions is a product (one leg per member); every other set kind is one
/// hierarchy leg, and the identity wrappers (`Hierarchize`, `NonEmpty`,
/// `Order`, `TopCount`) pass their child's legs through.
fn set_legs(set: &MemberSet) -> Vec<Leg> {
    match set.kind {
        MemberSetKind::CrossJoin => {
            let mut legs = Vec::new();
            for child in &set.children {
                legs.extend(set_legs(child));
            }
            legs
        }
        MemberSetKind::Tuple => {
            let dims: Vec<Option<String>> = set.children.iter().map(child_dim).collect();
            let uniform = !dims.is_empty() && dims.iter().all(|d| d.is_some() && *d == dims[0]);
            if uniform {
                if set_is_measures(set) {
                    vec![Leg::Measures]
                } else {
                    vec![Leg::Hierarchy]
                }
            } else {
                let mut legs = Vec::new();
                for child in &set.children {
                    legs.extend(set_legs(child));
                }
                legs
            }
        }
        MemberSetKind::Explicit => {
            if set_is_measures(set) {
                vec![Leg::Measures]
            } else {
                vec![Leg::Hierarchy]
            }
        }
        MemberSetKind::Members | MemberSetKind::Children | MemberSetKind::Filter => {
            vec![Leg::Hierarchy]
        }
        MemberSetKind::Drilldown
        | MemberSetKind::Order
        | MemberSetKind::TopCount
        | MemberSetKind::NonEmpty => set
            .children
            .first()
            .map(set_legs)
            .unwrap_or_else(|| vec![Leg::Hierarchy]),
    }
}

/// Position of the `[Measures]` hierarchy in the axis's tuple member list.
///
/// The position counts the hierarchy legs before the measures leg, which is
/// exactly the member index the cellset inserts the measures member at.
fn measure_leg_position(set: &MemberSet) -> Option<usize> {
    set_legs(set)
        .iter()
        .position(|l| matches!(l, Leg::Measures))
}

/// The members of the slicer (`WHERE`), as the MDDataSet SlicerAxis reports
/// them: one per member in the order the client wrote them.
fn collect_slicer_members(
    set: &MemberSet,
    ctx: &LowerCtx,
) -> Result<Vec<SlicerMember>, LowerError> {
    let mut out = Vec::new();
    collect_slicer_members_into(set, ctx, &mut out)?;
    Ok(out)
}

fn collect_slicer_members_into(
    set: &MemberSet,
    ctx: &LowerCtx,
    out: &mut Vec<SlicerMember>,
) -> Result<(), LowerError> {
    if let Some(m) = &set.member {
        if is_measures(m) {
            out.push(SlicerMember {
                hierarchy: "[Measures]".to_string(),
                unique_name: m.unique_name.clone(),
                caption: m.name.clone(),
                level_name: "[Measures].[MeasuresLevel]".to_string(),
                level_number: 0,
            });
        } else if let Some(dimension) = m.dimension.as_ref() {
            let (dim, levels) = dimension_levels(ctx.cube, dimension, None)?;
            let depth = group_value_depth(dim, levels, &m.unique_name);
            let (level_name, level_number) = if depth == 0 {
                // The `(All)` member sits at level 0, below the first level.
                (format!("[{}].[(All)]", dim.name), 0)
            } else {
                let level = &levels[depth - 1];
                (format!("[{}].[{}]", dim.name, level.name), depth as u32)
            };
            out.push(SlicerMember {
                hierarchy: format!("[{}]", dim.name),
                unique_name: m.unique_name.clone(),
                caption: m.name.clone(),
                level_name,
                level_number,
            });
        }
    }
    for child in &set.children {
        collect_slicer_members_into(child, ctx, out)?;
    }
    Ok(())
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

fn map_time_part(p: TimePart) -> RelTimePart {
    match p {
        TimePart::Year => RelTimePart::Year,
        TimePart::Quarter => RelTimePart::Quarter,
        TimePart::Month => RelTimePart::Month,
        TimePart::Day => RelTimePart::Day,
    }
}

fn qual_col(dim: &Dimension, fact_table: &str, column: &str) -> String {
    format!("{}.{column}", dim.effective_table(fact_table))
}

fn qual_level(dim: &Dimension, fact_table: &str, level: &Level) -> String {
    let base = qual_col(dim, fact_table, &level.column);
    match level.time_part {
        Some(p) => format!("{base}{}", map_time_part(p).suffix()),
        None => base,
    }
}

fn level_expr(dim: &Dimension, fact_table: &str, level: &Level) -> Expr {
    let base = Expr::Column(qual_col(dim, fact_table, &level.column));
    match level.time_part {
        Some(p) => Expr::TimePart {
            part: map_time_part(p),
            expr: Box::new(base),
        },
        None => base,
    }
}

/// Map a qualified group key (`foodmart.time_by_day.the_year` or
/// `rolap_sales.orders.order_ts@year`) back to its MDX identity: the dimension
/// (hierarchy) name plus the level name.
fn column_meta(cube: &Cube, qualified: &str) -> AxisColumnMeta {
    let (base_qualified, wanted_tp) = RelTimePart::split_key(qualified);
    for dim in &cube.dimensions {
        let prefix = format!("{}.", dim.effective_table(&cube.fact_table));
        if let Some(column) = base_qualified.strip_prefix(&prefix) {
            for hier in &dim.hierarchies {
                if let Some(level) = hier.levels.iter().find(|l| {
                    l.column == column && l.time_part.map(map_time_part) == wanted_tp
                }) {
                    return AxisColumnMeta {
                        hierarchy: dim.name.clone(),
                        level_name: level.name.clone(),
                    };
                }
            }
            if !dim.is_degenerate(&cube.fact_table) {
                return AxisColumnMeta {
                    hierarchy: dim.name.clone(),
                    level_name: column.to_string(),
                };
            }
        }
    }
    AxisColumnMeta {
        hierarchy: qualified.to_string(),
        level_name: qualified.to_string(),
    }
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
    fact_table: &str,
    levels: &[Level],
    unique_name: &str,
) -> Result<(Vec<String>, Vec<Expr>), LowerError> {
    let values = dim.member_values(levels, unique_name);
    if values.len() > levels.len() {
        return Err(LowerError::UnknownMember(unique_name.to_string()));
    }
    let mut cols = Vec::with_capacity(values.len());
    let mut filters = Vec::with_capacity(values.len());
    for (i, v) in values.iter().enumerate() {
        let lvl = &levels[i];
        filters.push(Expr::Binary {
            left: Box::new(level_expr(dim, fact_table, lvl)),
            op: BinOp::Eq,
            right: Box::new(str_or_num(v)),
        });
        cols.push(qual_level(dim, fact_table, lvl));
    }
    Ok((cols, filters))
}

/// How many level values a member path assigns (drives `Children`).
fn group_value_depth(dim: &Dimension, levels: &[Level], unique_name: &str) -> usize {
    dim.member_values(levels, unique_name).len()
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
                    let q = qual_col(dim, &cube.fact_table, &l.column);
                    if !hits.contains(&q) {
                        hits.push(q);
                    }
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
    /// The measure's Excel number format, inherited through calculated
    /// members when the member declares none of its own.
    format: Option<String>,
}

struct ResolvedMeasures {
    aggregates: Vec<AggExpr>,
    outputs: Vec<MeasureOut>,
    seen: BTreeSet<String>,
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
        seen,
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
            let format = m.format_string.clone();
            register_plain(ctx.cube, m, aggregates, seen);
            Ok(MeasureOut {
                alias,
                expr: None,
                format,
            })
        }
        Some(text) => {
            if stack.contains(&unique_name.to_string()) {
                return Err(LowerError::CyclicCalculatedMember(unique_name.to_string()));
            }
            if let Some(m) = ctx.cube.measure(&alias).filter(|m| m.calculated) {
                if m.offset.is_some()
                    || m.offset_key.is_some()
                    || m.semi_additive.is_some()
                    || !m.exclude_dimensions.is_empty()
                {
                    return Err(LowerError::UnsupportedShape(format!(
                        "calculated measure '{}' cannot declare offset, offset_key, exclude_dimensions, or semi_additive directly",
                        m.name
                    )));
                }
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
            // Declared format wins (a `WITH MEMBER ... FORMAT_STRING="..."` or
            // a schema `<CalculatedMember formatString>`), else Mondrian's
            // rule: inherit the first measure the expression references, so
            // `Profit = Store Sales - Store Cost` formats like Store Sales.
            let format = ctx
                .with_members
                .get(unique_name)
                .and_then(|w| w.format_string.clone())
                .or_else(|| {
                    ctx.cube
                        .measure(&alias)
                        .filter(|m| m.calculated)
                        .and_then(|m| m.format_string.clone())
                })
                .or_else(|| inherited_format(&ast, ctx));
            let expr = build_calc_expr(&ast, ctx, stack, aggregates, seen)?;
            stack.pop();
            Ok(MeasureOut {
                alias,
                expr: Some(expr),
                format,
            })
        }
    }
}

/// Number format of the first measure a calculated expression references,
/// so a calculated member with no declared format still formats its cells.
fn inherited_format(ast: &rolap_mdx::expr::Expr, ctx: &LowerCtx) -> Option<String> {
    match ast {
        rolap_mdx::expr::Expr::Member { unique_name, .. } => {
            let alias = last_segment(unique_name);
            ctx.with_members
                .get(unique_name)
                .and_then(|w| w.format_string.clone())
                .or_else(|| {
                    ctx.cube
                        .measure(&alias)
                        .and_then(|m| m.format_string.clone())
                })
        }
        rolap_mdx::expr::Expr::Bin { left, right, .. } => {
            inherited_format(left, ctx).or_else(|| inherited_format(right, ctx))
        }
        rolap_mdx::expr::Expr::Call { args, .. } => {
            args.iter().find_map(|a| inherited_format(a, ctx))
        }
        rolap_mdx::expr::Expr::Num(_) | rolap_mdx::expr::Expr::Str(_) => None,
    }
}

fn expr_has_window_agg(expr: &Expr) -> bool {
    match expr {
        Expr::WindowAgg { .. } => true,
        Expr::Binary { left, right, .. } => expr_has_window_agg(left) || expr_has_window_agg(right),
        Expr::Paren(inner)
        | Expr::TimePart { expr: inner, .. }
        | Expr::IsNotNull(inner)
        | Expr::DateAdd { expr: inner, .. } => expr_has_window_agg(inner),
        Expr::List(items) => items.iter().any(expr_has_window_agg),
        Expr::Column(_) | Expr::Str(_) | Expr::Num(_) | Expr::Null | Expr::Bool(_) => false,
    }
}

fn partition_order_for_time_intelligence(
    ctx: &LowerCtx,
    reset_at_or_above_level: Option<&str>,
) -> Result<(Vec<String>, Vec<(String, SortDir)>), LowerError> {
    let cal = cube_calendar_dim(ctx.cube).ok_or_else(|| {
        LowerError::UnsupportedShape(format!(
            "cube '{}' must declare a calendar dimension for time-intelligence window functions",
            ctx.cube.name
        ))
    })?;
    let mut cal_cols: Vec<String> = Vec::new();
    let mut non_cal_cols: Vec<String> = Vec::new();
    for c in &ctx.axis_group_cols {
        if dimension_for_col(ctx.cube, c).is_some_and(|d| d.name == cal.name) {
            cal_cols.push(c.clone());
        } else {
            non_cal_cols.push(c.clone());
        }
    }
    if cal_cols.is_empty() {
        return Err(LowerError::UnsupportedShape(
            "YTD/QTD/MTD/ParallelPeriod requires at least one calendar level on a query axis"
                .to_string(),
        ));
    }

    let mut partition_by = non_cal_cols;
    let mut order_by: Vec<(String, SortDir)> = Vec::new();

    if let Some(boundary) = reset_at_or_above_level {
        let levels = cal
            .hierarchies
            .first()
            .map(|h| h.levels.as_slice())
            .unwrap_or(&[]);
        let boundary_idx = levels
            .iter()
            .position(|l| l.name.eq_ignore_ascii_case(boundary));
        for c in &cal_cols {
            let meta = column_meta(ctx.cube, c);
            let col_idx = levels
                .iter()
                .position(|l| l.name.eq_ignore_ascii_case(&meta.level_name));
            if let (Some(bi), Some(ci)) = (boundary_idx, col_idx) {
                if ci <= bi {
                    partition_by.push(c.clone());
                } else {
                    order_by.push((c.clone(), SortDir::Asc));
                }
            } else {
                order_by.push((c.clone(), SortDir::Asc));
            }
        }
        if order_by.is_empty() {
            // Query only has the boundary level (e.g. YTD at Year level): order by it instead.
            for c in &cal_cols {
                partition_by.retain(|p| p != c);
                order_by.push((c.clone(), SortDir::Asc));
            }
        }
    } else {
        for c in cal_cols {
            order_by.push((c, SortDir::Asc));
        }
    }

    Ok((partition_by, order_by))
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
        rolap_mdx::expr::Expr::Str(s) => Ok(Expr::Str(s.clone())),
        rolap_mdx::expr::Expr::Member { unique_name, .. } => {
            if !unique_name.to_ascii_lowercase().starts_with("[measures].") {
                return Err(LowerError::BadExpression(format!(
                    "expected measure reference inside calculated member, got '{unique_name}'"
                )));
            }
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
        rolap_mdx::expr::Expr::Call { name, args } => {
            let upper = name.trim().to_ascii_uppercase();
            match upper.as_str() {
                "YTD" | "QTD" | "MTD" => {
                    if args.len() != 1 {
                        return Err(LowerError::BadExpression(format!(
                            "{upper}() expects 1 measure argument, got {}",
                            args.len()
                        )));
                    }
                    let boundary = match upper.as_str() {
                        "YTD" => "Year",
                        "QTD" => "Quarter",
                        _ => "Month",
                    };
                    let inner = build_calc_expr(&args[0], ctx, stack, aggregates, seen)?;
                    let (partition_by, order_by) =
                        partition_order_for_time_intelligence(ctx, Some(boundary))?;
                    Ok(Expr::WindowAgg {
                        func: WindowFunc::RunningSum,
                        arg: Box::new(inner),
                        partition_by,
                        order_by,
                    })
                }
                "PCTOFTOTAL" | "SHAREOFTOTAL" => {
                    if args.len() != 1 {
                        return Err(LowerError::BadExpression(format!(
                            "{name}() expects 1 measure argument, got {}",
                            args.len()
                        )));
                    }
                    let inner = build_calc_expr(&args[0], ctx, stack, aggregates, seen)?;
                    Ok(Expr::WindowAgg {
                        func: WindowFunc::ShareOfTotal,
                        arg: Box::new(inner),
                        partition_by: Vec::new(),
                        order_by: Vec::new(),
                    })
                }
                "PARALLELPERIOD" => {
                    // ParallelPeriod([Level], offset, [Measures].[M])
                    // or ParallelPeriod([Measures].[M], offset)
                    // or ParallelPeriod([Measures].[M])
                    let (offset, measure_ast) = match args.as_slice() {
                        [m] => (1u32, m),
                        [m, rolap_mdx::expr::Expr::Num(n)] => ((*n).max(1.0) as u32, m),
                        [_level, rolap_mdx::expr::Expr::Num(n), m] => ((*n).max(1.0) as u32, m),
                        _ => {
                            return Err(LowerError::BadExpression(format!(
                                "ParallelPeriod() expects (measure[, offset]) or (level, offset, measure), got {} args",
                                args.len()
                            )));
                        }
                    };
                    let inner = build_calc_expr(measure_ast, ctx, stack, aggregates, seen)?;
                    let (partition_by, order_by) =
                        partition_order_for_time_intelligence(ctx, None)?;
                    Ok(Expr::WindowAgg {
                        func: WindowFunc::Lag { offset },
                        arg: Box::new(inner),
                        partition_by,
                        order_by,
                    })
                }
                _ => Err(LowerError::UnsupportedShape(format!(
                    "unsupported MDX expression function '{name}()'"
                ))),
            }
        }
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
        Expr::TimePart { expr, .. }
        | Expr::IsNotNull(expr)
        | Expr::DateAdd { expr, .. }
        | Expr::WindowAgg { arg: expr, .. } => expr_columns(expr),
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

/// Find the dimension that owns `col` (qualified as `table.column[@part]`).
fn dimension_for_col<'a>(cube: &'a Cube, col: &str) -> Option<&'a Dimension> {
    let (base_col, _) = RelTimePart::split_key(col);
    // Match explicit level definitions first so multiple degenerate dimensions
    // sharing `cube.fact_table` do not shadow one another.
    for dim in &cube.dimensions {
        for hier in &dim.hierarchies {
            if hier.levels.iter().any(|l| {
                qual_level(dim, &cube.fact_table, l) == col
                    || qual_col(dim, &cube.fact_table, &l.column) == base_col
            }) {
                return Some(dim);
            }
        }
    }
    cube.dimensions
        .iter()
        .find(|d| base_col.starts_with(&format!("{}.", d.effective_table(&cube.fact_table))))
}

/// All group columns in `branch` belong to the same dimension? Return it.
fn single_axis_dimension<'a>(cube: &'a Cube, branch: &Branch) -> Option<&'a Dimension> {
    if branch.group_cols.is_empty() {
        return None;
    }
    let first = dimension_for_col(cube, &branch.group_cols[0])?;
    if branch
        .group_cols
        .iter()
        .all(|c| dimension_for_col(cube, c) == Some(first))
    {
        Some(first)
    } else {
        None
    }
}

/// Order non-degenerate dimensions topologically (parents before children)
/// including transitive `parent_dimension` ancestors of referenced dimensions.
fn topo_needed_dims<'a>(cube: &'a Cube, direct: &[&'a Dimension]) -> Vec<&'a Dimension> {
    fn visit<'a>(
        cube: &'a Cube,
        dim: &'a Dimension,
        visited: &mut BTreeSet<&'a str>,
        visiting: &mut BTreeSet<&'a str>,
        out: &mut Vec<&'a Dimension>,
    ) {
        if visited.contains(dim.name.as_str()) || !visiting.insert(dim.name.as_str()) {
            return;
        }
        if let Some(parent_name) = &dim.parent_dimension {
            if let Some(parent) = cube.dimension(parent_name) {
                visit(cube, parent, visited, visiting, out);
            }
        }
        visiting.remove(dim.name.as_str());
        if !dim.is_degenerate(&cube.fact_table) && visited.insert(dim.name.as_str()) {
            out.push(dim);
        }
    }

    let mut visited = BTreeSet::new();
    let mut visiting = BTreeSet::new();
    let mut out = Vec::new();
    for d in direct {
        visit(cube, d, &mut visited, &mut visiting, &mut out);
    }
    out
}

/// Non-degenerate dimensions referenced by any branch, slicer, or security
/// predicate — in topological join order (parents before children).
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
    needed_dims_for_cols(cube, &cols)
}

fn fact_scan(cube: &Cube) -> RelNode {
    if cube.final_required {
        RelNode::ScanFinal {
            table: cube.fact_table.clone(),
        }
    } else {
        RelNode::Scan {
            table: cube.fact_table.clone(),
        }
    }
}

fn build_base(cube: &Cube, needed: &[&Dimension]) -> RelNode {
    let mut node = fact_scan(cube);
    for d in needed {
        if d.is_degenerate(&cube.fact_table) {
            continue;
        }
        let dim_table = d.effective_table(&cube.fact_table);
        let left_table = d
            .parent_dimension
            .as_deref()
            .and_then(|p| cube.dimension(p))
            .map(|p| p.effective_table(&cube.fact_table))
            .unwrap_or(&cube.fact_table);

        if let Some(bridge) = &d.bridge {
            node = RelNode::Join {
                left: Box::new(node),
                right: Box::new(RelNode::Scan {
                    table: bridge.bridge_table.clone(),
                }),
                keys: vec![(
                    format!("{left_table}.{}", bridge.fact_column),
                    format!("{}.{}", bridge.bridge_table, bridge.bridge_fact_column),
                )],
                kind: JoinKind::Inner,
            };
            if dim_table != bridge.bridge_table {
                node = RelNode::Join {
                    left: Box::new(node),
                    right: Box::new(RelNode::Scan {
                        table: dim_table.to_string(),
                    }),
                    keys: vec![(
                        format!("{}.{}", bridge.bridge_table, bridge.bridge_dim_column),
                        format!("{dim_table}.{}", bridge.dim_column),
                    )],
                    kind: JoinKind::Inner,
                };
            }
            continue;
        }

        let Some(join) = &d.join else {
            continue;
        };
        node = RelNode::Join {
            left: Box::new(node),
            right: Box::new(RelNode::Scan {
                table: dim_table.to_string(),
            }),
            keys: vec![(
                format!("{left_table}.{}", join.fact_column),
                format!("{dim_table}.{}", join.dim_column),
            )],
            kind: JoinKind::Inner,
        };
    }
    node
}

// ── Branch → tree ────────────────────────────────────────────────────

struct PlanParts<'a> {
    cube: &'a Cube,
    slicer: Vec<Expr>,
    security: Option<Expr>,
    havings: Vec<Expr>,
    base: RelNode,
    aggregates: Vec<AggExpr>,
    /// Measure outputs in axis order: alias + expression.
    outputs: Vec<(String, Expr)>,
    weighted_bridges: Vec<&'a Dimension>,
}

enum Projection {
    /// Single branch: group passthrough + measure outputs (only when a
    /// calculated member forces a `Project` node).
    Single,
    /// Union branch: pad to the common group schema with `NULL`.
    Padded { common: Vec<String> },
}

fn build_branch(branch: &Branch, parts: &PlanParts, projection: &Projection) -> RelNode {
    if let Some(axis_dim) = spine_eligible(branch, parts) {
        return build_branch_with_spine(branch, parts, projection, axis_dim);
    }
    build_branch_fact_driven(branch, parts, projection)
}

fn spine_eligible<'a>(branch: &Branch, parts: &'a PlanParts) -> Option<&'a Dimension> {
    if parts.security.is_some()
        || parts.cube.final_required
        || !parts.havings.is_empty()
        || !parts.weighted_bridges.is_empty()
    {
        return None;
    }
    let dim = single_axis_dimension(parts.cube, branch)?;
    if dim.is_degenerate(&parts.cube.fact_table)
        || dim.parent_dimension.is_some()
        || dim.bridge.is_some()
    {
        return None;
    }
    let prefix = format!("{}.", dim.effective_table(&parts.cube.fact_table));
    let only_dim = |predicates: &[Expr]| {
        predicates
            .iter()
            .flat_map(expr_columns)
            .all(|c| RelTimePart::split_key(c).0.starts_with(&prefix))
    };
    if !only_dim(&branch.filters) || !only_dim(&parts.slicer) {
        return None;
    }
    Some(dim)
}

fn build_branch_fact_driven(
    branch: &Branch,
    parts: &PlanParts,
    projection: &Projection,
) -> RelNode {
    let mut node = parts.base.clone();
    let mut axis_filters = parts.slicer.clone();
    axis_filters.extend(branch.filters.iter().cloned());
    if let Some(f) = and_all_opt(&axis_filters) {
        node = RelNode::Filter {
            source: Box::new(node),
            predicate: f,
        };
    }
    if let Some(sec) = &parts.security {
        node = RelNode::Filter {
            source: Box::new(node),
            predicate: sec.clone(),
        };
    }

    if !parts.weighted_bridges.is_empty() {
        let cte_name = "weighted_fact".to_string();
        let mut proj_cols: Vec<(String, Expr)> = branch
            .group_cols
            .iter()
            .map(|c| (c.clone(), col_or_timepart_expr(c)))
            .collect();
        let weight_cols: Vec<String> = parts
            .weighted_bridges
            .iter()
            .filter_map(|d| {
                d.bridge.as_ref().and_then(|b| {
                    b.weight_column
                        .as_ref()
                        .map(|w| format!("{}.{}", b.bridge_table, w))
                })
            })
            .collect();
        let mut cte_aggs = Vec::with_capacity(parts.aggregates.len());
        let mut seen_weighted = BTreeSet::new();
        for agg in &parts.aggregates {
            if matches!(agg.aggregation, Aggregation::Sum | Aggregation::Avg) {
                if let Some(mcol) = &agg.column {
                    let w_alias = format!("__w_{}", agg.alias);
                    if seen_weighted.insert(w_alias.clone()) {
                        let mut expr = Expr::Column(mcol.clone());
                        for wc in &weight_cols {
                            expr = Expr::Binary {
                                left: Box::new(expr),
                                op: BinOp::Mul,
                                right: Box::new(Expr::Column(wc.clone())),
                            };
                        }
                        proj_cols.push((w_alias.clone(), expr));
                    }
                    cte_aggs.push(AggExpr {
                        alias: agg.alias.clone(),
                        aggregation: agg.aggregation,
                        column: Some(format!("{cte_name}.{w_alias}")),
                    });
                    continue;
                }
            }
            if let Some(mcol) = &agg.column {
                let passthrough = format!("__m_{}", agg.alias);
                if seen_weighted.insert(passthrough.clone()) {
                    proj_cols.push((passthrough.clone(), Expr::Column(mcol.clone())));
                }
                cte_aggs.push(AggExpr {
                    alias: agg.alias.clone(),
                    aggregation: agg.aggregation,
                    column: Some(format!("{cte_name}.{passthrough}")),
                });
            } else {
                cte_aggs.push(agg.clone());
            }
        }
        let cte_node = RelNode::Project {
            source: Box::new(node),
            columns: proj_cols,
        };
        let mut body = RelNode::Aggregate {
            source: Box::new(RelNode::Scan {
                table: cte_name.clone(),
            }),
            group_by: branch
                .group_cols
                .iter()
                .map(|c| format!("{cte_name}.{c}"))
                .collect(),
            measures: cte_aggs,
        };
        if let Some(h) = and_all_opt(&parts.havings) {
            body = RelNode::Having {
                source: Box::new(body),
                predicate: h,
            };
        }
        let body = project_above_aggregate(body, branch, parts, projection);
        return RelNode::With {
            ctes: vec![(cte_name, cte_node)],
            body: Box::new(body),
        };
    }

    node = RelNode::Aggregate {
        source: Box::new(node),
        group_by: branch.group_cols.clone(),
        measures: parts.aggregates.clone(),
    };
    if let Some(h) = and_all_opt(&parts.havings) {
        node = RelNode::Having {
            source: Box::new(node),
            predicate: h,
        };
    }
    project_above_aggregate(node, branch, parts, projection)
}

fn build_branch_with_spine(
    branch: &Branch,
    parts: &PlanParts,
    projection: &Projection,
    axis_dim: &Dimension,
) -> RelNode {
    let Some(join) = &axis_dim.join else {
        return build_branch_fact_driven(branch, parts, projection);
    };
    let dim_table = axis_dim.effective_table(&parts.cube.fact_table);
    let mut node = RelNode::Join {
        left: Box::new(RelNode::Scan {
            table: dim_table.to_string(),
        }),
        right: Box::new(fact_scan(parts.cube)),
        keys: vec![(
            format!("{dim_table}.{}", join.dim_column),
            format!("{}.{}", parts.cube.fact_table, join.fact_column),
        )],
        kind: JoinKind::Left,
    };

    let mut axis_filters = parts.slicer.clone();
    axis_filters.extend(branch.filters.iter().cloned());
    if let Some(f) = and_all_opt(&axis_filters) {
        node = RelNode::Filter {
            source: Box::new(node),
            predicate: f,
        };
    }

    node = RelNode::Aggregate {
        source: Box::new(node),
        group_by: branch.group_cols.clone(),
        measures: parts.aggregates.clone(),
    };
    if let Some(h) = and_all_opt(&parts.havings) {
        node = RelNode::Having {
            source: Box::new(node),
            predicate: h,
        };
    }

    project_above_aggregate(node, branch, parts, projection)
}

/// Calculated members (and union schema padding) are computed in a `Project`
/// directly above the aggregation. A passthrough-only project would be a
/// no-op node, so a single branch only gets one when a calculated member
/// forces it.
fn project_above_aggregate(
    node: RelNode,
    branch: &Branch,
    parts: &PlanParts,
    projection: &Projection,
) -> RelNode {
    let has_calc = parts
        .outputs
        .iter()
        .any(|(_, e)| !matches!(e, Expr::Column(_)));
    let project = match projection {
        Projection::Padded { .. } => true,
        Projection::Single => has_calc,
    };
    if !project {
        return node;
    }
    let cte_prefix = if !parts.weighted_bridges.is_empty() {
        Some("weighted_fact")
    } else {
        None
    };
    let ref_col = |c: &str| match cte_prefix {
        Some(p) => Expr::Column(format!("{p}.{c}")),
        None => Expr::Column(c.to_string()),
    };
    let mut columns: Vec<(String, Expr)> = match projection {
        Projection::Single => branch
            .group_cols
            .iter()
            .map(|c| (c.clone(), ref_col(c)))
            .collect(),
        Projection::Padded { common } => common
            .iter()
            .map(|c| {
                if branch.group_cols.contains(c) {
                    (c.clone(), ref_col(c))
                } else {
                    (c.clone(), Expr::Null)
                }
            })
            .collect(),
    };
    columns.extend(parts.outputs.iter().cloned());
    RelNode::Project {
        source: Box::new(node),
        columns,
    }
}

/// Time-intelligence / window CTE plan (`YTD`, `QTD`, `MTD`, `ParallelPeriod`, `PctOfTotal`):
/// ADR-0001 security filters run inside `ti_base` BEFORE aggregation and before `OVER (...)`.
fn build_window_cte_plan(branch: &Branch, parts: &PlanParts<'_>) -> Result<RelNode, LowerError> {
    let base_parts = PlanParts {
        cube: parts.cube,
        slicer: parts.slicer.clone(),
        security: parts.security.clone(),
        havings: parts.havings.clone(),
        base: parts.base.clone(),
        aggregates: parts.aggregates.clone(),
        outputs: parts
            .aggregates
            .iter()
            .map(|a| (a.alias.clone(), Expr::Column(a.alias.clone())))
            .collect(),
        weighted_bridges: parts.weighted_bridges.clone(),
    };
    let mut ctes: Vec<(String, RelNode)> = Vec::new();
    let agg_body = build_branch_fact_driven(branch, &base_parts, &Projection::Single);
    let inner_body = match agg_body {
        RelNode::With {
            ctes: inner_ctes,
            body,
        } => {
            ctes.extend(inner_ctes);
            *body
        }
        other => other,
    };
    let cte_name = "ti_base".to_string();
    ctes.push((cte_name.clone(), inner_body));

    let mut owner_map = BTreeMap::new();
    for c in &branch.group_cols {
        owner_map.insert(c.clone(), cte_name.clone());
    }
    for agg in &parts.aggregates {
        owner_map.insert(agg.alias.clone(), cte_name.clone());
    }

    let mut proj_cols: Vec<(String, Expr)> = branch
        .group_cols
        .iter()
        .map(|c| (c.clone(), Expr::Column(format!("{cte_name}.{c}"))))
        .collect();
    for (alias, expr) in &parts.outputs {
        proj_cols.push((alias.clone(), rewrite_project_expr(expr, &owner_map)));
    }

    Ok(RelNode::With {
        ctes,
        body: Box::new(RelNode::Project {
            source: Box::new(RelNode::Scan { table: cte_name }),
            columns: proj_cols,
        }),
    })
}

fn split_filter_and_clauses(raw: &str) -> Result<Vec<String>, LowerError> {
    let bytes = raw.as_bytes();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' => quote = Some(b),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ if bracket_depth == 0 => {
                let tail = &raw[i..];
                if tail.len() >= 5
                    && tail[..5].eq_ignore_ascii_case(" AND ")
                {
                    let seg = raw[start..i].trim();
                    if !seg.is_empty() {
                        out.push(seg.to_string());
                    }
                    i += 5;
                    start = i;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let last = raw[start..].trim();
    if !last.is_empty() {
        out.push(last.to_string());
    }
    if out.is_empty() {
        return Err(LowerError::UnsupportedShape(format!(
            "empty Filter() condition '{raw}'"
        )));
    }
    Ok(out)
}

fn parse_filter_clause(clause: &str) -> Result<(String, BinOp, String), LowerError> {
    let bytes = clause.as_bytes();
    let mut i = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' => quote = Some(b),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ if bracket_depth == 0 => {
                let rest = &clause[i..];
                let op_info = if rest.starts_with("<>") || rest.starts_with("!=") {
                    Some((2, BinOp::NotEq))
                } else if rest.starts_with("<=") {
                    Some((2, BinOp::LtEq))
                } else if rest.starts_with(">=") {
                    Some((2, BinOp::GtEq))
                } else if rest.starts_with('=') {
                    Some((1, BinOp::Eq))
                } else if rest.starts_with('<') {
                    Some((1, BinOp::Lt))
                } else if rest.starts_with('>') {
                    Some((1, BinOp::Gt))
                } else {
                    None
                };
                if let Some((len, op)) = op_info {
                    let lhs = clause[..i].trim();
                    let rhs = clause[i + len..].trim();
                    if lhs.is_empty() || rhs.is_empty() {
                        return Err(LowerError::UnsupportedShape(format!(
                            "malformed Filter() predicate '{clause}'"
                        )));
                    }
                    return Ok((lhs.to_string(), op, rhs.to_string()));
                }
            }
            _ => {}
        }
        i += 1;
    }
    Err(LowerError::UnsupportedShape(format!(
        "unsupported Filter() comparison '{clause}'"
    )))
}

fn resolve_filter_dim_expr(cube: &Cube, lhs: &str) -> Result<Expr, LowerError> {
    let segs = split_segments(lhs);
    if segs.len() >= 2 {
        let dim_name = &segs[0];
        let level_name = &segs[segs.len() - 1];
        if let Some(dim) = cube.dimension(dim_name) {
            for h in &dim.hierarchies {
                if let Some(lvl) = h.levels.iter().find(|l| l.name == *level_name) {
                    return Ok(level_expr(dim, &cube.fact_table, lvl));
                }
            }
            if let Some(lvl) = h_find_col(dim, level_name) {
                return Ok(level_expr(dim, &cube.fact_table, lvl));
            }
        }
    }
    resolve_attr(cube, lhs.trim()).map(Expr::Column)
}

fn h_find_col<'a>(dim: &'a Dimension, col_or_name: &str) -> Option<&'a Level> {
    dim.hierarchies
        .iter()
        .flat_map(|h| h.levels.iter())
        .find(|l| l.column == col_or_name || l.name == col_or_name)
}

fn parse_filter_rhs_literal(raw: &str) -> Expr {
    let t = raw.trim();
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        return Expr::Str(t[1..t.len() - 1].to_string());
    }
    if t.eq_ignore_ascii_case("true") {
        return Expr::Bool(true);
    }
    if t.eq_ignore_ascii_case("false") {
        return Expr::Bool(false);
    }
    str_or_num(t)
}

fn resolve_having_predicates(
    specs: &[HavingSpec],
    ctx: &LowerCtx,
    resolved: &mut ResolvedMeasures,
) -> Result<Vec<Expr>, LowerError> {
    let mut out = Vec::with_capacity(specs.len());
    for spec in specs {
        let m_out = resolve_measure_ref(
            &spec.lhs,
            ctx,
            &mut Vec::new(),
            &mut resolved.aggregates,
            &mut resolved.seen,
        )?;
        let lhs_expr = m_out.expr.unwrap_or_else(|| Expr::Column(m_out.alias));
        let rhs_expr = if spec.rhs_raw.to_ascii_lowercase().starts_with("[measures].") {
            let r_out = resolve_measure_ref(
                &spec.rhs_raw,
                ctx,
                &mut Vec::new(),
                &mut resolved.aggregates,
                &mut resolved.seen,
            )?;
            r_out.expr.unwrap_or_else(|| Expr::Column(r_out.alias))
        } else {
            parse_filter_rhs_literal(&spec.rhs_raw)
        };
        out.push(Expr::Binary {
            left: Box::new(lhs_expr),
            op: spec.op,
            right: Box::new(rhs_expr),
        });
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn select_aggregate_table<'a>(
    cube: &'a Cube,
    combined: &[Branch],
    slicer: &[Expr],
    security: Option<&Expr>,
    aggregates: &[AggExpr],
    havings: &[Expr],
    is_drillthrough: bool,
    has_window: bool,
    needed: &[&Dimension],
) -> Option<&'a rolap_semantic::AggregateTable> {
    if cube.aggregate_tables.is_empty()
        || is_drillthrough
        || has_window
        || cube.final_required
        || combined.len() != 1
        || needed
            .iter()
            .any(|d| d.bridge.is_some() || d.parent_dimension.is_some())
    {
        return None;
    }

    let mut ref_cols: Vec<&str> = combined[0].group_cols.iter().map(String::as_str).collect();
    ref_cols.extend(combined[0].filters.iter().flat_map(expr_columns));
    ref_cols.extend(slicer.iter().flat_map(expr_columns));
    if let Some(sec) = security {
        ref_cols.extend(expr_columns(sec));
    }
    ref_cols.extend(havings.iter().flat_map(expr_columns));

    let mut needed_dim_levels: Vec<(String, String)> = Vec::new();
    for col in ref_cols {
        if aggregates.iter().any(|a| a.alias == col) {
            continue;
        }
        let meta = column_meta(cube, col);
        if meta.hierarchy == col {
            return None;
        }
        let pair = (meta.hierarchy, meta.level_name);
        if !needed_dim_levels.contains(&pair) {
            needed_dim_levels.push(pair);
        }
    }

    for agg in aggregates {
        if let Some(m) = cube.measure(&agg.alias) {
            if m.semi_additive.is_some()
                || m.offset.is_some()
                || m.offset_key.is_some()
                || !m.exclude_dimensions.is_empty()
            {
                return None;
            }
        }
    }

    cube.aggregate_tables.iter().find(|agg_tbl| {
        let dims_covered = needed_dim_levels.iter().all(|(dim_name, lvl_name)| {
            let qualified = format!("{dim_name}.{lvl_name}");
            agg_tbl.grain_dimensions.iter().any(|g| {
                g.eq_ignore_ascii_case(dim_name) || g.eq_ignore_ascii_case(&qualified)
            })
        });
        let measures_covered = aggregates.iter().all(|a| {
            let explicitly_listed = agg_tbl.measures.iter().any(|m| m == &a.alias)
                || agg_tbl.measure_columns.contains_key(&a.alias);
            if !explicitly_listed {
                return false;
            }
            // Non-additive distinct count / avg require explicit mapped summary columns.
            match a.aggregation {
                Aggregation::Sum | Aggregation::Count | Aggregation::Min | Aggregation::Max => true,
                Aggregation::CountDistinct | Aggregation::Avg => {
                    agg_tbl.measure_columns.contains_key(&a.alias)
                }
            }
        });
        dims_covered && measures_covered
    })
}

fn rewrite_col_for_agg_table(col: &str, agg_table: &str) -> String {
    let (base, part) = RelTimePart::split_key(col);
    let leaf = base.rsplit('.').next().unwrap_or(base);
    match part {
        Some(p) => format!("{agg_table}.{leaf}{}", p.suffix()),
        None => format!("{agg_table}.{leaf}"),
    }
}

fn rewrite_expr_for_agg_table(expr: &mut Expr, agg_table: &str) {
    match expr {
        Expr::Column(c) => {
            if c.contains('.') {
                *c = rewrite_col_for_agg_table(c, agg_table);
            }
        }
        Expr::TimePart { expr: inner, .. }
        | Expr::Paren(inner)
        | Expr::IsNotNull(inner)
        | Expr::DateAdd { expr: inner, .. } => rewrite_expr_for_agg_table(inner, agg_table),
        Expr::Binary { left, right, .. } => {
            rewrite_expr_for_agg_table(left, agg_table);
            rewrite_expr_for_agg_table(right, agg_table);
        }
        Expr::List(items) => {
            for item in items {
                rewrite_expr_for_agg_table(item, agg_table);
            }
        }
        Expr::WindowAgg {
            arg,
            partition_by,
            order_by,
            ..
        } => {
            rewrite_expr_for_agg_table(arg, agg_table);
            for p in partition_by {
                if p.contains('.') {
                    *p = rewrite_col_for_agg_table(p, agg_table);
                }
            }
            for (o, _) in order_by {
                if o.contains('.') {
                    *o = rewrite_col_for_agg_table(o, agg_table);
                }
            }
        }
        Expr::Str(_) | Expr::Num(_) | Expr::Null | Expr::Bool(_) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn rewrite_plan_for_aggregate_table(
    _cube: &Cube,
    agg_tbl: &rolap_semantic::AggregateTable,
    combined: &mut [Branch],
    slicer: &mut [Expr],
    security: &mut Option<Expr>,
    havings: &mut [Expr],
    aggregates: &mut [AggExpr],
    axis_columns: &mut [Vec<String>],
    axis_branch_columns: &mut [Vec<Vec<String>>],
) {
    let tbl = &agg_tbl.table;
    for b in combined.iter_mut() {
        for c in &mut b.group_cols {
            *c = rewrite_col_for_agg_table(c, tbl);
        }
        for f in &mut b.filters {
            rewrite_expr_for_agg_table(f, tbl);
        }
    }
    for f in slicer.iter_mut() {
        rewrite_expr_for_agg_table(f, tbl);
    }
    if let Some(sec) = security.as_mut() {
        rewrite_expr_for_agg_table(sec, tbl);
    }
    for h in havings.iter_mut() {
        rewrite_expr_for_agg_table(h, tbl);
    }
    for agg in aggregates.iter_mut() {
        if let Some(custom_col) = agg_tbl.measure_columns.get(&agg.alias) {
            agg.column = Some(format!("{tbl}.{custom_col}"));
        } else if let Some(c) = agg.column.take() {
            agg.column = Some(rewrite_col_for_agg_table(&c, tbl));
        }
    }
    for cols in axis_columns.iter_mut() {
        for c in cols.iter_mut() {
            *c = rewrite_col_for_agg_table(c, tbl);
        }
    }
    for axis_branches in axis_branch_columns.iter_mut() {
        for branch_cols in axis_branches.iter_mut() {
            for c in branch_cols.iter_mut() {
                *c = rewrite_col_for_agg_table(c, tbl);
            }
        }
    }
}

// ── Declarative OLAP Shorthand CTE Lowering (AUD-P0-3) ───────────────

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum OffsetSpec {
    Key {
        py_col: String,
        prior_fact_col: String,
    },
    DateShift {
        amount: i32,
        unit: OffsetUnit,
        cal_date_col: String,
        prior_match_col: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SemiMode {
    LastNonEmpty,
    LastPeriodDay,
    FirstNonEmpty,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ShorthandBucketKey {
    Plain {
        eff_cols: Vec<String>,
    },
    Offset {
        eff_cols: Vec<String>,
        spec: OffsetSpec,
    },
    Semi {
        alias: String,
        mode: SemiMode,
        semi_order_by: Option<String>,
        eff_cols: Vec<String>,
    },
}

fn cube_calendar_dim(cube: &Cube) -> Option<&Dimension> {
    cube.dimensions
        .iter()
        .find(|d| d.is_calendar)
        .or_else(|| {
            cube.dimensions.iter().find(|d| {
                d.hierarchies
                    .iter()
                    .flat_map(|h| h.levels.iter())
                    .any(|l| l.time_part.is_some())
            })
        })
        .or_else(|| {
            cube.dimensions.iter().find(|d| {
                let lower = d.name.to_ascii_lowercase();
                lower.contains("time") || lower.contains("date")
            })
        })
}

fn parse_offset_expr(raw: &str) -> Result<(i32, OffsetUnit), LowerError> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() != 2 {
        return Err(LowerError::UnsupportedShape(format!(
            "invalid measure offset '{raw}': expected '<signed integer> year|quarter|month|week|day'"
        )));
    }
    let amount = parts[0].parse::<i32>().map_err(|_| {
        LowerError::UnsupportedShape(format!(
            "invalid measure offset '{raw}': expected signed integer amount"
        ))
    })?;
    let unit = match parts[1].to_ascii_lowercase().as_str() {
        "year" | "years" => OffsetUnit::Year,
        "quarter" | "quarters" => OffsetUnit::Quarter,
        "month" | "months" => OffsetUnit::Month,
        "week" | "weeks" => OffsetUnit::Week,
        "day" | "days" => OffsetUnit::Day,
        _ => {
            return Err(LowerError::UnsupportedShape(format!(
                "invalid measure offset unit in '{raw}'"
            )))
        }
    };
    Ok((amount, unit))
}

fn resolve_calendar_order_col(cube: &Cube, cal_dim: &Dimension) -> Result<String, LowerError> {
    for h in &cal_dim.hierarchies {
        if let Some(l) = h.levels.iter().find(|l| l.time_part == Some(TimePart::Day)) {
            return Ok(qual_col(cal_dim, &cube.fact_table, &l.column));
        }
        if let Some(l) = h.levels.iter().find(|l| l.time_part.is_some()) {
            return Ok(qual_col(cal_dim, &cube.fact_table, &l.column));
        }
    }
    if let Some(l) = cal_dim.hierarchies.first().and_then(|h| h.levels.last()) {
        return Ok(qual_col(cal_dim, &cube.fact_table, &l.column));
    }
    Err(LowerError::UnsupportedShape(format!(
        "calendar dimension '{}' has no ordering level for semi_additive measure",
        cal_dim.name
    )))
}

fn resolve_calendar_date_col(cube: &Cube, cal_dim: &Dimension) -> Result<String, LowerError> {
    for h in &cal_dim.hierarchies {
        if let Some(l) = h.levels.iter().find(|l| l.time_part == Some(TimePart::Day)) {
            return Ok(qual_col(cal_dim, &cube.fact_table, &l.column));
        }
        if let Some(l) = h.levels.iter().find(|l| l.time_part.is_some()) {
            return Ok(qual_col(cal_dim, &cube.fact_table, &l.column));
        }
    }
    if cal_dim.is_calendar {
        if let Some(l) = cal_dim.hierarchies.first().and_then(|h| h.levels.last()) {
            let lname = l.name.to_ascii_lowercase();
            let col = l.column.to_ascii_lowercase();
            if lname == "date"
                || lname == "day"
                || col.contains("date")
                || col.contains("day")
                || col.contains("_dt")
                || col.ends_with("dt")
                || col.contains("_ts")
                || col.ends_with("ts")
            {
                return Ok(qual_col(cal_dim, &cube.fact_table, &l.column));
            }
        }
    }
    Err(LowerError::UnsupportedShape(format!(
        "offset measure on cube '{}' requires either offset_key, a time_part level, or a calendar date column on '{}'",
        cube.name, cal_dim.name
    )))
}

fn col_or_timepart_expr(col: &str) -> Expr {
    let (base, part) = RelTimePart::split_key(col);
    match part {
        Some(p) => Expr::TimePart {
            part: p,
            expr: Box::new(Expr::Column(base.to_string())),
        },
        None => Expr::Column(col.to_string()),
    }
}

fn needed_dims_for_cols<'a>(cube: &'a Cube, cols: &[&str]) -> Vec<&'a Dimension> {
    let direct: Vec<&'a Dimension> = cube
        .dimensions
        .iter()
        .filter(|d| {
            if d.is_degenerate(&cube.fact_table) {
                return false;
            }
            let prefix = format!("{}.", d.effective_table(&cube.fact_table));
            cols.iter()
                .map(|c| RelTimePart::split_key(c).0)
                .any(|c| c.starts_with(&prefix))
        })
        .collect();
    topo_needed_dims(cube, &direct)
}

fn split_cal_filters(
    cube: &Cube,
    filters: &[Expr],
    cal_dim: &Dimension,
) -> Result<(Vec<Expr>, Vec<Expr>), LowerError> {
    let mut cal_filters = Vec::new();
    let mut non_cal_filters = Vec::new();
    for f in filters {
        let cols = expr_columns(f);
        let any_cal = cols
            .iter()
            .any(|c| dimension_for_col(cube, c).is_some_and(|d| d.name == cal_dim.name));
        let any_non_cal = cols
            .iter()
            .any(|c| dimension_for_col(cube, c).is_none_or(|d| d.name != cal_dim.name));
        if any_cal && any_non_cal {
            return Err(LowerError::UnsupportedShape(
                "compound predicate mixes calendar and non-calendar columns on an offset measure"
                    .to_string(),
            ));
        }
        if any_cal {
            cal_filters.push(f.clone());
        } else {
            non_cal_filters.push(f.clone());
        }
    }
    Ok((cal_filters, non_cal_filters))
}

fn rewrite_project_expr(expr: &Expr, owner_map: &BTreeMap<String, String>) -> Expr {
    match expr {
        Expr::Column(c) => match owner_map.get(c) {
            Some(cte) => Expr::Column(format!("{cte}.{c}")),
            None => Expr::Column(c.clone()),
        },
        Expr::TimePart { part, expr } => Expr::TimePart {
            part: *part,
            expr: Box::new(rewrite_project_expr(expr, owner_map)),
        },
        Expr::Binary { left, op, right } => Expr::Binary {
            left: Box::new(rewrite_project_expr(left, owner_map)),
            op: *op,
            right: Box::new(rewrite_project_expr(right, owner_map)),
        },
        Expr::Paren(inner) => Expr::Paren(Box::new(rewrite_project_expr(inner, owner_map))),
        Expr::List(items) => Expr::List(
            items
                .iter()
                .map(|x| rewrite_project_expr(x, owner_map))
                .collect(),
        ),
        Expr::IsNotNull(inner) => {
            Expr::IsNotNull(Box::new(rewrite_project_expr(inner, owner_map)))
        }
        Expr::DateAdd { amount, unit, expr } => Expr::DateAdd {
            amount: *amount,
            unit: *unit,
            expr: Box::new(rewrite_project_expr(expr, owner_map)),
        },
        Expr::WindowAgg {
            func,
            arg,
            partition_by,
            order_by,
        } => Expr::WindowAgg {
            func: *func,
            arg: Box::new(rewrite_project_expr(arg, owner_map)),
            partition_by: partition_by
                .iter()
                .map(|p| match owner_map.get(p) {
                    Some(cte) => format!("{cte}.{p}"),
                    None => p.clone(),
                })
                .collect(),
            order_by: order_by
                .iter()
                .map(|(o, d)| {
                    (
                        match owner_map.get(o) {
                            Some(cte) => format!("{cte}.{o}"),
                            None => o.clone(),
                        },
                        *d,
                    )
                })
                .collect(),
        },
        other => other.clone(),
    }
}

fn build_fact_filtered_source(
    cube: &Cube,
    cols: &[String],
    filters: &[Expr],
    security: Option<&Expr>,
    extra_cols: &[&str],
) -> RelNode {
    let mut ref_cols: Vec<&str> = cols.iter().map(String::as_str).collect();
    ref_cols.extend(filters.iter().flat_map(expr_columns));
    if let Some(sec) = security {
        ref_cols.extend(expr_columns(sec));
    }
    ref_cols.extend_from_slice(extra_cols);
    let needed = needed_dims_for_cols(cube, &ref_cols);
    let mut node = build_base(cube, &needed);
    if let Some(f) = and_all_opt(filters) {
        node = RelNode::Filter {
            source: Box::new(node),
            predicate: f,
        };
    }
    if let Some(sec) = security {
        node = RelNode::Filter {
            source: Box::new(node),
            predicate: sec.clone(),
        };
    }
    node
}

fn build_shorthand_plan(combined: &[Branch], parts: &PlanParts<'_>) -> Result<RelNode, LowerError> {
    let cube = parts.cube;
    let needs_calendar = parts.aggregates.iter().any(|agg| {
        cube.measure(&agg.alias).is_some_and(|m| {
            m.semi_additive.is_some() || m.offset.is_some() || m.offset_key.is_some()
        })
    });
    let cal_dim = if needs_calendar {
        Some(cube_calendar_dim(cube).ok_or_else(|| {
            LowerError::UnsupportedShape(format!(
                "cube '{}' must define a calendar dimension for semi_additive/offset measures",
                cube.name
            ))
        })?)
    } else {
        None
    };

    // Pre-validate each aggregate measure's shorthand specification.
    let mut bucket_specs: Vec<(
        AggExpr,
        Option<SemiMode>,
        Option<String>,
        Option<OffsetSpec>,
        Vec<String>,
    )> = Vec::with_capacity(parts.aggregates.len());
    for agg in &parts.aggregates {
        let Some(m) = cube.measure(&agg.alias) else {
            return Err(LowerError::UnknownMeasure(agg.alias.clone()));
        };
        if m.semi_additive.is_some() && (m.offset.is_some() || m.offset_key.is_some()) {
            return Err(LowerError::UnsupportedShape(format!(
                "measure '{}' cannot combine semi_additive and offset/offset_key",
                m.name
            )));
        }
        let semi_mode = if let Some(sa) = m.semi_additive {
            let mode = match sa {
                rolap_semantic::SemiAdditiveMode::LastNonEmpty => SemiMode::LastNonEmpty,
                rolap_semantic::SemiAdditiveMode::LastPeriodDay => SemiMode::LastPeriodDay,
                rolap_semantic::SemiAdditiveMode::FirstNonEmpty => SemiMode::FirstNonEmpty,
            };
            if matches!(mode, SemiMode::LastNonEmpty | SemiMode::FirstNonEmpty)
                && m.column.is_none()
            {
                return Err(LowerError::UnsupportedShape(format!(
                    "semi_additive measure '{}' requires a source column",
                    m.name
                )));
            }
            Some(mode)
        } else {
            None
        };
        let semi_order_by = if semi_mode.is_some() {
            m.semi_additive_order_by
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|col| {
                    if col.contains('.') {
                        col.to_string()
                    } else {
                        format!("{}.{}", cube.fact_table, col)
                    }
                })
        } else {
            None
        };
        let offset_spec = if m.offset.is_some() || m.offset_key.is_some() {
            let cal = cal_dim.expect("cal_dim checked above");
            let parsed = m.offset.as_deref().map(parse_offset_expr).transpose()?;
            if let Some(ok) = m.offset_key.as_deref() {
                let py_col = qual_col(cal, &cube.fact_table, ok);
                let prior_fact_col = if !cal.is_degenerate(&cube.fact_table) {
                    let j = cal.join.as_ref().ok_or_else(|| {
                        LowerError::UnsupportedShape(format!(
                            "calendar dimension '{}' has no join key for offset_key",
                            cal.name
                        ))
                    })?;
                    format!("{}.{}", cube.fact_table, j.fact_column)
                } else {
                    resolve_calendar_order_col(cube, cal)?
                };
                Some(OffsetSpec::Key {
                    py_col,
                    prior_fact_col,
                })
            } else if let (Some((amount, unit)), Some(py_col_name)) =
                (parsed, cal.py_day_column.as_deref())
            {
                if amount == -1 && unit == OffsetUnit::Year {
                    let py_col = qual_col(cal, &cube.fact_table, py_col_name);
                    let prior_fact_col = if !cal.is_degenerate(&cube.fact_table) {
                        let j = cal.join.as_ref().ok_or_else(|| {
                            LowerError::UnsupportedShape(format!(
                                "calendar dimension '{}' has no join key",
                                cal.name
                            ))
                        })?;
                        format!("{}.{}", cube.fact_table, j.fact_column)
                    } else {
                        resolve_calendar_order_col(cube, cal)?
                    };
                    Some(OffsetSpec::Key {
                        py_col,
                        prior_fact_col,
                    })
                } else {
                    let cal_date_col = resolve_calendar_date_col(cube, cal)?;
                    Some(OffsetSpec::DateShift {
                        amount,
                        unit,
                        cal_date_col: cal_date_col.clone(),
                        prior_match_col: cal_date_col,
                    })
                }
            } else if let Some((amount, unit)) = parsed {
                let cal_date_col = resolve_calendar_date_col(cube, cal)?;
                Some(OffsetSpec::DateShift {
                    amount,
                    unit,
                    cal_date_col: cal_date_col.clone(),
                    prior_match_col: cal_date_col,
                })
            } else {
                return Err(LowerError::UnsupportedShape(format!(
                    "measure '{}' has invalid offset configuration",
                    m.name
                )));
            }
        } else {
            None
        };

        bucket_specs.push((
            agg.clone(),
            semi_mode,
            semi_order_by,
            offset_spec,
            m.exclude_dimensions.clone(),
        ));
    }

    let projection_is_union = combined.len() > 1;
    let common_cols = if projection_is_union {
        union_group_cols(combined)
    } else {
        Vec::new()
    };

    let mut all_ctes: Vec<(String, RelNode)> = Vec::new();
    let mut branch_bodies: Vec<RelNode> = Vec::with_capacity(combined.len());

    for (b_idx, branch) in combined.iter().enumerate() {
        let prefix = if combined.len() == 1 {
            String::new()
        } else {
            format!("b{b_idx}_")
        };

        let mut axis_filters = parts.slicer.clone();
        axis_filters.extend(branch.filters.iter().cloned());

        // Group branch measures into CTE buckets deterministically (insertion order).
        let mut bucket_keys: Vec<ShorthandBucketKey> = Vec::new();
        let mut bucket_aggs: Vec<Vec<AggExpr>> = Vec::new();
        for (agg, semi_mode, semi_order_by, offset_spec, excluded) in &bucket_specs {
            let eff_cols = effective_group_cols_for(cube, &branch.group_cols, excluded);
            let key = if let Some(mode) = semi_mode {
                ShorthandBucketKey::Semi {
                    alias: agg.alias.clone(),
                    mode: *mode,
                    semi_order_by: semi_order_by.clone(),
                    eff_cols,
                }
            } else if let Some(spec) = offset_spec {
                ShorthandBucketKey::Offset {
                    eff_cols,
                    spec: spec.clone(),
                }
            } else {
                ShorthandBucketKey::Plain { eff_cols }
            };
            if let Some(pos) = bucket_keys.iter().position(|k| k == &key) {
                bucket_aggs[pos].push(agg.clone());
            } else {
                bucket_keys.push(key);
                bucket_aggs.push(vec![agg.clone()]);
            }
        }

        // Materialize each bucket into one or two CTEs.
        struct BucketOut {
            cte_name: String,
            eff_cols: Vec<String>,
            is_plain: bool,
            is_semi: bool,
        }
        let mut materialized: Vec<BucketOut> = Vec::with_capacity(bucket_keys.len());
        let mut owner_map: BTreeMap<String, String> = BTreeMap::new();

        for (k_idx, (bkey, aggs)) in bucket_keys.iter().zip(bucket_aggs.iter()).enumerate() {
            match bkey {
                ShorthandBucketKey::Plain { eff_cols } => {
                    let cte_name = format!("{prefix}m_{k_idx}");
                    let source = build_fact_filtered_source(
                        cube,
                        eff_cols,
                        &axis_filters,
                        parts.security.as_ref(),
                        &[],
                    );
                    let node = RelNode::Aggregate {
                        source: Box::new(source),
                        group_by: eff_cols.clone(),
                        measures: aggs.clone(),
                    };
                    for a in aggs {
                        owner_map.insert(a.alias.clone(), cte_name.clone());
                    }
                    all_ctes.push((cte_name.clone(), node));
                    materialized.push(BucketOut {
                        cte_name,
                        eff_cols: eff_cols.clone(),
                        is_plain: true,
                        is_semi: false,
                    });
                }
                ShorthandBucketKey::Semi {
                    alias,
                    mode,
                    semi_order_by,
                    eff_cols,
                } => {
                    let cal = cal_dim.expect("calendar dim checked");
                    let cal_order_col = resolve_calendar_order_col(cube, cal)?;
                    let rank_cte = format!("{prefix}sa_rank_{k_idx}");
                    let agg_cte = format!("{prefix}sa_agg_{k_idx}");
                    let agg = &aggs[0];

                    let mut extra: Vec<&str> = vec![cal_order_col.as_str()];
                    if let Some(tie_col) = semi_order_by.as_deref() {
                        extra.push(tie_col);
                    }
                    if let Some(col) = agg.column.as_deref() {
                        extra.push(col);
                    }

                    // Non-calendar dimension foreign keys on fact table give per-entity keys
                    // (e.g. account_id, product_id, store_id) even when not in SELECT.
                    let mut entity_keys: Vec<String> = Vec::new();
                    for c in eff_cols {
                        if dimension_for_col(cube, c).is_none_or(|d| d.name != cal.name)
                            && !entity_keys.contains(c)
                        {
                            entity_keys.push(c.clone());
                        }
                    }
                    if matches!(mode, SemiMode::LastNonEmpty | SemiMode::FirstNonEmpty) {
                        for d in &cube.dimensions {
                            if d.name != cal.name {
                                if let Some(j) = &d.join {
                                    let fk = format!("{}.{}", cube.fact_table, j.fact_column);
                                    if !entity_keys.contains(&fk) {
                                        entity_keys.push(fk);
                                    }
                                } else if let Some(lvl) = d
                                    .hierarchies
                                    .first()
                                    .and_then(|h| h.levels.last())
                                    .filter(|l| l.time_part.is_none())
                                {
                                    // Degenerate non-calendar dimension lives on the fact table
                                    // directly (e.g. account_id): preserve per-entity partitioning.
                                    let deg = format!("{}.{}", cube.fact_table, lvl.column);
                                    if !entity_keys.contains(&deg) {
                                        entity_keys.push(deg);
                                    }
                                }
                            }
                        }
                    }

                    let mut partition_by: Vec<String> = eff_cols
                        .iter()
                        .filter(|c| dimension_for_col(cube, c).is_some_and(|d| d.name == cal.name))
                        .cloned()
                        .collect();
                    if matches!(mode, SemiMode::LastNonEmpty | SemiMode::FirstNonEmpty) {
                        for ek in entity_keys {
                            if !partition_by.contains(&ek) {
                                partition_by.push(ek);
                            }
                        }
                    }

                    let mut source = build_fact_filtered_source(
                        cube,
                        eff_cols,
                        &axis_filters,
                        parts.security.as_ref(),
                        &extra,
                    );
                    if matches!(mode, SemiMode::LastNonEmpty | SemiMode::FirstNonEmpty) {
                        if let Some(mcol) = &agg.column {
                            source = RelNode::Filter {
                                source: Box::new(source),
                                predicate: Expr::IsNotNull(Box::new(Expr::Column(mcol.clone()))),
                            };
                        }
                    }

                    let mut win_cols: Vec<(String, Expr)> = eff_cols
                        .iter()
                        .map(|c| (c.clone(), col_or_timepart_expr(c)))
                        .collect();
                    if let Some(mcol) = &agg.column {
                        win_cols.push(("__sa_val".to_string(), Expr::Column(mcol.clone())));
                    }
                    let sort_dir = match mode {
                        SemiMode::FirstNonEmpty => SortDir::Asc,
                        SemiMode::LastNonEmpty | SemiMode::LastPeriodDay => SortDir::Desc,
                    };
                    let mut order_by = vec![(cal_order_col.clone(), sort_dir)];
                    if let Some(tie_col) = semi_order_by {
                        if *tie_col != cal_order_col {
                            order_by.push((tie_col.clone(), sort_dir));
                        }
                    }
                    let rank_node = RelNode::Window {
                        source: Box::new(source),
                        columns: win_cols,
                        rank_alias: "__sa_rk".to_string(),
                        partition_by,
                        order_by,
                    };
                    all_ctes.push((rank_cte.clone(), rank_node));

                    let agg_node = RelNode::Aggregate {
                        source: Box::new(RelNode::Filter {
                            source: Box::new(RelNode::Scan {
                                table: rank_cte.clone(),
                            }),
                            predicate: Expr::Binary {
                                left: Box::new(Expr::Column(format!("{rank_cte}.__sa_rk"))),
                                op: BinOp::Eq,
                                right: Box::new(Expr::Num(1.0)),
                            },
                        }),
                        group_by: eff_cols
                            .iter()
                            .map(|c| format!("{rank_cte}.{c}"))
                            .collect(),
                        measures: vec![AggExpr {
                            alias: alias.clone(),
                            aggregation: agg.aggregation,
                            column: agg
                                .column
                                .as_ref()
                                .map(|_| format!("{rank_cte}.__sa_val")),
                        }],
                    };
                    owner_map.insert(alias.clone(), agg_cte.clone());
                    all_ctes.push((agg_cte.clone(), agg_node));
                    materialized.push(BucketOut {
                        cte_name: agg_cte,
                        eff_cols: eff_cols.clone(),
                        is_plain: false,
                        is_semi: true,
                    });
                }
                ShorthandBucketKey::Offset { eff_cols, spec } => {
                    let cal = cal_dim.expect("calendar dim checked");
                    let cal_cte = format!("{prefix}off_cal_{k_idx}");
                    let agg_cte = format!("{prefix}off_agg_{k_idx}");
                    let (cal_filters, non_cal_filters) =
                        split_cal_filters(cube, &axis_filters, cal)?;

                    let cal_group_cols: Vec<String> = eff_cols
                        .iter()
                        .filter(|c| dimension_for_col(cube, c).is_some_and(|d| d.name == cal.name))
                        .cloned()
                        .collect();
                    let non_cal_group_cols: Vec<String> = eff_cols
                        .iter()
                        .filter(|c| dimension_for_col(cube, c).is_none_or(|d| d.name != cal.name))
                        .cloned()
                        .collect();

                    let (shift_expr, prior_match_col, need_cal_join_in_agg) = match spec {
                        OffsetSpec::Key {
                            py_col,
                            prior_fact_col,
                        } => (Expr::Column(py_col.clone()), prior_fact_col.clone(), false),
                        OffsetSpec::DateShift {
                            amount,
                            unit,
                            cal_date_col,
                            prior_match_col,
                        } => (
                            Expr::DateAdd {
                                amount: *amount,
                                unit: *unit,
                                expr: Box::new(Expr::Column(cal_date_col.clone())),
                            },
                            prior_match_col.clone(),
                            !cal.is_degenerate(&cube.fact_table),
                        ),
                    };

                    // Build target calendar mapping CTE (`off_cal_k`).
                    let cal_table = cal.effective_table(&cube.fact_table).to_string();
                    let cal_source = if cal.is_degenerate(&cube.fact_table) {
                        build_fact_filtered_source(
                            cube,
                            &cal_group_cols,
                            &cal_filters,
                            parts.security.as_ref(),
                            &[],
                        )
                    } else {
                        let mut node = RelNode::Scan { table: cal_table };
                        if let Some(f) = and_all_opt(&cal_filters) {
                            node = RelNode::Filter {
                                source: Box::new(node),
                                predicate: f,
                            };
                        }
                        if let Some(sec) = &parts.security {
                            let sec_on_cal = expr_columns(sec)
                                .iter()
                                .all(|c| dimension_for_col(cube, c).is_some_and(|d| d.name == cal.name));
                            if sec_on_cal {
                                node = RelNode::Filter {
                                    source: Box::new(node),
                                    predicate: sec.clone(),
                                };
                            }
                        }
                        node
                    };
                    let mut cal_proj: Vec<(String, Expr)> =
                        vec![("__offset_join_key".to_string(), shift_expr)];
                    for c in &cal_group_cols {
                        cal_proj.push((c.clone(), col_or_timepart_expr(c)));
                    }
                    let cal_cte_node = RelNode::Distinct {
                        source: Box::new(RelNode::Project {
                            source: Box::new(cal_source),
                            columns: cal_proj,
                        }),
                    };
                    all_ctes.push((cal_cte.clone(), cal_cte_node));

                    // Build prior-period fact aggregation CTE (`off_agg_k`).
                    let mut agg_ref_cols: Vec<&str> =
                        non_cal_group_cols.iter().map(String::as_str).collect();
                    agg_ref_cols.extend(non_cal_filters.iter().flat_map(expr_columns));
                    if let Some(sec) = &parts.security {
                        agg_ref_cols.extend(expr_columns(sec));
                    }
                    if need_cal_join_in_agg {
                        agg_ref_cols.push(prior_match_col.as_str());
                    }
                    let needed_agg_dims = needed_dims_for_cols(cube, &agg_ref_cols);
                    let mut agg_source = RelNode::Join {
                        left: Box::new(build_base(cube, &needed_agg_dims)),
                        right: Box::new(RelNode::Scan {
                            table: cal_cte.clone(),
                        }),
                        keys: vec![(prior_match_col, format!("{cal_cte}.__offset_join_key"))],
                        kind: JoinKind::Inner,
                    };
                    if let Some(f) = and_all_opt(&non_cal_filters) {
                        agg_source = RelNode::Filter {
                            source: Box::new(agg_source),
                            predicate: f,
                        };
                    }
                    if let Some(sec) = &parts.security {
                        agg_source = RelNode::Filter {
                            source: Box::new(agg_source),
                            predicate: sec.clone(),
                        };
                    }
                    let mut agg_group_by: Vec<String> = cal_group_cols
                        .iter()
                        .map(|c| format!("{cal_cte}.{c}"))
                        .collect();
                    agg_group_by.extend(non_cal_group_cols);
                    let agg_node = RelNode::Aggregate {
                        source: Box::new(agg_source),
                        group_by: agg_group_by,
                        measures: aggs.clone(),
                    };
                    for a in aggs {
                        owner_map.insert(a.alias.clone(), agg_cte.clone());
                    }
                    all_ctes.push((agg_cte.clone(), agg_node));
                    materialized.push(BucketOut {
                        cte_name: agg_cte,
                        eff_cols: eff_cols.clone(),
                        is_plain: false,
                        is_semi: false,
                    });
                }
            }
        }

        // Choose driving relation for branch output (`branch.group_cols` grain).
        let driver_idx = materialized
            .iter()
            .position(|m| m.eff_cols == branch.group_cols && m.is_plain)
            .or_else(|| {
                materialized
                    .iter()
                    .position(|m| m.eff_cols == branch.group_cols && m.is_semi)
            })
            .or_else(|| {
                materialized
                    .iter()
                    .position(|m| m.eff_cols == branch.group_cols)
            });

        let (driver_name, mut joined_tree) = if let Some(idx) = driver_idx {
            let name = materialized[idx].cte_name.clone();
            let mut tree = RelNode::Scan {
                table: name.clone(),
            };
            for (i, m) in materialized.iter().enumerate() {
                if i == idx {
                    continue;
                }
                let keys: Vec<(String, String)> = m
                    .eff_cols
                    .iter()
                    .map(|c| (format!("{name}.{c}"), format!("{}.{c}", m.cte_name)))
                    .collect();
                tree = RelNode::Join {
                    left: Box::new(tree),
                    right: Box::new(RelNode::Scan {
                        table: m.cte_name.clone(),
                    }),
                    keys,
                    kind: JoinKind::LeftNullSafe,
                };
            }
            (name, tree)
        } else {
            let spine_name = format!("{prefix}grain");
            let spine_source = build_fact_filtered_source(
                cube,
                &branch.group_cols,
                &axis_filters,
                parts.security.as_ref(),
                &[],
            );
            all_ctes.push((
                spine_name.clone(),
                RelNode::Aggregate {
                    source: Box::new(spine_source),
                    group_by: branch.group_cols.clone(),
                    measures: Vec::new(),
                },
            ));
            let mut tree = RelNode::Scan {
                table: spine_name.clone(),
            };
            for m in &materialized {
                let keys: Vec<(String, String)> = m
                    .eff_cols
                    .iter()
                    .map(|c| (format!("{spine_name}.{c}"), format!("{}.{c}", m.cte_name)))
                    .collect();
                tree = RelNode::Join {
                    left: Box::new(tree),
                    right: Box::new(RelNode::Scan {
                        table: m.cte_name.clone(),
                    }),
                    keys,
                    kind: JoinKind::LeftNullSafe,
                };
            }
            (spine_name, tree)
        };

        let mut proj_cols: Vec<(String, Expr)> = if projection_is_union {
            common_cols
                .iter()
                .map(|c| {
                    if branch.group_cols.contains(c) {
                        (c.clone(), Expr::Column(format!("{driver_name}.{c}")))
                    } else {
                        (c.clone(), Expr::Null)
                    }
                })
                .collect()
        } else {
            branch
                .group_cols
                .iter()
                .map(|c| (c.clone(), Expr::Column(format!("{driver_name}.{c}"))))
                .collect()
        };
        for (alias, expr) in &parts.outputs {
            proj_cols.push((alias.clone(), rewrite_project_expr(expr, &owner_map)));
        }

        joined_tree = RelNode::Project {
            source: Box::new(joined_tree),
            columns: proj_cols,
        };
        branch_bodies.push(joined_tree);
    }

    let body = if branch_bodies.len() == 1 {
        branch_bodies.into_iter().next().expect("one branch")
    } else {
        RelNode::Union {
            inputs: branch_bodies,
        }
    };

    Ok(RelNode::With {
        ctes: all_ctes,
        body: Box::new(body),
    })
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

    // ── Dimension-spine (empty axis members) ─────────────────────────

    fn dim(name: &str, table: &str, key: &str) -> Dimension {
        Dimension {
            name: name.to_string(),
            table: Some(table.to_string()),
            datasource: None,
            join: Some(rolap_semantic::Join {
                fact_column: key.to_string(),
                dim_column: key.to_string(),
                relationship: rolap_semantic::Relationship::ManyToOne,
            }),
            parent_dimension: None,
            bridge: None,
            hierarchies: vec![],
            is_calendar: false,
            py_day_column: None,
        }
    }

    fn test_cube() -> Cube {
        Cube {
            name: "Sales".to_string(),
            catalog: None,
            description: None,
            datasource: "ch".to_string(),
            fact_table: "foodmart.sales_fact_1997".to_string(),
            grain: "one sale".to_string(),
            measures: vec![],
            default_measure: None,
            dimensions: vec![
                dim("Time", "foodmart.time_by_day", "time_id"),
                dim("Product", "foodmart.product", "product_id"),
            ],
            roles: vec![],
            final_required: false,
            aggregate_tables: vec![],
        }
    }

    fn time_branch() -> Branch {
        Branch {
            filters: vec![Expr::Binary {
                left: Box::new(Expr::Column("foodmart.time_by_day.the_year".to_string())),
                op: BinOp::Eq,
                right: Box::new(Expr::Num(1997.0)),
            }],
            group_cols: vec!["foodmart.time_by_day.quarter".to_string()],
        }
    }

    fn parts<'a>(cube: &'a Cube, slicer: Vec<Expr>, security: Option<Expr>) -> PlanParts<'a> {
        PlanParts {
            cube,
            slicer,
            security,
            havings: Vec::new(),
            base: RelNode::Scan {
                table: cube.fact_table.clone(),
            },
            aggregates: vec![AggExpr {
                alias: "Unit Sales".to_string(),
                aggregation: Aggregation::Sum,
                column: Some("foodmart.sales_fact_1997.unit_sales".to_string()),
            }],
            outputs: vec![(
                "Unit Sales".to_string(),
                Expr::Column("Unit Sales".to_string()),
            )],
            weighted_bridges: Vec::new(),
        }
    }

    /// A member with no facts (Q3 in the fixture) must still reach the axis,
    /// so the dimension table drives `FROM` and the fact table is joined
    /// optionally.
    #[test]
    fn single_dimension_branch_enumerates_from_the_dimension_table() {
        let cube = test_cube();
        let branch = time_branch();
        let p = parts(&cube, Vec::new(), None);
        let plan = build_branch(&branch, &p, &Projection::Single);

        let RelNode::Aggregate {
            source, group_by, ..
        } = plan
        else {
            panic!("expected Aggregate at the top, got {plan:#?}");
        };
        assert_eq!(group_by, vec!["foodmart.time_by_day.quarter".to_string()]);
        // Filter(axis) sits above the join.
        let RelNode::Filter { source: inner, .. } = *source else {
            panic!("expected Filter above the join, got {source:#?}");
        };
        let RelNode::Join {
            left,
            right,
            keys,
            kind,
        } = *inner
        else {
            panic!("expected Join below the filter, got {inner:#?}");
        };
        assert_eq!(kind, JoinKind::Left);
        assert_eq!(
            *left,
            RelNode::Scan {
                table: "foodmart.time_by_day".to_string()
            },
            "the dimension table must be the preserved (left) side"
        );
        assert_eq!(
            *right,
            RelNode::Scan {
                table: "foodmart.sales_fact_1997".to_string()
            }
        );
        assert_eq!(
            keys,
            vec![(
                "foodmart.time_by_day.time_id".to_string(),
                "foodmart.sales_fact_1997.time_id".to_string()
            )]
        );
    }

    /// A slice on a *different* dimension cannot be pushed into the outer
    /// join's `WHERE` (it would drop the very members the spine adds), so
    /// that plan stays fact-driven.
    #[test]
    fn slice_on_another_dimension_stays_fact_driven() {
        let cube = test_cube();
        let branch = time_branch();
        let slicer = vec![Expr::Binary {
            left: Box::new(Expr::Column(
                "foodmart.product.product_category".to_string(),
            )),
            op: BinOp::Eq,
            right: Box::new(Expr::Str("Drink".to_string())),
        }];
        let p = parts(&cube, slicer, None);
        assert!(spine_eligible(&branch, &p).is_none());

        let plan = build_branch(&branch, &p, &Projection::Single);
        let mut node = &plan;
        while let RelNode::Filter { source, .. } = node {
            node = source;
        }
        let RelNode::Aggregate { source, .. } = node else {
            panic!("expected Aggregate, got {plan:#?}");
        };
        let mut node = source.as_ref();
        while let RelNode::Filter { source, .. } = node {
            node = source;
        }
        assert_eq!(
            *node,
            RelNode::Scan {
                table: "foodmart.sales_fact_1997".to_string()
            },
            "a cross-dimension slice must keep the fact table as the base"
        );
    }

    /// Row security is fact-scoped, so the spine plan would silently turn the
    /// outer join into an inner one. Security keeps the fact-driven plan.
    #[test]
    fn security_predicate_stays_fact_driven() {
        let cube = test_cube();
        let branch = time_branch();
        let security = Some(Expr::Binary {
            left: Box::new(Expr::Column("store_id".to_string())),
            op: BinOp::Eq,
            right: Box::new(Expr::Num(7.0)),
        });
        let p = parts(&cube, Vec::new(), security);
        assert!(spine_eligible(&branch, &p).is_none());
    }

    #[test]
    fn degenerate_and_derived_time_levels_lower_without_self_join() {
        let yaml = include_str!("../../../templates/connections/starrocks_cube.yaml");
        let model = SemanticModel::load_str(yaml, "starrocks_cube.yaml").unwrap();
        let mdx = "SELECT {[Measures].[Net Revenue]} ON COLUMNS, {[Order Date].[Year].Members} ON ROWS FROM [StarRocksSales]";
        let ast = rolap_mdx::parse_mdx(mdx).unwrap();
        let ir = crate::Resolver::new(&model).resolve(&ast, None).unwrap();
        let plan = lower(&ir, &model, &BTreeMap::new()).unwrap();
        assert_eq!(
            plan.axis_columns[1],
            vec!["rolap_sales.orders.order_ts@year".to_string()]
        );
        assert_eq!(plan.axis_column_meta[1][0].hierarchy, "Order Date");
        assert_eq!(plan.axis_column_meta[1][0].level_name, "Year");
        // Fact table scan only — no self-join for degenerate Order Date!
        assert!(matches!(
            plan.root,
            RelNode::Aggregate { ref source, .. }
            if matches!(source.as_ref(), RelNode::Scan { ref table } if table == "rolap_sales.orders")
        ));
    }

    #[test]
    fn drillthrough_lowers_unaggregated_with_rls_and_maxrows_cap() {
        let text = include_str!("../tests/fixtures/foodmart.yaml");
        let model = SemanticModel::load_str(text, "foodmart.yaml").unwrap();
        let stmt = rolap_mdx::parse_mdx_statement(
            "DRILLTHROUGH MAXROWS 25000 SELECT {[Measures].[Unit Sales]} ON COLUMNS, {[Time].[1997].Children} ON ROWS FROM [Sales]",
        )
        .unwrap();
        let ir = crate::Resolver::new(&model)
            .resolve_statement(&stmt, Some("RegionalManager"))
            .unwrap();
        let session = BTreeMap::from([("$user.store_country".to_string(), "USA".to_string())]);
        let plan = lower(&ir, &model, &session).unwrap();
        assert!(plan.is_drillthrough);
        // Hard cap clamped to 10_000 even when MAXROWS 25000 was asked.
        match &plan.root {
            RelNode::Limit { n, source } => {
                assert_eq!(*n, 10_000);
                match source.as_ref() {
                    RelNode::Project { source, .. } => {
                        let rendered = plan.render();
                        assert!(
                            rendered.contains("store_country"),
                            "ADR-0001 security filter must be preserved in drillthrough: {rendered}"
                        );
                        assert!(matches!(source.as_ref(), RelNode::Filter { .. }));
                    }
                    other => panic!("expected Project below Limit, got {other:?}"),
                }
            }
            other => panic!("expected Limit at root, got {other:?}"),
        }
    }

    #[test]
    fn measure_shorthands_drop_excluded_dimension_and_record_meta() {
        let yaml = r#"
cube:
  name: Retail
  datasource: clickhouse_prod
  fact_table: retail.sales
  grain: one row per receipt line
  measures:
    - name: Category Total
      column: net_sales
      aggregation: sum
      hidden: true
      folder: Helpers
      exclude_dimensions:
        - Product.Item
  dimensions:
    - name: Product
      table: retail.dim_product
      join:
        fact_column: product_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Product
          levels:
            - name: Category
              column: category
            - name: Item
              column: item_name
"#;
        let model = SemanticModel::load_str(yaml, "retail.yaml").unwrap();
        let ast = rolap_mdx::parse_mdx(
            "SELECT {[Measures].[Category Total]} ON COLUMNS, {[Product].[Item].Members} ON ROWS FROM [Retail]",
        )
        .unwrap();
        let ir = crate::Resolver::new(&model).resolve(&ast, None).unwrap();
        let plan = lower(&ir, &model, &BTreeMap::new()).unwrap();
        assert_eq!(plan.measure_shorthands.len(), 1);
        assert!(plan.measure_shorthands[0].hidden);
        assert_eq!(plan.measure_shorthands[0].folder.as_deref(), Some("Helpers"));
        let rendered = plan.render();
        assert!(
            rendered.contains("retail.dim_product.category")
                && !rendered.contains("Aggregate by [retail.dim_product.category, retail.dim_product.item_name]"),
            "excluded level Product.Item must be omitted from Aggregate group_by: {rendered}"
        );
    }

    fn shorthand_cube_yaml() -> &'static str {
        r#"
cube:
  name: InventoryAndSales
  datasource: clickhouse_prod
  fact_table: analytics.fact_daily
  grain: one row per store product day
  measures:
    - name: Sales Amount
      column: net_sales
      aggregation: sum
    - name: Sales LY
      column: net_sales
      aggregation: sum
      folder: Time Intelligence
      offset: "-1 year"
    - name: Sales LY Keyed
      column: net_sales
      aggregation: sum
      offset: "-1 year"
      offset_key: py_day_id
    - name: Category Total
      column: net_sales
      aggregation: sum
      exclude_dimensions:
        - Product.Product Name
    - name: Sales Share
      calculated: true
      expression: "[Measures].[Sales Amount] / [Measures].[Category Total]"
    - name: Closing Stock
      column: on_hand_qty
      aggregation: sum
      semi_additive: last_non_empty
      semi_additive_order_by: snapshot_ts
    - name: Closing Period Stock
      column: on_hand_qty
      aggregation: sum
      semi_additive: last_period_day
    - name: Opening Stock
      column: on_hand_qty
      aggregation: sum
      semi_additive: first_non_empty
  dimensions:
    - name: Calendar
      is_calendar: true
      hierarchies:
        - name: Calendar
          levels:
            - name: Year
              column: order_date
              time_part: year
            - name: Month
              column: order_date
              time_part: month
            - name: Day
              column: order_date
              time_part: day
    - name: Product
      table: analytics.dim_product
      join:
        fact_column: product_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Product
          levels:
            - name: Category
              column: category
            - name: Product Name
              column: name
  roles:
    - name: CategoryRestricted
      row_security:
        dimension: Product
        predicate: "category = 'Beverages'"
"#
    }

    #[test]
    fn mixed_exclude_dimensions_lowers_to_cte_join_with_rls() {
        let model = SemanticModel::load_str(shorthand_cube_yaml(), "inv.yaml").unwrap();
        let mdx = "SELECT {[Measures].[Sales Amount], [Measures].[Category Total], [Measures].[Sales Share]} ON COLUMNS, {[Product].[Product Name].Members} ON ROWS FROM [InventoryAndSales]";
        let ast = rolap_mdx::parse_mdx(mdx).unwrap();
        let ir = crate::Resolver::new(&model)
            .resolve(&ast, Some("CategoryRestricted"))
            .unwrap();
        let plan = lower(&ir, &model, &BTreeMap::new()).unwrap();
        let rendered = plan.render();
        assert!(rendered.contains("With"), "{rendered}");
        assert!(rendered.contains("CTE m_0"), "{rendered}");
        assert!(rendered.contains("CTE m_1"), "{rendered}");
        assert!(rendered.contains("Beverages"), "RLS predicate must sit in every CTE: {rendered}");
        assert!(rendered.contains("Left Join"), "{rendered}");
    }

    #[test]
    fn semi_additive_modes_lower_to_window_dense_rank_ctes() {
        let model = SemanticModel::load_str(shorthand_cube_yaml(), "inv.yaml").unwrap();
        let mdx = "SELECT {[Measures].[Closing Stock], [Measures].[Closing Period Stock], [Measures].[Opening Stock]} ON COLUMNS, {[Calendar].[Month].Members} ON ROWS FROM [InventoryAndSales]";
        let ast = rolap_mdx::parse_mdx(mdx).unwrap();
        let ir = crate::Resolver::new(&model).resolve(&ast, None).unwrap();
        let plan = lower(&ir, &model, &BTreeMap::new()).unwrap();
        let rendered = plan.render();
        assert!(rendered.contains("DENSE_RANK() OVER"), "{rendered}");
        assert!(rendered.contains("IS NOT NULL"), "{rendered}");
        assert!(rendered.contains("product_id"), "per-entity FK partition key must be preserved: {rendered}");
        assert!(
            rendered.contains("analytics.fact_daily.snapshot_ts Desc"),
            "intraday tie-breaker column must appear in Window ORDER BY: {rendered}"
        );
    }

    #[test]
    fn offset_measures_lower_with_date_shift_and_offset_key() {
        let model = SemanticModel::load_str(shorthand_cube_yaml(), "inv.yaml").unwrap();
        let mdx = "SELECT {[Measures].[Sales Amount], [Measures].[Sales LY], [Measures].[Sales LY Keyed]} ON COLUMNS, {[Calendar].[Month].Members} ON ROWS FROM [InventoryAndSales] WHERE ([Calendar].[Year].[2026])";
        let ast = rolap_mdx::parse_mdx(mdx).unwrap();
        let ir = crate::Resolver::new(&model).resolve(&ast, None).unwrap();
        let plan = lower(&ir, &model, &BTreeMap::new()).unwrap();
        let rendered = plan.render();
        assert!(rendered.contains("DateAdd(-1 Year"), "{rendered}");
        assert!(rendered.contains("py_day_id"), "{rendered}");
        assert!(rendered.contains("__offset_join_key"), "{rendered}");
    }

    #[test]
    fn foodmart_offset_without_date_level_or_key_fails_closed() {
        let mut text = include_str!("../tests/fixtures/foodmart.yaml").to_string();
        text = text.replace(
            "aggregation: sum\n",
            "aggregation: sum\n      offset: \"-1 year\"\n",
        );
        // Only the first measure gets offset; model still loads if Time is named Time.
        let model = SemanticModel::load_str(&text, "foodmart_off.yaml").unwrap();
        let ast = rolap_mdx::parse_mdx(
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS, {[Time].[Month].Members} ON ROWS FROM [Sales]",
        )
        .unwrap();
        let ir = crate::Resolver::new(&model).resolve(&ast, None).unwrap();
        let err = lower(&ir, &model, &BTreeMap::new()).unwrap_err();
        assert!(matches!(err, LowerError::UnsupportedShape(_)), "{err:?}");
    }

    #[test]
    fn multi_hop_snowflake_chain_topologically_orders_joins() {
        let yaml = r#"
cube:
  name: EnterpriseSales
  datasource: clickhouse_prod
  fact_table: dw.fact_sales
  grain: one line item
  measures:
    - name: Revenue
      column: amount
      aggregation: sum
  dimensions:
    - name: Country
      table: dw.dim_country
      parent_dimension: City
      join:
        fact_column: country_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Country
          levels:
            - name: Country Name
              column: country_name
    - name: Store
      table: dw.dim_store
      join:
        fact_column: store_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Store
          levels:
            - name: Store Name
              column: store_name
    - name: City
      table: dw.dim_city
      parent_dimension: Store
      join:
        fact_column: city_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: City
          levels:
            - name: City Name
              column: city_name
"#;
        let model = SemanticModel::load_str(yaml, "snow.yaml").unwrap();
        let ast = rolap_mdx::parse_mdx(
            "SELECT {[Measures].[Revenue]} ON COLUMNS, {[Country].[Country Name].Members} ON ROWS FROM [EnterpriseSales]",
        )
        .unwrap();
        let ir = crate::Resolver::new(&model).resolve(&ast, None).unwrap();
        let plan = lower(&ir, &model, &BTreeMap::new()).unwrap();
        let rendered = plan.render();
        let pos_store = rendered.find("dw.dim_store.id").expect("store join");
        let pos_city = rendered.find("dw.dim_city.id").expect("city join");
        let pos_country = rendered.find("dw.dim_country.id").expect("country join");
        assert!(pos_country < pos_city && pos_city < pos_store, "join chain order: {rendered}");
    }

    #[test]
    fn weighted_m2m_bridge_scales_additive_measures_with_rls() {
        let yaml = r#"
cube:
  name: AccountRevenue
  datasource: clickhouse_prod
  fact_table: fin.fact_tx
  grain: one transaction
  final_required: true
  measures:
    - name: Allocated Amount
      column: amount
      aggregation: sum
    - name: Tx Count
      aggregation: count
  dimensions:
    - name: Account
      table: fin.dim_account
      bridge:
        bridge_table: fin.bridge_tx_account
        fact_column: tx_id
        bridge_fact_column: tx_id
        bridge_dim_column: account_id
        dim_column: id
        weight_column: split_weight
      hierarchies:
        - name: Account
          levels:
            - name: Account Name
              column: account_name
  roles:
    - name: Restricted
      row_security:
        dimension: Account
        predicate: "account_name = 'Core'"
"#;
        let model = SemanticModel::load_str(yaml, "m2m.yaml").unwrap();
        let ast = rolap_mdx::parse_mdx(
            "SELECT {[Measures].[Allocated Amount], [Measures].[Tx Count]} ON COLUMNS, {[Account].[Account Name].Members} ON ROWS FROM [AccountRevenue]",
        )
        .unwrap();
        let ir = crate::Resolver::new(&model)
            .resolve(&ast, Some("Restricted"))
            .unwrap();
        let plan = lower(&ir, &model, &BTreeMap::new()).unwrap();
        let rendered = plan.render();
        assert!(rendered.contains("Scan fin.fact_tx FINAL"), "{rendered}");
        assert!(rendered.contains("fin.bridge_tx_account"), "{rendered}");
        assert!(rendered.contains("split_weight"), "{rendered}");
        assert!(rendered.contains("weighted_fact"), "{rendered}");
        assert!(rendered.contains("'Core'"), "ADR-0001 RLS must remain: {rendered}");
    }

    #[test]
    fn filter_set_pushes_measures_to_having_and_dims_to_where() {
        let text = include_str!("../tests/fixtures/foodmart.yaml");
        let model = SemanticModel::load_str(text, "foodmart.yaml").unwrap();
        let ast = rolap_mdx::parse_mdx(
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS, Filter({[Product].[Product Family].Members}, [Measures].[Store Sales] > 500 AND [Product].[Product Family] <> 'Non-Consumable') ON ROWS FROM [Sales]",
        )
        .unwrap();
        let ir = crate::Resolver::new(&model).resolve(&ast, None).unwrap();
        let plan = lower(&ir, &model, &BTreeMap::new()).unwrap();
        let rendered = plan.render();
        assert!(rendered.contains("Having"), "{rendered}");
        assert!(rendered.contains("Store Sales"), "{rendered}");
        assert!(rendered.contains("Non-Consumable"), "{rendered}");
    }

    #[test]
    fn time_intelligence_windows_preserve_security_filter_inside_cte() {
        let yaml = r#"
cube:
  name: TiCube
  datasource: clickhouse_prod
  fact_table: analytics.sales
  grain: one row per order
  measures:
    - name: Revenue
      column: amount
      aggregation: sum
    - name: YTD Revenue
      calculated: true
      expression: "YTD([Measures].[Revenue])"
    - name: Prior Revenue
      calculated: true
      expression: "ParallelPeriod([Calendar].[Month], 1, [Measures].[Revenue])"
    - name: Share
      calculated: true
      expression: "PctOfTotal([Measures].[Revenue])"
  dimensions:
    - name: Calendar
      is_calendar: true
      hierarchies:
        - name: Calendar
          levels:
            - name: Year
              column: order_date
              time_part: year
            - name: Month
              column: order_date
              time_part: month
    - name: Region
      hierarchies:
        - name: Region
          levels:
            - name: Country
              column: country
  roles:
    - name: EuOnly
      row_security:
        dimension: Region
        predicate: "country = 'DE'"
"#;
        let model = SemanticModel::load_str(yaml, "ti.yaml").unwrap();
        let ast = rolap_mdx::parse_mdx(
            "SELECT {[Measures].[Revenue], [Measures].[YTD Revenue], [Measures].[Prior Revenue], [Measures].[Share]} ON COLUMNS, CrossJoin({[Calendar].[Year].Members}, {[Calendar].[Month].Members}) ON ROWS FROM [TiCube]",
        )
        .unwrap();
        let ir = crate::Resolver::new(&model)
            .resolve(&ast, Some("EuOnly"))
            .unwrap();
        let plan = lower(&ir, &model, &BTreeMap::new()).unwrap();
        let rendered = plan.render();
        assert!(rendered.contains("CTE ti_base"), "{rendered}");
        assert!(rendered.contains("Filter (analytics.sales.country Eq 'DE')"), "{rendered}");
        assert!(rendered.contains("RunningSum"), "{rendered}");
        assert!(rendered.contains("Lag { offset: 1 }"), "{rendered}");
        assert!(rendered.contains("ShareOfTotal"), "{rendered}");
    }

    #[test]
    fn aggregate_table_routing_rewrites_coarse_queries() {
        let yaml = r#"
cube:
  name: SalesWithMv
  datasource: clickhouse_prod
  fact_table: dw.fact_lineitem
  grain: one lineitem
  measures:
    - name: Revenue
      column: revenue
      aggregation: sum
  dimensions:
    - name: Time
      table: dw.dim_time
      join:
        fact_column: time_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Time
          levels:
            - name: Year
              column: yr
            - name: Month
              column: mo
  aggregate_tables:
    - name: agg_yearly
      table: dw.mv_sales_yearly
      grain_dimensions:
        - Time.Year
      measures:
        - Revenue
      measure_columns:
        Revenue: revenue_sum
"#;
        let model = SemanticModel::load_str(yaml, "mv.yaml").unwrap();
        let coarse_ast = rolap_mdx::parse_mdx(
            "SELECT {[Measures].[Revenue]} ON COLUMNS, {[Time].[Year].Members} ON ROWS FROM [SalesWithMv]",
        )
        .unwrap();
        let coarse_ir = crate::Resolver::new(&model).resolve(&coarse_ast, None).unwrap();
        let coarse_plan = lower(&coarse_ir, &model, &BTreeMap::new()).unwrap();
        assert_eq!(coarse_plan.effective_table.as_deref(), Some("dw.mv_sales_yearly"));
        assert!(coarse_plan.render().contains("Scan dw.mv_sales_yearly"));

        let fine_ast = rolap_mdx::parse_mdx(
            "SELECT {[Measures].[Revenue]} ON COLUMNS, {[Time].[Month].Members} ON ROWS FROM [SalesWithMv]",
        )
        .unwrap();
        let fine_ir = crate::Resolver::new(&model).resolve(&fine_ast, None).unwrap();
        let fine_plan = lower(&fine_ir, &model, &BTreeMap::new()).unwrap();
        assert!(fine_plan.effective_table.is_none());
        assert!(fine_plan.render().contains("Scan dw.fact_lineitem"));
    }
}
