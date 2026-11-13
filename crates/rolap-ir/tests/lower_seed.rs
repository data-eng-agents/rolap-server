//! OLAP IR → Relational IR lowering tests (Phase 3 Step 3.1).
//!
//! Test-first: these define what `lower()` must produce before the
//! implementation is declared done. Each seed resolves (RegionalManager,
//! so the ADR-0001 security Filter is present), lowers, and snapshots
//! the rendered plan. Structural tests assert the security predicate
//! survives lowering as the outermost [`RelNode::Filter`] — a calculated
//! member must never observe rows the predicate removed (ADR-0001).

use std::collections::BTreeMap;

use rolap_ir::{lower, RelNode, Resolver};
use rolap_semantic::SemanticModel;

fn foodmart_model() -> SemanticModel {
    let text = include_str!("fixtures/foodmart.yaml");
    SemanticModel::load_str(text, "foodmart.yaml").unwrap()
}

/// Session attributes for `RegionalManager` (the fixture's row-security
/// rule binds `$user.store_country`; unbound attributes fail closed).
fn session() -> BTreeMap<String, String> {
    BTreeMap::from([("$user.store_country".to_string(), "USA".to_string())])
}

fn lower_seed(mdx_path: &str) -> rolap_ir::RelPlan {
    let mdx_root = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../test-workspace/tests/mdx/"
    );
    let text = std::fs::read_to_string(format!("{mdx_root}{mdx_path}"))
        .unwrap_or_else(|e| panic!("cannot read {mdx_path}: {e}"));
    let model = foodmart_model();
    let ast = rolap_mdx::parse_mdx(text.trim())
        .unwrap_or_else(|e| panic!("parse failed for {mdx_path}: {e:?}"));
    let ir = Resolver::new(&model)
        .resolve(&ast, Some("RegionalManager"))
        .unwrap_or_else(|e| panic!("resolve failed for {mdx_path}: {e}"));
    lower(&ir, &model, &session()).unwrap_or_else(|e| panic!("lower failed for {mdx_path}: {e}"))
}

/// Descend from the root past output nodes (Project/Sort/Limit) to the
/// first Filter — the security predicate must be there, directly below the
/// Aggregate (ADR-0001 preserved through lowering).
fn root_node(plan: &rolap_ir::RelPlan) -> &RelNode {
    let mut node = &plan.root;
    loop {
        match node {
            RelNode::Filter { .. } => return node,
            RelNode::Join { left, .. } => node = left,
            RelNode::Aggregate { source, .. } => node = source,
            RelNode::Project { source, .. } => node = source,
            RelNode::Sort { source, .. } => node = source,
            RelNode::Limit { source, .. } => node = source,
            other => return other,
        }
    }
}

macro_rules! lower_snapshot {
    ($name:ident, $path:literal) => {
        #[test]
        fn $name() {
            let plan = lower_seed($path);
            insta::assert_snapshot!(stringify!($name), plan.render());
        }
    };
}

lower_snapshot!(
    basic_measure_columns,
    "01-basic/select-measure-on-columns.mdx"
);
lower_snapshot!(two_measures, "01-basic/select-two-measures.mdx");
lower_snapshot!(
    crossjoin_year_product,
    "02-dimensions/crossjoin-year-product.mdx"
);
lower_snapshot!(
    product_category_members,
    "02-dimensions/product-category-members.mdx"
);
lower_snapshot!(where_country_usa, "03-filters/where-country-usa.mdx");
lower_snapshot!(topcount, "04-functions/topcount.mdx");
lower_snapshot!(order_desc, "04-functions/order.mdx");
lower_snapshot!(nonempty, "04-functions/nonempty.mdx");
// Excel's pivot-cache refresh (`DrilldownLevel({[Product].[All Products]})`).
// Pins the lowered union: the `(All)` branch groups nothing on Product, the
// drilled branch groups the first level. Excel reads the NULL row as the
// hierarchy root, so this shape is the contract, not an implementation detail.
lower_snapshot!(
    excel_pivot_refresh,
    "04-functions/hierarchize-addcalculatedmembers.mdx"
);
lower_snapshot!(calc_profit, "05-calculated-members/simple-arithmetic.mdx");
lower_snapshot!(calc_ratio, "05-calculated-members/ratio.mdx");
lower_snapshot!(subtotal_union, "06-subtotals/subtotal-by-year.mdx");
lower_snapshot!(drilldown_quarter, "07-drilldown/drilldown-year-quarter.mdx");

