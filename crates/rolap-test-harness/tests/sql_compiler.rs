//! Asserts on SQL **compiled by `rolap-sql`**, not on hand-written
//! reference SQL. This is the test file the original draft was missing:
//! `sql_generation_clickhouse.rs`/`sql_generation_duckdb.rs` in the earlier
//! version ran raw, hand-authored SQL strings directly against each
//! backend — which proves the backend can execute a query shaped like the
//! one we'd generate, not that our compiler actually generates it.
//!
//! Backend-independent (no Docker required): these tests build a
//! `rolap-ir::RelNode` (or lower a seed MDX through the real pipeline) and
//! check the SQL `rolap-sql` emits for it, per backend capability profile.
//! They run on every `cargo test`, not gated behind the compose
//! environment. Live execution of the emitted SQL lands in Step 3.7.

use std::collections::BTreeMap;

use rolap_connector::Capabilities;
use rolap_ir::{AggExpr, Aggregation, RelNode, Resolver};
use rolap_semantic::SemanticModel;

// ── Capability profiles (pinned explicitly, mirroring the connectors) ──

fn clickhouse_caps() -> Capabilities {
    Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: true,
        approx_aggregations: true,
    }
}

fn duckdb_caps() -> Capabilities {
    Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: false,
        approx_aggregations: true,
    }
}

// ── Hand-built RelNode rules ─────────────────────────────────────────

fn distinct_count_plan() -> RelNode {
    RelNode::Aggregate {
        source: Box::new(RelNode::Scan {
            table: "foodmart.sales_fact_1997".to_string(),
        }),
        group_by: vec![],
        measures: vec![AggExpr {
            alias: "Customer Count".to_string(),
            aggregation: Aggregation::CountDistinct,
            column: Some("foodmart.sales_fact_1997.customer_id".to_string()),
        }],
    }
}

#[test]
fn clickhouse_distinct_count_uses_exact_when_available() {
    let sql = rolap_sql::compile(&distinct_count_plan(), "clickhouse", &clickhouse_caps())
        .expect("distinct-count plan must compile");
    assert!(sql.contains("uniqExact("), "{sql}");
}

#[test]
fn duckdb_distinct_count_is_exact_standard_sql() {
    let sql = rolap_sql::compile(&distinct_count_plan(), "duckdb", &duckdb_caps())
        .expect("distinct-count plan must compile");
    assert!(sql.contains("count(DISTINCT "), "{sql}");
}

#[test]
fn backend_without_exact_distinct_falls_back_to_approx() {
    let caps = Capabilities {
        exact_distinct_count: false,
        approx_aggregations: true,
        ..Default::default()
    };
    let sql = rolap_sql::compile(&distinct_count_plan(), "clickhouse", &caps)
        .expect("distinct-count plan must compile");
    assert!(sql.contains("uniq("), "{sql}");
    assert!(!sql.contains("uniqExact("), "{sql}");
    let explained =
        rolap_sql::explain(&distinct_count_plan(), "clickhouse", &caps).expect("explain");
    assert_eq!(explained.capabilities_used, vec!["approx_aggregations"]);
}

#[test]
fn unknown_backend_is_an_error() {
    // Doris arrives in Phase 4, not as a surprise string (SPEC §1.2).
    let err = rolap_sql::compile(&distinct_count_plan(), "doris", &clickhouse_caps()).unwrap_err();
    assert!(matches!(err, rolap_sql::SqlError::UnknownBackend(_)));
}

// ── Seed pipeline: parse → resolve → lower → compile ─────────────────

fn foodmart_model() -> SemanticModel {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../rolap-ir/tests/fixtures/foodmart.yaml"
    );
    let text = std::fs::read_to_string(path).expect("foodmart fixture must exist");
    SemanticModel::load_str(&text, "foodmart.yaml").expect("fixture must validate")
}

fn compile_seed(mdx_path: &str, backend: &str) -> String {
    let mdx_root = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../test-workspace/tests/mdx/"
    );
    let text = std::fs::read_to_string(format!("{mdx_root}{mdx_path}"))
        .unwrap_or_else(|e| panic!("cannot read {mdx_path}: {e}"));
    let model = foodmart_model();
    let ast = rolap_mdx::parse_mdx(text.trim())
        .unwrap_or_else(|e| panic!("parse failed for {mdx_path}: {e:?}"));
    let ir = Resolver::new(&model)
        .resolve(&ast, Some("RegionalManager"))
        .unwrap_or_else(|e| panic!("resolve failed for {mdx_path}: {e}"));
    let session = BTreeMap::from([("$user.store_country".to_string(), "USA".to_string())]);
    let plan = rolap_ir::lower(&ir, &model, &session)
        .unwrap_or_else(|e| panic!("lower failed for {mdx_path}: {e}"));
    let caps = match backend {
        "clickhouse" => clickhouse_caps(),
        _ => duckdb_caps(),
    };
    rolap_sql::compile(&plan.root, backend, &caps)
        .unwrap_or_else(|e| panic!("compile failed for {mdx_path} ({backend}): {e}"))
}

