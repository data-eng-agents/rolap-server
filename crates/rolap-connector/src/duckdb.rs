//! DuckDB v2 query, Lakehouse & federation pool (ADR-0016, P1).
//!
//! Executes embedded DuckDB queries via ADBC (`duckdb_adbc_init` entrypoint,
//! resolved via `ROLAP_DUCKDB_DRIVER` or `adbc_driver_manager`), replacing the
//! legacy global `DUCKDB_LOCK` execution bottleneck with a bounded per-connector
//! [`DuckDbPool`] of warm worker threads.
//!
//! Each worker thread owns its own ADBC `Connection` locally (guaranteeing
//! `Send + Sync` safety across Tokio async tasks regardless of FFI handle
//! thread-affinity), applies DuckDB v2 resource bounds (`memory_limit`,
//! `threads`, `temp_directory`, `extension_directory`) and Lakehouse
//! extensions (`iceberg`, `delta`, `httpfs`, `parquet`, `ducklake`) once at
//! session creation, and executes statements concurrently.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use adbc_core::options::{AdbcVersion, OptionDatabase, OptionValue};
use adbc_core::{Connection, Database, Driver, Statement, LOAD_FLAG_DEFAULT};
use adbc_driver_manager::ManagedDriver;
use arrow::record_batch::RecordBatch;
use tokio::sync::{oneshot, Notify, Semaphore};

use super::{Endpoint, Error};

/// Guards only dynamic-library driver loading (`ManagedDriver::load_from_name`),
/// never query execution — so concurrent queries run in parallel across workers.
static DRIVER_LOAD_LOCK: Mutex<()> = Mutex::new(());

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// DuckDB v2 engine, Lakehouse extension, and resource-guardrail configuration.
#[derive(Clone, PartialEq, Eq)]
pub struct DuckDbConfig {
    /// Maximum DuckDB buffer pool memory (e.g. `"4GB"`, `"512MB"`).
    pub memory_limit: Option<String>,
    /// Worker threads inside DuckDB per connection (`SET threads = N`).
    pub threads: Option<usize>,
    /// Spill directory for out-of-core sorts/joins (`SET temp_directory = '...'`).
    pub temp_directory: Option<String>,
    /// Offline/air-gapped extension directory (`SET extension_directory = '...'`).
    pub extension_directory: Option<String>,
    /// Extensions to `LOAD` at connection warmup (e.g. `iceberg`, `delta`, `httpfs`, `parquet`, `ducklake`).
    pub extensions: Vec<String>,
    /// Optional `CREATE [OR REPLACE] SECRET ...` statements executed before `ATTACH`.
    /// Omitted/redacted in `Debug` output so resolved S3/OAuth credentials never enter logs.
    pub secret_statements: Vec<String>,
    /// Optional `ATTACH ...` statements for external Lakehouse catalogs.
    pub attach_statements: Vec<String>,
    /// Number of warm worker connections in [`DuckDbPool`] (default 4).
    pub pool_size: usize,
    /// Maximum queued + executing queries permitted before backpressure timeout (default 8).
    pub max_queued: usize,
    /// Timeout waiting for a worker/queue permit (default 15s).
    pub acquire_timeout: Duration,
    /// Per-query execution timeout (default 60s).
    pub query_timeout: Duration,
}

impl std::fmt::Debug for DuckDbConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DuckDbConfig")
            .field("memory_limit", &self.memory_limit)
            .field("threads", &self.threads)
            .field("temp_directory", &self.temp_directory)
            .field("extension_directory", &self.extension_directory)
            .field("extensions", &self.extensions)
            .field(
                "secret_statements",
                &format!("[{} redacted statement(s)]", self.secret_statements.len()),
            )
            .field("attach_statements", &self.attach_statements)
            .field("pool_size", &self.pool_size)
            .field("max_queued", &self.max_queued)
            .field("acquire_timeout", &self.acquire_timeout)
            .field("query_timeout", &self.query_timeout)
            .finish()
    }
}

impl Default for DuckDbConfig {
    fn default() -> Self {
        Self {
            memory_limit: None,
            threads: None,
            temp_directory: None,
            extension_directory: None,
            extensions: Vec::new(),
            secret_statements: Vec::new(),
            attach_statements: Vec::new(),
            pool_size: 4,
            max_queued: 8,
            acquire_timeout: Duration::from_secs(15),
            query_timeout: Duration::from_secs(60),
        }
    }
}

