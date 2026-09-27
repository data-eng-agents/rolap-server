mod common;
use common::*;
use insta::assert_snapshot;

fn redact_tag(out: &mut String, tag: &str) {
    // Matches `<TAG>…</TAG>` AND `<TAG xmlns="…">…</TAG>` (eMondrian emits
    // namespaced LastDataUpdate/LastSchemaUpdate in Execute responses).
    let open_prefix = format!("<{tag}");
    let close = format!("</{tag}>");
    let replacement = format!("<{tag}>REDACTED</{tag}>");
    let mut search_from = 0;
    while search_from <= out.len() {
        let rel_start = match out[search_from..].find(&open_prefix) {
            Some(i) => i,
            None => break,
        };
        let start = search_from + rel_start;
        // Boundary check: the char after the tag name must end the name
        // (`>` or whitespace before attributes).
        let after = &out[start + open_prefix.len()..];
        match after.chars().next() {
            Some('>') | Some(' ') | Some('\t') | Some('\n') | Some('\r') => {}
            _ => {
                search_from = start + open_prefix.len();
                continue;
            }
        }
        let open_end = match after.find('>') {
            Some(i) => i,
            None => break,
        };
        let content_start = start + open_prefix.len() + open_end + 1;
        let rel_end = match out[content_start..].find(&close) {
            Some(i) => i,
            None => break,
        };
        let end = content_start + rel_end + close.len();
        out.replace_range(start..end, &replacement);
        search_from = start + replacement.len();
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
        // Execute-response variants (namespaced in raw XML)
        "LastDataUpdate",
        "LastSchemaUpdate",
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