const SEEDS: &[&str] = &[
    "01-basic/select-measure-on-columns.mdx",
    "01-basic/select-measure-on-rows.mdx",
    "01-basic/select-two-measures.mdx",
    "02-dimensions/crossjoin-year-product.mdx",
    "02-dimensions/crossjoin-measures.mdx",
    "02-dimensions/product-category-members.mdx",
    "03-filters/where-country-usa.mdx",
    "03-filters/where-year-1997.mdx",
    "03-filters/where-measure.mdx",
    "04-functions/nonempty.mdx",
    "04-functions/topcount.mdx",
    "04-functions/order.mdx",
    "04-functions/hierarchize-addcalculatedmembers.mdx",
    "05-calculated-members/simple-arithmetic.mdx",
    "05-calculated-members/ratio.mdx",
    "06-subtotals/subtotal-by-year.mdx",
    "06-subtotals/grand-total.mdx",
    "07-drilldown/drilldown-year-quarter.mdx",
    "07-drilldown/drilldown-product-family.mdx",
];

/// Exit criterion (PLAN Step 3.2): all 16 seed IRs compile for ClickHouse
/// AND DuckDB.
#[test]
fn all_seeds_compile_both_backends() {
    for path in SEEDS {
        for backend in ["clickhouse", "duckdb"] {
            let sql = compile_seed(path, backend);
            assert!(!sql.is_empty(), "{path} ({backend}) compiled to empty SQL");
            assert!(sql.contains("SELECT"), "{path} ({backend}): {sql}");
            assert!(sql.contains("FROM"), "{path} ({backend}): {sql}");
        }
    }
}

#[test]
fn topcount_compiles_to_limit() {
    for backend in ["clickhouse", "duckdb"] {
        let sql = compile_seed("04-functions/topcount.mdx", backend);
        assert!(sql.contains("LIMIT 10"), "{sql}");
        assert!(sql.contains("ORDER BY"), "{sql}");
        assert!(sql.contains("DESC"), "{sql}");
    }
}

#[test]
fn order_compiles_to_order_by() {
    let sql = compile_seed("04-functions/order.mdx", "clickhouse");
    assert!(sql.contains("ORDER BY \"Store Sales\" DESC"), "{sql}");
    assert!(!sql.contains("LIMIT"), "{sql}");
}

#[test]
fn calculated_members_compile_to_expressions() {
    let sql = compile_seed("05-calculated-members/simple-arithmetic.mdx", "clickhouse");
    assert!(sql.contains("AS \"Profit\""), "{sql}");
    let ratio = compile_seed("05-calculated-members/ratio.mdx", "duckdb");
    assert!(ratio.contains("AS \"Margin Ratio\""), "{ratio}");
    assert!(ratio.contains('/'), "{ratio}");
}

#[test]
fn subtotals_compile_to_union_all_with_null_padding() {
    for backend in ["clickhouse", "duckdb"] {
        let sql = compile_seed("06-subtotals/subtotal-by-year.mdx", backend);
        assert!(sql.contains("UNION ALL"), "{sql}");
        assert!(sql.contains("NULL"), "{sql}");
    }
}

#[test]
fn slicer_and_security_compile_to_where() {
    let sql = compile_seed("03-filters/where-country-usa.mdx", "clickhouse");
    assert!(sql.contains("WHERE"), "{sql}");
    assert!(sql.contains("'USA'"), "{sql}");
    assert!(sql.contains("store_country"), "{sql}");
    // Security predicate survives compilation (ADR-0001 through codegen).
    assert!(sql.contains("JOIN"), "{sql}");
}

#[test]
fn shorthand_cte_window_and_offset_compile_across_all_dialects() {
    let yaml = r#"
cube:
  name: InventoryAndSales
  datasource: clickhouse_prod
  fact_table: analytics.fact_daily
  grain: one row per store product day
  measures:
    - name: Sales Amount
      column: net_sales
      aggregation: sum
    - name: Sales LY
      column: net_sales
      aggregation: sum
      offset: "-1 year"
    - name: Category Total
      column: net_sales
      aggregation: sum
      exclude_dimensions:
        - Product.Product Name
    - name: Sales Share
      calculated: true
      expression: "[Measures].[Sales Amount] / [Measures].[Category Total]"
    - name: Closing Stock
      column: on_hand_qty
      aggregation: sum
      semi_additive: last_non_empty
  dimensions:
    - name: Calendar
      is_calendar: true
      hierarchies:
        - name: Calendar
          levels:
            - name: Year
              column: order_date
              time_part: year
            - name: Month
              column: order_date
              time_part: month
            - name: Day
              column: order_date
              time_part: day
    - name: Product
      table: analytics.dim_product
      join:
        fact_column: product_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Product
          levels:
            - name: Category
              column: category
            - name: Product Name
              column: name
"#;
    let model = SemanticModel::load_str(yaml, "inv.yaml").unwrap();
    let queries = [
        "SELECT {[Measures].[Sales Amount], [Measures].[Category Total], [Measures].[Sales Share]} ON COLUMNS, {[Product].[Product Name].Members} ON ROWS FROM [InventoryAndSales]",
        "SELECT {[Measures].[Sales Amount], [Measures].[Sales LY], [Measures].[Closing Stock]} ON COLUMNS, {[Calendar].[Month].Members} ON ROWS FROM [InventoryAndSales] WHERE ([Calendar].[Year].[2026])",
    ];
    for mdx in queries {
        let ast = rolap_mdx::parse_mdx(mdx).unwrap();
        let ir = Resolver::new(&model).resolve(&ast, None).unwrap();
        let plan = rolap_ir::lower(&ir, &model, &BTreeMap::new()).unwrap();
        for backend in ["clickhouse", "duckdb", "doris", "starrocks"] {
            let sql = rolap_sql::compile(&plan.root, backend, &clickhouse_caps()).unwrap();
            assert!(sql.starts_with("WITH "), "{backend}: {sql}");
            assert!(sql.contains("SELECT "), "{backend}: {sql}");
        }
    }
}
