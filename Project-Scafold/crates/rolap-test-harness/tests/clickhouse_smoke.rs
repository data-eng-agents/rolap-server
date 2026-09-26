//! Environment/connectivity smoke tests for the ClickHouse container — is
//! FoodMart loaded, is the driver reachable. **Not** SQL-compiler
//! correctness tests; those live in `sql_compiler.rs` and assert on
//! `rolap-sql`'s actual output. See `docs/TESTING.md §3.1`.

mod common;
use common::*;
use arrow::array::UInt64Array;

#[tokio::test]
async fn foodmart_is_loaded() {
    let env = TestEnvironment::start().await.unwrap();
    let batches = env
        .execute_clickhouse_sql("SELECT count(*) FROM foodmart.sales_fact_1997")
        .await
        .unwrap();
    let cnt = batches[0]
        .column(0)
        .as_any()
        .downcast_ref::<UInt64Array>()
        .unwrap();
    assert!(cnt.value(0) > 0, "sales_fact_1997 should have data");
}

#[tokio::test]
async fn clickhouse_specific_functions_are_available() {
    // Smoke-checks that the ClickHouse-specific functions rolap-sql may
    // choose to emit (per Capabilities) actually exist on this server
    // version — a compiler-correctness bug would show up in
    // sql_compiler.rs, not here; this only catches "the function doesn't
    // exist on this ClickHouse version."
    let env = TestEnvironment::start().await.unwrap();
    let batches = env
        .execute_clickhouse_sql(
            "SELECT uniqExact(customer_id) AS distinct_customers, \
                    sum(store_sales) AS revenue \
             FROM foodmart.sales_fact_1997",
        )
        .await
        .unwrap();
    assert_eq!(batches[0].num_columns(), 2);
}
