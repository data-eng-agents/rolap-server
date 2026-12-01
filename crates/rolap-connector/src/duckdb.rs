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
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use adbc_core::options::{AdbcVersion, OptionDatabase, OptionValue};
use adbc_core::{Connection, Database, Driver, Statement, LOAD_FLAG_DEFAULT};
use adbc_driver_manager::ManagedDriver;
use arrow::record_batch::RecordBatch;
use tokio::sync::oneshot;

use super::{Endpoint, Error};

/// Guards only dynamic-library driver loading (`ManagedDriver::load_from_name`),
/// never query execution — so concurrent queries run in parallel across workers.
static DRIVER_LOAD_LOCK: Mutex<()> = Mutex::new(());

/// DuckDB v2 engine, Lakehouse extension, and resource-guardrail configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Optional `ATTACH ...` statements for external Lakehouse catalogs.
    pub attach_statements: Vec<String>,
    /// Number of warm worker connections in [`DuckDbPool`] (default 4).
    pub pool_size: usize,
}

impl Default for DuckDbConfig {
    fn default() -> Self {
        Self {
            memory_limit: None,
            threads: None,
            temp_directory: None,
            extension_directory: None,
            extensions: Vec::new(),
            attach_statements: Vec::new(),
            pool_size: 4,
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
        let threads = env_non_empty("ROLAP_DUCKDB_THREADS")
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n > 0);
        Self {
            memory_limit: env_non_empty("ROLAP_DUCKDB_MEMORY_LIMIT"),
            threads,
            temp_directory: env_non_empty("ROLAP_DUCKDB_TEMP_DIR"),
            extension_directory: env_non_empty("ROLAP_DUCKDB_EXTENSION_DIR"),
            extensions,
            attach_statements: Vec::new(),
            pool_size,
        }
    }

    fn fingerprint(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.memory_limit.hash(&mut h);
        self.threads.hash(&mut h);
        self.temp_directory.hash(&mut h);
        self.extension_directory.hash(&mut h);
        self.extensions.hash(&mut h);
        self.attach_statements.hash(&mut h);
        h.finish()
    }
}

struct PoolJob {
    path: String,
    driver_spec: String,
    entrypoints: Vec<Option<Vec<u8>>>,
    config: DuckDbConfig,
    sql: String,
    reply: oneshot::Sender<Result<Vec<RecordBatch>, Error>>,
}

/// Concurrent worker-thread pool for DuckDB ADBC connections.
///
/// Each worker thread holds a warm `ManagedConnection` for the current
/// `(path, driver_spec, config)` tuple and runs queries independently of other
/// workers, avoiding both global `DUCKDB_LOCK` serialization and `!Send` FFI traps.
#[derive(Clone)]
pub struct DuckDbPool {
    workers: Arc<Vec<mpsc::Sender<PoolJob>>>,
    next: Arc<AtomicUsize>,
    config: DuckDbConfig,
}

impl std::fmt::Debug for DuckDbPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DuckDbPool")
            .field("workers", &self.workers.len())
            .field("config", &self.config)
            .finish()
    }
}

impl DuckDbPool {
    pub fn new(config: DuckDbConfig) -> Self {
        let count = config.pool_size.clamp(1, 32);
        let mut workers = Vec::with_capacity(count);
        for idx in 0..count {
            let (tx, rx) = mpsc::channel::<PoolJob>();
            let _ = std::thread::Builder::new()
                .name(format!("rolap-duckdb-worker-{idx}"))
                .spawn(move || worker_loop(rx));
            workers.push(tx);
        }
        Self {
            workers: Arc::new(workers),
            next: Arc::new(AtomicUsize::new(0)),
            config,
        }
    }

    pub fn config(&self) -> &DuckDbConfig {
        &self.config
    }

    pub async fn execute(&self, endpoint: &Endpoint, sql: &str) -> Result<Vec<RecordBatch>, Error> {
        let path = resolve_db_path(&endpoint.endpoint)?;
        let driver_spec = resolve_driver_spec();
        let entrypoints = resolve_entrypoints();
        let (reply_tx, reply_rx) = oneshot::channel();
        let job = PoolJob {
            path,
            driver_spec,
            entrypoints,
            config: self.config.clone(),
            sql: sql.to_string(),
            reply: reply_tx,
        };
        let slot = self.next.fetch_add(1, Ordering::Relaxed) % self.workers.len();
        self.workers[slot]
            .send(job)
            .map_err(|_| Error::Execution("duckdb worker channel closed".to_string()))?;
        reply_rx
            .await
            .map_err(|_| Error::Execution("duckdb worker dropped response".to_string()))?
    }
}

/// Standalone helper: executes `sql` against the DuckDB file at `endpoint.endpoint`
/// without holding a global execution lock.
pub async fn execute(endpoint: &Endpoint, sql: &str) -> Result<Vec<RecordBatch>, Error> {
    let path = resolve_db_path(&endpoint.endpoint)?;
    let driver_spec = resolve_driver_spec();
    let entrypoints = resolve_entrypoints();
    let config = DuckDbConfig::from_env();
    let sql = sql.to_string();
    tokio::task::spawn_blocking(move || {
        let mut session = open_session(&path, &driver_spec, &entrypoints, &config)?;
        run_statement(&mut session.conn, &sql)
    })
    .await
    .map_err(|e| Error::Execution(format!("duckdb task: {e}")))?
}

/// Cancellation is not supported at the ADBC layer for embedded DuckDB.
pub async fn cancel(_query_id: &str) -> Result<(), Error> {
    Err(Error::NotImplemented(
        "duckdb cancel (embedded engine; no kill endpoint)",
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

fn worker_loop(rx: mpsc::Receiver<PoolJob>) {
    let mut cached: Option<WorkerSession> = None;
    while let Ok(job) = rx.recv() {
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
        let res = match cached.as_mut() {
            Some(session) => run_statement(&mut session.conn, &job.sql),
            None => Err(Error::Connection("duckdb session unavailable".to_string())),
        };
        if res.is_err() {
            // Evict broken/stale connection so next call cleanly re-opens.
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
        let _load_guard = DRIVER_LOAD_LOCK
            .lock()
            .map_err(|e| Error::Execution(format!("duckdb driver load lock: {e}")))?;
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
    let mut stmt = conn
        .new_statement()
        .map_err(|e| Error::Execution(format!("duckdb statement: {e:?}")))?;
    stmt.set_sql_query(sql)
        .map_err(|e| Error::Execution(format!("duckdb prepare: {e:?}")))?;
    let reader = stmt
        .execute()
        .map_err(|e| Error::Execution(format!("duckdb execute: {e:?}")))?;
    reader
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| Error::Execution(format!("duckdb batches: {e:?}")))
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
            attach_statements: vec![
                "ATTACH 's3://bucket/warehouse' AS lake (TYPE ICEBERG);".to_string(),
            ],
            pool_size: 2,
        };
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
}
