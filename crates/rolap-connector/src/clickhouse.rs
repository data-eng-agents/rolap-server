//! ClickHouse query path (Phase 3 Step 3.3).
//!
//! Native protocol via `clickhouse-arrow` → Arrow `RecordBatch`es.
//! Endpoint/credentials/database come from [`Endpoint`](super::Endpoint)
//! (native `host:port`, e.g. `localhost:9000`). A client is built per call —
//! the driver pools TCP connections internally — mirroring the proven
//! harness pattern (`crates/rolap-test-harness/tests/common/mod.rs`).

use arrow::record_batch::RecordBatch;
use clickhouse_arrow::prelude::*;
use futures_util::StreamExt;

use super::{Endpoint, Error};

/// Execute `sql` over the native protocol and collect the Arrow batches.
pub async fn execute(endpoint: &Endpoint, sql: &str) -> Result<Vec<RecordBatch>, Error> {
    execute_with_qid(endpoint, sql, None).await
}

/// Execute with a caller-supplied query id (the governor's, so a timeout can
/// `KILL QUERY` exactly this statement). `None` mints a fresh one.
pub async fn execute_with_qid(
    endpoint: &Endpoint,
    sql: &str,
    qid: Option<uuid::Uuid>,
) -> Result<Vec<RecordBatch>, Error> {
    let client = build_client(endpoint)
        .await
        .map_err(|e| Error::Connection(format!("clickhouse: {e}")))?;
    // Explicit server-side query id so `cancel` can target this query; also
    // traced for operator correlation (the governor consumes it in Step 3.6).
    let qid = qid.map(Qid::from).unwrap_or_default();
    tracing::info!(query_id = %qid, database = %endpoint.database, "clickhouse execute");
    let mut response = client
        .query(sql, Some(qid))
        .await
        .map_err(|e| Error::Execution(format!("clickhouse: {e}")))?;
    let mut batches = Vec::new();
    while let Some(batch) = response.next().await {
        batches.push(batch.map_err(|e| Error::Execution(format!("clickhouse batch: {e}")))?);
    }
    Ok(batches)
}

/// Best-effort kill of an in-flight query by server-side query id
/// (`KILL QUERY WHERE query_id = ...` on a fresh control connection).
/// Implausible ids are refused without dialing (fail closed, no injection).
pub async fn cancel(endpoint: &Endpoint, query_id: &str) -> Result<(), Error> {
    if !plausible_qid(query_id) {
        return Err(Error::Execution(format!(
            "clickhouse: refusing to kill implausible query id {query_id:?}"
        )));
    }
    let client = build_client(endpoint)
        .await
        .map_err(|e| Error::Connection(format!("clickhouse: {e}")))?;
    client
        .execute_now(format!("KILL QUERY WHERE query_id = '{query_id}'"), None)
        .await
        .map_err(|e| Error::Execution(format!("clickhouse kill: {e}")))?;
    Ok(())
}

/// Server-side ids are 32-hex (native protocol) or hyphenated UUIDs; anything
/// else never reaches the `KILL` statement.
fn plausible_qid(id: &str) -> bool {
    (id.len() == 32 || id.len() == 36) && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

async fn build_client(
    endpoint: &Endpoint,
) -> Result<clickhouse_arrow::prelude::Client<ArrowFormat>, clickhouse_arrow::Error> {
    let mut builder = Client::<ArrowFormat>::builder().with_endpoint(endpoint.endpoint.clone());
    if !endpoint.username.is_empty() {
        builder = builder.with_username(endpoint.username.clone());
    }
    // Empty password means no password — pass through explicitly.
    builder = builder.with_password(endpoint.password.clone());
    if !endpoint.database.is_empty() {
        builder = builder.with_database(endpoint.database.clone());
    }
    builder.build_arrow().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qid_plausibility_gate() {
        assert!(plausible_qid("550e8400e29b41d4a716446655440000"));
        assert!(plausible_qid("550e8400-e29b-41d4-a716-446655440000"));
        assert!(!plausible_qid(""));
        assert!(!plausible_qid("1"));
        assert!(!plausible_qid("'; DROP TABLE t; --"));
        assert!(!plausible_qid(
            "550e8400e29b41d4a716446655440000' OR '1'='1"
        ));
    }
}
