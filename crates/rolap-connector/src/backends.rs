//! Backend connectors (ClickHouse, Apache Doris, StarRocks, DuckDB v2).
//!
//! Each backend gets a pooled config-holding struct with a real
//! [`Capabilities`] profile:
//! - [`ClickHouseConnector`]: native `clickhouse-arrow` via [`ClientPool`].
//! - [`DorisConnector`]: pooled HTTP SQL + Arrow conversion (`KILL QUERY`).
//! - [`StarRocksConnector`]: pooled HTTP SQL + Arrow conversion (`KILL QUERY`).
//! - [`DuckDBConnector`]: concurrent [`DuckDbPool`] with DuckDB v2 resource
//!   bounds and Lakehouse extension support (`iceberg`, `delta`, `httpfs`,
//!   `parquet`, `ducklake`).

use async_trait::async_trait;

use super::duckdb::{DuckDbConfig, DuckDbPool};
use super::http_sql::HttpSqlClient;
use super::{Capabilities, DatabaseConnector, Error};

/// Shared connection parameters.
#[derive(Debug, Clone)]
pub struct Endpoint {
    /// `host:port` (or HTTP base URL / local path for DuckDB).
    pub endpoint: String,
    pub username: String,
    pub password: String,
    pub database: String,
}

impl Endpoint {
    fn validated(
        backend: &'static str,
        endpoint: &str,
        username: &str,
        password: &str,
        database: &str,
    ) -> Result<Self, Error> {
        if endpoint.trim().is_empty() {
            return Err(Error::Connection(format!(
                "{backend}: endpoint must not be empty"
            )));
        }
        Ok(Self {
            endpoint: endpoint.to_string(),
            username: username.to_string(),
            password: password.to_string(),
            database: database.to_string(),
        })
    }
}

/// ClickHouse (v1/v2 production target). Native `clickhouse-arrow` with shared [`ClientPool`].
#[derive(Debug, Clone)]
pub struct ClickHouseConnector {
    pub endpoint: Endpoint,
    pool: super::clickhouse::ClientPool,
}

impl ClickHouseConnector {
    pub fn connect(
        endpoint: &str,
        username: &str,
        password: &str,
        database: &str,
    ) -> Result<Self, Error> {
        Ok(Self {
            endpoint: Endpoint::validated(
                "ClickHouseConnector",
                endpoint,
                username,
                password,
                database,
            )?,
            pool: super::clickhouse::ClientPool::new(),
        })
    }

    pub fn profile() -> Capabilities {
        Capabilities {
            exact_distinct_count: true,
            materialized_view_rewrite: true,
            approx_aggregations: true,
            supports_cte: true,
            supports_window_functions: true,
            supports_rollup_grouping_sets: true,
            supports_array_join: true,
            supports_query_comment_tags: true,
            supports_kill_query: true,
            supports_iceberg_external: true,
            dialect_id: "clickhouse",
        }
    }

    pub fn dialect() -> &'static str {
        "clickhouse"
    }
}

/// Apache Doris connector (P1). Pooled HTTP SQL transport returning Arrow batches.
#[derive(Debug, Clone)]
pub struct DorisConnector {
    pub endpoint: Endpoint,
    http: HttpSqlClient,
}

impl DorisConnector {
    pub fn connect(
        endpoint: &str,
        username: &str,
        password: &str,
        database: &str,
    ) -> Result<Self, Error> {
        Ok(Self {
            endpoint: Endpoint::validated(
                "DorisConnector",
                endpoint,
                username,
                password,
                database,
            )?,
            http: HttpSqlClient::new(),
        })
    }

    pub fn profile() -> Capabilities {
        Capabilities {
            exact_distinct_count: true,
            materialized_view_rewrite: false,
            approx_aggregations: true,
            supports_cte: true,
            supports_window_functions: true,
            supports_rollup_grouping_sets: true,
            supports_array_join: false,
            supports_query_comment_tags: true,
            supports_kill_query: true,
            supports_iceberg_external: true,
            dialect_id: "doris",
        }
    }

    pub fn dialect() -> &'static str {
        "doris"
    }
}

/// StarRocks connector (P1). Pooled HTTP SQL transport returning Arrow batches.
#[derive(Debug, Clone)]
pub struct StarRocksConnector {
    pub endpoint: Endpoint,
    http: HttpSqlClient,
}

impl StarRocksConnector {
    pub fn connect(
        endpoint: &str,
        username: &str,
        password: &str,
        database: &str,
    ) -> Result<Self, Error> {
        Ok(Self {
            endpoint: Endpoint::validated(
                "StarRocksConnector",
                endpoint,
                username,
                password,
                database,
            )?,
            http: HttpSqlClient::new(),
        })
    }