impl DuckDbConfig {
    /// Build configuration from `ROLAP_DUCKDB_*` environment variables.
    pub fn from_env() -> Self {
        let env_non_empty = |k: &str| {
            std::env::var(k)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let extensions = env_non_empty("ROLAP_DUCKDB_EXTENSIONS")
            .map(|raw| {
                raw.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let pool_size = env_non_empty("ROLAP_DUCKDB_POOL_SIZE")
            .and_then(|v| v.parse::<usize>().ok())
            .map(|n| n.clamp(1, 32))
            .unwrap_or(4);
        let max_queued = env_non_empty("ROLAP_DUCKDB_MAX_QUEUE")
            .and_then(|v| v.parse::<usize>().ok())
            .map(|n| n.clamp(pool_size, 256))
            .unwrap_or((pool_size * 2).max(4));
        let threads = env_non_empty("ROLAP_DUCKDB_THREADS")
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n > 0);
        let acquire_timeout = env_non_empty("ROLAP_DUCKDB_ACQUIRE_TIMEOUT_SECS")
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&s| s > 0)
            .map(Duration::from_secs)
            .unwrap_or_else(|| Duration::from_secs(15));
        let query_timeout = env_non_empty("ROLAP_DUCKDB_TIMEOUT_SECS")
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&s| s > 0)
            .map(Duration::from_secs)
            .unwrap_or_else(|| Duration::from_secs(60));
        Self {
            memory_limit: env_non_empty("ROLAP_DUCKDB_MEMORY_LIMIT"),
            threads,
            temp_directory: env_non_empty("ROLAP_DUCKDB_TEMP_DIR"),
            extension_directory: env_non_empty("ROLAP_DUCKDB_EXTENSION_DIR"),
            extensions,
            secret_statements: Vec::new(),
            attach_statements: Vec::new(),
            pool_size,
            max_queued,
            acquire_timeout,
            query_timeout,
        }
    }

    fn fingerprint(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.memory_limit.hash(&mut h);
        self.threads.hash(&mut h);
        self.temp_directory.hash(&mut h);
        self.extension_directory.hash(&mut h);
        self.extensions.hash(&mut h);
        self.secret_statements.hash(&mut h);
        self.attach_statements.hash(&mut h);
        h.finish()
    }
}

struct ActiveQuerySignal {
    cancelled: AtomicBool,
    notify: Arc<Notify>,
}

impl ActiveQuerySignal {
    fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            notify: Arc::new(Notify::new()),
        }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

struct PoolJob {
    path: String,
    driver_spec: String,
    entrypoints: Vec<Option<Vec<u8>>>,
    config: DuckDbConfig,
    sql: String,
    signal: Arc<ActiveQuerySignal>,
    reply: oneshot::Sender<Result<Vec<RecordBatch>, Error>>,
}

struct WorkersShared {
    queue: Mutex<VecDeque<PoolJob>>,
    cvar: Condvar,
    shutdown: AtomicBool,
    active: Mutex<HashMap<String, Arc<ActiveQuerySignal>>>,
}

struct PoolInner {
    workers: Arc<WorkersShared>,
    permits: Arc<Semaphore>,
    config: DuckDbConfig,
    worker_count: usize,
}

impl Drop for PoolInner {
    fn drop(&mut self) {
        self.workers.shutdown.store(true, Ordering::Release);
        self.workers.cvar.notify_all();
    }
}

struct ActiveQueryGuard {
    workers: Arc<WorkersShared>,
    qid: Option<String>,
}

impl Drop for ActiveQueryGuard {
    fn drop(&mut self) {
        if let Some(id) = self.qid.take() {
            lock_unpoisoned(&self.workers.active).remove(&id);
        }
    }
}

/// Concurrent worker-thread pool for DuckDB ADBC connections with bounded
/// backpressure, shared idle-worker dispatch, per-query timeouts, and active
/// query cancellation.
///
/// Each worker thread holds a warm `ManagedConnection` for the current
/// `(path, driver_spec, config)` tuple and pulls the next queued query as soon
/// as it becomes idle, avoiding both global `DUCKDB_LOCK` serialization and
/// round-robin head-of-line blocking while guaranteeing `!Send` FFI safety.
#[derive(Clone)]
pub struct DuckDbPool {
    inner: Arc<PoolInner>,
}

impl std::fmt::Debug for DuckDbPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DuckDbPool")
            .field("workers", &self.inner.worker_count)
            .field("max_queued", &self.inner.config.max_queued)
            .field("query_timeout", &self.inner.config.query_timeout)
            .field("config", &self.inner.config)
            .finish()
    }
}

impl DuckDbPool {
    pub fn new(config: DuckDbConfig) -> Self {
        let count = config.pool_size.clamp(1, 32);
        let max_queued = config.max_queued.max(count).clamp(1, 256);
        let workers = Arc::new(WorkersShared {
            queue: Mutex::new(VecDeque::new()),
            cvar: Condvar::new(),
            shutdown: AtomicBool::new(false),
            active: Mutex::new(HashMap::new()),
        });
        for idx in 0..count {
            let shared = Arc::clone(&workers);
            let _ = std::thread::Builder::new()
                .name(format!("rolap-duckdb-worker-{idx}"))
                .spawn(move || worker_loop(shared));
        }
        Self {
            inner: Arc::new(PoolInner {
                workers,
                permits: Arc::new(Semaphore::new(max_queued)),
                config,
                worker_count: count,
            }),
        }
    }

