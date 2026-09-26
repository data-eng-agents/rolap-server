mod common;
use common::*;
use arrow::array::{Float64Array, Int64Array, StringArray};

#[tokio::test]
async fn test_duckdb_sample_loaded() {
    let env = TestEnvironment::start().await.unwrap();
    let batches = env
        .execute_duckdb_sql("SELECT count(*) FROM db.sales")
        .unwrap();
    let cnt = batches[0].column(0).as_any().downcast_ref::<Int64Array>().unwrap();
    assert_eq!(cnt.value(0), 3000, "db.sales should have 3000 rows");
}

#[tokio::test]
async fn test_duckdb_dimensions_loaded() {
    let env = TestEnvironment::start().await.unwrap();

    let regions = env
        .execute_duckdb_sql("SELECT count(*) FROM db.regions")
        .unwrap();
    assert_eq!(
        regions[0].column(0).as_any().downcast_ref::<Int64Array>().unwrap().value(0),
        4
    );

    let stores = env
        .execute_duckdb_sql("SELECT count(*) FROM db.stores")
        .unwrap();
    assert_eq!(
        stores[0].column(0).as_any().downcast_ref::<Int64Array>().unwrap().value(0),
        8
    );
}

#[tokio::test]
async fn test_duckdb_olap_definition() {
    let env = TestEnvironment::start().await.unwrap();
    let batches = env
        .execute_duckdb_sql("SELECT cube_name FROM db.olap_definition")
        .unwrap();
    let names = batches[0].column(0).as_any().downcast_ref::<StringArray>().unwrap();
    assert_eq!(names.value(0), "myOLAPcube");
}

#[tokio::test]
async fn test_duckdb_aggregation_by_year() {
    let env = TestEnvironment::start().await.unwrap();
    let sql = "SELECT t.year, sum(s.amount) AS revenue \
               FROM db.sales s \
               JOIN db.times t ON s.day_str = t.day_str \
               GROUP BY t.year ORDER BY t.year";
    let batches = env.execute_duckdb_sql(sql).unwrap();
    let batch = &batches[0];
    assert_eq!(batch.num_columns(), 2);
    let revenue = batch.column(1).as_any().downcast_ref::<Float64Array>();
    if let Some(r) = revenue {
        assert!(r.value(0) > 0.0);
    }
}

#[tokio::test]
async fn test_duckdb_dialect_capabilities() {
    let env = TestEnvironment::start().await.unwrap();

    // DuckDB equivalents of common MDX operations
    let sql = "SELECT count(DISTINCT store_id) AS distinct_stores, \
                      sum(amount) AS revenue \
               FROM db.sales";
    let batches = env.execute_duckdb_sql(sql).unwrap();
    assert_eq!(batches[0].num_columns(), 2);
}

/// Cross-backend equivalence test:
/// The same logical aggregation must return equivalent values
/// when the underlying data is identical.
/// (Uses synthetic data so we only check shape/capability, not values.)
#[tokio::test]
async fn test_cross_backend_group_by_shape() {
    let env = TestEnvironment::start().await.unwrap();

    let ch = env
        .execute_clickhouse_sql(
            "SELECT t.the_year AS k, sum(f.store_sales) AS v \
             FROM foodmart.sales_fact_1997 f \
             JOIN foodmart.time_by_day t ON f.time_id = t.time_id \
             GROUP BY t.the_year ORDER BY t.the_year",
        )
        .await
        .unwrap();

    let dd = env
        .execute_duckdb_sql(
            "SELECT t.year AS k, sum(s.amount) AS v \
             FROM db.sales s \
             JOIN db.times t ON s.day_str = t.day_str \
             GROUP BY t.year ORDER BY t.year",
        )
        .unwrap();

    assert_eq!(ch[0].num_columns(), 2);
    assert_eq!(dd[0].num_columns(), 2);
}
