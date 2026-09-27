//! AST round-trip tests (Phase 2 Step 2.1c).
//!
//! `parse → Display → parse → Display` must fixpoint: the canonical Display
//! output re-parses to an AST that displays identically. (AST equality is
//! NOT asserted — byte spans legitimately differ between the original and
//! canonical text.)

use rolap_mdx::parse_mdx;

macro_rules! round_trip {
    ($name:ident, $path:literal) => {
        #[test]
        fn $name() {
            let text = std::fs::read_to_string(concat!("../../test-workspace/tests/mdx/", $path))
                .unwrap_or_else(|e| panic!("cannot read {}: {e}", $path));
            let first = parse_mdx(text.trim())
                .unwrap_or_else(|e| panic!("first parse failed for {}: {e:?}", $path));
            let canonical = first.to_string();
            let second = parse_mdx(&canonical).unwrap_or_else(|e| {
                panic!(
                    "reparse failed for {}: {e:?}\ncanonical was:\n{canonical}",
                    $path
                )
            });
            assert_eq!(
                canonical,
                second.to_string(),
                "Display not stable for {}",
                $path
            );
        }
    };
}

round_trip!(
    select_measure_on_columns,
    "01-basic/select-measure-on-columns.mdx"
);
round_trip!(
    select_measure_on_rows,
    "01-basic/select-measure-on-rows.mdx"
);
round_trip!(select_two_measures, "01-basic/select-two-measures.mdx");
round_trip!(
    crossjoin_year_product,
    "02-dimensions/crossjoin-year-product.mdx"
);
round_trip!(
    product_category_members,
    "02-dimensions/product-category-members.mdx"
);
round_trip!(where_country_usa, "03-filters/where-country-usa.mdx");
round_trip!(where_year_1997, "03-filters/where-year-1997.mdx");
round_trip!(nonempty, "04-functions/nonempty.mdx");
round_trip!(topcount, "04-functions/topcount.mdx");
round_trip!(order, "04-functions/order.mdx");
round_trip!(
    simple_arithmetic,
    "05-calculated-members/simple-arithmetic.mdx"
);
round_trip!(ratio, "05-calculated-members/ratio.mdx");
round_trip!(subtotal_by_year, "06-subtotals/subtotal-by-year.mdx");
round_trip!(grand_total, "06-subtotals/grand-total.mdx");
round_trip!(
    drilldown_year_quarter,
    "07-drilldown/drilldown-year-quarter.mdx"
);
round_trip!(
    drilldown_product_family,
    "07-drilldown/drilldown-product-family.mdx"
);