/// `DrilldownLevel(set, level)` drills only the members **at** the named
/// level. Mondrian answers `DrilldownLevel({[Product].[Product Family].Members},
/// [Product].[Product Department])` with the Product Family members
/// themselves — `[Product].[Drink]`, not `[Product].[Drink].[Grocery]` — so
/// widening the branch to the child level here silently turns every parent
/// into its children, and the corpus parity case compares member counts.
#[test]
fn drilldown_level_leaves_members_above_the_named_level_alone() {
    let plan = lower_seed("07-drilldown/drilldown-product-family.mdx");
    let rows = plan
        .axis_columns
        .get(1)
        .expect("drilldown-product-family groups on axis 1");
    assert!(
        rows.iter().any(|c| c.ends_with("product_family")),
        "the Family members stay the axis: {rows:?}"
    );
    assert!(
        !rows.iter().any(|c| c.ends_with("product_department")),
        "no Department column: members above the named level do not drill: {rows:?}"
    );
}

/// The same rule one level down: `DrilldownLevel({[Time].[1997]},
/// [Time].[Quarter])` returns the year member, not its quarters.
#[test]
fn drilldown_level_does_not_drill_a_member_that_is_above_it() {
    let plan = lower_seed("07-drilldown/drilldown-year-quarter.mdx");
    let rows = plan
        .axis_columns
        .get(1)
        .expect("drilldown-year-quarter groups on axis 1");
    assert!(
        rows.iter().any(|c| c.ends_with("the_year")),
        "the year member stays the axis: {rows:?}"
    );
    assert!(
        !rows.iter().any(|c| c.ends_with("quarter")),
        "no Quarter column: {rows:?}"
    );
}

/// `{[Time].[1997].Children, [Time].[1997]}` is two branches, in MDX order —
/// quarters first, the year last. The row order in the answer follows that
/// list; sorting by column value instead puts the year first (its Quarter is
/// NULL and NULL sorts first) and reorders the axis against eMondrian.
#[test]
fn a_mixed_level_union_keeps_its_branch_order() {
    let plan = lower_seed("06-subtotals/subtotal-by-year.mdx");
    let branches = plan
        .axis_branch_columns
        .get(1)
        .expect("subtotal-by-year unions on axis 1");
    assert_eq!(
        branches.len(),
        2,
        "the quarters and the year are two branches: {branches:?}"
    );
    let ends = |c: &Vec<String>| c.last().cloned().unwrap_or_default();
    assert!(
        ends(&branches[0]).ends_with("quarter"),
        "the children's branch comes first, as written: {branches:?}"
    );
    assert!(
        ends(&branches[1]).ends_with("the_year"),
        "the year's branch comes last: {branches:?}"
    );
}

/// Excel's second-measure statement — the corpus case
/// `02-dimensions/crossjoin-measures.mdx`, captured verbatim from
/// `app.log.2026-11-07` — puts the measures set on an axis:
/// `CrossJoin(Hierarchize(…Time…), {[Measures].[Unit Sales],
/// [Measures].[Store Sales]})`.
///
/// The measures hierarchy is a **tuple member** (position 1, after Time), not
/// a cell multiplier: the MDDataSet must declare `[Measures]` in that axis's
/// `HierarchyInfo` and emit one measure member per tuple. Folding it into the
/// cells instead left a 2×12 tuple space with 12 cells and crashed Excel.
#[test]
fn measures_crossjoin_is_a_tuple_member() {
    let plan = lower_seed("02-dimensions/crossjoin-measures.mdx");
    assert_eq!(
        plan.axis_measure_position,
        vec![Some(1), None],
        "measures belong to the Time axis at member 1:\n{}",
        plan.render()
    );
    assert_eq!(
        plan.measure_columns,
        vec!["Unit Sales".to_string(), "Store Sales".to_string()],
        "both measures are projected in axis order:\n{}",
        plan.render()
    );
}

/// A measure in the slicer (`WHERE ([Measures].[Unit Sales])`) selects the
/// measure the query evaluates. Excel sends exactly that shape on a
/// pivot-cache refresh; ignoring the slicer answered with the cube's default
/// measure instead, which is only correct when the two happen to agree.
#[test]
fn slicer_measure_selects_the_measure() {
    let plan = lower_seed("03-filters/where-measure.mdx");
    assert_eq!(
        plan.measure_columns,
        vec!["Store Sales".to_string()],
        "the slicer's measure is the one projected:\n{}",
        plan.render()
    );
    assert_eq!(
        plan.slicer_members.len(),
        1,
        "the slicer is reported on the SlicerAxis:\n{}",
        plan.render()
    );
    assert_eq!(plan.slicer_members[0].hierarchy, "[Measures]");
    assert_eq!(
        plan.slicer_members[0].unique_name,
        "[Measures].[Store Sales]"
    );
}

