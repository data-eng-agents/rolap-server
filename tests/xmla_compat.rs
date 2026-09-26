mod common;
use common::*;
use insta::assert_snapshot;

fn redact_tag(out: &mut String, tag: &str) {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let replacement = format!("<{}>REDACTED</{}>", tag, tag);
    // NOTE: search must resume AFTER each replacement — the replacement
    // itself contains the open/close tags, so re-scanning from 0 loops forever.
    let mut search_from = 0;
    while let Some(rel_start) = out[search_from..].find(&open) {
        let start = search_from + rel_start;
        if let Some(rel_end) = out[start..].find(&close) {
            let end = start + rel_end + close.len();
            out.replace_range(start..end, &replacement);
            search_from = start + replacement.len();
        } else {
            break;
        }
    }
}

fn normalize_xmla_response(xml: &str) -> String {
    let mut out = xml.to_string();

    redact_tag(&mut out, "SessionId");

    for tag in &[
        "LastUpdated",
        "LastSchemaUpdate",
        "CreatedTimestamp",
        // eMondrian rowset variants (change on every server start)
        "LAST_SCHEMA_UPDATE",
        "LAST_DATA_UPDATE",
        "CREATED_ON",
        "LAST_UPDATED",
        "CUBE_GUID",
    ] {
        redact_tag(&mut out, tag);
    }

    out
}

#[tokio::test]
async fn test_discover_cubes() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let response = env.discover_emondrian("MDSCHEMA_CUBES", &[]).await.unwrap();
    assert_snapshot!("emondrian_discover_cubes", normalize_xmla_response(&response));
}

#[tokio::test]
async fn test_discover_measures() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let response = env
        .discover_emondrian("MDSCHEMA_MEASURES", &[("CUBE_NAME", "Sales")])
        .await
        .unwrap();
    assert_snapshot!("emondrian_discover_measures", normalize_xmla_response(&response));
}

#[tokio::test]
async fn test_discover_dimensions() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let response = env
        .discover_emondrian("MDSCHEMA_DIMENSIONS", &[("CUBE_NAME", "Sales")])
        .await
        .unwrap();
    assert_snapshot!("emondrian_discover_dimensions", normalize_xmla_response(&response));
}

macro_rules! mdx_test {
    ($name:ident, $mdx:expr) => {
        #[tokio::test]
        async fn $name() {
            let env = TestEnvironment::start().await.expect("env start failed");
            let response = env
                .execute_mdx_emondrian($mdx, "FoodMart")
                .await
                .expect("MDX execute failed");
            assert_snapshot!(
                concat!("emondrian_", stringify!($name)),
                normalize_xmla_response(&response)
            );
        }
    };
}

mdx_test!(
    basic_measure_on_columns,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     {[Time].[1997].Children} ON ROWS FROM [Sales]"
);

mdx_test!(
    two_measures,
    "SELECT {[Measures].[Unit Sales], [Measures].[Store Sales]} ON COLUMNS, \
     {[Time].[1997].[Q1]} ON ROWS FROM [Sales]"
);

mdx_test!(
    crossjoin_year_product,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     NON EMPTY CrossJoin({[Product].[Product Family].Members}, \
       {[Time].[1997].[Q1], [Time].[1997].[Q2]}) ON ROWS FROM [Sales]"
);

mdx_test!(
    where_filter_usa,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     {[Time].[1997].Children} ON ROWS FROM [Sales] \
     WHERE [Store].[Store Country].[USA]"
);

mdx_test!(
    topcount_products,
    "SELECT {[Measures].[Store Sales]} ON COLUMNS, \
     TopCount([Product].[Product Name].Members, 10, [Measures].[Store Sales]) \
     ON ROWS FROM [Sales]"
);

mdx_test!(
    calculated_member_profit,
    "WITH MEMBER [Measures].[Profit] AS \
       [Measures].[Store Sales] - [Measures].[Store Cost] \
     SELECT {[Measures].[Store Sales], [Measures].[Store Cost], [Measures].[Profit]} \
     ON COLUMNS, {[Time].[1997].[Q1]} ON ROWS FROM [Sales]"
);
