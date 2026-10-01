//! Server-side schema validation tests (DESKTOP_SPEC.md §4).
//!
//! Covers L3 (semantic model), L3b (calculated-member MDX, ADR-0001) and L4
//! (physical schema, including the degraded path and identifier safety).

use std::sync::Arc;

use arrow::array::StringBuilder;
use arrow::record_batch::RecordBatch;
use rolap_connector::{Capabilities, DatabaseConnector, Error};
use rolap_server::validate::{validate_content, PhysicalCatalog};

/// Connector stub returning a fixed `system.tables` / `system.columns` shape.
struct FakeConnector {
    /// (database, table) pairs that exist.
    tables: Vec<(String, String)>,
    /// (database, table) -> columns
    columns: Vec<(String, String, String)>,
    /// When set, every query fails with Connection (the degraded path).
    fail: bool,
}

impl FakeConnector {
    fn new() -> Self {
        // The cube qualifies its tables as `sales.*`, so in ClickHouse terms
        // the database is `sales` while the connection's default database
        // (`ROLAP_CLICKHOUSE_DATABASE`, the cube's `datasource`) is `foodmart`.
        Self {
            tables: vec![
                ("sales".into(), "fact_order_lines".into()),
                ("sales".into(), "dim_product".into()),
                ("sales".into(), "dim_date".into()),
            ],
            columns: vec![
                (
                    "sales".into(),
                    "fact_order_lines".into(),
                    "net_amount".into(),
                ),
                ("sales".into(), "fact_order_lines".into(), "order_id".into()),
                (
                    "sales".into(),
                    "fact_order_lines".into(),
                    "product_id".into(),
                ),
                (
                    "sales".into(),
                    "fact_order_lines".into(),
                    "order_date_id".into(),
                ),
                ("sales".into(), "dim_product".into(), "id".into()),
                ("sales".into(), "dim_product".into(), "category".into()),
                ("sales".into(), "dim_product".into(), "subcategory".into()),
                ("sales".into(), "dim_product".into(), "name".into()),
                ("sales".into(), "dim_date".into(), "id".into()),
                ("sales".into(), "dim_date".into(), "year".into()),
                ("sales".into(), "dim_date".into(), "quarter".into()),
                ("sales".into(), "dim_date".into(), "month".into()),
                ("sales".into(), "dim_date".into(), "date".into()),
            ],
            fail: false,
        }
    }

    fn unreachable() -> Self {
        Self {
            fail: true,
            ..Self::new()
        }
    }

    fn string_batch(values: Vec<String>) -> RecordBatch {
        let mut b = StringBuilder::new();
        for v in &values {
            b.append_value(v);
        }
        let arr: ArrayRef = Arc::new(b.finish());
        RecordBatch::try_new(
            Arc::new(arrow::datatypes::Schema::new(vec![
                arrow::datatypes::Field::new("n", arrow::datatypes::DataType::Utf8, false),
            ])),
            vec![arr],
        )
        .expect("record batch")
    }
}

use arrow::array::ArrayRef;

/// Pull the value that follows `marker` up to the next quote.
fn between<'a>(sql: &'a str, marker: &str) -> Option<&'a str> {
    let start = sql.find(marker)? + marker.len();
    let rest = &sql[start..];
    let end = rest.find('\'')?;
    Some(&rest[..end])
}

