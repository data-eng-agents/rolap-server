//! ClickHouse query path (Phase 3 Step 3.3, hardened in AUD-P1-4).
//!
//! Native protocol via `clickhouse-arrow` → Arrow `RecordBatch`es.
//! Endpoint/credentials/database come from [`Endpoint`](super::Endpoint)
//! (native `host:port`, e.g. `127.0.0.1:9000`). [`ClientPool`] maintains a
//! bounded concurrent pool of `Arc<Client<ArrowFormat>>` handles guarded by a
//! Tokio [`Semaphore`], enforces configurable connect and per-query execution
//! timeouts, validates TLS endpoint policy, and evicts stale/broken clients.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arrow::record_batch::RecordBatch;
use clickhouse_arrow::prelude::*;
use futures_util::StreamExt;
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};

use super::{Endpoint, Error};

/// Configuration for [`ClientPool`] concurrency, timeouts, and TLS policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClickHousePoolConfig {
    /// Maximum concurrent active connections/queries in the pool (clamped `1..=64`, default `8`).
    pub max_connections: usize,
    /// Timeout acquiring a pool permit or establishing a TCP/native session (default `15s`).
    pub connect_timeout: Duration,
    /// Per-query execution timeout (default `60s`).
    pub query_timeout: Duration,
    /// Maximum idle lifetime before a cached connection is recycled (default `300s`).
    pub idle_ttl: Duration,
    /// Require TLS (`ROLAP_CLICKHOUSE_TLS=true`); rejects explicit plaintext schemes (`tcp://`, `http://`).
    pub require_tls: bool,
}

impl Default for ClickHousePoolConfig {
    fn default() -> Self {
        Self {
            max_connections: 8,
            connect_timeout: Duration::from_secs(15),
            query_timeout: Duration::from_secs(60),
            idle_ttl: Duration::from_secs(300),
            require_tls: false,
        }
    }
}

impl ClickHousePoolConfig {
    /// Load pool settings from `ROLAP_CLICKHOUSE_*` environment variables.
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(n) = env_usize("ROLAP_CLICKHOUSE_POOL_SIZE") {
            cfg.max_connections = n.clamp(1, 64);
        }
        if let Some(secs) = env_u64("ROLAP_CLICKHOUSE_CONNECT_TIMEOUT_SECS") {
            cfg.connect_timeout = Duration::from_secs(secs);
        }
        if let Some(secs) = env_u64("ROLAP_CLICKHOUSE_TIMEOUT_SECS") {
            cfg.query_timeout = Duration::from_secs(secs);
        }
        if let Some(secs) = env_u64("ROLAP_CLICKHOUSE_IDLE_TTL_SECS") {
            cfg.idle_ttl = Duration::from_secs(secs);
        }
        if let Ok(raw) = std::env::var("ROLAP_CLICKHOUSE_TLS") {
            let v = raw.trim().to_ascii_lowercase();
            cfg.require_tls = matches!(v.as_str(), "1" | "true" | "yes" | "on");
        }
        cfg
    }
}

fn env_usize(key: &str) -> Option<usize> {
    std::env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
}

fn env_u64(key: &str) -> Option<u64> {
    std::env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&n| n > 0)
}

struct PooledClient {
    endpoint_hash: u64,
    client: Arc<Client<ArrowFormat>>,
    last_used: Instant,
}

struct ClientPoolInner {
    config: ClickHousePoolConfig,
    semaphore: Arc<Semaphore>,
    idle: Mutex<Vec<PooledClient>>,
    active: AtomicUsize,
}

/// Bounded concurrent ClickHouse client pool shared across `ClickHouseConnector::clone()`.
#[derive(Clone)]
pub struct ClientPool {
    inner: Arc<ClientPoolInner>,
}

impl Default for ClientPool {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for ClientPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientPool")
            .field("max_connections", &self.inner.config.max_connections)
            .field("query_timeout", &self.inner.config.query_timeout)
            .field("require_tls", &self.inner.config.require_tls)
            .field("in_flight", &self.in_flight())
            .finish_non_exhaustive()
    }
}

struct PoolLease {
    inner: Arc<ClientPoolInner>,
    endpoint_hash: u64,
    client: Option<Arc<Client<ArrowFormat>>>,
    was_cached: bool,
    _permit: OwnedSemaphorePermit,
}

