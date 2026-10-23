//! `DatabaseConnector` trait and backend implementations (ADBC-first,
//! native/MySQL-protocol fallback) for ClickHouse, Doris, StarRocks, DuckDB.
//!
//! See `docs/ARCHITECTURE.md#36-rolap-connector--database-connectors` for
//! the ADBC-first-with-fallback rationale.

use async_trait::async_trait;

pub mod backends;
pub mod clickhouse;
pub mod duckdb;

pub use backends::{
    ClickHouseConnector, DorisConnector, DuckDBConnector, Endpoint, StarRocksConnector,
};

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
/// Implementations should prefer ADBC / Arrow Flight SQL where the backend
/// supports it, and fall back to a native or MySQL-protocol driver where it
/// doesn't (notably: Doris's Flight SQL support is documented upstream as
/// experimental, so its MySQL-protocol fallback is mandatory, not optional).
#[async_trait]
pub trait DatabaseConnector: Send + Sync {
    /// Execute a compiled SQL statement and return the resulting Arrow
    /// record batches.
    ///
    /// TODO: return a proper streaming type (e.g. a boxed `Stream` of
    /// `RecordBatch`) once a streaming dependency is pulled in; a `Vec` is
    /// a placeholder to keep the trait dependency-light for now.
    async fn execute(&self, sql: &str) -> Result<Vec<arrow::record_batch::RecordBatch>, Error>;

    /// Execute with a caller-minted query id, so the governor can cancel
    /// exactly this query when its deadline expires.
    ///
    /// The default forwards to [`execute`](DatabaseConnector::execute): a
    /// backend that cannot name a query (DuckDB is embedded, Doris is a stub)
    /// stays correct, it just cannot be cancelled server-side. ClickHouse
    /// overrides it because it has a `KILL QUERY` path.
    async fn execute_with_id(
        &self,
        sql: &str,
        _query_id: &str,
    ) -> Result<Vec<arrow::record_batch::RecordBatch>, Error> {
        self.execute(sql).await
    }

    /// Report which optional capabilities this backend supports, so the SQL
    /// compiler (`rolap-sql`) can decide, e.g., whether to emit exact or
    /// approximate `COUNT(DISTINCT ...)`, or use materialized-view rewrites.
    fn capabilities(&self) -> Capabilities;

    /// Backend name for SQL compilation (`"clickhouse"` / `"duckdb"`).
    /// Defaults to the type name; backends override with the dialect key.
    fn name(&self) -> &'static str {
        "clickhouse"
    }

    /// Cancel an in-flight query, given the token returned when it was
    /// started. Required for `rolap-governor`'s cancellation support.
    async fn cancel(&self, query_id: &str) -> Result<(), Error>;
}

/// Backend capability flags consulted by the SQL compiler.
///
/// Intentionally a plain struct of booleans/limits rather than a
/// trait-object-based capability system — capabilities are data, and the
/// compiler should be able to reason about them without dynamic dispatch.
#[derive(Debug, Clone, Default)]
pub struct Capabilities {
    /// Backend supports exact `COUNT(DISTINCT ...)` efficiently at scale.
    pub exact_distinct_count: bool,
    /// Backend supports materialized-view-based query rewriting.
    pub materialized_view_rewrite: bool,
    /// Backend supports approximate aggregation functions (e.g. HLL).
    pub approx_aggregations: bool,
}