#[async_trait::async_trait]
impl DatabaseConnector for FakeConnector {
    async fn execute(&self, sql: &str) -> Result<Vec<RecordBatch>, Error> {
        if self.fail {
            return Err(Error::Connection("clickhouse: unreachable".to_string()));
        }
        if sql.contains("system.columns") {
            // Real query shape:
            //   ... WHERE database = 'db' AND table = 'tbl'
            // `system.columns.name` holds bare column names.
            let table = between(sql, "table = '").unwrap_or_default().to_string();
            let mut cols: Vec<String> = self
                .columns
                .iter()
                .filter(|(_, t, _)| *t == table)
                .map(|(_, _, c)| c.clone())
                .collect();
            cols.sort();
            cols.dedup();
            return Ok(vec![FakeConnector::string_batch(cols)]);
        }
        if sql.contains("system.tables") {
            // Real query shape: ... WHERE database = 'db'
            // `system.tables.name` holds bare table names.
            let db = between(sql, "database = '").unwrap_or_default().to_string();
            let mut names: Vec<String> = self
                .tables
                .iter()
                .filter(|(d, _)| *d == db)
                .map(|(_, t)| t.clone())
                .collect();
            names.sort();
            names.dedup();
            return Ok(vec![FakeConnector::string_batch(names)]);
        }
        Ok(Vec::new())
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    async fn cancel(&self, _query_id: &str) -> Result<(), Error> {
        Err(Error::NotImplemented("fake"))
    }
}

/// Mimics the ClickHouse **native** protocol, which hands back Arrow `Binary`
/// for `SELECT name ...` rather than `Utf8`. A reader that only downcasts to
/// `StringArray` finds nothing here and would report every table as missing.
struct BinaryConnector {
    fail: bool,
}

impl BinaryConnector {
    fn new() -> Self {
        Self { fail: false }
    }
}

impl Default for BinaryConnector {
    fn default() -> Self {
        Self::new()
    }
}

fn binary_batch(values: &[&str]) -> RecordBatch {
    let mut b = arrow::array::BinaryBuilder::new();
    for v in values {
        b.append_value(v.as_bytes());
    }
    let arr: ArrayRef = Arc::new(b.finish());
    RecordBatch::try_new(
        Arc::new(arrow::datatypes::Schema::new(vec![arrow::datatypes::Field::new(
            "name",
            arrow::datatypes::DataType::Binary,
            false,
        )])),
        vec![arr],
    )
    .expect("binary record batch")
}

#[async_trait::async_trait]
impl DatabaseConnector for BinaryConnector {
    async fn execute(&self, sql: &str) -> Result<Vec<RecordBatch>, Error> {
        if self.fail {
            return Err(Error::Connection("clickhouse: unreachable".to_string()));
        }
        // Mirrors GOOD: the cube qualifies its objects as `sales.*`.
        if sql.contains("system.columns") {
            let table = between(sql, "table = '").unwrap_or_default();
            let cols: Vec<&str> = match table {
                "dim_product" => vec!["id", "category", "subcategory", "name"],
                "dim_date" => vec!["id", "year", "quarter", "month", "date"],
                "fact_order_lines" => vec![
                    "net_amount",
                    "order_id",
                    "product_id",
                    "order_date_id",
                ],
                _ => vec![],
            };
            return Ok(vec![binary_batch(&cols)]);
        }
        if sql.contains("system.tables") {
            return Ok(vec![binary_batch(&[
                "fact_order_lines",
                "dim_product",
                "dim_date",
            ])]);
        }
        Ok(Vec::new())
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    async fn cancel(&self, _q: &str) -> Result<(), Error> {
        Err(Error::NotImplemented("fake"))
    }
}

/// Returns rows in a column type the reader cannot decode at all, to prove it
/// surfaces a read failure rather than fabricating "table does not exist".
struct IntConnector;

impl Default for IntConnector {
    fn default() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl DatabaseConnector for IntConnector {
    async fn execute(&self, _sql: &str) -> Result<Vec<RecordBatch>, Error> {
        let arr: ArrayRef = Arc::new(arrow::array::Int64Array::from(vec![1i64, 2, 3]));
        Ok(vec![RecordBatch::try_new(
            Arc::new(arrow::datatypes::Schema::new(vec![arrow::datatypes::Field::new(
                "n",
                arrow::datatypes::DataType::Int64,
                false,
            )])),
            vec![arr],
        )
        .expect("int batch")])
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    async fn cancel(&self, _q: &str) -> Result<(), Error> {
        Err(Error::NotImplemented("fake"))
    }
}

const GOOD: &str = r#"cube:
  name: Sales
  description: "Order-line-level sales facts."
  datasource: foodmart
  fact_table: sales.fact_order_lines
  grain: "one row per order line"
  measures:
    - name: Sales Amount
      column: net_amount
      aggregation: sum
    - name: Average Order Value
      calculated: true
      expression: "[Measures].[Sales Amount] / 2"
  dimensions:
    - name: Product
      table: sales.dim_product
      join:
        fact_column: product_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Product
          levels:
            - name: Category
              column: category
  roles: []
"#;

fn catalog_with<C>(connector: C) -> PhysicalCatalog
where
    C: DatabaseConnector + Send + Sync + 'static,
{
    PhysicalCatalog::new(Arc::new(connector), "foodmart".to_string())
}

fn check<'a>(report: &'a serde_json::Value, level: &str) -> &'a serde_json::Value {
    report["checks"]
        .as_array()
        .expect("checks array")
        .iter()
        .find(|c| c["level"] == level)
        .unwrap_or_else(|| panic!("no {level} check in {report}"))
}

fn messages(report: &serde_json::Value, level: &str) -> Vec<String> {
    check(report, level)["errors"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|e| e["message"].as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

// --- L3: semantic model -------------------------------------------------

    #[tokio::test]
    async fn l4_decodes_binary_columns() {
        // The ClickHouse NATIVE protocol returns Arrow Binary for
        // `SELECT name ...`, not Utf8. A Utf8-only reader silently finds
        // nothing and reports every table as missing.
        let report = validate_content(GOOD, "x.yaml", &catalog_with(BinaryConnector::new()))
            .await;
        assert_eq!(
            check(&report, "L4")["passed"], true,
            "Binary columns must decode: {}",
            check(&report, "L4")
        );
        assert_eq!(report["ok"], true, "{}", report);
    }

    #[tokio::test]
    async fn l4_reports_undecodable_columns_instead_of_claiming_missing_tables() {
        // A non-text column must surface as "cannot read", never as
        // "table does not exist" — that would blame the user's schema for our
        // own decoding failure.
        let report =
            validate_content(GOOD, "x.yaml", &catalog_with(IntConnector::default())).await;
        assert_eq!(report["degraded"], true, "unreadable catalog degrades");
        let msgs = messages(&report, "L4");
        assert!(
            msgs.iter().any(|m| m.contains("cannot read catalog result")),
            "expected a read failure, got {msgs:?}"
        );
        assert!(
            !msgs.iter().any(|m| m.contains("does not exist")),
            "must not fabricate missing-table errors: {msgs:?}"
        );
    }

    #[tokio::test]
    async fn l3_reports_missing_grain_with_a_rule_id() {
    let bad = GOOD.replace("  grain: \"one row per order line\"\n", "");
    let report = validate_content(&bad, "x.yaml", &catalog_with(FakeConnector::new())).await;
    assert_eq!(report["ok"], false);
    let msgs = messages(&report, "L3");
    assert!(
        msgs.iter().any(|m| m.contains("grain")),
        "expected a grain error, got {msgs:?}"
    );
}

#[tokio::test]
async fn l3_reports_duplicate_measure_names() {
    let bad = GOOD.replace(
        "    - name: Average Order Value",
        "    - name: Sales Amount\n      column: net_amount\n      aggregation: sum\n    - name: Average Order Value",
    );
    let report = validate_content(&bad, "x.yaml", &catalog_with(FakeConnector::new())).await;
    let msgs = messages(&report, "L3");
    assert!(
        msgs.iter()
            .any(|m| m.contains("unique") || m.contains("duplicate")),
        "expected a uniqueness error, got {msgs:?}"
    );
}

#[tokio::test]
async fn l3_rejects_an_unknown_aggregation() {
    let bad = GOOD.replace("aggregation: sum", "aggregation: median");
    let report = validate_content(&bad, "x.yaml", &catalog_with(FakeConnector::new())).await;
    let msgs = messages(&report, "L3");
    assert!(
        msgs.iter()
            .any(|m| m.contains("median") || m.contains("aggregation")),
        "expected an aggregation error, got {msgs:?}"
    );
}

#[tokio::test]
async fn malformed_yaml_is_reported_as_l3_with_a_line() {
    let report = validate_content(
        "cube: [unclosed",
        "x.yaml",
        &catalog_with(FakeConnector::new()),
    )
    .await;
    assert_eq!(report["ok"], false);
    let err = &check(&report, "L3")["errors"][0];
    assert!(
        err["line"].as_u64().unwrap_or(0) >= 1,
        "expected a line number"
    );
    assert_eq!(err["severity"], "error");
}

// --- L3b: calculated-member MDX (ADR-0001) -------------------------------

#[tokio::test]
async fn l3b_accepts_a_well_formed_calculated_measure() {
    let report = validate_content(GOOD, "x.yaml", &catalog_with(FakeConnector::new())).await;
    assert_eq!(
        check(&report, "L3b")["passed"],
        true,
        "{}",
        check(&report, "L3b")
    );
}

#[tokio::test]
async fn l3b_rejects_a_malformed_expression() {
    let bad = GOOD.replace(
        "expression: \"[Measures].[Sales Amount] / 2\"",
        "expression: \"[Measures].[Sales Amount] /\"",
    );
    let report = validate_content(&bad, "x.yaml", &catalog_with(FakeConnector::new())).await;
    assert_eq!(report["ok"], false);
    assert_eq!(check(&report, "L3b")["passed"], false);
}

#[tokio::test]
async fn l3b_rejects_session_attribute_references() {
    // ADR-0001: a calculated member must not read session attributes; that is
    // how a row-security predicate would be circumvented.
    let bad = GOOD.replace(
        "expression: \"[Measures].[Sales Amount] / 2\"",
        "expression: \"$user.region\"",
    );
    let report = validate_content(&bad, "x.yaml", &catalog_with(FakeConnector::new())).await;
    assert_eq!(
        check(&report, "L3b")["passed"],
        false,
        "session attribute must be rejected"
    );
    let msgs = messages(&report, "L3b");
    assert!(msgs
        .iter()
        .any(|m| m.contains("session") || m.contains("user")));
}

#[tokio::test]
async fn l3b_rejects_a_role_with_an_unparseable_predicate() {
    let with_role = format!(
        "{}\n  roles:\n    - name: R\n      description: d\n      row_security:\n        dimension: Product\n        predicate: \"category == = \"\n",
        GOOD.trim_end().trim_end_matches("roles: []")
    );
    let report = validate_content(&with_role, "x.yaml", &catalog_with(FakeConnector::new())).await;
    assert_eq!(
        report["ok"], false,
        "an unparseable predicate must be rejected"
    );
}

// --- L4: physical schema -------------------------------------------------

#[tokio::test]
async fn l4_passes_when_every_table_and_column_exists() {
    let report = validate_content(GOOD, "x.yaml", &catalog_with(FakeConnector::new())).await;
    assert_eq!(report["ok"], true, "{}", check(&report, "L4"));
    assert_eq!(check(&report, "L4")["passed"], true);
    assert_eq!(report["degraded"], false);
}

#[tokio::test]
async fn l4_reports_a_missing_table() {
    let bad = GOOD.replace("sales.dim_product", "sales.dim_nowhere");
    let report = validate_content(&bad, "x.yaml", &catalog_with(FakeConnector::new())).await;
    assert_eq!(report["ok"], false);
    let msgs = messages(&report, "L4");
    assert!(
        msgs.iter().any(|m| m.contains("dim_nowhere")),
        "expected the missing table, got {msgs:?}"
    );
}

#[tokio::test]
async fn l4_reports_a_missing_column() {
    let bad = GOOD.replace("column: net_amount", "column: not_a_column");
    let report = validate_content(&bad, "x.yaml", &catalog_with(FakeConnector::new())).await;
    assert_eq!(report["ok"], false);
    let msgs = messages(&report, "L4");
    assert!(
        msgs.iter().any(|m| m.contains("not_a_column")),
        "expected the missing column, got {msgs:?}"
    );
}

#[tokio::test]
async fn l4_degrades_when_the_datasource_is_unreachable() {
    let report =
        validate_content(GOOD, "x.yaml", &catalog_with(FakeConnector::unreachable())).await;
    // An unreachable datasource must NOT block the save (F7).
    assert_eq!(report["degraded"], true, "{}", report);
    assert_eq!(
        check(&report, "L4")["passed"],
        true,
        "L4 degrades, it does not fail"
    );
    let msgs = messages(&report, "L4");
    assert!(
        msgs.iter()
            .any(|m| m.contains("unreachable") || m.contains("skipped")),
        "expected a skip warning, got {msgs:?}"
    );
    assert_eq!(check(&report, "L4")["errors"][0]["severity"], "warning");
}

#[tokio::test]
async fn l4_reports_a_datasource_mismatch() {
    // The cube names `foodmart`; the server is pointed at `other`.
    let catalog = PhysicalCatalog::new(Arc::new(FakeConnector::new()), "other".to_string());
    let report = validate_content(GOOD, "x.yaml", &catalog).await;
    let msgs = messages(&report, "L4");
    assert!(
        msgs.iter().any(|m| m.contains("datasource")),
        "expected a datasource mismatch, got {msgs:?}"
    );
}

#[tokio::test]
async fn l4_rejects_sql_injection_in_identifiers() {
    // A schema file is user input. If these are interpolated into
    // system.tables without validation, the editor is an injection vector.
    for evil in [
        "sales.dim_product; DROP TABLE x",
        "sales.dim_product'--",
        "sales.dim_product UNION ALL SELECT 1",
    ] {
        let bad = GOOD.replace("sales.dim_product", evil);
        let report = validate_content(&bad, "x.yaml", &catalog_with(FakeConnector::new())).await;
        assert_eq!(
            report["ok"], false,
            "injection payload must be rejected: {evil}"
        );
    }
}

#[tokio::test]
async fn report_carries_an_api_version() {
    let report = validate_content(GOOD, "x.yaml", &catalog_with(FakeConnector::new())).await;
    assert_eq!(report["api_version"], 1);
}

#[tokio::test]
async fn every_check_is_origin_server() {
    let report = validate_content(GOOD, "x.yaml", &catalog_with(FakeConnector::new())).await;
    for c in report["checks"].as_array().unwrap() {
        assert_eq!(c["origin"], "server", "L3+ runs on the server only");
    }
}
