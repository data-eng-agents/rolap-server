//! MDX → OLAP IR integration (Phase 2 Step 2.3).
//!
//! Proves the workspace crates (`rolap-mdx`, `rolap-ir`, `rolap-semantic`)
//! work from this companion crate: every seed MDX parses, resolves against
//! the FoodMart fixture with `RegionalManager`, and yields a root `Filter`
//! (ADR-0001 injection proof).
//!
//! NOTE: canonical IR golden files live in
//! `crates/rolap-ir/tests/snapshots/` (single source of truth, ADR-0004) —
//! this suite asserts structure, not snapshots.

use rolap_ir::{OlapIr, Resolver};
use rolap_semantic::SemanticModel;

fn foodmart_model() -> SemanticModel {
    // Fixture owned by rolap-ir; referenced by relative path (CWD is the
    // test-workspace root when cargo test runs here).
    let text = std::fs::read_to_string("../crates/rolap-ir/tests/fixtures/foodmart.yaml")
        .expect("foodmart fixture must exist");
    SemanticModel::load_str(&text, "foodmart.yaml").expect("fixture must validate")
}

fn check_seed(mdx_path: &str) {
    let text = std::fs::read_to_string(format!("tests/mdx/{mdx_path}"))
        .unwrap_or_else(|e| panic!("cannot read {mdx_path}: {e}"));
    let model = foodmart_model();
    let ast = rolap_mdx::parse_mdx(text.trim())
        .unwrap_or_else(|e| panic!("parse failed for {mdx_path}: {e:?}"));
    assert!(
        !ast.select.axes.is_empty(),
        "axes must not be empty for {mdx_path}"
    );
    let ir = Resolver::new(&model)
        .resolve(&ast, Some("RegionalManager"))
        .unwrap_or_else(|e| panic!("resolve failed for {mdx_path}: {e}"));
    assert!(
        matches!(ir, OlapIr::Filter { .. }),
        "restricted role must produce a root Filter for {mdx_path}"
    );
}

macro_rules! seed_case {
    ($name:ident, $path:literal) => {
        #[test]
        fn $name() {
            check_seed($path);
        }
    };
}

seed_case!(select_measure_on_columns, "01-basic/select-measure-on-columns.mdx");
seed_case!(select_measure_on_rows, "01-basic/select-measure-on-rows.mdx");
seed_case!(select_two_measures, "01-basic/select-two-measures.mdx");
seed_case!(
    crossjoin_year_product,
    "02-dimensions/crossjoin-year-product.mdx"
);
seed_case!(
    product_category_members,
    "02-dimensions/product-category-members.mdx"
);
seed_case!(where_country_usa, "03-filters/where-country-usa.mdx");
seed_case!(where_year_1997, "03-filters/where-year-1997.mdx");
seed_case!(nonempty, "04-functions/nonempty.mdx");
seed_case!(topcount, "04-functions/topcount.mdx");
seed_case!(order, "04-functions/order.mdx");
seed_case!(
    simple_arithmetic,
    "05-calculated-members/simple-arithmetic.mdx"
);
seed_case!(ratio, "05-calculated-members/ratio.mdx");
seed_case!(subtotal_by_year, "06-subtotals/subtotal-by-year.mdx");
seed_case!(grand_total, "06-subtotals/grand-total.mdx");
seed_case!(
    drilldown_year_quarter,
    "07-drilldown/drilldown-year-quarter.mdx"
);
seed_case!(
    drilldown_product_family,
    "07-drilldown/drilldown-product-family.mdx"
);
