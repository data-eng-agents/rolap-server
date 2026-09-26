mod common;
use common::*;
use arrow::array::{Array, BinaryArray, Decimal128Array, Int16Array, UInt64Array};

#[tokio::test]
async fn test_foodmart_loaded() {
    let env = TestEnvironment::start().await.unwrap();
    let batches = env
        .execute_clickhouse_sql("SELECT count(*) FROM foodmart.sales_fact_1997")
        .await
        .unwrap();
    let cnt = batches[0].column(0).as_any().downcast_ref::<UInt64Array>().unwrap();
    assert!(cnt.value(0) > 0, "sales_fact_1997 should have data");
}

#[tokio::test]
async fn test_olap_definition() {
    let env = TestEnvironment::start().await.unwrap();
    let batches = env
        .execute_clickhouse_sql(
            "SELECT cube_name FROM foodmart.olap_definition ORDER BY cube_name",
        )
        .await
        .unwrap();
    let names = batches[0].column(0).as_any().downcast_ref::<BinaryArray>().unwrap();
    let cubes: Vec<&str> = (0..names.len())
        .map(|i| std::str::from_utf8(names.value(i)).unwrap())
        .collect();
    assert!(cubes.contains(&"Sales"));
    assert!(cubes.contains(&"Inventory"));
}

#[tokio::test]
async fn test_sales_aggregation_by_year() {
    let env = TestEnvironment::start().await.unwrap();
    let sql = "SELECT t.the_year, sum(f.store_sales) AS revenue \
               FROM foodmart.sales_fact_1997 f \
               JOIN foodmart.time_by_day t ON f.time_id = t.time_id \
               GROUP BY t.the_year ORDER BY t.the_year";
    let batches = env.execute_clickhouse_sql(sql).await.unwrap();
    let batch = &batches[0];
    assert_eq!(batch.num_columns(), 2);
    let years = batch.column(0).as_any().downcast_ref::<Int16Array>().unwrap();
    // sum(Decimal) comes back as Decimal128(38, 2); scaled value must be > 0
    let revenue = batch.column(1).as_any().downcast_ref::<Decimal128Array>().unwrap();
    assert!(years.len() > 0);
    assert!(revenue.value(0) > 0);
}

#[tokio::test]
async fn test_clickhouse_dialect_capabilities() {
    let env = TestEnvironment::start().await.unwrap();

    // Verify ClickHouse-specific functions available for MDX compilation
    let sql = "SELECT uniqExact(customer_id) AS distinct_customers, \
                      sum(store_sales) AS revenue \
               FROM foodmart.sales_fact_1997";
    let batches = env.execute_clickhouse_sql(sql).await.unwrap();
    assert_eq!(batches[0].num_columns(), 2);
}
