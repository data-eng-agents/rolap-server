//! Environment/connectivity smoke tests for the DuckDB (CI-only) backend.
//! See `docs/TESTING.md §3.1` and `docs/ARCHITECTURE.md §3.6` — DuckDB is a
//! testing tool here, not a v1 product target.

mod common;
use arrow::array::Int64Array;
use common::*;

#[tokio::test]
async fn duckdb_sample_is_loaded() {
    let env = TestEnvironment::start().await.unwrap();
    let batches = env
        .execute_duckdb_sql("SELECT count(*) FROM db.sales")
        .await
        .unwrap();
    let cnt = batches[0]
        .column(0)
        .as_any()
        .downcast_ref::<Int64Array>()
        .unwrap();
    assert!(cnt.value(0) > 0, "db.sales should have data");
}

#[tokio::test]
async fn duckdb_dimensions_are_loaded() {
    let env = TestEnvironment::start().await.unwrap();
    let regions = env
        .execute_duckdb_sql("SELECT count(*) FROM db.regions")
        .await
        .unwrap();
    assert_eq!(
        regions[0]
            .column(0)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap()
            .value(0),
        4
    );
}

// Deliberately no "cross-backend value equality" test here: the DuckDB
// fixture is synthetic and independent of the ClickHouse FoodMart fixture,
// so their aggregates are not expected to match. See docs/TESTING.md §3 for
// why a shape-only comparison across mismatched fixtures isn't kept as a
// "cross-backend" test — it doesn't validate the thing its name implies.