/// Two *drilled* hierarchies on one axis — the statement Excel sends when a
/// second field is dragged onto Rows:
/// `CrossJoin(Hierarchize(…DrilldownLevel(Product)…),
/// Hierarchize(…DrilldownLevel(Time)…))`.
///
/// Axis order is the MDX `CrossJoin` order, and the eMondrian oracle agrees
/// (`[Product]` then `[Time]` on every tuple). The cellset side of the same
/// case is pinned by
/// `cellset::tests::every_all_member_of_a_crossjoin_is_named_not_blank`:
/// an empty path here means each hierarchy's `(All)` member, and emitting a
/// blank one crashed Excel with "the schema of the store declared that a
/// column never contain null values".
#[test]
fn two_drilled_hierarchies_keep_crossjoin_order() {
    let plan = lower_seed("02-dimensions/crossjoin-two-drilldowns.mdx");
    let hierarchies: Vec<&str> = plan.axis_column_meta[0]
        .iter()
        .map(|m| m.hierarchy.as_str())
        .collect();
    // `column_meta` reports the dimension name as the model spells it (bare);
    // the MDDataSet encoder brackets it (`[Product]`), and the oracle's
    // `HierarchyInfo` names are bracketed too.
    assert_eq!(
        hierarchies,
        vec!["Product", "Time"],
        "axis 0 must keep the MDX CrossJoin order (Product, then Time):\n{}",
        plan.render()
    );
    assert_eq!(
        plan.axis_columns[0].len(),
        2,
        "one group column per drilled hierarchy:\n{}",
        plan.render()
    );
    assert_eq!(
        plan.axis_properties,
        vec![vec!["PARENT_UNIQUE_NAME".to_string()]],
        "DIMENSION PROPERTIES must reach the drilled axis:\n{}",
        plan.render()
    );
}

/// ADR-0001 through lowering: the plan's outermost filter must be the
/// security predicate (store_country), never a calculated member or
/// slicer that could be computed around.
#[test]
fn security_filter_is_outermost() {
    let plan = lower_seed("05-calculated-members/simple-arithmetic.mdx");
    match root_node(&plan) {
        RelNode::Filter { predicate, .. } => {
            let rendered = format!("{predicate:?}");
            assert!(
                rendered.contains("store_country"),
                "outermost filter must be the security predicate, got: {rendered}"
            );
        }
        other => panic!("expected outermost Filter, got {other:?}"),
    }
}

/// Every seed lowers (structure + no crash), and normalization stays
/// deterministic: lower twice → identical render.
#[test]
fn lowering_is_deterministic() {
    for path in [
        "01-basic/select-measure-on-columns.mdx",
        "02-dimensions/crossjoin-year-product.mdx",
        "04-functions/topcount.mdx",
    ] {
        let a = lower_seed(path).render();
        let b = lower_seed(path).render();
        assert_eq!(a, b, "lowering must be deterministic for {path}");
    }
}

/// Excel's PivotTable refresh statement — the corpus case
/// `04-functions/hierarchize-addcalculatedmembers.mdx`, captured verbatim from
/// `app.log.2026-11-07` — must lower rather than fault.
///
/// Two things it pins, both of which were real Excel failures:
/// - the drilled `(All)` member is an **unfiltered** aggregate; a filter on a
///   member literally named `All Products` matches no row and silently
///   returns an empty cellset;
/// - `DIMENSION PROPERTIES PARENT_UNIQUE_NAME` reaches the plan, so the
///   MDDataSet can declare the property in `HierarchyInfo` and carry it on
///   each member.
#[test]
fn excel_pivot_refresh_lowers_all_member_drilldown() {
    let plan = lower_seed("04-functions/hierarchize-addcalculatedmembers.mdx");
    let rendered = plan.render();
    assert!(
        rendered.contains("foodmart.product.product_family as [Product].[Product Family]"),
        "drilldown must group the first Product level:\n{rendered}"
    );
    assert!(
        !rendered.contains("All Products"),
        "the (All) member must not become a literal filter:\n{rendered}"
    );
    assert_eq!(
        plan.axis_properties,
        vec![vec!["PARENT_UNIQUE_NAME".to_string()]],
        "DIMENSION PROPERTIES must reach the plan:\n{rendered}"
    );
}
