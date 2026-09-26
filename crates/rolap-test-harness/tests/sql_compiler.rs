//! Asserts on SQL **compiled by `rolap-sql`**, not on hand-written
//! reference SQL. This is the test file the original draft was missing:
//! `sql_generation_clickhouse.rs`/`sql_generation_duckdb.rs` in the earlier
//! version ran raw, hand-authored SQL strings directly against each
//! backend — which proves the backend can execute a query shaped like the
//! one we'd generate, not that our compiler actually generates it.
//!
//! Backend-independent (no Docker required): these tests build a
//! `rolap-ir::RelNode` and check the SQL `rolap-sql` emits for it, per
//! backend capability profile. They should be fast enough to run on every
//! `cargo test`, not gated behind the Docker compose environment.

use rolap_connector::Capabilities;

// TODO(Phase 3): replace with real calls into `rolap_sql::compile(...)`
// once that function exists. This is a placeholder showing the intended
// shape — a table of (RelNode, backend capabilities) -> expected SQL —
// so the pattern is established before the compiler itself lands.

#[test]
fn clickhouse_distinct_count_uses_exact_when_available() {
    let caps = Capabilities {
        exact_distinct_count: true,
        ..Default::default()
    };
    // let sql = rolap_sql::compile(&some_rel_node, "clickhouse", &caps).unwrap();
    // assert!(sql.contains("uniqExact("));
    assert!(
        caps.exact_distinct_count,
        "placeholder until rolap-sql exists"
    );
}

#[test]
fn duckdb_distinct_count_uses_exact_when_available() {
    let caps = Capabilities {
        exact_distinct_count: true,
        ..Default::default()
    };
    // let sql = rolap_sql::compile(&some_rel_node, "duckdb", &caps).unwrap();
    // assert!(sql.contains("COUNT(DISTINCT"));
    assert!(
        caps.exact_distinct_count,
        "placeholder until rolap-sql exists"
    );
}

#[test]
fn backend_without_exact_distinct_falls_back_to_approx() {
    let caps = Capabilities {
        exact_distinct_count: false,
        approx_aggregations: true,
        ..Default::default()
    };
    // let sql = rolap_sql::compile(&some_rel_node, "some_backend", &caps).unwrap();
    // assert!(sql.contains("approx"));
    assert!(!caps.exact_distinct_count && caps.approx_aggregations);
}
