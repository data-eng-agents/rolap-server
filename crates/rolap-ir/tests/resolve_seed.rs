//! Seed-corpus resolver snapshot tests (Phase 2 Step 2.2c).
//!
//! Every seed MDX in `test-workspace/tests/mdx/` resolves against the
//! FoodMart fixture with `RegionalManager` and snapshots the normalized
//! OLAP IR. Each test additionally asserts the root node is `Filter` —
//! the ADR-0001 injection proof (SPEC §3.5).

use rolap_ir::{normalize_ir, OlapIr, Resolver};
use rolap_semantic::SemanticModel;

fn foodmart_model() -> SemanticModel {
    let text = include_str!("fixtures/foodmart.yaml");
    SemanticModel::load_str(text, "foodmart.yaml").unwrap()
}

fn resolve_snapshot(mdx_path: &str, snapshot_name: &str) {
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
    assert!(
        matches!(ir, OlapIr::Filter { .. }),
        "restricted role must produce a root Filter for {mdx_path}, got: {ir:?}"
    );
    insta::assert_snapshot!(snapshot_name.to_string(), normalize_ir(&ir));
}

macro_rules! seed_resolve {
    ($name:ident, $path:literal) => {
        #[test]
        fn $name() {
            resolve_snapshot($path, stringify!($name));
        }
    };
}

seed_resolve!(
    select_measure_on_columns,
    "01-basic/select-measure-on-columns.mdx"
);
seed_resolve!(
    select_measure_on_rows,
    "01-basic/select-measure-on-rows.mdx"
);
seed_resolve!(select_two_measures, "01-basic/select-two-measures.mdx");
seed_resolve!(
    crossjoin_year_product,
    "02-dimensions/crossjoin-year-product.mdx"
);
seed_resolve!(
    product_category_members,
    "02-dimensions/product-category-members.mdx"
);
seed_resolve!(where_country_usa, "03-filters/where-country-usa.mdx");
seed_resolve!(where_year_1997, "03-filters/where-year-1997.mdx");
seed_resolve!(nonempty, "04-functions/nonempty.mdx");
seed_resolve!(topcount, "04-functions/topcount.mdx");
seed_resolve!(order, "04-functions/order.mdx");
seed_resolve!(
    simple_arithmetic,
    "05-calculated-members/simple-arithmetic.mdx"
);
seed_resolve!(ratio, "05-calculated-members/ratio.mdx");
seed_resolve!(subtotal_by_year, "06-subtotals/subtotal-by-year.mdx");
seed_resolve!(grand_total, "06-subtotals/grand-total.mdx");
seed_resolve!(
    drilldown_year_quarter,
    "07-drilldown/drilldown-year-quarter.mdx"
);
seed_resolve!(
    drilldown_product_family,
    "07-drilldown/drilldown-product-family.mdx"
);
