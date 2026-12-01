//! Apache Doris query path (P1).
//!
//! Uses Doris FE's HTTP SQL endpoint (`POST /api/query/default_cluster/{db}`)
//! via a shared [`HttpSqlClient`] connection pool and decodes tabular JSON rows
//! into Arrow `RecordBatch`es cleanly, with `KILL QUERY` cancellation support.

use arrow::record_batch::RecordBatch;

use super::http_sql::{HttpEngine, HttpSqlClient};
use super::{Endpoint, Error};

/// Execute `sql` against Apache Doris using a pooled HTTP client.
pub async fn execute_pooled(
    endpoint: &Endpoint,
    client: &HttpSqlClient,
    sql: &str,
    query_id: Option<&str>,
) -> Result<Vec<RecordBatch>, Error> {
    client
        .execute(HttpEngine::Doris, endpoint, sql, query_id)
        .await
}

/// Best-effort kill of an in-flight Doris query by connection/query id.
pub async fn cancel(
    endpoint: &Endpoint,
    client: &HttpSqlClient,
    query_id: &str,
) -> Result<(), Error> {
    client.cancel(HttpEngine::Doris, endpoint, query_id).await
}
