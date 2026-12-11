//! Tabular DAX engine (`P3.2`, `ADR-0001`): lexes, parses, and lowers Power BI
//! Tabular DAX queries into governed `OlapIr` trees with outermost security
//! predicate injection.

pub mod ast;
pub mod lexer;
pub mod lower;
pub mod parser;

pub use ast::*;
pub use lower::{lower_dax, DaxOutputColumn, LowerDaxError, LoweredDax};
pub use parser::{parse_dax, ParseError};

/// Returns `true` when `statement` is a Tabular DAX query (`DEFINE ...` or
/// `EVALUATE ...`) rather than an MDX `SELECT` or `DRILLTHROUGH` query.
pub fn is_dax_statement(statement: &str) -> bool {
    let trimmed = statement.trim_start();
    let first_word: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    first_word.eq_ignore_ascii_case("EVALUATE") || first_word.eq_ignore_ascii_case("DEFINE")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rolap_ir::olap::OlapIr;
    use rolap_semantic::rbac::UserPrincipal;
    use rolap_semantic::SemanticModel;
    use std::collections::BTreeMap;

    const SAMPLE_YAML: &str = r#"
cube:
  name: Sales
  datasource: ch
  fact_table: sales_fact
  grain: one row per order line
  measures:
    - name: Unit Sales
      column: unit_sales
      aggregation: sum
    - name: Store Sales
      column: store_sales
      aggregation: sum
  dimensions:
    - name: Store
      hierarchies:
        - name: Store
          levels:
            - name: Country
              column: country
    - name: Time
      is_calendar: true
      hierarchies:
        - name: Time
          levels:
            - name: Year
              column: year
            - name: Quarter
              column: quarter
  roles:
    - name: RegionalManager
      row_security:
        dimension: Store
        predicate: "country = $user.store_country"
"#;

    #[test]
    fn parses_powerbi_define_var_summarizecolumns_topn() {
        let dax = r#"
DEFINE
  VAR __DS0FilterTable = TREATAS({"USA"}, 'Store'[Country])
  VAR __DS0Core = SUMMARIZECOLUMNS('Time'[Year], __DS0FilterTable, "Sales", [Unit Sales])
  VAR __DS0PrimaryWindowed = TOPN(501, __DS0Core, [Sales], 0)
EVALUATE
  __DS0PrimaryWindowed
ORDER BY
  [Sales] DESC
"#;
        assert!(is_dax_statement(dax));
        assert!(!is_dax_statement("SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]"));

        let parsed = parse_dax(dax).expect("parse Power BI DAX");
        assert_eq!(parsed.defines.len(), 3);
        assert_eq!(parsed.order_by.len(), 1);
        assert!(!parsed.order_by[0].asc);
    }

    #[test]
    fn dax_lowering_injects_outermost_rls_and_lowers_to_sql() {
        let model = SemanticModel::load_str(SAMPLE_YAML, "sales.yaml").unwrap();
        let dax = r#"
DEFINE
  MEASURE 'Sales'[Avg Price] = DIVIDE([Store Sales], [Unit Sales])
EVALUATE
  TOPN(10, SUMMARIZECOLUMNS('Time'[Year], "AvgPrice", [Avg Price]), [AvgPrice], DESC)
ORDER BY [AvgPrice] DESC
"#;
        let ast = parse_dax(dax).unwrap();

        // Unauthorized principal fails closed.
        let unauth = UserPrincipal::restricted("eve", Vec::new(), None);
        let denied = lower_dax(&ast, &model, &unauth, None, Some("Sales"));
        assert!(matches!(denied, Err(LowerDaxError::AccessDenied(_))));

        // Authorized RegionalManager injects ADR-0001 Filter outermost and compiles cleanly.
        let mgr = UserPrincipal::with_role("alice", "RegionalManager")
            .with_session_attr("store_country", "Canada");
        let lowered = lower_dax(&ast, &model, &mgr, Some("RegionalManager"), Some("Sales"))
            .expect("lower DAX for RegionalManager");
        assert!(
            matches!(lowered.ir, OlapIr::Filter { .. }),
            "ADR-0001 requires outermost Filter on restricted DAX role: {:?}",
            lowered.ir
        );

        let plan = rolap_ir::lower(&lowered.ir, &model, &mgr.session_map())
            .expect("lower DAX OLAP-IR to RelPlan");
        let sql = rolap_sql::compile(
            &plan.root,
            "clickhouse",
            &rolap_connector::Capabilities {
                dialect_id: "clickhouse",
                ..Default::default()
            },
        )
        .expect("compile DAX RelPlan to SQL");
        assert!(sql.contains("Canada"), "expected $user.store_country RLS in SQL: {sql}");
        assert!(sql.contains("LIMIT 10"), "expected TOPN limit in SQL: {sql}");
    }

    #[test]
    fn dax_time_intelligence_lowers_with_window_agg() {
        let model = SemanticModel::load_str(SAMPLE_YAML, "sales.yaml").unwrap();
        let dax = r#"
DEFINE
  MEASURE 'Sales'[YTD Units] = TOTALYTD([Unit Sales], 'Time'[Year])
EVALUATE
  SUMMARIZECOLUMNS('Time'[Year], 'Time'[Quarter], "YTD Units", [YTD Units])
"#;
        let ast = parse_dax(dax).unwrap();
        let admin = UserPrincipal::admin("admin");
        let lowered = lower_dax(&ast, &model, &admin, None, Some("Sales")).unwrap();
        let plan = rolap_ir::lower(&lowered.ir, &model, &BTreeMap::new()).unwrap();
        let sql = rolap_sql::compile(
            &plan.root,
            "clickhouse",
            &rolap_connector::Capabilities::default(),
        )
        .unwrap();
        assert!(sql.contains("OVER"), "expected window SQL for TOTALYTD: {sql}");
    }
}