    pub fn profile() -> Capabilities {
        Capabilities {
            exact_distinct_count: true,
            materialized_view_rewrite: true,
            approx_aggregations: true,
            supports_cte: true,
            supports_window_functions: true,
            supports_rollup_grouping_sets: true,
            supports_array_join: false,
            supports_query_comment_tags: true,
            supports_kill_query: true,
            supports_iceberg_external: true,
            dialect_id: "starrocks",
        }
    }

    pub fn dialect() -> &'static str {
        "starrocks"
    }
}

/// DuckDB v2 connector (Hybrid Lakehouse & federation engine — ADR-0016).
#[derive(Debug, Clone)]
pub struct DuckDBConnector {
    pub endpoint: Endpoint,
    pool: DuckDbPool,
}

impl DuckDBConnector {
    pub fn connect(
        endpoint: &str,
        username: &str,
        password: &str,
        database: &str,
    ) -> Result<Self, Error> {
        Self::connect_with_config(endpoint, username, password, database, DuckDbConfig::from_env())
    }

    pub fn connect_with_config(
        endpoint: &str,
        username: &str,
        password: &str,
        database: &str,
        config: DuckDbConfig,
    ) -> Result<Self, Error> {
        Ok(Self {
            endpoint: Endpoint::validated(
                "DuckDBConnector",
                endpoint,
                username,
                password,
                database,
            )?,
            pool: DuckDbPool::new(config),
        })
    }

    pub fn profile() -> Capabilities {
        Capabilities {
            exact_distinct_count: true,
            materialized_view_rewrite: false,
            approx_aggregations: true,
            supports_cte: true,
            supports_window_functions: true,
            supports_rollup_grouping_sets: true,
            supports_array_join: false,
            supports_query_comment_tags: true,
            supports_kill_query: true,
            supports_iceberg_external: true,
            dialect_id: "duckdb",
        }
    }

    pub fn dialect() -> &'static str {
        "duckdb"
    }
}

// ── Query paths ──────────────────────────────────────────────────────

#[async_trait]
impl DatabaseConnector for ClickHouseConnector {
    async fn execute(&self, sql: &str) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        super::clickhouse::execute_with_qid_pooled(&self.endpoint, &self.pool, sql, None).await
    }

    async fn execute_with_id(
        &self,
        sql: &str,
        query_id: &str,
    ) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        let parsed = uuid::Uuid::parse_str(query_id).ok();
        super::clickhouse::execute_with_qid_pooled(&self.endpoint, &self.pool, sql, parsed).await
    }

    fn capabilities(&self) -> Capabilities {
        Self::profile()
    }

    fn name(&self) -> &'static str {
        Self::dialect()
    }

    async fn cancel(&self, query_id: &str) -> Result<(), Error> {
        super::clickhouse::cancel(&self.endpoint, query_id).await
    }
}

#[async_trait]
impl DatabaseConnector for DorisConnector {
    async fn execute(&self, sql: &str) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        super::doris::execute_pooled(&self.endpoint, &self.http, sql, None).await
    }

    async fn execute_with_id(
        &self,
        sql: &str,
        query_id: &str,
    ) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        super::doris::execute_pooled(&self.endpoint, &self.http, sql, Some(query_id)).await
    }

    fn capabilities(&self) -> Capabilities {
        Self::profile()
    }

    fn name(&self) -> &'static str {
        Self::dialect()
    }

    async fn cancel(&self, query_id: &str) -> Result<(), Error> {
        super::doris::cancel(&self.endpoint, &self.http, query_id).await
    }
}

#[async_trait]
impl DatabaseConnector for StarRocksConnector {
    async fn execute(&self, sql: &str) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        super::starrocks::execute_pooled(&self.endpoint, &self.http, sql, None).await
    }

    async fn execute_with_id(
        &self,
        sql: &str,
        query_id: &str,
    ) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        super::starrocks::execute_pooled(&self.endpoint, &self.http, sql, Some(query_id)).await
    }

    fn capabilities(&self) -> Capabilities {
        Self::profile()
    }

    fn name(&self) -> &'static str {
        Self::dialect()
    }

    async fn cancel(&self, query_id: &str) -> Result<(), Error> {
        super::starrocks::cancel(&self.endpoint, &self.http, query_id).await
    }
}