    pub fn config(&self) -> &DuckDbConfig {
        &self.inner.config
    }

    pub fn active_count(&self) -> usize {
        lock_unpoisoned(&self.inner.workers.active).len()
    }

    pub async fn execute(&self, endpoint: &Endpoint, sql: &str) -> Result<Vec<RecordBatch>, Error> {
        self.execute_with_id(endpoint, sql, None).await
    }

    pub async fn execute_with_id(
        &self,
        endpoint: &Endpoint,
        sql: &str,
        query_id: Option<&str>,
    ) -> Result<Vec<RecordBatch>, Error> {
        let path = resolve_db_path(&endpoint.endpoint)?;
        let driver_spec = resolve_driver_spec();
        let entrypoints = resolve_entrypoints();
        let signal = Arc::new(ActiveQuerySignal::new());

        let tracked_id = match query_id {
            Some(raw) => {
                let clean = raw.trim();
                if clean.is_empty() {
                    return Err(Error::Execution(
                        "duckdb: query_id must not be empty".to_string(),
                    ));
                }
                let mut active = lock_unpoisoned(&self.inner.workers.active);
                if active.contains_key(clean) {
                    return Err(Error::Execution(format!(
                        "duckdb: duplicate active query_id {clean:?}"
                    )));
                }
                active.insert(clean.to_string(), Arc::clone(&signal));
                Some(clean.to_string())
            }
            None => None,
        };
        let _active_guard = ActiveQueryGuard {
            workers: Arc::clone(&self.inner.workers),
            qid: tracked_id.clone(),
        };

        let acquire_timeout = self.inner.config.acquire_timeout;
        let _permit = tokio::select! {
            _ = signal.notify.notified() => {
                signal.cancel();
                return Err(Error::Execution("duckdb: query cancelled".to_string()));
            }
            res = tokio::time::timeout(acquire_timeout, self.inner.permits.clone().acquire_owned()) => {
                match res {
                    Ok(Ok(p)) => p,
                    Ok(Err(_)) => return Err(Error::Execution("duckdb pool closed".to_string())),
                    Err(_) => {
                        return Err(Error::Execution(format!(
                            "duckdb: queue saturated (timed out waiting for worker after {}ms)",
                            acquire_timeout.as_millis()
                        )));
                    }
                }
            }
        };

        if signal.is_cancelled() {
            return Err(Error::Execution("duckdb: query cancelled".to_string()));
        }

        let (reply_tx, reply_rx) = oneshot::channel();
        let job = PoolJob {
            path,
            driver_spec,
            entrypoints,
            config: self.inner.config.clone(),
            sql: sql.to_string(),
            signal: Arc::clone(&signal),
            reply: reply_tx,
        };
        {
            let mut q = lock_unpoisoned(&self.inner.workers.queue);
            q.push_back(job);
        }
        self.inner.workers.cvar.notify_one();

        let query_timeout = self.inner.config.query_timeout;
        tokio::select! {
            res = reply_rx => {
                res.map_err(|_| Error::Execution("duckdb worker dropped response".to_string()))?
            }
            _ = signal.notify.notified() => {
                signal.cancel();
                Err(Error::Execution("duckdb: query cancelled".to_string()))
            }
            _ = tokio::time::sleep(query_timeout) => {
                signal.cancel();
                Err(Error::Execution(format!(
                    "duckdb: query timed out after {}ms",
                    query_timeout.as_millis()
                )))
            }
        }
    }

    /// Cancel a queued or executing DuckDB query tracked in this pool.
    /// Fails closed when no active query matches `query_id`.
    pub async fn cancel(&self, query_id: &str) -> Result<(), Error> {
        let clean = query_id.trim();
        if clean.is_empty() {
            return Err(Error::Execution(
                "duckdb: refusing to cancel empty query id".to_string(),
            ));
        }
        let maybe_signal = {
            let guard = lock_unpoisoned(&self.inner.workers.active);
            guard.get(clean).cloned()
        };
        match maybe_signal {
            Some(sig) => {
                sig.cancel();
                Ok(())
            }
            None => Err(Error::Execution(format!(
                "duckdb: no active query with id {clean:?}"
            ))),
        }
    }
}

/// Standalone helper: executes `sql` against the DuckDB file at `endpoint.endpoint`
/// without holding a global execution lock.
pub async fn execute(endpoint: &Endpoint, sql: &str) -> Result<Vec<RecordBatch>, Error> {
    let path = resolve_db_path(&endpoint.endpoint)?;
    let driver_spec = resolve_driver_spec();
    let entrypoints = resolve_entrypoints();
    let config = DuckDbConfig::from_env();
    let query_timeout = config.query_timeout;
    let sql = sql.to_string();
    let handle = tokio::task::spawn_blocking(move || {
        let mut session = open_session(&path, &driver_spec, &entrypoints, &config)?;
        run_statement(&mut session.conn, &sql)
    });
    tokio::time::timeout(query_timeout, handle)
        .await
        .map_err(|_| {
            Error::Execution(format!(
                "duckdb: query timed out after {}ms",
                query_timeout.as_millis()
            ))
        })?
        .map_err(|e| Error::Execution(format!("duckdb task: {e}")))?
}

