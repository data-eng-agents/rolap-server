//! `DatabaseConnector` trait and backend implementations (ADBC-first,
//! native/MySQL-protocol fallback) for ClickHouse, Doris, StarRocks, DuckDB.
//!
//! See `docs/ARCHITECTURE.md#36-rolap-connector--database-connectors` for
//! the ADBC-first-with-fallback rationale.

use async_trait::async_trait;

pub mod backends;
pub mod clickhouse;
pub mod doris;
pub mod duckdb;
pub mod http_sql;
pub mod starrocks;

pub use backends::{
    ClickHouseConnector, DorisConnector, DuckDBConnector, Endpoint, StarRocksConnector,
};
pub use duckdb::DuckDbConfig;

/// Errors surfaced by connector implementations.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Connector could not connect to the backend.
    #[error("connection failed: {0}")]
    Connection(String),
    /// Backend rejected or failed to execute the compiled SQL.
    #[error("query execution failed: {0}")]
    Execution(String),
    /// Catch-all until this crate has a real implementation.
    #[error("not yet implemented: {0}")]
    NotImplemented(&'static str),
}

/// Common interface every backend (ClickHouse, Doris, StarRocks, DuckDB)
/// implements, so the SQL compiler and query executor stay backend-agnostic.
///
/// Implementations prefer ADBC / Arrow Flight SQL or native Arrow protocols
/// where available, with pooled HTTP/MySQL-protocol fallbacks where upstream
/// Flight SQL is experimental (notably Apache Doris / StarRocks).
#[async_trait]
pub trait DatabaseConnector: Send + Sync {
    /// Execute a compiled SQL statement and return the resulting Arrow
    /// record batches.
    async fn execute(&self, sql: &str) -> Result<Vec<arrow::record_batch::RecordBatch>, Error>;

    /// Execute with a caller-minted query id, so the governor can cancel
    /// exactly this query when its deadline expires.
    async fn execute_with_id(
        &self,
        sql: &str,
        _query_id: &str,
    ) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        self.execute(sql).await
    }

    /// Report which optional capabilities this backend supports, so the SQL
    /// compiler (`rolap-sql`) can decide dialect features, exact vs.
    /// approximate `COUNT(DISTINCT ...)`, query tagging, and MV rewrites.
    fn capabilities(&self) -> Capabilities;

    /// Backend name for SQL compilation (`"clickhouse"` / `"doris"` /
    /// `"starrocks"` / `"duckdb"`). Defaults to `"clickhouse"`.
    fn name(&self) -> &'static str {
        "clickhouse"
    }

    /// Cancel an in-flight query, given the token returned when it was
    /// started. Required for `rolap-governor`'s cancellation support.
    async fn cancel(&self, query_id: &str) -> Result<(), Error>;
}

/// Backend capability flags consulted by the SQL compiler and query executor.
///
/// Intentionally a plain struct of booleans/metadata rather than a
/// trait-object-based capability system — capabilities are data, and the
/// compiler should be able to reason about them without dynamic dispatch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// Backend supports exact `COUNT(DISTINCT ...)` efficiently at scale.
    pub exact_distinct_count: bool,
    /// Backend supports materialized-view-based query rewriting.
    pub materialized_view_rewrite: bool,
    /// Backend supports approximate aggregation functions (e.g. HLL).
    pub approx_aggregations: bool,
    /// Backend supports `WITH` common table expressions cleanly.
    pub supports_cte: bool,
    /// Backend supports SQL window functions (`OVER (...)`).
    pub supports_window_functions: bool,
    /// Backend supports `GROUP BY GROUPING SETS` / `ROLLUP` / `CUBE`.
    pub supports_rollup_grouping_sets: bool,
    /// Backend supports `ARRAY JOIN` / `UNNEST` patterns.
    pub supports_array_join: bool,
    /// Backend safely ignores leading `/* rolap_request_id=... */` comments.
    pub supports_query_comment_tags: bool,
    /// Backend supports server-side query cancellation (`KILL QUERY` / Flight cancel).
    pub supports_kill_query: bool,
    /// Backend can query external Iceberg/Delta tables directly.
    pub supports_iceberg_external: bool,
    /// Canonical SQL dialect identifier (`"clickhouse"`, `"doris"`, `"starrocks"`, `"duckdb"`).
    pub dialect_id: &'static str,
}
