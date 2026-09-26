//! The compatibility acceptance suite — see `docs/TESTING.md §4` and
//! `docs/SPEC.md §7`. Two kinds of test live here:
//!
//! 1. `capture_*` — run against eMondrian only, to establish/update golden
//!    files. These always run.
//! 2. `compat_*` — run the same MDX against **both** eMondrian and
//!    `rolap-server`, normalize both, and assert equality. These are
//!    `#[ignore]`d until `rolap-xmla` implements `Execute` (see
//!    `crates/rolap-xmla`), so CI stays green on a still-scaffolded server
//!    instead of failing on work not yet done — un-ignore them as each
//!    piece of MDX grammar lands, per `docs/ROADMAP.md` Phase 2/3.

mod common;
use common::*;
use insta::assert_snapshot;

#[tokio::test]
async fn capture_discover_cubes() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let response = env.discover_emondrian("MDSCHEMA_CUBES", &[]).await.unwrap();
    assert_snapshot!(
        "emondrian_discover_cubes",
        normalize_xmla_response(&response)
    );
}

#[tokio::test]
async fn capture_discover_measures() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let response = env
        .discover_emondrian("MDSCHEMA_MEASURES", &[("CUBE_NAME", "Sales")])
        .await
        .unwrap();
    assert_snapshot!(
        "emondrian_discover_measures",
        normalize_xmla_response(&response)
    );
}

/// Macro for the "capture a golden from eMondrian" half of a corpus case.
macro_rules! capture_mdx {
    ($name:ident, $mdx:expr) => {
        #[tokio::test]
        async fn $name() {
            let env = TestEnvironment::start().await.expect("env start failed");
            let response = env
                .execute_mdx_emondrian($mdx, "FoodMart")
                .await
                .expect("MDX execute against eMondrian failed");
            assert_snapshot!(
                concat!("emondrian_", stringify!($name)),
                normalize_xmla_response(&response)
            );
        }
    };
}

/// Macro for the real acceptance test: run the same MDX against eMondrian
/// AND rolap-server, normalize both, and diff. `#[ignore]`d until the
/// relevant MDX grammar/execution path exists in rolap-server — remove the
/// `#[ignore]` for a given case as soon as it's expected to pass, don't
/// wait for the whole corpus to be ready at once.
macro_rules! compat_mdx {
    ($name:ident, $mdx:expr) => {
        #[tokio::test]
        #[ignore = "enable once rolap-xmla implements Execute for this query shape"]
        async fn $name() {
            let env = TestEnvironment::start().await.expect("env start failed");
            let reference = env
                .execute_mdx_emondrian($mdx, "FoodMart")
                .await
                .expect("MDX execute against eMondrian failed");
            let under_test = env
                .execute_mdx_rolap($mdx, "FoodMart")
                .await
                .expect("MDX execute against rolap-server failed");
            pretty_assertions::assert_eq!(
                normalize_xmla_response(&reference),
                normalize_xmla_response(&under_test),
                "rolap-server's MDDataSet must match eMondrian's for: {}",
                $mdx
            );
        }
    };
}

capture_mdx!(
    basic_measure_on_columns,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     {[Time].[1997].Children} ON ROWS FROM [Sales]"
);
compat_mdx!(
    compat_basic_measure_on_columns,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     {[Time].[1997].Children} ON ROWS FROM [Sales]"
);

capture_mdx!(
    crossjoin_year_product,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     NON EMPTY CrossJoin({[Product].[Product Family].Members}, \
       {[Time].[1997].[Q1], [Time].[1997].[Q2]}) ON ROWS FROM [Sales]"
);
compat_mdx!(
    compat_crossjoin_year_product,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     NON EMPTY CrossJoin({[Product].[Product Family].Members}, \
       {[Time].[1997].[Q1], [Time].[1997].[Q2]}) ON ROWS FROM [Sales]"
);

capture_mdx!(
    topcount_products,
    "SELECT {[Measures].[Store Sales]} ON COLUMNS, \
     TopCount([Product].[Product Name].Members, 10, [Measures].[Store Sales]) \
     ON ROWS FROM [Sales]"
);

capture_mdx!(
    calculated_member_profit,
    "WITH MEMBER [Measures].[Profit] AS \
       [Measures].[Store Sales] - [Measures].[Store Cost] \
     SELECT {[Measures].[Store Sales], [Measures].[Store Cost], [Measures].[Profit]} \
     ON COLUMNS, {[Time].[1997].[Q1]} ON ROWS FROM [Sales]"
);
