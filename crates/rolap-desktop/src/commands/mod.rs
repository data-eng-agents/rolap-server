//! Tauri commands for server management (ADR-0006).
//!
//! Each command forwards to rolap-server over the management IPC socket.
//! Commands return `Result<T, String>` — Tauri serializes the Err variant
//! as a JS-rejectable string.

use tauri::State;

use crate::config::DatabaseConfig;
use crate::ipc;
use crate::AppState;

/// Default management socket path (platform-appropriate).
pub fn default_socket_path() -> String {
    ipc::default_socket_path()
}

/// GET /health equivalent — is the server reachable?
#[tauri::command]
pub async fn health(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    ipc::call(&state.socket_path, "health", None).await
}

/// List schemas currently loaded on the server.
#[tauri::command]
pub async fn list_schemas(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    ipc::call(&state.socket_path, "schema.list", None).await
}

/// Load (or reload) a schema file on the server.
#[tauri::command]
pub async fn load_schema(
    state: State<'_, AppState>,
    path: String,
) -> Result<serde_json::Value, String> {
    ipc::call(
        &state.socket_path,
        "schema.load",
        Some(serde_json::json!({ "path": path })),
    )
    .await
}

/// Reload the currently loaded schema from disk.
#[tauri::command]
pub async fn reload_schema(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    ipc::call(&state.socket_path, "schema.reload", None).await
}

/// Server info: version, uptime, backend, capabilities.
#[tauri::command]
pub async fn get_server_info(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    ipc::call(&state.socket_path, "server.info", None).await
}

/// List configured databases from OlapAssist.yaml.
#[tauri::command]
pub fn list_databases(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let config = state
        .assist_config
        .lock()
        .map_err(|e| format!("lock failed: {e}"))?;
    let dbs: Vec<serde_json::Value> = config
        .databases
        .iter()
        .map(|d| {
            serde_json::json!({
                "name": d.name,
                "type": d.db_type,
                "host": d.host,
                "port": d.port,
                "database": d.database,
            })
        })
        .collect();
    Ok(serde_json::json!({ "databases": dbs }))
}

/// Get the active database connection details.
#[tauri::command]
pub fn get_active_database(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let config = state
        .assist_config
        .lock()
        .map_err(|e| format!("lock failed: {e}"))?;
    let db = config.active_database()?;
    Ok(serde_json::json!({
        "name": db.name,
        "type": db.db_type,
        "host": db.host,
        "port": db.port,
        "user": db.user,
        "database": db.database,
        "schema": db.schema,
    }))
}

/// Add a new database configuration to OlapAssist.yaml
#[tauri::command]
pub fn add_database(
    state: State<'_, AppState>,
    database: DatabaseConfig,
) -> Result<serde_json::Value, String> {
    let mut config = state
        .assist_config
        .lock()
        .map_err(|e| format!("lock failed: {e}"))?;

    // Check if database with same name already exists
    if config.databases.iter().any(|d| d.name == database.name) {
        return Err(format!(
            "Database with name '{}' already exists",
            database.name
        ));
    }

    // Add to config
    config.databases.push(database.clone());

    // Save to file
    config.save()?;

    Ok(serde_json::json!({ "success": true }))
}

/// Remove a database configuration from OlapAssist.yaml
#[tauri::command]
pub fn remove_database(
    state: State<'_, AppState>,
    name: String,
) -> Result<serde_json::Value, String> {
    let mut config = state
        .assist_config
        .lock()
        .map_err(|e| format!("lock failed: {e}"))?;

    // Find and remove the database
    let initial_len = config.databases.len();
    config.databases.retain(|d| d.name != name);

    if config.databases.len() == initial_len {
        return Err(format!("Database '{}' not found", name));
    }

    // If removing active database, clear active
    if config.active.as_ref() == Some(&name) {
        config.active = None;
    }

    // Save to file
    config.save()?;

    Ok(serde_json::json!({ "success": true }))
}

