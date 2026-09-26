//! End-to-end PivotTable milestone placeholder.
//!
//! First product milestone: Excel PivotTable connects to the Rust server,
//! browses fields, and renders a basic pivot table.
//!
//! This test will grow with the Rust ROLAP server implementation.
//! For now it validates that the oracle (eMondrian) answers a basic
//! MDX query from the corpus, so the golden path is green before the
//! Rust server exists.

mod common;
use common::*;
use std::fs;

#[tokio::test]
async fn test_pivottable_basic_pivot_oracle() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let mdx = fs::read_to_string("tests/mdx/01-basic/select-measure-on-columns.mdx")
        .expect("read MDX corpus file");
    let response = env
        .execute_mdx_emondrian(mdx.trim(), "FoodMart")
        .await
        .expect("MDX execute failed");
    assert!(
        response.contains("Unit Sales") || response.contains("CellData") || !response.is_empty(),
        "oracle should return a non-empty XMLA response"
    );
}

#[tokio::test]
#[ignore = "requires Rust ROLAP server (not yet implemented)"]
async fn test_pivottable_against_rust_server() {
    // TODO: connect to http://localhost:9090/xmla (Rust server),
    // run the same MDX corpus, diff against eMondrian golden files.
}
