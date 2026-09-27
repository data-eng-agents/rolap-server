//! Seed-corpus parser tests (Phase 2 Step 2.1).
//!
//! One test per file in `test-workspace/tests/mdx/`. Each asserts the
//! seed query parses without error. Structural assertions (axis counts,
//! function shapes) land with the snapshot tests in Step 2.2c.

use rolap_mdx::parse_mdx;

macro_rules! seed_test {
    ($name:ident, $path:literal) => {
        #[test]
        fn $name() {
            let text = std::fs::read_to_string(concat!(
                "../../test-workspace/tests/mdx/",
                $path
            ))
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", $path));
            parse_mdx(text.trim())
                .unwrap_or_else(|e| panic!("parse failed for {}: {e:?}", $path));
        }
    };
}

seed_test!(select_measure_on_columns, "01-basic/select-measure-on-columns.mdx");
seed_test!(select_measure_on_rows, "01-basic/select-measure-on-rows.mdx");
seed_test!(select_two_measures, "01-basic/select-two-measures.mdx");
seed_test!(crossjoin_year_product, "02-dimensions/crossjoin-year-product.mdx");
seed_test!(
    product_category_members,
    "02-dimensions/product-category-members.mdx"
);
seed_test!(where_country_usa, "03-filters/where-country-usa.mdx");
seed_test!(where_year_1997, "03-filters/where-year-1997.mdx");
seed_test!(nonempty, "04-functions/nonempty.mdx");
seed_test!(topcount, "04-functions/topcount.mdx");
seed_test!(order, "04-functions/order.mdx");
seed_test!(
    simple_arithmetic,
    "05-calculated-members/simple-arithmetic.mdx"
);
seed_test!(ratio, "05-calculated-members/ratio.mdx");
seed_test!(subtotal_by_year, "06-subtotals/subtotal-by-year.mdx");
seed_test!(grand_total, "06-subtotals/grand-total.mdx");
seed_test!(
    drilldown_year_quarter,
    "07-drilldown/drilldown-year-quarter.mdx"
);
seed_test!(
    drilldown_product_family,
    "07-drilldown/drilldown-product-family.mdx"
);