/// Set the active database
#[tauri::command]
pub fn set_active_database(
    state: State<'_, AppState>,
    name: String,
) -> Result<serde_json::Value, String> {
    let mut config = state
        .assist_config
        .lock()
        .map_err(|e| format!("lock failed: {e}"))?;

    // Check if database exists
    if !config.databases.iter().any(|d| d.name == name) {
        return Err(format!("Database '{}' not found", name));
    }

    config.active = Some(name);

    // Save to file
    config.save()?;

    Ok(serde_json::json!({ "success": true }))
}

/// Re-export the local schema-file service (SCHEMA_SPEC.md §5.1).
///
/// The Tauri commands themselves live in [`schema`] and are registered as
/// `commands::schema::*` in `lib.rs` — `generate_handler!` resolves each
/// command's hidden `__cmd__` companion in its defining module, so a `pub
/// use` re-export is not sufficient.
pub mod schema;

/// Ask the server to run L3/L3b/L4 validation (`schema.validate` mgmt method).
///
/// Degraded by design (FINAL-AUDIT F7): when the server has no `schema.validate`
/// method yet (or is unreachable), returns `{ degraded: true, ... }` with the
/// reason instead of failing — L1/L2 still gate the save.
#[tauri::command]
pub async fn validate_schema_remote(
    state: State<'_, AppState>,
    path: String,
    content: String,
) -> Result<serde_json::Value, String> {
    match ipc::call(
        &state.socket_path,
        "schema.validate",
        Some(serde_json::json!({ "path": path, "content": content })),
    )
    .await
    {
        Ok(report) => Ok(report),
        Err(e) => Ok(serde_json::json!({
            "ok": true,
            "degraded": true,
            "reason": e,
            "checks": [{
                "level": "L3+",
                "origin": "server",
                "name": "Semantic + physical (server)",
                "passed": true,
                "errors": [{
                    "line": 1, "col": 1,
                    "message": format!("server validation unavailable ({e}); L1/L2 only"),
                    "severity": "warning",
                }],
            }],
        })),
    }
}

/// Validated, archived, atomic save (SCHEMA_SPEC.md §5A).
///
/// Flow: L1/L2 local (hard block) → `schema.validate` remote (L3/L3b block;
/// L4 blocks only when the datasource is reachable-and-missing, warns
/// otherwise) → idempotent no-op when unchanged → 409 on stale disk →
/// archive → atomic write. Does NOT reload; call `reload_schema` after.
#[tauri::command]
pub async fn save_schema_file_archived(
    state: State<'_, AppState>,
    path: String,
    content: String,
    expected_disk: Option<String>,
) -> Result<serde_json::Value, String> {
    let root = schema::workspace_root();
    let root_canon = root
        .canonicalize()
        .map_err(|e| format!("workspace root not accessible: {e}"))?;
    let abs = schema::resolve_schema_path(&root, &path)?;

    // 1. L1/L2 local gate.
    let local = schema::validate_local_report(&path, &content, "");
    if !local["ok"].as_bool().unwrap_or(false) {
        return Err(format!(
            "local validation failed: {}",
            summarize_errors(&local)
        ));
    }

    // 2. Remote L3/L3b/L4 (degraded when unavailable).
    let mut validation_passed: Option<bool> = Some(true);
    let mut physical_check = "skipped-unreachable";
    let remote = validate_schema_remote_inner(&state.socket_path, &path, &content).await;
    if !remote["degraded"].as_bool().unwrap_or(false) {
        let ok = remote["ok"].as_bool().unwrap_or(false);
        validation_passed = Some(ok);
        if !ok {
            return Err(format!(
                "server validation failed: {}",
                summarize_errors(&remote)
            ));
        }
        physical_check = "passed";
    }

    // 3. Idempotency + optimistic concurrency.
    let disk_bytes = std::fs::read(&abs).unwrap_or_default();
    let disk_text = String::from_utf8_lossy(&disk_bytes).to_string();
    if disk_text == content {
        return Ok(serde_json::json!({ "success": true, "noop": true }));
    }
    if let Some(expected) = expected_disk {
        if expected != disk_text {
            return Err(
                "409 conflict: file changed on disk since load (reload, diff, or overwrite)"
                    .to_string(),
            );
        }
    }

    // 4. Archive + atomic write (skip archive for brand-new files).
    let outcome = if abs.exists() {
        let summary = schema::diff_summary(&disk_text, &content);
        let o = schema::archive_current(
            &root_canon,
            &abs,
            &disk_bytes,
            &summary,
            validation_passed,
            physical_check,
        )?;
        Some(o)
    } else {
        None
    };
    schema::write_atomic(&abs, &content)?;

    Ok(serde_json::json!({
        "success": true,
        "noop": false,
        "archive_path": outcome.as_ref().map(|o| &o.bak_path),
        "meta_path": outcome.as_ref().map(|o| &o.meta_path),
        "physical_check": physical_check,
    }))
}

