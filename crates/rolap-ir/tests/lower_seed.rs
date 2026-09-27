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
lower_snapshot!(calc_profit, "05-calculated-members/simple-arithmetic.mdx");
lower_snapshot!(calc_ratio, "05-calculated-members/ratio.mdx");
lower_snapshot!(subtotal_union, "06-subtotals/subtotal-by-year.mdx");
lower_snapshot!(drilldown_quarter, "07-drilldown/drilldown-year-quarter.mdx");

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