/// Standalone cancel helper when invoked without a [`DuckDbPool`].
/// Pooled callers should route cancellation through [`DuckDbPool::cancel`].
pub async fn cancel(_query_id: &str) -> Result<(), Error> {
    Err(Error::NotImplemented(
        "duckdb standalone cancel requires a DuckDbPool",
    ))
}

/// Build validated DuckDB v2 resource-bound and Lakehouse extension statements.
pub fn build_preamble_statements(config: &DuckDbConfig) -> Result<Vec<String>, Error> {
    let mut stmts = Vec::new();
    if let Some(mem) = &config.memory_limit {
        let clean = sanitize_single_quoted_value("memory_limit", mem)?;
        stmts.push(format!("SET memory_limit = '{clean}'"));
    }
    if let Some(threads) = config.threads {
        if threads == 0 {
            return Err(Error::Connection("duckdb threads must be > 0".to_string()));
        }
        stmts.push(format!("SET threads = {threads}"));
    }
    if let Some(temp_dir) = &config.temp_directory {
        let clean = sanitize_single_quoted_value("temp_directory", temp_dir)?;
        stmts.push(format!("SET temp_directory = '{clean}'"));
    }
    if let Some(ext_dir) = &config.extension_directory {
        let clean = sanitize_single_quoted_value("extension_directory", ext_dir)?;
        stmts.push(format!("SET extension_directory = '{clean}'"));
    }
    for ext in &config.extensions {
        let clean = sanitize_extension_name(ext)?;
        stmts.push(format!("LOAD {clean}"));
    }
    for secret in &config.secret_statements {
        let trimmed = secret.trim();
        if !trimmed.is_empty() {
            let upper = trimmed.to_ascii_uppercase();
            if !upper.starts_with("CREATE SECRET ")
                && !upper.starts_with("CREATE OR REPLACE SECRET ")
            {
                return Err(Error::Connection(
                    "duckdb secret_statements entries must begin with CREATE [OR REPLACE] SECRET"
                        .to_string(),
                ));
            }
            stmts.push(trimmed.trim_end_matches(';').to_string());
        }
    }
    for attach in &config.attach_statements {
        let trimmed = attach.trim();
        if !trimmed.is_empty() {
            if !trimmed.to_ascii_uppercase().starts_with("ATTACH ") {
                return Err(Error::Connection(
                    "duckdb attach_statements entries must begin with ATTACH".to_string(),
                ));
            }
            stmts.push(trimmed.trim_end_matches(';').to_string());
        }
    }
    Ok(stmts)
}

fn sanitize_single_quoted_value(field: &str, val: &str) -> Result<String, Error> {
    let trimmed = val.trim();
    if trimmed.is_empty() || trimmed.contains('\'') || trimmed.contains(';') || trimmed.contains('\n')
    {
        return Err(Error::Connection(format!(
            "duckdb: invalid {field} value {val:?}"
        )));
    }
    Ok(trimmed.to_string())
}

fn escape_sql_literal(field: &str, val: &str) -> Result<String, Error> {
    if val.contains('\0') || val.contains('\n') || val.contains('\r') {
        return Err(Error::Connection(format!(
            "duckdb: control characters rejected in {field}"
        )));
    }
    Ok(val.replace('\'', "''"))
}

fn sanitize_extension_name(ext: &str) -> Result<String, Error> {
    let trimmed = ext.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(Error::Connection(format!(
            "duckdb: invalid extension name {ext:?}"
        )));
    }
    Ok(trimmed.to_string())
}

