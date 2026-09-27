//! DuckDB query path (Phase 3 Step 3.3).
//!
//! Embedded engine via ADBC: `duckdb_adbc_init` entrypoint (not
//! `AdbcDriverInit`), driver resolved exactly like the harness
//! (`ROLAP_DUCKDB_DRIVER`, else manager lookup), access mutex-serialized
//! because concurrent driver loads crash the DuckDB driver on some
//! platforms. ADBC is synchronous, so execution runs on a blocking thread.
//! CI/test-only backend (ADR-0002). `cancel` stays unimplemented: the
//! embedded engine has no server-side kill, and true cancellation needs the
//! streaming executor (post-v1).

use std::path::PathBuf;

use adbc_core::options::{AdbcVersion, OptionDatabase, OptionValue};
use adbc_core::{Connection, Database, Driver, Statement, LOAD_FLAG_DEFAULT};
use adbc_driver_manager::ManagedDriver;
use arrow::record_batch::RecordBatch;

use super::{Endpoint, Error};

/// Serializes DuckDB access process-wide (see module docs).
static DUCKDB_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Execute `sql` against the DuckDB file at `endpoint.endpoint`.
pub async fn execute(endpoint: &Endpoint, sql: &str) -> Result<Vec<RecordBatch>, Error> {
    let path = resolve_db_path(&endpoint.endpoint)?;
    let sql = sql.to_string();
    tokio::task::spawn_blocking(move || execute_blocking(&path, &sql))
        .await
        .map_err(|e| Error::Execution(format!("duckdb task: {e}")))?
}

/// Cancellation is not supported: DuckDB is an embedded engine with no
/// server-side kill endpoint. Fails loudly rather than pretending.
pub async fn cancel(_query_id: &str) -> Result<(), Error> {
    Err(Error::NotImplemented(
        "duckdb cancel (embedded engine; no kill endpoint)",
    ))
}

/// The DuckDB file path: absolute as given, else resolved against the
/// process working directory (same rule as the harness).
fn resolve_db_path(spec: &str) -> Result<String, Error> {
    if spec.trim().is_empty() {
        return Err(Error::Connection(
            "duckdb: database path must not be empty".to_string(),
        ));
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

fn execute_blocking(path: &str, sql: &str) -> Result<Vec<RecordBatch>, Error> {
    let _guard = DUCKDB_LOCK
        .lock()
        .map_err(|e| Error::Execution(format!("duckdb lock: {e}")))?;

    // Honor ROLAP_DUCKDB_ENTRYPOINT, else try the DuckDB custom entrypoint
    // first and the ADBC default second (same rule as the harness).
    let entrypoints: Vec<Option<Vec<u8>>> = match std::env::var("ROLAP_DUCKDB_ENTRYPOINT") {
        Ok(e) => vec![Some(e.into_bytes())],
        Err(_) => vec![Some(b"duckdb_adbc_init".to_vec()), None],
    };
    let driver_spec = resolve_driver_spec();
    let mut driver: Option<ManagedDriver> = None;
    let mut last_err = None;
    for ep in &entrypoints {
        match ManagedDriver::load_from_name(
            driver_spec.as_str(),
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