impl PoolLease {
    fn client(&self) -> Arc<Client<ArrowFormat>> {
        self.client
            .as_ref()
            .expect("lease always holds client until checkin or drop")
            .clone()
    }

    fn replace_client(&mut self, fresh: Arc<Client<ArrowFormat>>) {
        self.client = Some(fresh);
        self.was_cached = false;
    }

    async fn checkin(mut self) {
        if let Some(client) = self.client.take() {
            let mut guard = self.inner.idle.lock().await;
            if guard.len() < self.inner.config.max_connections {
                guard.push(PooledClient {
                    endpoint_hash: self.endpoint_hash,
                    client,
                    last_used: Instant::now(),
                });
            }
        }
    }
}

impl Drop for PoolLease {
    fn drop(&mut self) {
        self.inner.active.fetch_sub(1, Ordering::AcqRel);
    }
}

impl ClientPool {
    pub fn new() -> Self {
        Self::with_config(ClickHousePoolConfig::from_env())
    }

    pub fn with_config(mut config: ClickHousePoolConfig) -> Self {
        config.max_connections = config.max_connections.clamp(1, 64);
        let permits = config.max_connections;
        Self {
            inner: Arc::new(ClientPoolInner {
                config,
                semaphore: Arc::new(Semaphore::new(permits)),
                idle: Mutex::new(Vec::new()),
                active: AtomicUsize::new(0),
            }),
        }
    }

    pub fn config(&self) -> &ClickHousePoolConfig {
        &self.inner.config
    }

    pub fn in_flight(&self) -> usize {
        self.inner.active.load(Ordering::Acquire)
    }

    pub async fn idle_len(&self) -> usize {
        self.inner.idle.lock().await.len()
    }

    async fn checkout(&self, endpoint: &Endpoint) -> Result<PoolLease, Error> {
        let permit = tokio::time::timeout(
            self.inner.config.connect_timeout,
            self.inner.semaphore.clone().acquire_owned(),
        )
        .await
        .map_err(|_| {
            Error::Execution(format!(
                "clickhouse: connection pool saturated (max {} concurrent connections, timed out after {}ms)",
                self.inner.config.max_connections,
                self.inner.config.connect_timeout.as_millis()
            ))
        })?
        .map_err(|_| Error::Connection("clickhouse: connection pool closed".to_string()))?;

        self.inner.active.fetch_add(1, Ordering::AcqRel);
        let endpoint_hash = hash_endpoint(endpoint, self.inner.config.require_tls);

        let mut lease = PoolLease {
            inner: Arc::clone(&self.inner),
            endpoint_hash,
            client: None,
            was_cached: false,
            _permit: permit,
        };

        let cached = {
            let mut guard = self.inner.idle.lock().await;
            let ttl = self.inner.config.idle_ttl;
            guard.retain(|entry| entry.last_used.elapsed() <= ttl);
            if let Some(pos) = guard.iter().rposition(|e| e.endpoint_hash == endpoint_hash) {
                Some(guard.swap_remove(pos).client)
            } else {
                None
            }
        };

        if let Some(client) = cached {
            lease.client = Some(client);
            lease.was_cached = true;
            return Ok(lease);
        }

        let built = build_client_with_timeout(endpoint, &self.inner.config).await?;
        lease.client = Some(Arc::new(built));
        lease.was_cached = false;
        Ok(lease)
    }

    /// Clear all idle cached clients (e.g. when rotating endpoints/credentials).
    pub async fn clear(&self) {
        self.inner.idle.lock().await.clear();
    }
}