/// Build a [`DuckDbConfig`] wired for Apache Iceberg REST (e.g. Apache Polaris)
/// with DuckDB v2 (`httpfs` + `iceberg`), optional S3/RustFS secrets, and
/// `ATTACH '<warehouse>' AS <alias> (TYPE iceberg, URI '<uri>', ...)`.
pub fn build_iceberg_rest_config(
    endpoint: &str,
    database: &str,
    username: &str,
    password: &str,
    options: &std::collections::BTreeMap<String, String>,
    resolve_env: impl Fn(&str) -> Option<String>,
) -> Result<DuckDbConfig, Error> {
    let mut cfg = DuckDbConfig::from_env();
    for ext in ["httpfs", "iceberg"] {
        if !cfg.extensions.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
            cfg.extensions.push(ext.to_string());
        }
    }

    let catalog_uri = options
        .get("catalog_uri")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| endpoint.trim())
        .trim_end_matches('/');
    if catalog_uri.is_empty() {
        return Err(Error::Connection(
            "iceberg_rest: catalog endpoint URI must not be empty".to_string(),
        ));
    }

    let warehouse = options
        .get("warehouse")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let db = database.trim();
            (!db.is_empty()).then_some(db)
        })
        .ok_or_else(|| {
            Error::Connection(
                "iceberg_rest: warehouse/catalog database name must not be empty".to_string(),
            )
        })?;

    let alias = options
        .get("catalog_alias")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("lake");
    let alias_clean = sanitize_extension_name(alias)?;

    let resolve_ref = |key_opt: Option<&String>, default_env: &str| -> Option<String> {
        let var_name = key_opt
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|r| r.strip_prefix("env:").unwrap_or(r).trim())
            .unwrap_or(default_env);
        resolve_env(var_name)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };

    // Optional S3 / RustFS storage secret when credentials are available in env.
    let s3_key = resolve_ref(options.get("s3_access_key_ref"), "ROLAP_S3_ACCESS_KEY_ID")
        .or_else(|| resolve_env("RUSTFS_ACCESS_KEY"));
    let s3_secret = resolve_ref(options.get("s3_secret_key_ref"), "ROLAP_S3_SECRET_ACCESS_KEY")
        .or_else(|| resolve_env("RUSTFS_SECRET_KEY"));
    if let (Some(ak), Some(sk)) = (s3_key, s3_secret) {
        let raw_s3_ep = options
            .get("s3_endpoint")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| resolve_env("ROLAP_S3_ENDPOINT"))
            .unwrap_or_else(|| "127.0.0.1:9005".to_string());
        let use_ssl = raw_s3_ep.starts_with("https://");
        let ep_host = raw_s3_ep
            .strip_prefix("https://")
            .or_else(|| raw_s3_ep.strip_prefix("http://"))
            .unwrap_or(&raw_s3_ep)
            .trim_end_matches('/');
        let region = options
            .get("s3_region")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| resolve_env("AWS_REGION"))
            .unwrap_or_else(|| "us-east-1".to_string());
        cfg.secret_statements.push(format!(
            "CREATE OR REPLACE SECRET rolap_{alias_clean}_s3 (TYPE s3, PROVIDER config, KEY_ID '{}', SECRET '{}', REGION '{}', ENDPOINT '{}', URL_STYLE 'path', USE_SSL {})",
            escape_sql_literal("s3_access_key", &ak)?,
            escape_sql_literal("s3_secret_key", &sk)?,
            escape_sql_literal("s3_region", &region)?,
            escape_sql_literal("s3_endpoint", ep_host)?,
            if use_ssl { "true" } else { "false" },
        ));
    }

    // Iceberg REST catalog auth (OAuth2 client_credentials, bearer token, or anonymous).
    let auth_type = options
        .get("auth_type")
        .map(String::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let user_trimmed = username.trim();
    let pass_trimmed = password.trim();
    let secret_name = format!("rolap_{alias_clean}_iceberg");
    let has_iceberg_secret = if auth_type.eq_ignore_ascii_case("bearer")
        || (user_trimmed.is_empty() && !pass_trimmed.is_empty())
    {
        if pass_trimmed.is_empty() {
            return Err(Error::Connection(
                "iceberg_rest: bearer auth_type requires a non-empty token".to_string(),
            ));
        }
        cfg.secret_statements.push(format!(
            "CREATE OR REPLACE SECRET {secret_name} (TYPE iceberg, TOKEN '{}')",
            escape_sql_literal("token", pass_trimmed)?,
        ));
        true
    } else if !user_trimmed.is_empty() && !pass_trimmed.is_empty() {
        let oauth_uri = options
            .get("oauth2_server_uri")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{catalog_uri}/v1/oauth/tokens"));
        let scope = options
            .get("oauth2_scope")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("PRINCIPAL_ROLE:ALL");
        cfg.secret_statements.push(format!(
            "CREATE OR REPLACE SECRET {secret_name} (TYPE iceberg, CLIENT_ID '{}', CLIENT_SECRET '{}', OAUTH2_SCOPE '{}', OAUTH2_SERVER_URI '{}')",
            escape_sql_literal("username", user_trimmed)?,
            escape_sql_literal("password", pass_trimmed)?,
            escape_sql_literal("oauth2_scope", scope)?,
            escape_sql_literal("oauth2_server_uri", &oauth_uri)?,
        ));
        true
    } else {
        false
    };

    let attach_stmt = if has_iceberg_secret {
        format!(
            "ATTACH '{}' AS {alias_clean} (TYPE iceberg, URI '{}', SECRET {secret_name})",
            escape_sql_literal("warehouse", warehouse)?,
            escape_sql_literal("catalog_uri", catalog_uri)?,
        )
    } else {
        format!(
            "ATTACH '{}' AS {alias_clean} (TYPE iceberg, URI '{}', AUTHORIZATION_TYPE 'none')",
            escape_sql_literal("warehouse", warehouse)?,
            escape_sql_literal("catalog_uri", catalog_uri)?,
        )
    };
    cfg.attach_statements.push(attach_stmt);
    Ok(cfg)
}