#[async_trait]
impl DatabaseConnector for DuckDBConnector {
    async fn execute(&self, sql: &str) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        self.pool.execute(&self.endpoint, sql).await
    }

    async fn execute_with_id(
        &self,
        sql: &str,
        query_id: &str,
    ) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        self.pool
            .execute_with_id(&self.endpoint, sql, Some(query_id))
            .await
    }

    fn capabilities(&self) -> Capabilities {
        Self::profile()
    }

    fn name(&self) -> &'static str {
        Self::dialect()
    }

    async fn cancel(&self, query_id: &str) -> Result<(), Error> {
        self.pool.cancel(query_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn empty_endpoint_is_rejected() {
        assert!(ClickHouseConnector::connect("", "u", "p", "db").is_err());
        assert!(DorisConnector::connect(" ", "u", "p", "db").is_err());
        assert!(StarRocksConnector::connect("", "u", "p", "db").is_err());
        assert!(DuckDBConnector::connect("  ", "u", "p", "db").is_err());
    }

    #[test]
    fn backends_are_not_interchangeable() {
        let ch = ClickHouseConnector::connect("h:9000", "u", "p", "db").unwrap();
        let dd = DuckDBConnector::connect("h:0000", "u", "p", "db").unwrap();
        let doris = DorisConnector::connect("h:8030", "u", "p", "db").unwrap();
        let sr = StarRocksConnector::connect("h:8030", "u", "p", "db").unwrap();
        assert!(ch.capabilities().materialized_view_rewrite);
        assert!(sr.capabilities().materialized_view_rewrite);
        assert!(!dd.capabilities().materialized_view_rewrite);
        assert!(!doris.capabilities().materialized_view_rewrite);
        assert!(ch.capabilities().supports_array_join);
        assert!(!doris.capabilities().supports_array_join);
        assert!(ch.capabilities().supports_kill_query);
        assert!(doris.capabilities().supports_kill_query);
        assert!(sr.capabilities().supports_kill_query);
        assert!(dd.capabilities().supports_kill_query);
        assert_eq!(ch.capabilities().dialect_id, "clickhouse");
        assert_eq!(doris.capabilities().dialect_id, "doris");
        assert_eq!(sr.capabilities().dialect_id, "starrocks");
        assert_eq!(dd.capabilities().dialect_id, "duckdb");
    }

    #[test]
    fn embedded_duckdb_cancel_fails_closed() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let dd = DuckDBConnector::connect("dummy.duckdb", "", "", "").unwrap();
            assert!(matches!(
                dd.cancel("anything").await,
                Err(Error::Execution(_))
            ));
        });
    }

    #[tokio::test]
    async fn doris_and_starrocks_execute_against_mock_http_and_reject_bad_kill_ids() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for idx in 0..2 {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let body = if idx == 0 {
                        r#"{"code":0,"msg":"success","data":{"meta":[{"name":"one","type":"BIGINT"}],"data":[[1]]}}"#
                    } else {
                        "{\"meta\":[{\"name\":\"one\",\"type\":\"INT\"}]}\n{\"data\":[1]}\n"
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            }
        });

        let doris = DorisConnector::connect(&addr.to_string(), "root", "", "foodmart").unwrap();
        let b1 = doris.execute_with_id("SELECT 1", "req-1").await.unwrap();
        assert_eq!(b1[0].num_rows(), 1);
        assert!(doris.cancel("'; DROP TABLE x; --").await.is_err());

        let sr = StarRocksConnector::connect(&addr.to_string(), "root", "", "foodmart").unwrap();
        let b2 = sr.execute_with_id("SELECT 1", "req-2").await.unwrap();
        assert_eq!(b2[0].num_rows(), 1);
        assert!(sr.cancel("'; DROP TABLE x; --").await.is_err());
    }

    #[test]
    fn unreachable_clickhouse_fails_closed() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                loop {
                    let _ = listener.accept().await;
                }
            });
            let ch =
                ClickHouseConnector::connect(&format!("127.0.0.1:{port}"), "u", "p", "db").unwrap();
            assert!(ch.execute("SELECT 1").await.is_err());
            assert!(ch.cancel("'; DROP TABLE t; --").await.is_err());
        });
    }

    #[ignore]
    #[tokio::test]
    async fn live_clickhouse_select_1() {
        let port = std::env::var("CLICKHOUSE_NATIVE_PORT").unwrap_or_else(|_| "9000".to_string());
        let user = std::env::var("CLICKHOUSE_USER").unwrap_or_else(|_| "rolap".to_string());
        let password = std::env::var("CLICKHOUSE_PASSWORD").unwrap_or_else(|_| "rolap".to_string());
        let ch = ClickHouseConnector::connect(
            &format!("localhost:{port}"),
            &user,
            &password,
            "foodmart",
        )
        .unwrap();
        let batches = ch.execute("SELECT 1 AS one").await.unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].num_rows(), 1);
    }

    #[ignore]
    #[tokio::test]
    async fn live_duckdb_select_1() {
        let path = std::env::var("ROLAP_DUCKDB_SAMPLE").unwrap_or_else(|_| {
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../test-workspace/sample-data/duckdb/sample.duckdb"
            )
            .to_string()
        });
        let dd = DuckDBConnector::connect(&path, "", "", "").unwrap();
        let batches = dd.execute("SELECT 1 AS one").await.unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].num_rows(), 1);
    }
}
