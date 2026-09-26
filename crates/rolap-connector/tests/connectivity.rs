//! Per-backend connectivity smokes (Phase 1 Step 1.6: scaffolding).
//!
//! These prove host:port reachability with a bare TCP dial — no drivers,
//! no query path (that lands with each backend's phase). They are
//! `#[ignore]`d without a live cluster:
//! - ClickHouse/DuckDB: runnable today via `test-workspace/`
//!   (`docker compose -f test-workspace/docker-compose.test.yml up -d clickhouse`)
//! - Doris/StarRocks: reserved for Phase 4 / post-v1.

use rolap_connector::backends::{
    ClickHouseConnector, DorisConnector, DuckDBConnector, StarRocksConnector,
};
use rolap_connector::DatabaseConnector;
use std::time::Duration;

fn tcp_reachable(endpoint: &str) -> bool {
    endpoint
        .parse::<std::net::SocketAddr>()
        .ok()
        .and_then(|addr| std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).ok())
        .is_some()
}

#[test]
#[ignore = "needs ClickHouse reachable (test-workspace cluster, :9000)"]
fn clickhouse_is_reachable() {
    let ep =
        std::env::var("ROLAP_CLICKHOUSE_ENDPOINT").unwrap_or_else(|_| "127.0.0.1:9000".to_string());
    let c = ClickHouseConnector::connect(&ep, "rolap", "rolap", "foodmart").unwrap();
    assert!(c.capabilities().exact_distinct_count);
    assert!(tcp_reachable(&ep), "ClickHouse not reachable at {ep}");
}

#[test]
#[ignore = "needs Doris FE reachable (Phase 4)"]
fn doris_is_reachable() {
    let ep = std::env::var("ROLAP_DORIS_ENDPOINT").unwrap_or_else(|_| "127.0.0.1:9030".to_string());
    let c = DorisConnector::connect(&ep, "root", "", "foodmart").unwrap();
    assert!(c.capabilities().approx_aggregations);
    assert!(tcp_reachable(&ep), "Doris not reachable at {ep}");
}

#[test]
#[ignore = "needs StarRocks FE reachable (post-v1)"]
fn starrocks_is_reachable() {
    let ep =
        std::env::var("ROLAP_STARROCKS_ENDPOINT").unwrap_or_else(|_| "127.0.0.1:9030".to_string());
    let c = StarRocksConnector::connect(&ep, "root", "", "foodmart").unwrap();
    assert!(c.capabilities().materialized_view_rewrite);
    assert!(tcp_reachable(&ep), "StarRocks not reachable at {ep}");
}

#[test]
fn duckdb_needs_no_server() {
    // DuckDB is embedded/ADBC: the scaffold asserts config + capabilities
    // only. Live DuckDB execution is covered by test-workspace/ today and
    // crates/rolap-test-harness duckdb_smoke.rs once its stack exists.
    let c = DuckDBConnector::connect("embedded", "", "", "sample.duckdb").unwrap();
    assert!(c.capabilities().exact_distinct_count);
    assert!(!c.capabilities().materialized_view_rewrite);
}