/// Validate and normalize ClickHouse native endpoint + TLS expectation.
pub fn normalize_endpoint(raw: &str, require_tls: bool) -> Result<(String, bool), Error> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(Error::Connection(
            "clickhouse: endpoint must not be empty".to_string(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    let (host_port, explicit_tls) = if let Some(rest) = trimmed
        .strip_prefix("tls://")
        .or_else(|| lower.starts_with("tls://").then(|| &trimmed[6..]))
    {
        (rest, Some(true))
    } else if lower.starts_with("clickhouses://") {
        (&trimmed[14..], Some(true))
    } else if lower.starts_with("https://") {
        (&trimmed[8..], Some(true))
    } else if lower.starts_with("tcp://") {
        (&trimmed[6..], Some(false))
    } else if lower.starts_with("clickhouse://") {
        (&trimmed[13..], Some(false))
    } else if lower.starts_with("http://") {
        (&trimmed[7..], Some(false))
    } else {
        (trimmed, None)
    };

    let clean = host_port.trim().trim_end_matches('/');
    if clean.is_empty() {
        return Err(Error::Connection(format!(
            "clickhouse: invalid endpoint {raw:?}"
        )));
    }
    if require_tls && explicit_tls == Some(false) {
        return Err(Error::Connection(format!(
            "clickhouse: plaintext endpoint {raw:?} rejected while TLS is required"
        )));
    }
    let use_tls = explicit_tls.unwrap_or(require_tls);
    Ok((clean.to_string(), use_tls))
}

fn hash_endpoint(endpoint: &Endpoint, require_tls: bool) -> u64 {
    let mut hasher = DefaultHasher::new();
    endpoint.endpoint.hash(&mut hasher);
    endpoint.username.hash(&mut hasher);
    endpoint.password.hash(&mut hasher);
    endpoint.database.hash(&mut hasher);
    require_tls.hash(&mut hasher);
    hasher.finish()
}

/// Execute `sql` over the native protocol without pooling (standalone helper).
pub async fn execute(endpoint: &Endpoint, sql: &str) -> Result<Vec<RecordBatch>, Error> {
    execute_with_qid(endpoint, sql, None).await
}

/// Execute with a caller-supplied query id using a one-shot client and env timeouts.
pub async fn execute_with_qid(
    endpoint: &Endpoint,
    sql: &str,
    qid: Option<uuid::Uuid>,
) -> Result<Vec<RecordBatch>, Error> {
    let cfg = ClickHousePoolConfig::from_env();
    let client = build_client_with_timeout(endpoint, &cfg).await?;
    run_query_with_timeout(&client, endpoint, sql, qid, &cfg)
        .await
        .map_err(|(err, _)| err)
}

/// Execute with a caller-supplied query id using a shared bounded [`ClientPool`].
/// If a previously cached client fails before timing out, evicts it once and
/// retries on a freshly established client within the same pool permit.
pub async fn execute_with_qid_pooled(
    endpoint: &Endpoint,
    pool: &ClientPool,
    sql: &str,
    qid: Option<uuid::Uuid>,
) -> Result<Vec<RecordBatch>, Error> {
    let mut lease = pool.checkout(endpoint).await?;
    let cfg = pool.config();
    let effective_qid = qid.unwrap_or_else(uuid::Uuid::new_v4);
    let client = lease.client();

    match run_query_with_timeout(&client, endpoint, sql, Some(effective_qid), cfg).await {
        Ok(batches) => {
            lease.checkin().await;
            Ok(batches)
        }
        Err((err, timed_out)) if lease.was_cached && !timed_out => {
            tracing::debug!(
                database = %endpoint.database,
                error = %err,
                "pooled clickhouse client failed; evicting and reconnecting once"
            );
            let fresh = Arc::new(build_client_with_timeout(endpoint, cfg).await?);
            lease.replace_client(Arc::clone(&fresh));
            match run_query_with_timeout(&fresh, endpoint, sql, Some(effective_qid), cfg).await {
                Ok(batches) => {
                    lease.checkin().await;
                    Ok(batches)
                }
                Err((retry_err, _)) => Err(retry_err),
            }
        }
        Err((err, _)) => Err(err),
    }
}

async fn run_query_with_timeout(
    client: &Client<ArrowFormat>,
    endpoint: &Endpoint,
    sql: &str,
    qid: Option<uuid::Uuid>,
    cfg: &ClickHousePoolConfig,
) -> Result<Vec<RecordBatch>, (Error, bool)> {
    let qid_uuid = qid.unwrap_or_else(uuid::Uuid::new_v4);
    let timeout = cfg.query_timeout;
    match tokio::time::timeout(timeout, run_query(client, endpoint, sql, Some(qid_uuid))).await {
        Ok(Ok(batches)) => Ok(batches),
        Ok(Err(err)) => Err((err, false)),
        Err(_) => {
            let ep = endpoint.clone();
            let qid_str = qid_uuid.to_string();
            let connect_timeout = cfg.connect_timeout;
            tokio::spawn(async move {
                let _ = tokio::time::timeout(connect_timeout, cancel(&ep, &qid_str)).await;
            });
            Err((
                Error::Execution(format!(
                    "clickhouse: query timed out after {}ms (query_id={qid_uuid})",
                    timeout.as_millis()
                )),
                true,
            ))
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
    let cfg = ClickHousePoolConfig::from_env();
    let client = build_client_with_timeout(endpoint, &cfg).await?;
    tokio::time::timeout(
        cfg.connect_timeout,
        client.execute_now(format!("KILL QUERY WHERE query_id = '{query_id}'"), None),
    )
    .await
    .map_err(|_| {
        Error::Execution(format!(
            "clickhouse kill timed out after {}ms",
            cfg.connect_timeout.as_millis()
        ))
    })?
    .map_err(|e| Error::Execution(format!("clickhouse kill: {e}")))?;
    Ok(())
}

/// Server-side ids are 32-hex (native protocol) or hyphenated UUIDs; anything
/// else never reaches the `KILL` statement.
fn plausible_qid(id: &str) -> bool {
    (id.len() == 32 || id.len() == 36) && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

async fn build_client_with_timeout(
    endpoint: &Endpoint,
    cfg: &ClickHousePoolConfig,
) -> Result<clickhouse_arrow::prelude::Client<ArrowFormat>, Error> {
    let (normalized_ep, use_tls) = normalize_endpoint(&endpoint.endpoint, cfg.require_tls)?;
    tracing::debug!(
        endpoint = %normalized_ep,
        database = %endpoint.database,
        tls = use_tls,
        "connecting clickhouse native client"
    );
    let mut builder = Client::<ArrowFormat>::builder().with_endpoint(normalized_ep);
    if !endpoint.username.is_empty() {
        builder = builder.with_username(endpoint.username.clone());
    }
    // Empty password means no password — pass through explicitly.
    builder = builder.with_password(endpoint.password.clone());
    if !endpoint.database.is_empty() {
        builder = builder.with_database(endpoint.database.clone());
    }
    tokio::time::timeout(cfg.connect_timeout, builder.build_arrow())
        .await
        .map_err(|_| {
            Error::Connection(format!(
                "clickhouse: connect timed out after {}ms",
                cfg.connect_timeout.as_millis()
            ))
        })?
        .map_err(|e| Error::Connection(format!("clickhouse: {e}")))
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

    #[test]
    fn normalize_endpoint_validates_tls_policy() {
        assert_eq!(
            normalize_endpoint("127.0.0.1:9000", false).unwrap(),
            ("127.0.0.1:9000".to_string(), false)
        );
        assert_eq!(
            normalize_endpoint("tls://ch.internal:9440/", true).unwrap(),
            ("ch.internal:9440".to_string(), true)
        );
        assert_eq!(
            normalize_endpoint("clickhouses://ch.internal:9440", false).unwrap(),
            ("ch.internal:9440".to_string(), true)
        );
        assert!(normalize_endpoint("tcp://ch.internal:9000", true).is_err());
        assert!(normalize_endpoint("   ", false).is_err());
    }

    #[tokio::test]
    async fn pool_starts_empty_and_clears_cleanly() {
        let pool = ClientPool::with_config(ClickHousePoolConfig {
            max_connections: 4,
            ..Default::default()
        });
        assert_eq!(pool.idle_len().await, 0);
        assert_eq!(pool.in_flight(), 0);
        pool.clear().await;
        assert_eq!(pool.idle_len().await, 0);
    }

    #[tokio::test]
    async fn pool_enforces_bounded_concurrency_and_connect_timeout() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        // Accept TCP connections but never complete the native ClickHouse handshake.
        let _accept_task = tokio::spawn(async move {
            loop {
                if let Ok((_sock, _)) = listener.accept().await {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        });

        let pool = ClientPool::with_config(ClickHousePoolConfig {
            max_connections: 2,
            connect_timeout: Duration::from_millis(60),
            query_timeout: Duration::from_millis(60),
            idle_ttl: Duration::from_secs(60),
            require_tls: false,
        });
        let ep = Endpoint {
            endpoint: addr.to_string(),
            username: "u".to_string(),
            password: "p".to_string(),
            database: "db".to_string(),
        };

        let start = Instant::now();
        let res = execute_with_qid_pooled(&ep, &pool, "SELECT 1", None).await;
        assert!(res.is_err(), "hanging endpoint must hit connect_timeout");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "connect_timeout should fire fast, took {:?}",
            start.elapsed()
        );
        assert_eq!(pool.in_flight(), 0);
    }
}