async fn validate_schema_remote_inner(
    socket_path: &str,
    path: &str,
    content: &str,
) -> serde_json::Value {
    match ipc::call(
        socket_path,
        "schema.validate",
        Some(serde_json::json!({ "path": path, "content": content })),
    )
    .await
    {
        Ok(report) => report,
        Err(e) => serde_json::json!({ "ok": true, "degraded": true, "reason": e }),
    }
}

fn summarize_errors(report: &serde_json::Value) -> String {
    report
        .get("checks")
        .and_then(|c| c.as_array())
        .map(|checks| {
            checks
                .iter()
                .flat_map(|c| {
                    c.get("errors")
                        .and_then(|e| e.as_array())
                        .cloned()
                        .unwrap_or_default()
                })
                .filter(|e| e.get("severity").and_then(|s| s.as_str()) == Some("error"))
                .map(|e| {
                    e.get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("error")
                        .to_string()
                })
                .take(5)
                .collect::<Vec<_>>()
                .join("; ")
        })
        .unwrap_or_else(|| "validation failed".to_string())
}

/// Current OlapAssistServer endpoint settings.
#[tauri::command]
pub fn get_server_settings(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let config = state
        .assist_config
        .lock()
        .map_err(|e| format!("lock failed: {e}"))?;
    Ok(serde_json::json!({ "url": config.server_url() }))
}

/// Update the OlapAssistServer endpoint and persist to OlapAssist.yaml.
#[tauri::command]
pub fn set_server_settings(
    state: State<'_, AppState>,
    url: String,
) -> Result<serde_json::Value, String> {
    let url = url.trim().trim_end_matches('/').to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("server URL must start with http:// or https://".to_string());
    }
    let mut config = state
        .assist_config
        .lock()
        .map_err(|e| format!("lock failed: {e}"))?;
    config.set_server_url(url);
    config.save()?;
    Ok(serde_json::json!({ "success": true }))
}

/// Execute an MDX statement against the OlapAssistServer XMLA endpoint.
///
/// Returns `{columns, rows, row_count, elapsed_ms}` for the DataGrid.
#[tauri::command]
pub async fn execute_mdx(
    state: State<'_, AppState>,
    mdx: String,
    #[allow(unused_variables)] connection: Option<String>,
) -> Result<serde_json::Value, String> {
    let base = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| format!("lock failed: {e}"))?;
        config.server_url().to_string()
    };
    let result = crate::xmla::execute_mdx(&base, &mdx).await?;
    serde_json::to_value(result).map_err(|e| e.to_string())
}

/// XMLA Discover request; returns the raw SOAP response XML.
#[tauri::command]
pub async fn xmla_discover(
    state: State<'_, AppState>,
    request_type: String,
) -> Result<String, String> {
    let base = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| format!("lock failed: {e}"))?;
        config.server_url().to_string()
    };
    crate::xmla::discover(&base, &request_type).await
}
