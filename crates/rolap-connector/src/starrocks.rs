//! StarRocks query path (P1).
//!
//! Uses StarRocks FE's HTTP SQL endpoint
//! (`POST /api/v1/catalogs/default_catalog/databases/{db}/sql`) via a shared
//! [`HttpSqlClient`] connection pool and decodes JSON/NDJSON rows into Arrow
//! `RecordBatch`es cleanly, with `KILL QUERY` cancellation support.

use arrow::record_batch::RecordBatch;

use super::http_sql::{HttpEngine, HttpSqlClient};
use super::{Endpoint, Error};

/// Execute `sql` against StarRocks using a pooled HTTP client.
pub async fn execute_pooled(
    endpoint: &Endpoint,
    client: &HttpSqlClient,
    sql: &str,
    query_id: Option<&str>,
) -> Result<Vec<RecordBatch>, Error> {
    client
        .execute(HttpEngine::StarRocks, endpoint, sql, query_id)
        .await
}

/// Best-effort kill of an in-flight StarRocks query by connection/query id.
pub async fn cancel(
    endpoint: &Endpoint,
    client: &HttpSqlClient,
    query_id: &str,
) -> Result<(), Error> {
    client
        .cancel(HttpEngine::StarRocks, endpoint, query_id)
        .await
}