/// The DuckDB file path: absolute as given, else resolved against the
/// process working directory (same rule as the harness).
fn resolve_db_path(spec: &str) -> Result<String, Error> {
    if spec.trim().is_empty() {
        return Err(Error::Connection(
            "duckdb: database path must not be empty".to_string(),
        ));
    }
    if spec.trim().eq_ignore_ascii_case(":memory:") || spec.trim().eq_ignore_ascii_case("embedded")
    {
        return Ok(":memory:".to_string());
    }
    let p = PathBuf::from(spec);
    let abs = if p.is_absolute() {
        p
    } else {
        std::env::current_dir()
            .map_err(|e| Error::Connection(format!("duckdb: cannot resolve CWD: {e}")))?
            .join(p)
    };
    Ok(abs.to_string_lossy().to_string())
}

/// Driver library spec: `ROLAP_DUCKDB_DRIVER` when set (absolute or
/// CWD-relative path), else the `"duckdb"` manager lookup that works after
/// `dbc install duckdb`.
fn resolve_driver_spec() -> String {
    match std::env::var("ROLAP_DUCKDB_DRIVER") {
        Ok(spec) if spec != "duckdb" => {
            let p = PathBuf::from(&spec);
            if p.is_absolute() {
                spec
            } else {
                std::env::current_dir()
                    .map(|cwd| cwd.join(p).to_string_lossy().to_string())
                    .unwrap_or(spec)
            }
        }
        _ => "duckdb".to_string(),
    }
}

fn resolve_entrypoints() -> Vec<Option<Vec<u8>>> {
    match std::env::var("ROLAP_DUCKDB_ENTRYPOINT") {
        Ok(e) => vec![Some(e.into_bytes())],
        Err(_) => vec![Some(b"duckdb_adbc_init".to_vec()), None],
    }
}

type AdbcDatabase = <ManagedDriver as Driver>::DatabaseType;
type AdbcConnection = <AdbcDatabase as Database>::ConnectionType;

struct WorkerSession {
    key: (String, String, u64),
    // Keep driver & db alive for the lifetime of `conn`.
    _driver: ManagedDriver,
    _db: AdbcDatabase,
    conn: AdbcConnection,
}

fn next_job(shared: &WorkersShared) -> Option<PoolJob> {
    let mut guard = lock_unpoisoned(&shared.queue);
    loop {
        if let Some(job) = guard.pop_front() {
            return Some(job);
        }
        if shared.shutdown.load(Ordering::Acquire) {
            return None;
        }
        guard = shared.cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
    }
}

fn worker_loop(shared: Arc<WorkersShared>) {
    let mut cached: Option<WorkerSession> = None;
    while let Some(job) = next_job(&shared) {
        if job.signal.is_cancelled() {
            let _ = job
                .reply
                .send(Err(Error::Execution("duckdb: query cancelled".to_string())));
            continue;
        }
        let key = (
            job.path.clone(),
            job.driver_spec.clone(),
            job.config.fingerprint(),
        );
        let reuse = cached.as_ref().is_some_and(|s| s.key == key);
        if !reuse {
            cached = None;
            match open_session(&job.path, &job.driver_spec, &job.entrypoints, &job.config) {
                Ok(session) => cached = Some(session),
                Err(err) => {
                    let _ = job.reply.send(Err(err));
                    continue;
                }
            }
        }
        if job.signal.is_cancelled() {
            let _ = job
                .reply
                .send(Err(Error::Execution("duckdb: query cancelled".to_string())));
            continue;
        }
        let res = match cached.as_mut() {
            Some(session) => run_statement_cancellable(
                &mut session.conn,
                &job.sql,
                Some(&job.signal.cancelled),
            ),
            None => Err(Error::Connection("duckdb session unavailable".to_string())),
        };
        if res.is_err() {
            // Evict broken/cancelled/timed-out connection so next call cleanly re-opens.
            cached = None;
        }
        let _ = job.reply.send(res);
    }
}

fn open_session(
    path: &str,
    driver_spec: &str,
    entrypoints: &[Option<Vec<u8>>],
    config: &DuckDbConfig,
) -> Result<WorkerSession, Error> {
    let mut driver: Option<ManagedDriver> = None;
    let mut last_err = None;
    {
        let _load_guard = lock_unpoisoned(&DRIVER_LOAD_LOCK);
        for ep in entrypoints {
            match ManagedDriver::load_from_name(
                driver_spec,
                ep.as_deref(),
                AdbcVersion::default(),
                LOAD_FLAG_DEFAULT,
                None,
            ) {
                Ok(d) => {
                    driver = Some(d);
                    break;
                }
                Err(e) => last_err = Some(format!("{e:?}")),
            }
        }
    }
    let mut driver = driver.ok_or_else(|| {
        Error::Connection(format!(
            "duckdb: cannot load ADBC driver {driver_spec:?} (see AGENTS.md for the dbc install step): {}",
            last_err.unwrap_or_default()
        ))
    })?;

    let db = driver
        .new_database_with_opts([(OptionDatabase::Uri, OptionValue::String(path.to_string()))])
        .map_err(|e| Error::Connection(format!("duckdb open {path}: {e:?}")))?;
    let mut conn = db
        .new_connection()
        .map_err(|e| Error::Connection(format!("duckdb connect: {e:?}")))?;

    for preamble_sql in build_preamble_statements(config)? {
        run_statement(&mut conn, &preamble_sql)?;
    }

    Ok(WorkerSession {
        key: (
            path.to_string(),
            driver_spec.to_string(),
            config.fingerprint(),
        ),
        _driver: driver,
        _db: db,
        conn,
    })
}

