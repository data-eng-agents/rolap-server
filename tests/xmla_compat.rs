mod common;
use common::*;
use insta::assert_snapshot;

fn normalize_xmla_response(xml: &str) -> String {
    let mut out = xml.to_string();

    while let Some(start) = out.find("<SessionId>") {
        if let Some(end) = out.find("</SessionId>") {
            out.replace_range(start..end + 12, "<SessionId>REDACTED</SessionId>");
        } else { break; }
    }

    for tag in &["LastUpdated", "LastSchemaUpdate", "CreatedTimestamp"] {
        let open = format!("<{}>", tag);
        let close = format!("</{}>", tag);
        while let Some(start) = out.find(&open) {
            if let Some(end) = out.find(&close) {
                out.replace_range(
                    start..end + close.len(),
                    &format!("<{}>REDACTED</{}>", tag, tag),
                );
            } else { break; }
        }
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
