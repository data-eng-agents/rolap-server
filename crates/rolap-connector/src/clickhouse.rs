//! ClickHouse query path (Phase 3 Step 3.3, enhanced with P0 client reuse pool).
//!
//! Native protocol via `clickhouse-arrow` → Arrow `RecordBatch`es.
//! Endpoint/credentials/database come from [`Endpoint`](super::Endpoint)
//! (native `host:port`, e.g. `localhost:9000`). [`ClientPool`] caches a shared
//! `Arc<Client<ArrowFormat>>` so steady-state PivotTable bursts reuse the warm
//! connection rather than dialing a fresh client per cellset query, evicting
//! and reconnecting cleanly if a pooled connection drops.

use std::sync::Arc;

use arrow::record_batch::RecordBatch;
use clickhouse_arrow::prelude::*;
use futures_util::StreamExt;
use tokio::sync::Mutex;

use super::{Endpoint, Error};

/// Reusable client handle shared across `ClickHouseConnector::clone()` instances.
#[derive(Clone, Default)]
pub struct ClientPool {
    slot: Arc<Mutex<Option<Arc<Client<ArrowFormat>>>>>,
}

impl std::fmt::Debug for ClientPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientPool").finish_non_exhaustive()
    }
}

impl ClientPool {
    pub fn new() -> Self {
        Self::default()
    }

    async fn get_or_connect(
        &self,
        endpoint: &Endpoint,
    ) -> Result<(Arc<Client<ArrowFormat>>, bool), Error> {
        let mut guard = self.slot.lock().await;
        if let Some(client) = guard.as_ref() {
            return Ok((Arc::clone(client), true));
        }
        let built = build_client(endpoint)
            .await
            .map_err(|e| Error::Connection(format!("clickhouse: {e}")))?;
        let arc = Arc::new(built);
        *guard = Some(Arc::clone(&arc));
        Ok((arc, false))
    }

    async fn invalidate_if_same(&self, stale: &Arc<Client<ArrowFormat>>) {
        let mut guard = self.slot.lock().await;
        if let Some(current) = guard.as_ref() {
            if Arc::ptr_eq(current, stale) {
                *guard = None;
            }
        }
    }

    /// Clear any cached client (useful when rotating endpoints/credentials).
    pub async fn clear(&self) {
        let mut guard = self.slot.lock().await;
        *guard = None;
    }
}

/// Execute `sql` over the native protocol without pooling (standalone helper).
pub async fn execute(endpoint: &Endpoint, sql: &str) -> Result<Vec<RecordBatch>, Error> {
    execute_with_qid(endpoint, sql, None).await
}

/// Execute with a caller-supplied query id using a one-shot client.
pub async fn execute_with_qid(
    endpoint: &Endpoint,
    sql: &str,
    qid: Option<uuid::Uuid>,
) -> Result<Vec<RecordBatch>, Error> {
    let client = build_client(endpoint)
        .await
        .map_err(|e| Error::Connection(format!("clickhouse: {e}")))?;
    run_query(&client, endpoint, sql, qid).await
}

/// Execute with a caller-supplied query id using a shared [`ClientPool`].
/// If a previously cached client fails during query dispatch, evicts it once
/// and retries on a freshly established client.
pub async fn execute_with_qid_pooled(
    endpoint: &Endpoint,
    pool: &ClientPool,
    sql: &str,
    qid: Option<uuid::Uuid>,
) -> Result<Vec<RecordBatch>, Error> {
    let (client, was_cached) = pool.get_or_connect(endpoint).await?;
    match run_query(&client, endpoint, sql, qid).await {
        Ok(batches) => Ok(batches),
        Err(err) if was_cached => {
            tracing::debug!(
                database = %endpoint.database,
                error = %err,
                "pooled clickhouse client failed; evicting and reconnecting once"
            );
            pool.invalidate_if_same(&client).await;
            let (fresh, _) = pool.get_or_connect(endpoint).await?;
            match run_query(&fresh, endpoint, sql, qid).await {
                Ok(batches) => Ok(batches),
                Err(retry_err) => {
                    pool.invalidate_if_same(&fresh).await;
                    Err(retry_err)
                }
            }
        }
        Err(err) => {
            pool.invalidate_if_same(&client).await;
            Err(err)
        }
    }
}

async fn run_query(
    client: &Client<ArrowFormat>,
    endpoint: &Endpoint,
    sql: &str,
    qid: Option<uuid::Uuid>,
) -> Result<Vec<RecordBatch>, Error> {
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

    #[tokio::test]
    async fn pool_starts_empty_and_clears_cleanly() {
        let pool = ClientPool::new();
        assert!(pool.slot.lock().await.is_none());
        pool.clear().await;
        assert!(pool.slot.lock().await.is_none());
    }
}