fn run_statement(conn: &mut AdbcConnection, sql: &str) -> Result<Vec<RecordBatch>, Error> {
    run_statement_cancellable(conn, sql, None)
}

fn run_statement_cancellable(
    conn: &mut AdbcConnection,
    sql: &str,
    cancel_flag: Option<&AtomicBool>,
) -> Result<Vec<RecordBatch>, Error> {
    if cancel_flag.is_some_and(|f| f.load(Ordering::Acquire)) {
        return Err(Error::Execution("duckdb: query cancelled".to_string()));
    }
    let mut stmt = conn
        .new_statement()
        .map_err(|e| Error::Execution(format!("duckdb statement: {e:?}")))?;
    stmt.set_sql_query(sql)
        .map_err(|e| Error::Execution(format!("duckdb prepare: {e:?}")))?;
    let reader = stmt
        .execute()
        .map_err(|e| Error::Execution(format!("duckdb execute: {e:?}")))?;
    let mut batches = Vec::new();
    for batch_res in reader {
        if cancel_flag.is_some_and(|f| f.load(Ordering::Acquire)) {
            return Err(Error::Execution("duckdb: query cancelled".to_string()));
        }
        batches.push(batch_res.map_err(|e| Error::Execution(format!("duckdb batches: {e:?}")))?);
    }
    Ok(batches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_db_path_is_rejected() {
        assert!(resolve_db_path("").is_err());
        assert!(resolve_db_path("   ").is_err());
    }

    #[test]
    fn relative_db_path_resolves_against_cwd() {
        let resolved = resolve_db_path("sample.duckdb").unwrap();
        assert!(PathBuf::from(&resolved).is_absolute(), "{resolved}");
        assert!(resolved.ends_with("sample.duckdb"), "{resolved}");
        assert_eq!(resolve_db_path(":memory:").unwrap(), ":memory:");
        assert_eq!(resolve_db_path("embedded").unwrap(), ":memory:");
    }

    #[test]
    fn preamble_builds_resource_and_lakehouse_statements_safely() {
        let cfg = DuckDbConfig {
            memory_limit: Some("4GB".to_string()),
            threads: Some(4),
            temp_directory: Some("/tmp/duckdb_spill".to_string()),
            extension_directory: Some("/opt/duckdb_ext".to_string()),
            extensions: vec!["iceberg".to_string(), "httpfs".to_string(), "parquet".to_string()],
            secret_statements: vec![
                "CREATE OR REPLACE SECRET my_s3 (TYPE s3, KEY_ID 'ak', SECRET 'sk')".to_string(),
            ],
            attach_statements: vec![
                "ATTACH 's3://bucket/warehouse' AS lake (TYPE ICEBERG);".to_string(),
            ],
            pool_size: 2,
            ..Default::default()
        };
        let debug_text = format!("{cfg:?}");
        assert!(
            !debug_text.contains("sk") && debug_text.contains("redacted"),
            "DuckDbConfig Debug must redact secret_statements: {debug_text}"
        );
        let stmts = build_preamble_statements(&cfg).unwrap();
        assert_eq!(
            stmts,
            vec![
                "SET memory_limit = '4GB'",
                "SET threads = 4",
                "SET temp_directory = '/tmp/duckdb_spill'",
                "SET extension_directory = '/opt/duckdb_ext'",
                "LOAD iceberg",
                "LOAD httpfs",
                "LOAD parquet",
                "CREATE OR REPLACE SECRET my_s3 (TYPE s3, KEY_ID 'ak', SECRET 'sk')",
                "ATTACH 's3://bucket/warehouse' AS lake (TYPE ICEBERG)",
            ]
        );

        let bad_ext = DuckDbConfig {
            extensions: vec!["iceberg; DROP TABLE t".to_string()],
            ..Default::default()
        };
        assert!(build_preamble_statements(&bad_ext).is_err());

        let bad_attach = DuckDbConfig {
            attach_statements: vec!["DROP TABLE users".to_string()],
            ..Default::default()
        };
        assert!(build_preamble_statements(&bad_attach).is_err());

        let bad_secret = DuckDbConfig {
            secret_statements: vec!["DROP TABLE users".to_string()],
            ..Default::default()
        };
        assert!(build_preamble_statements(&bad_secret).is_err());
    }

    #[test]
    fn iceberg_rest_config_builds_secrets_before_attach_and_redacts_debug() {
        let mut opts = std::collections::BTreeMap::new();
        opts.insert("catalog_alias".to_string(), "lake".to_string());
        opts.insert("s3_endpoint".to_string(), "http://127.0.0.1:9005".to_string());
        opts.insert("s3_region".to_string(), "us-east-1".to_string());

        let cfg = build_iceberg_rest_config(
            "http://127.0.0.1:8181/api/catalog",
            "rustfs_catalog",
            "root",
            "polaris_super_secret",
            &opts,
            |k| match k {
                "ROLAP_S3_ACCESS_KEY_ID" => Some("dev_ak".to_string()),
                "ROLAP_S3_SECRET_ACCESS_KEY" => Some("dev_sk".to_string()),
                _ => None,
            },
        )
        .unwrap();

        assert!(cfg.extensions.iter().any(|e| e == "httpfs"));
        assert!(cfg.extensions.iter().any(|e| e == "iceberg"));
        let debug = format!("{cfg:?}");
        assert!(!debug.contains("polaris_super_secret"), "{debug}");
        assert!(!debug.contains("dev_sk"), "{debug}");

        let preamble = build_preamble_statements(&cfg).unwrap();
        let attach_idx = preamble
            .iter()
            .position(|s| s.starts_with("ATTACH 'rustfs_catalog' AS lake"))
            .expect("attach present");
        assert!(
            preamble[..attach_idx]
                .iter()
                .any(|s| s.contains("CREATE OR REPLACE SECRET rolap_lake_s3")
                    && s.contains("ENDPOINT '127.0.0.1:9005'")
                    && s.contains("USE_SSL false")),
            "{preamble:?}"
        );
        assert!(
            preamble[..attach_idx]
                .iter()
                .any(|s| s.contains("CREATE OR REPLACE SECRET rolap_lake_iceberg")
                    && s.contains("OAUTH2_SERVER_URI 'http://127.0.0.1:8181/api/catalog/v1/oauth/tokens'")),
            "{preamble:?}"
        );
    }

    #[test]
    fn bogus_driver_fails_closed() {
        // Save/restore: env is process-global and other tests run in parallel.
        let saved = std::env::var("ROLAP_DUCKDB_DRIVER").ok();
        std::env::set_var(
            "ROLAP_DUCKDB_DRIVER",
            "C:\\definitely-not-a-duckdb-driver-rolap-test.dll",
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = rt.block_on(execute(
            &Endpoint {
                endpoint: "dummy.duckdb".to_string(),
                username: String::new(),
                password: String::new(),
                database: String::new(),
            },
            "SELECT 1",
        ));
        match saved {
            Some(v) => std::env::set_var("ROLAP_DUCKDB_DRIVER", v),
            None => std::env::remove_var("ROLAP_DUCKDB_DRIVER"),
        }
        assert!(result.is_err(), "bogus driver must fail, not hang");
    }

    #[tokio::test]
    async fn pool_enforces_backpressure_timeout_and_cancel() {
        let pool = DuckDbPool::new(DuckDbConfig {
            pool_size: 1,
            max_queued: 1,
            acquire_timeout: Duration::from_millis(50),
            query_timeout: Duration::from_millis(120),
            ..Default::default()
        });
        assert_eq!(pool.active_count(), 0);

        // Unknown/inactive cancel requests fail closed.
        assert!(pool.cancel("nonexistent-qid").await.is_err());
        assert!(pool.cancel("").await.is_err());

        // Hold the sole semaphore permit to simulate a saturated pool queue.
        let held = pool.inner.permits.clone().acquire_owned().await.unwrap();
        let ep = Endpoint {
            endpoint: ":memory:".to_string(),
            username: String::new(),
            password: String::new(),
            database: String::new(),
        };

        // Second caller waiting on the saturated queue hits acquire_timeout cleanly.
        let saturated_err = pool
            .execute_with_id(&ep, "SELECT 1", Some("qid-sat"))
            .await
            .unwrap_err();
        assert!(
            saturated_err.to_string().contains("queue saturated"),
            "unexpected error: {saturated_err}"
        );
        assert_eq!(pool.active_count(), 0);

        // A queued query can be cancelled by query_id while waiting on semaphore backpressure.
        let pool_clone = pool.clone();
        let ep_clone = ep.clone();
        let handle = tokio::spawn(async move {
            pool_clone
                .execute_with_id(&ep_clone, "SELECT 1", Some("qid-cancel-me"))
                .await
        });

        tokio::time::sleep(Duration::from_millis(10)).await;
        pool.cancel("qid-cancel-me").await.unwrap();
        let cancel_err = handle.await.unwrap().unwrap_err();
        assert!(
            cancel_err.to_string().contains("cancelled"),
            "unexpected error: {cancel_err}"
        );
        drop(held);
        assert_eq!(pool.active_count(), 0);
    }
}
