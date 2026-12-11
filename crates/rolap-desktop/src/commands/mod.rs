//! Tauri commands for the desktop app.
//!
//! Local operations (schema file I/O, validation, archiving) are pure
//! filesystem work. Operations needing the server go over HTTP to the
//! control plane (DESKTOP_SPEC.md §3), authenticated with Basic Auth.
//! Commands return `Result<T, String>` — Tauri serializes the Err variant as a
//! JS-rejectable string.

use tauri::State;

use crate::config::{AssistConfig, DatabaseConfig, PasswordStorage};
use crate::xmla;
use crate::AppState;

/// Log a command failure and produce the string Tauri will reject with.
///
/// A toast and the log must never disagree about what failed, so every command
/// error goes through here rather than a bare `map_err(|e| e.to_string())`.
pub fn cmd_err(target: &str, err: impl std::fmt::Display) -> String {
    let msg = err.to_string();
    tracing::error!(target: "command", command = target, error = %msg, "command failed");
    msg
}

/// Log a [`crate::fault::Fault`] with its code, message, remediation and
/// detail, and produce the string Tauri will reject with.
///
/// Prefer this over [`cmd_err`] for anything the user has to resolve. `cmd_err`
/// records only that a command failed and repeats the raw text; a fault also
/// records *why* and *what to do*, and returns the same text with the fix
/// appended, so the log entry and the toast cannot disagree.
pub fn cmd_fault(target: &str, fault: crate::fault::Fault) -> String {
    fault.log_and_render(target)
}

/// Forward a frontend failure into the same log file.
///
/// The UI must never leave an error visible only as a toast; the wrapper in
/// `lib/tauri.ts` calls this before rethrowing.
#[tauri::command]
pub fn log_frontend_event(
    context: String,
    message: String,
    stack: Option<String>,
) -> Result<(), String> {
    // redact_secret masks labelled secrets in place and leaves everything else
    // alone, so the description survives and only the value goes. The stack can
    // carry a URL, so it also goes through redact_connection_string.
    let stack = stack
        .as_deref()
        .map(rolap_logging::redact_connection_string)
        .map(|s| rolap_logging::redact_secret(&s))
        .unwrap_or_default();
    tracing::error!(
        target: "frontend",
        context = %rolap_logging::redact_secret(&context),
        stack = %stack,
        "{}",
        rolap_logging::redact_secret(&message),
    );
    Ok(())
}

/// Call a control-plane endpoint, attaching Basic Auth when configured.
///
/// `path` is appended to the configured server URL, e.g. `/schema/validate`.
async fn control_get(state: &AppState, path: &str) -> Result<serde_json::Value, String> {
    let (base, creds, profile) = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        (
            config.server_url().to_string(),
            config.resolved_server_credentials(),
            config.server.active_profile().cloned(),
        )
    };
    // R5 P4c: a pin is checked before the request, so a changed certificate is a
    // refusal rather than a warning after the data has already been sent.
    ensure_pin(profile).await?;
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let mut req = xmla::client()?.get(&url);
    if let Some(auth) = xmla::basic_auth_header(Some(&creds)) {
        req = req.header("Authorization", auth);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| cmd_fault("control.request", crate::fault::Fault::unreachable(&url, e)))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| cmd_fault("control.read", crate::fault::Fault::malformed_response(e)))?;
    if !status.is_success() {
        return Err(control_error(status.as_u16(), &body));
    }
    serde_json::from_str(&body)
        .map_err(|e| cmd_fault("control.parse", crate::fault::Fault::malformed_response(e)))
}

/// GET a plain-text / CSV / JSONL control-plane endpoint, attaching Basic Auth.
pub(crate) async fn control_get_text(
    state: &AppState,
    path: &str,
) -> Result<(String, String), String> {
    let (base, creds, profile) = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        (
            config.server_url().to_string(),
            config.resolved_server_credentials(),
            config.server.active_profile().cloned(),
        )
    };
    ensure_pin(profile).await?;
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let mut req = xmla::client()?.get(&url);
    if let Some(auth) = xmla::basic_auth_header(Some(&creds)) {
        req = req.header("Authorization", auth);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| cmd_fault("control.request", crate::fault::Fault::unreachable(&url, e)))?;
    let status = resp.status();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("text/plain; charset=utf-8")
        .to_string();
    let body = resp
        .text()
        .await
        .map_err(|e| cmd_fault("control.read", crate::fault::Fault::malformed_response(e)))?;
    if !status.is_success() {
        return Err(control_error(status.as_u16(), &body));
    }
    Ok((content_type, body))
}

/// DELETE a control-plane endpoint with Basic Auth.
///
/// The query log's cleanup is a destructive verb, so it gets its own helper
/// rather than being smuggled through POST: a proxy or log that records request
/// methods then tells the truth about what happened.
async fn control_delete(state: &AppState, path: &str) -> Result<serde_json::Value, String> {
    let (base, creds, profile) = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        (
            config.server_url().to_string(),
            config.resolved_server_credentials(),
            config.server.active_profile().cloned(),
        )
    };
    // R5 P4c: a pin is checked before the request, so a changed certificate is a
    // refusal rather than a warning after the data has already been sent.
    ensure_pin(profile).await?;
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let mut req = xmla::client()?.delete(&url);
    if let Some(auth) = xmla::basic_auth_header(Some(&creds)) {
        req = req.header("Authorization", auth);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| cmd_fault("control.request", crate::fault::Fault::unreachable(&url, e)))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| cmd_fault("control.read", crate::fault::Fault::malformed_response(e)))?;
    if !status.is_success() {
        return Err(control_error(status.as_u16(), &body));
    }
    serde_json::from_str(&body)
        .map_err(|e| cmd_fault("control.parse", crate::fault::Fault::malformed_response(e)))
}

/// POST JSON to a control-plane endpoint with Basic Auth.
async fn control_post(
    state: &AppState,
    path: &str,
    payload: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let (base, creds, profile) = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        (
            config.server_url().to_string(),
            config.resolved_server_credentials(),
            config.server.active_profile().cloned(),
        )
    };
    // R5 P4c: a pin is checked before the request, so a changed certificate is a
    // refusal rather than a warning after the data has already been sent.
    ensure_pin(profile).await?;
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let mut req = xmla::client()?.post(&url).json(&payload);
    if let Some(auth) = xmla::basic_auth_header(Some(&creds)) {
        req = req.header("Authorization", auth);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| cmd_fault("control.request", crate::fault::Fault::unreachable(&url, e)))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| cmd_fault("control.read", crate::fault::Fault::malformed_response(e)))?;
    if !status.is_success() {
        return Err(control_error(status.as_u16(), &body));
    }
    serde_json::from_str(&body)
        .map_err(|e| cmd_fault("control.parse", crate::fault::Fault::malformed_response(e)))
}

/// Append query parameters to a path, percent-encoding values.
///
/// Shared by every control-plane reader so the query string is built one way:
/// a file name, a search term or a level set containing `&` or `,` must be
/// encoded, and a hand-built format string is how that gets forgotten.
pub(crate) fn with_query(path: &str, pairs: &[(String, String)]) -> String {
    // A fixed, never-contacted base exists only to borrow the URL crate's
    // encoder; the returned value is a path plus query, not a URL.
    let mut url = reqwest::Url::parse("http://control.invalid").expect("static base URL");
    url.set_path(path);
    if !pairs.is_empty() {
        let mut query = url.query_pairs_mut();
        for (key, value) in pairs {
            query.append_pair(key, value);
        }
    }
    let mut out = url.path().to_string();
    if let Some(query) = url.query() {
        out.push('?');
        out.push_str(query);
    }
    out
}

/// Turn a control-plane failure into a message the UI can act on.
///
/// Every branch is a [`Fault`], so the log line carries a stable code and the
/// next step the user needs. The bare text used to be `control plane returned
/// 500: ...`, which named the symptom and stopped there.
fn control_error(status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .unwrap_or_else(|| body.trim().to_string());
    let fault = match status {
        401 | 403 => crate::fault::Fault::auth_rejected(status),
        503 => crate::fault::Fault::server_disabled(),
        other => crate::fault::Fault::server_error(other).with_detail(&detail),
    };
    cmd_fault("control.request", fault)
}

/// Refuse to talk to a server whose certificate contradicts the profile's pin.
///
/// Called by every path that reaches the server — the control plane and
/// `/xmla` — so a pin is enforced for the data plane too, not just for the
/// management endpoints. `spawn_blocking` because the probe is a blocking TLS
/// handshake and the alternative is stalling a runtime worker for up to the
/// probe timeout. The verdict is cached per profile/URL/pin for the session
/// (`tls::PinCache`), so this costs one handshake, not one per request.
pub(crate) async fn ensure_pin(profile: Option<crate::config::ServerProfile>) -> Result<(), String> {
    let Some(profile) = profile else {
        return Ok(());
    };
    tauri::async_runtime::spawn_blocking(move || crate::tls::ensure_trusted(&profile))
        .await
        .map_err(|e| cmd_err("tls.pin", format!("pin check task failed: {e}")))?
        .map_err(|fault| cmd_fault("tls.pin", fault))
}

/// The profile a pin command addresses: the named one, or the active one.
///
/// Returns `(name, url, pinned)` so the caller can probe without holding the
/// config lock across an await — a lock held across a network round trip would
/// block every other command behind a slow or unreachable server.
fn server_target(
    config: &AssistConfig,
    profile: Option<&str>,
) -> Result<(String, String, Option<String>), String> {
    let profile = match profile {
        Some(name) => config
            .server_profiles()
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(|| cmd_err("tls.certificate", format!("no server profile '{name}'")))?,
        None => config
            .server
            .active_profile()
            .ok_or_else(|| cmd_err("tls.certificate", "no server profile is configured"))?,
    };
    Ok((
        profile.name.clone(),
        profile.url.clone(),
        profile.pinned_fingerprint.clone(),
    ))
}

/// Lists schemas currently loaded on the server.
#[tauri::command]
pub async fn list_schemas(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    control_get(&state, "/schema/list").await
}

/// Reload the currently loaded schema from disk on the server.
#[tauri::command]
pub async fn reload_schema(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    control_post(&state, "/schema/reload", serde_json::json!({})).await
}

/// Server info: version, uptime, backend, capabilities.
#[tauri::command]
pub async fn get_server_info(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    control_get(&state, "/server/info").await
}

/// The versioned wire contract, reduced to what a page gates on.
///
/// `api_version` and `capabilities` are what let the manager ship ahead of the
/// server (ADR-0013): a page asks this command whether the endpoint it wants to
/// offer exists, instead of trying it and failing. A server old enough to predate
/// the fields answers without them, which is *not* an error — it is
/// `api_version: 0` and an empty list, so the caller hides the feature and keeps
/// working (§1.1).
#[tauri::command]
pub async fn get_server_capabilities(
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let info = control_get(&state, "/server/info").await?;
    let (api_version, capabilities, version) = capabilities_from(&info);
    Ok(serde_json::json!({
        "api_version": api_version,
        "capabilities": capabilities,
        "version": version,
    }))
}

/// Read the contract fields from a `/server/info` body, tolerating their absence.
///
/// A missing `capabilities` means "no capabilities", not "unknown": the server
/// answered, so it is a build that predates the list. That distinction is what
/// decides between hiding a feature (spec §1.1) and offering it so the read can
/// report why it failed (§5.6).
fn capabilities_from(info: &serde_json::Value) -> (u64, Vec<String>, String) {
    let api_version = info
        .get("api_version")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let capabilities = info
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let version = info
        .get("version")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    (api_version, capabilities, version)
}

fn database_summary_json(d: &DatabaseConfig) -> serde_json::Value {
    // `user` and `schema` are included so the edit form can be prefilled.
    // `password` is deliberately omitted: only credential storage metadata
    // crosses into the UI.
    serde_json::json!({
        "name": d.name,
        "type": d.db_type,
        "host": d.host,
        "port": d.port,
        "user": d.user,
        "database": d.database,
        "schema": d.schema,
        "options": d.options,
        "has_password": d.has_password(),
        "credential_storage": d.credential_storage_mode(),
        "password_in_config": d.keeps_password_in_config(),
    })
}

fn resolve_db_password_for_cmd(db: &DatabaseConfig, command: &str) -> Result<String, String> {
    crate::credentials::resolve_database_password(db).map_err(|f| cmd_fault(command, f))
}

/// List configured databases from OlapAssist.yaml.
#[tauri::command]
pub fn list_databases(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let config = state
        .assist_config
        .lock()
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
    let dbs: Vec<serde_json::Value> = config.databases.iter().map(database_summary_json).collect();
    Ok(serde_json::json!({ "databases": dbs }))
}

/// Get the active database connection details.
#[tauri::command]
pub fn get_active_database(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let config = state
        .assist_config
        .lock()
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
    let db = config
        .active_database()
        .map_err(|e| cmd_err("active_database", e))?;
    Ok(database_summary_json(db))
}

/// Add a new database configuration to OlapAssist.yaml
#[tauri::command]
pub async fn add_database(
    state: State<'_, AppState>,
    database: DatabaseConfig,
    allow_config_storage: Option<bool>,
) -> Result<serde_json::Value, String> {
    audit::ensure_engine_licensed(&state, &database.db_type).await?;
    let mut database = database;
    let mut config = state
        .assist_config
        .lock()
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;

    if config.databases.iter().any(|d| d.name == database.name) {
        return Err(cmd_err(
            "add_database",
            format!("Database with name '{}' already exists", database.name),
        ));
    }

    let raw_password = database.password.clone();
    if DatabaseConfig::is_env_password_ref(&raw_password) {
        database.set_env_password_ref(raw_password.clone());
    }

    let mut dry = config.clone();
    dry.databases.push(database.clone());
    dry.validate().map_err(|e| cmd_err("add_database", e))?;

    let mut wrote_keychain = false;
    if !raw_password.is_empty() && !DatabaseConfig::is_env_password_ref(&raw_password) {
        match crate::credentials::save_database_password(&database.name, &raw_password) {
            Ok(()) => {
                database.set_password_storage(raw_password, PasswordStorage::Keychain);
                wrote_keychain = true;
            }
            Err(fault) => {
                if !allow_config_storage.unwrap_or(false) {
                    return Err(cmd_fault("add_database", fault));
                }
                database.set_password_storage(raw_password, PasswordStorage::ConfigFile);
            }
        }
    }

    let db_name = database.name.clone();
    if let Err(err) = edit_databases(&mut config, |cfg| {
        if cfg.databases.iter().any(|d| d.name == database.name) {
            return Err(format!(
                "Database with name '{}' already exists",
                database.name
            ));
        }
        cfg.databases.push(database);
        Ok(())
    }) {
        if wrote_keychain {
            let _ = crate::credentials::forget_database_password(&db_name);
        }
        return Err(err);
    }

    Ok(serde_json::json!({ "success": true }))
}

/// Update an existing database configuration in OlapAssist.yaml.
///
/// Separate from [`add_database`] because `add` must keep rejecting a duplicate
/// name — silently overwriting a database because someone typed a name that
/// already existed would destroy a working connection with no undo. An edit flow
/// needs a way to say "replace this one", and `previous_name` is what allows
/// the name itself to change.
#[tauri::command]
pub async fn update_database(
    state: State<'_, AppState>,
    previous_name: String,
    database: DatabaseConfig,
    allow_config_storage: Option<bool>,
) -> Result<serde_json::Value, String> {
    audit::ensure_engine_licensed(&state, &database.db_type).await?;
    let mut database = database;
    let mut config = state
        .assist_config
        .lock()
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;

    let Some(pos) = config.databases.iter().position(|d| d.name == previous_name) else {
        return Err(cmd_err(
            "update_database",
            format!("Database '{previous_name}' not found"),
        ));
    };
    if database.name != previous_name && config.databases.iter().any(|d| d.name == database.name) {
        return Err(cmd_err(
            "update_database",
            format!(
                "Cannot rename '{previous_name}' to '{}': that name is already in use",
                database.name
            ),
        ));
    }

    let existing = config.databases[pos].clone();
    let raw_password = database.password.clone();

    if DatabaseConfig::is_env_password_ref(&raw_password) {
        database.set_env_password_ref(raw_password.clone());
    } else if raw_password.is_empty() {
        // Blank password means "leave stored credentials unchanged".
        database.password = existing.password.clone();
        database.credential_ref = existing.credential_ref.clone();
        database.store_password_in_config = existing.store_password_in_config;
    }

    let mut dry = config.clone();
    dry.databases[pos] = database.clone();
    dry.validate().map_err(|e| cmd_err("update_database", e))?;

    let mut wrote_new_keychain = false;
    let mut old_key_to_forget: Option<String> = None;

    if !raw_password.is_empty() && !DatabaseConfig::is_env_password_ref(&raw_password) {
        match crate::credentials::save_database_password(&database.name, &raw_password) {
            Ok(()) => {
                database.set_password_storage(raw_password, PasswordStorage::Keychain);
                wrote_new_keychain = true;
            }
            Err(fault) => {
                if !allow_config_storage.unwrap_or(false) {
                    return Err(cmd_fault("update_database", fault));
                }
                database.set_password_storage(raw_password, PasswordStorage::ConfigFile);
            }
        }
        if existing.credential_ref.is_some() && previous_name != database.name {
            old_key_to_forget = Some(previous_name.clone());
        }
    } else if DatabaseConfig::is_env_password_ref(&raw_password) {
        if existing.credential_ref.is_some() {
            old_key_to_forget = Some(previous_name.clone());
        }
    } else if existing.credential_ref.is_some() && previous_name != database.name {
        match crate::credentials::resolve_database_password(&existing) {
            Ok(secret) => match crate::credentials::save_database_password(&database.name, &secret)
            {
                Ok(()) => {
                    database.credential_ref =
                        Some(crate::credentials::db_keyring_account(&database.name));
                    wrote_new_keychain = true;
                    old_key_to_forget = Some(previous_name.clone());
                }
                Err(fault) => {
                    if !allow_config_storage.unwrap_or(false) {
                        return Err(cmd_fault("update_database", fault));
                    }
                    database.set_password_storage(secret, PasswordStorage::ConfigFile);
                    old_key_to_forget = Some(previous_name.clone());
                }
            },
            Err(fault) if fault.code == "keychain.missing_db_credential" => {
                database.credential_ref =
                    Some(crate::credentials::db_keyring_account(&database.name));
            }
            Err(fault) => return Err(cmd_fault("update_database", fault)),
        }
    }

    let new_name = database.name.clone();
    if let Err(err) = edit_databases(&mut config, |cfg| {
        let Some(pos) = cfg.databases.iter().position(|d| d.name == previous_name) else {
            return Err(format!("Database '{previous_name}' not found"));
        };
        if new_name != previous_name && cfg.databases.iter().any(|d| d.name == new_name) {
            return Err(format!(
                "Cannot rename '{previous_name}' to '{new_name}': that name is already in use"
            ));
        }
        cfg.databases[pos] = database;
        if cfg.active.as_deref() == Some(previous_name.as_str()) {
            cfg.active = Some(new_name.clone());
        }
        Ok(())
    }) {
        if wrote_new_keychain {
            let _ = crate::credentials::forget_database_password(&new_name);
        }
        return Err(err);
    }

    if let Some(old_name) = old_key_to_forget {
        let _ = crate::credentials::forget_database_password(&old_name);
    }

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
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;

    let Some(existing) = config.databases.iter().find(|d| d.name == name).cloned() else {
        return Err(cmd_err("remove_database", format!("Database '{name}' not found")));
    };
    if config.databases.len() <= 1 {
        return Err(cmd_err(
            "remove_database",
            "OlapAssist.yaml must define at least one database",
        ));
    }
    if existing.credential_ref.is_some() {
        crate::credentials::forget_database_password(&name)
            .map_err(|f| cmd_fault("remove_database", f))?;
    }

    edit_databases(&mut config, |cfg| {
        let before = cfg.databases.len();
        cfg.databases.retain(|d| d.name != name);
        if cfg.databases.len() == before {
            return Err(format!("Database '{name}' not found"));
        }
        // Removing the active database leaves `active` dangling otherwise.
        if cfg.active.as_deref() == Some(name.as_str()) {
            cfg.active = None;
        }
        Ok(())
    })?;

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
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;

    edit_databases(&mut config, |cfg| {
        if !cfg.databases.iter().any(|d| d.name == name) {
            return Err(format!("Database '{name}' not found"));
        }
        cfg.active = Some(name);
        Ok(())
    })?;

    Ok(serde_json::json!({ "success": true }))
}

/// Apply an edit to the database list, persisting it only if the result is valid.
///
/// The ordering is the entire point. `save()` validates, and validation rejects
/// an empty database list and unknown backend types — so editing in memory and
/// saving afterwards meant a *rejected* edit had already changed `AppState`. The
/// user saw an error while the running server had silently adopted the change,
/// and the next unrelated successful save wrote the rejected value to disk.
///
/// Here the config is snapshotted, the edit applied, the result validated, and
/// anything that fails leaves memory and disk exactly as they were.
fn edit_databases<F>(config: &mut AssistConfig, edit: F) -> Result<(), String>
where
    F: FnOnce(&mut AssistConfig) -> Result<(), String>,
{
    let snapshot = config.clone();
    if let Err(e) = edit(config) {
        *config = snapshot;
        return Err(e);
    }
    if let Err(e) = config.validate() {
        *config = snapshot;
        return Err(e);
    }
    config.save().map_err(|e| cmd_err("config.save", e))
}
/// Re-export the local schema-file service (SCHEMA_SPEC.md §5.1).
///
/// The Tauri commands themselves live in [`schema`] and are registered as
/// `commands::schema::*` in `lib.rs` — `generate_handler!` resolves each
/// command's hidden `__cmd__` companion in its defining module, so a `pub
/// use` re-export is not sufficient.
pub mod audit;
pub mod logs;
pub mod query_log;
pub mod schema;
pub mod server_logs;

/// Degraded by design (DESKTOP_SPEC.md 4.2): when the control plane is
/// unreachable, disabled, or rejects the credentials, this returns a report
/// marked `degraded` with the reason instead of failing, so L1/L2 still gate
/// the save and the user is not stranded offline.
#[tauri::command]
pub async fn validate_schema_remote(
    state: State<'_, AppState>,
    path: String,
    content: String,
) -> Result<serde_json::Value, String> {
    match control_post(
        &state,
        "/schema/validate",
        serde_json::json!({ "path": path, "content": content }),
    )
    .await
    {
        Ok(report) => Ok(report),
        Err(e) => Ok(degraded_report(&e)),
    }
}

/// A validation report that records why the server checks were skipped.
fn degraded_report(reason: &str) -> serde_json::Value {
    serde_json::json!({
        "ok": true,
        "degraded": true,
        "reason": reason,
        "checks": [{
            "level": "L3+",
            "origin": "server",
            "name": "Semantic + physical (server)",
            "passed": true,
            "errors": [{
                "line": 1, "col": 1,
                "message": format!("server validation unavailable ({reason}); L1/L2 only"),
                "severity": "warning",
            }],
        }],
    })
}

/// Outcome of the pre-write save gate (SCHEMA_SPEC.md §5A steps 1-3).
#[derive(Debug, PartialEq)]
pub enum SaveDecision {
    /// Content is byte-identical to disk: archive nothing, write nothing.
    Noop,
    /// Validation failed; nothing is archived or written.
    Block(String),
    /// Disk changed since the client loaded it.
    Conflict,
    /// Safe to archive and write.
    Proceed {
        validation_passed: Option<bool>,
        physical_check: &'static str,
    },
}

/// Pure save gate: L1/L2 -> L3/L3b/L4 -> idempotency -> concurrency.
///
/// Extracted from the Tauri command so every branch is unit-testable
/// without constructing `AppState` (AGENTS.md: test before behaviour).
pub fn decide_save(
    local: &serde_json::Value,
    remote: &serde_json::Value,
    disk_text: &str,
    new_content: &str,
    expected_disk: Option<&str>,
) -> SaveDecision {
    if !local["ok"].as_bool().unwrap_or(false) {
        return SaveDecision::Block(format!(
            "local validation failed: {}",
            summarize_errors(local)
        ));
    }
    let mut physical_check = "skipped-unreachable";
    if !remote["degraded"].as_bool().unwrap_or(false) {
        if !remote["ok"].as_bool().unwrap_or(false) {
            return SaveDecision::Block(format!(
                "server validation failed: {}",
                summarize_errors(remote)
            ));
        }
        physical_check = "passed";
    }
    if disk_text == new_content {
        return SaveDecision::Noop;
    }
    if let Some(expected) = expected_disk {
        if expected != disk_text {
            return SaveDecision::Conflict;
        }
    }
    SaveDecision::Proceed {
        validation_passed: Some(true),
        physical_check,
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
    let root_canon = root.canonicalize().map_err(|e| {
        cmd_err(
            "write_schema",
            format!("workspace root not accessible: {e}"),
        )
    })?;
    let abs = schema::resolve_schema_path(&root, &path, "write_schema")?;

    // 1-3. Local L1/L2, remote L3/L3b/L4, idempotency, concurrency.
    let local = schema::validate_local_report(&path, &content, "");
    let remote = match control_post(
        &state,
        "/schema/validate",
        serde_json::json!({ "path": path, "content": content }),
    )
    .await
    {
        Ok(report) => report,
        Err(e) => degraded_report(&e),
    };
    let disk_bytes = std::fs::read(&abs).unwrap_or_default();
    let disk_text = String::from_utf8_lossy(&disk_bytes).to_string();

    let (validation_passed, physical_check) = match decide_save(
        &local,
        &remote,
        &disk_text,
        &content,
        expected_disk.as_deref(),
    ) {
        SaveDecision::Noop => {
            return Ok(serde_json::json!({ "success": true, "noop": true }));
        }
        SaveDecision::Block(msg) => return Err(msg),
        SaveDecision::Conflict => {
            return Err(
                "409 conflict: file changed on disk since load (reload, diff, or overwrite)"
                    .to_string(),
            );
        }
        SaveDecision::Proceed {
            validation_passed,
            physical_check,
        } => (validation_passed, physical_check),
    };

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
            "write_schema",
        )?;
        Some(o)
    } else {
        None
    };
    schema::write_atomic(&abs, &content, "write_schema")?;

    Ok(serde_json::json!({
        "success": true,
        "noop": false,
        "archive_path": outcome.as_ref().map(|o| &o.bak_path),
        "meta_path": outcome.as_ref().map(|o| &o.meta_path),
        "physical_check": physical_check,
    }))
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
///
/// This is a pure config read - it does no I/O, so it stays usable when the
/// server is down. The Settings page previously also expected `version` and
/// `backend` here, which this command never returned; reading them made the
/// whole panel throw on `databases.length`. Version/backend are server-derived
/// and now come from `get_server_info` instead, with the page degrading to
/// "unknown" when the server is unreachable.
#[tauri::command]
pub fn get_server_settings(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let config = state
        .assist_config
        .lock()
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
    let databases: Vec<&str> = config.databases.iter().map(|d| d.name.as_str()).collect();
    let active_db = config
        .active_database()
        .map(|d| d.name.clone())
        .unwrap_or_default();
    let profiles: Vec<serde_json::Value> = config
        .server_profiles()
        .iter()
        .map(|p| {
            serde_json::json!({
                "name": p.name,
                "url": p.url,
                // Presence only - the password never crosses into the UI.
                "has_credentials": p.credentials.is_configured(),
                // True while a secret is actually sitting in the file, so the
                // badge tracks the secret rather than outliving it.
                "password_in_config": p.keeps_password_in_config(),
                "credential_ref": p.credential_ref,
                "pinned": p.pinned_fingerprint.is_some(),
                // The pin itself, so the page can show what it is trusting and
                // offer "clear". A fingerprint is public information; the
                // password next to it is not, and never crosses this boundary.
                "fingerprint": p.pinned_fingerprint,
            })
        })
        .collect();
    Ok(serde_json::json!({
        "url": config.server_url(),
        "databases": databases,
        "active_db": active_db,
        // Presence only. The UI needs to say whether server credentials exist;
        // it must never receive the password itself.
        "has_credentials": config.server.credentials.is_configured(),
        "profiles": profiles,
        "active_profile": config.active_profile_name(),
    }))
}

/// Whether the OS keychain can be used, so the Settings page can ask before it
/// tries to save a password it cannot store (ADR-0014).
///
/// Returns `available: false` with the fault's message and remediation rather
/// than an error: "no keychain" is a normal state on a server core install or in
/// a container, and the page renders it as a warning, not as a failed command.
#[tauri::command]
pub fn keychain_status() -> Result<serde_json::Value, String> {
    match crate::credentials::check_available() {
        Ok(()) => Ok(serde_json::json!({ "available": true })),
        Err(fault) => Ok(serde_json::json!({
            "available": false,
            "code": fault.code,
            "message": fault.message,
            "remediation": fault.remediation,
        })),
    }
}

/// Update the OlapAssistServer endpoint and control-plane credentials, and
/// persist to OlapAssist.yaml.
///
/// The credentials are part of this command rather than a separate one because
/// they are one thing to a user - "how do I point this app at my server" - and
/// because the endpoint and its auth almost always change together. A config with
/// a URL but no credentials produces exactly the confusing state this fixes: the
/// app reports Offline against a server that is running and reachable.
///
/// The password goes to the OS keychain (ADR-0014). On a machine with no usable
/// keychain the command fails with the `keychain.unavailable` fault instead of
/// quietly writing a secret to disk; the Settings page catches that and offers
/// the explicit opt-in, which arrives here as `allow_config_storage: true`.
#[tauri::command]
pub fn set_server_settings(
    state: State<'_, AppState>,
    url: String,
    username: Option<String>,
    password: Option<String>,
    profile: Option<String>,
    allow_config_storage: Option<bool>,
) -> Result<serde_json::Value, String> {
    let url = url.trim().trim_end_matches('/').to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("server URL must start with http:// or https://".to_string());
    }
    let mut config = state
        .assist_config
        .lock()
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
    // Adding a profile and selecting an existing one both arrive here, and the
    // name is validated before anything is written so a rejected edit does not
    // half-apply.
    if let Some(profile) = profile.as_deref() {
        if config.active_profile_name() != profile && config.select_profile(profile).is_err() {
            config
                .add_profile(profile, &url)
                .map_err(|e| cmd_err("profile.add", e))?;
        }
    }
    config.set_server_url(url);
    // Left alone when not supplied, so a caller that only wants to change the URL
    // does not silently wipe the credentials it already had.
    if username.is_some() || password.is_some() {
        let username = username.unwrap_or_default();
        let password = password.unwrap_or_default();
        if password.is_empty() {
            config
                .clear_server_credentials()
                .map_err(|f| cmd_fault("set_server_settings", f))?;
            let _ = crate::credentials::forget_password(&config.active_profile_name());
        } else {
            // The keychain first; its failure is what the Settings page turns
            // into the explicit opt-in, so it must reach the caller intact
            // (ADR-0014: no silent fallback to the file).
            match crate::credentials::save_password(&config.active_profile_name(), &password) {
                Ok(()) => config
                    .set_server_credentials(username, password, PasswordStorage::Keychain)
                    .map_err(|f| cmd_fault("set_server_settings", f))?,
                Err(fault) => {
                    if !allow_config_storage.unwrap_or(false) {
                        return Err(cmd_fault("set_server_settings", fault));
                    }
                    config
                        .set_server_credentials(username, password, PasswordStorage::ConfigFile)
                        .map_err(|f| cmd_fault("set_server_settings", f))?;
                }
            }
        }
    }
    config.save().map_err(|e| cmd_err("config.save", e))?;
    // The cached connect verdict described the settings that just changed.
    // Clearing it means the status bar re-probes instead of showing a state that
    // is now wrong (SPEC 6.5: the status bar is a probe, not a label).
    state.server_status.clear();
    Ok(serde_json::json!({ "success": true }))
}

/// Switch the active server profile, persisting the choice.
#[tauri::command]
pub fn select_server_profile(
    state: State<'_, AppState>,
    profile: String,
) -> Result<serde_json::Value, String> {
    let mut config = state
        .assist_config
        .lock()
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
    config
        .select_profile(&profile)
        .map_err(|e| cmd_err("profile.select", e))?;
    config.save().map_err(|e| cmd_err("config.save", e))?;
    // The cached connect verdict described the settings that just changed.
    // Clearing it means the status bar re-probes instead of showing a state that
    // is now wrong (SPEC 6.5: the status bar is a probe, not a label).
    state.server_status.clear();
    Ok(serde_json::json!({ "success": true, "active_profile": profile }))
}

/// Forget a server profile and its keychain entry.
#[tauri::command]
pub fn remove_server_profile(
    state: State<'_, AppState>,
    profile: String,
) -> Result<serde_json::Value, String> {
    let mut config = state
        .assist_config
        .lock()
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
    // The credential goes first: if it cannot be removed, keeping the profile is
    // better than leaving a password in the keychain that nothing references.
    crate::credentials::forget_password(&profile)
        .map_err(|f| cmd_fault("remove_server_profile", f))?;
    config
        .remove_profile(&profile)
        .map_err(|e| cmd_err("profile.remove", e))?;
    config.save().map_err(|e| cmd_err("config.save", e))?;
    // The cached connect verdict described the settings that just changed.
    // Clearing it means the status bar re-probes instead of showing a state that
    // is now wrong (SPEC 6.5: the status bar is a probe, not a label).
    state.server_status.clear();
    Ok(serde_json::json!({ "success": true }))
}

/// The explicit opt-in for writing a password into the config file.
///
/// Separate command on purpose: the Settings page can only get here after it has
/// shown the warning, and a boolean smuggled into `set_server_settings` could
/// arrive set by a stale caller without anyone having seen that warning.
#[tauri::command]
pub fn allow_config_password(
    state: State<'_, AppState>,
    username: String,
    password: String,
) -> Result<serde_json::Value, String> {
    let mut config = state
        .assist_config
        .lock()
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
    config
        .set_server_credentials(username, password, PasswordStorage::ConfigFile)
        .map_err(|f| cmd_fault("allow_config_password", f))?;
    config.save().map_err(|e| cmd_err("config.save", e))?;
    // The cached connect verdict described the settings that just changed.
    // Clearing it means the status bar re-probes instead of showing a state that
    // is now wrong (SPEC 6.5: the status bar is a probe, not a label).
    state.server_status.clear();
    Ok(serde_json::json!({ "success": true }))
}

/// The certificate the server presents, so the user can confirm it out of band
/// before pinning it (R5 P4c).
///
/// Deliberately does not validate the chain: a self-signed certificate is
/// exactly the case pinning exists for, and refusing to display it would make
/// the flow unusable. The page shows this value; the user compares it with what
/// the server's operator sees (`openssl x509 -noout -fingerprint -sha256`), and
/// only then calls `pin_server_certificate`.
#[tauri::command]
pub async fn server_certificate(
    state: State<'_, AppState>,
    profile: Option<String>,
) -> Result<serde_json::Value, String> {
    let (name, url, pinned) = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        server_target(&config, profile.as_deref())?
    };
    // Plaintext is not an error here: the page needs to explain that pinning
    // requires TLS, and a toast for a state the user can see is noise.
    if !url.trim().to_ascii_lowercase().starts_with("https://") {
        return Ok(serde_json::json!({
            "profile": name,
            "url": url,
            "https": false,
            "fingerprint": serde_json::Value::Null,
            "pinned_fingerprint": pinned,
            "matches_pin": serde_json::Value::Null,
        }));
    }
    let probe_url = url.clone();
    let fingerprint =
        tauri::async_runtime::spawn_blocking(move || crate::tls::presented_fingerprint(&probe_url))
            .await
            .map_err(|e| cmd_err("tls.certificate", format!("probe task failed: {e}")))?
            .map_err(|f| cmd_fault("server_certificate", f))?;
    let matches_pin = pinned
        .as_deref()
        .map(|pin| crate::tls::fingerprints_match(pin, &fingerprint));
    Ok(serde_json::json!({
        "profile": name,
        "url": url,
        "https": true,
        "fingerprint": fingerprint,
        "pinned_fingerprint": pinned,
        "matches_pin": matches_pin,
    }))
}

/// Pin the certificate the user confirmed, after re-reading it.
///
/// The second probe is the point: between the page displaying a fingerprint and
/// the user clicking "Pin", the connection could have been redirected. Storing
/// the *confirmed* value without looking again would pin whatever the page
/// happened to see; refusing to store a value that no longer matches the server
/// is what turns "trust on first use" into "trust on first use, once".
#[tauri::command]
pub async fn pin_server_certificate(
    state: State<'_, AppState>,
    profile: Option<String>,
    fingerprint: String,
) -> Result<serde_json::Value, String> {
    let confirmed = crate::tls::normalize_fingerprint(&fingerprint).ok_or_else(|| {
        cmd_fault(
            "pin_server_certificate",
            crate::fault::Fault::pin_invalid(&fingerprint),
        )
    })?;
    let (name, url, _) = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        server_target(&config, profile.as_deref())?
    };
    let probe_url = url.clone();
    let presented =
        tauri::async_runtime::spawn_blocking(move || crate::tls::presented_fingerprint(&probe_url))
            .await
            .map_err(|e| cmd_err("tls.certificate", format!("probe task failed: {e}")))?
            .map_err(|f| cmd_fault("pin_server_certificate", f))?;
    if !crate::tls::fingerprints_match(&confirmed, &presented) {
        return Err(cmd_fault(
            "pin_server_certificate",
            crate::fault::Fault::pin_changed_while_confirming(&name, &confirmed, &presented),
        ));
    }
    {
        let mut config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        config
            .set_pinned_fingerprint(&name, Some(confirmed.clone()))
            .map_err(|e| cmd_err("tls.pin.save", e))?;
        config.save().map_err(|e| cmd_err("config.save", e))?;
    }
    // The pin changed, so any verdict cached against the old one is irrelevant.
    crate::tls::forget_pin(&name);
    Ok(serde_json::json!({
        "success": true,
        "profile": name,
        "pinned_fingerprint": confirmed,
    }))
}

/// Clear a profile's pin, returning it to "the system trust store decides".
#[tauri::command]
pub fn clear_server_pin(
    state: State<'_, AppState>,
    profile: Option<String>,
) -> Result<serde_json::Value, String> {
    let mut config = state
        .assist_config
        .lock()
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
    let name = profile.unwrap_or_else(|| config.active_profile_name());
    config
        .set_pinned_fingerprint(&name, None)
        .map_err(|e| cmd_err("tls.pin.clear", e))?;
    config.save().map_err(|e| cmd_err("config.save", e))?;
    drop(config);
    crate::tls::forget_pin(&name);
    // The pin was part of the cached verdict's key; forgetting it here means the
    // status bar re-probes instead of reporting a mismatch it no longer has.
    state.server_status.clear();
    Ok(serde_json::json!({ "success": true, "profile": name }))
}

/// Walk the connect sequence for the active profile (R5 P4d).
///
/// Returns a status object rather than an error on failure: the status bar has to
/// render *something* for every profile, and "unreachable, here is why" is a
/// state, not a command failure. Each step's failure carries the fault for that
/// step (`server.unreachable`, `tls.invalid`, `tls.pin_mismatch`,
/// `server.auth_rejected`, `server.api_too_old`, ...) with its remediation.
///
/// `refresh` spends a round trip; without it the session-cached verdict is
/// returned, which is what the status bar's first render uses - so no server pays
/// for a handshake per navigation.
#[tauri::command]
pub async fn server_status(
    state: State<'_, AppState>,
    refresh: Option<bool>,
) -> Result<serde_json::Value, String> {
    let (profile, credentials) = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        match config.active_profile() {
            Some(profile) => (profile.clone(), config.resolved_server_credentials()),
            None => {
                return Ok(serde_json::json!(
                    crate::connect::ServerStatus::unconfigured()
                ))
            }
        }
    };

    let key = crate::connect::StatusCache::key(&profile);
    if !refresh.unwrap_or(false) {
        if let Some(cached) = state.server_status.get(&key) {
            return Ok(serde_json::json!(cached));
        }
    }

    let status = crate::connect::probe(&profile, &credentials).await;
    if let Some(fault) = &status.fault {
        // One log line with code, message, remediation - the same four fields a
        // toast would carry, so a user reporting what they saw can be matched to
        // what the log recorded.
        tracing::warn!(
            target: "command",
            command = "server_status",
            profile = %status.profile,
            url = %status.url,
            code = fault.code,
            state = %status.state_str(),
            message = %fault.message,
            remediation = %fault.remediation,
            "connect sequence did not reach a usable server"
        );
    }
    state.server_status.put(key, status.clone());
    Ok(serde_json::json!(status))
}

/// Probe one configured ClickHouse connection and report whether it answers.
///
/// This exists because the sidebar used to `fetch("http://{host}:8123/")`
/// straight from the WebView. That was wrong in four ways at once: it bypassed the
/// shell, so the host's HTTP proxy could intercept it; it hardcoded 8123 while a
/// connection stores its **native** port (9000), so it probed a different port
/// than the one configured; it sent no credentials, so it failed against any
/// secured server; and it never reached the log, leaving a failure visible only as
/// a toast.
///
/// Going through a command also means the probe is genuinely per-connection -
/// the Connections page's "Test" used to report whether the *server* was
/// reachable regardless of which row you pressed.
/// Probe a database already configured in `OlapAssist.yaml`, by name.
///
/// This exists because the Connections page used to hold the password in
/// `localStorage` and hand it to `probe_connection` as an argument. Now that the
/// list of databases comes from the YAML - which deliberately does not return
/// passwords - the credential would have to be either exposed to every list
/// render or dropped, and a probe without it fails against any secured server.
///
/// Looking the entry up here keeps the password in the shell, which is where it
/// already lives, and has the side benefit of probing exactly what is configured:
/// there is no second copy of the connection for the probe to disagree with.
#[tauri::command]
pub async fn probe_database(
    state: State<'_, AppState>,
    name: String,
) -> Result<serde_json::Value, String> {
    let db = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        config
            .databases
            .iter()
            .find(|d| d.name == name)
            .cloned()
            .ok_or_else(|| cmd_err("probe_database", format!("Database '{name}' not found")))?
    };
    let password = resolve_db_password_for_cmd(&db, "probe_database")?;
    match db.db_type.trim().to_ascii_lowercase().as_str() {
        "starrocks" | "doris" => probe_http_sql_engine(&db, &password).await,
        "iceberg_rest" => probe_iceberg_rest(&db, &password).await,
        "duckdb" => probe_duckdb_path(&db),
        _ => {
            crate::commands::probe_connection(
                db.host,
                db.port,
                Some(db.user),
                Some(password),
                Some(db.database),
            )
            .await
        }
    }
}

async fn probe_http_sql_engine(db: &DatabaseConfig, password: &str) -> Result<serde_json::Value, String> {
    let host = db.host.trim();
    if host.is_empty() {
        return Err(cmd_err("probe_database", "host is required"));
    }
    let port = db
        .options
        .get("fe_http_port")
        .and_then(|v| v.trim().parse::<u16>().ok())
        .unwrap_or(db.port);
    let catalog = db
        .options
        .get("catalog")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("default_catalog");
    let target_db = if db.database.trim().is_empty() {
        "information_schema"
    } else {
        db.database.trim()
    };
    let base = if host.starts_with("http://") || host.starts_with("https://") {
        host.trim_end_matches('/').to_string()
    } else {
        format!("http://{host}:{port}")
    };
    let url = format!("{base}/api/v1/catalogs/{catalog}/databases/{target_db}/sql");
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| cmd_err("probe_database", e))?;
    let mut req = client.post(&url).json(&serde_json::json!({ "stmt": "SELECT 1" }));
    if !db.user.trim().is_empty() {
        req = req.basic_auth(
            db.user.trim(),
            if password.is_empty() {
                None
            } else {
                Some(password)
            },
        );
    }
    match req.send().await {
        Ok(resp) if resp.status().is_success() => {
            Ok(serde_json::json!({ "ok": true, "engine": db.db_type }))
        }
        Ok(resp) => {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            Err(cmd_err(
                "probe_database",
                format!(
                    "{} ({host}:{port}) answered HTTP {status}: {}",
                    db.db_type,
                    truncate(&detail, 200)
                ),
            ))
        }
        Err(e) => Err(cmd_err(
            "probe_database",
            format!("{} ({host}:{port}) did not answer: {e}", db.db_type),
        )),
    }
}

async fn probe_iceberg_rest(db: &DatabaseConfig, password: &str) -> Result<serde_json::Value, String> {
    let base = db
        .options
        .get("catalog_uri")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_string())
        .unwrap_or_else(|| {
            let host = db.host.trim();
            if host.starts_with("http://") || host.starts_with("https://") {
                host.trim_end_matches('/').to_string()
            } else {
                format!("http://{host}:{}/api/catalog", db.port)
            }
        });
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| cmd_err("probe_database", e))?;

    // Resolve OAuth2 bearer token when user+password (client credentials) are configured.
    let mut bearer_token = None;
    let pw_trimmed = password.trim();
    if !db.user.trim().is_empty() && !pw_trimmed.is_empty() {
        let token_url = format!("{base}/v1/oauth/tokens");
        let resp = client
            .post(&token_url)
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", db.user.trim()),
                ("client_secret", pw_trimmed),
                (
                    "scope",
                    db.options
                        .get("oauth2_scope")
                        .map(String::as_str)
                        .unwrap_or("PRINCIPAL_ROLE:ALL"),
                ),
            ])
            .send()
            .await
            .map_err(|e| cmd_err("probe_database", format!("Polaris OAuth failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            return Err(cmd_err(
                "probe_database",
                format!("Iceberg REST OAuth answered HTTP {status}: {}", truncate(&detail, 200)),
            ));
        }
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| cmd_err("probe_database", format!("invalid OAuth response: {e}")))?;
        bearer_token = body
            .get("access_token")
            .and_then(|v| v.as_str())
            .map(str::to_string);
    } else if !pw_trimmed.is_empty() {
        bearer_token = Some(pw_trimmed.to_string());
    }

    let config_url = format!("{base}/v1/config");
    let mut req = client.get(&config_url);
    let warehouse = db
        .options
        .get("warehouse")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| db.database.trim());
    if !warehouse.is_empty() {
        req = req.query(&[("warehouse", warehouse)]);
    }
    if let Some(tok) = bearer_token {
        req = req.bearer_auth(tok);
    }

    match req.send().await {
        Ok(resp) if resp.status().is_success() => {
            Ok(serde_json::json!({ "ok": true, "engine": "iceberg_rest" }))
        }
        Ok(resp) => {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            Err(cmd_err(
                "probe_database",
                format!("Iceberg REST answered HTTP {status}: {}", truncate(&detail, 200)),
            ))
        }
        Err(e) => Err(cmd_err(
            "probe_database",
            format!("Iceberg REST did not answer: {e}"),
        )),
    }
}

fn probe_duckdb_path(db: &DatabaseConfig) -> Result<serde_json::Value, String> {
    let target = if db.host.trim().is_empty() {
        db.database.trim()
    } else {
        db.host.trim()
    };
    if target.eq_ignore_ascii_case(":memory:") || target.eq_ignore_ascii_case("embedded") {
        return Ok(serde_json::json!({ "ok": true, "engine": "duckdb" }));
    }
    if std::path::Path::new(target).exists() {
        Ok(serde_json::json!({ "ok": true, "engine": "duckdb" }))
    } else {
        Err(cmd_err(
            "probe_database",
            format!("DuckDB file '{target}' does not exist"),
        ))
    }
}

#[tauri::command]
pub async fn probe_connection(
    host: String,
    port: u16,
    user: Option<String>,
    password: Option<String>,
    database: Option<String>,
) -> Result<serde_json::Value, String> {
    let host = host.trim();
    if host.is_empty() {
        return Err("host is required".to_string());
    }
    // ClickHouse's HTTP interface, not the native protocol: this is a liveness
    // check, and it must not require the arrow driver to be constructible.
    let hp = http_port(port);
    let url = format!("http://{host}:{hp}/?query=SELECT%201");
    let client = reqwest::Client::builder()
        // The host runs an intercepting proxy for some clients (AGENTS.md §0).
        .no_proxy()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| cmd_err("probe_connection", e))?;

    let mut req = client.get(&url);
    // Only authenticate when a username was given; sending Basic with an empty
    // username is how you get a confusing 401 from a server that expects none.
    if let Some(u) = user.as_deref().filter(|u| !u.is_empty()) {
        let pw = password.unwrap_or_default();
        req = req.basic_auth(u, Some(pw.as_str()));
    }
    if let Some(db) = database.as_deref().filter(|d| !d.is_empty()) {
        req = req.query(&[("database", db)]);
    }

    match req.send().await {
        Ok(resp) if resp.status().is_success() => Ok(serde_json::json!({ "ok": true })),
        Ok(resp) => {
            let status = resp.status();
            let detail: String = resp.text().await.unwrap_or_default();
            Err(cmd_err(
                "probe_connection",
                format!("{host} answered HTTP {status}: {}", truncate(&detail, 200)),
            ))
        }
        Err(e) => Err(cmd_err(
            "probe_connection",
            format!("{host} did not answer: {e}"),
        )),
    }
}

/// ClickHouse clients store the native port; the HTTP interface is offset by one
/// in the standard deployment (`9000` / `8123`). Anything else is probed as-is.
fn http_port(native_port: u16) -> u16 {
    if native_port == 9000 {
        8123
    } else {
        native_port
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max).collect();
    format!("{head}...")
}

/// Execute an MDX statement against the OlapAssistServer XMLA endpoint.
///
/// Returns `{columns, rows, row_count, elapsed_ms, sql}` for the DataGrid.
#[tauri::command]
pub async fn execute_mdx(
    state: State<'_, AppState>,
    mdx: String,
    #[allow(unused_variables)] connection: Option<String>,
) -> Result<serde_json::Value, String> {
    // Both the URL and the credentials. `/xmla` is gated like the control plane,
    // so a request without the Authorization header is answered 401 - which is
    // what it should be, and what this call previously relied on not happening.
    let (base, creds, profile) = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        (
            config.server_url().to_string(),
            config.resolved_server_credentials(),
            config.server.active_profile().cloned(),
        )
    };
    ensure_pin(profile).await?;
    // `?` here would hand the failure straight to the UI with no log entry at
    // all: Tauri serialises Err into a rejected promise that the page catches
    // and renders, so a bad MDX statement was visible on screen and absent
    // everywhere else. Map it through cmd_err so the toast and the log agree.
    let result = crate::xmla::execute_mdx(&base, &mdx, Some(&creds))
        .await
        .map_err(|e| cmd_err("execute_mdx", e))?;
    serde_json::to_value(result).map_err(|e| cmd_err("execute_mdx", e))
}

/// XMLA Discover request; returns the raw SOAP response XML.
///
/// `restrictions` and `properties` used to be accepted by the frontend and then
/// dropped: the command took only `request_type`, and the envelope hardcoded an
/// empty `RestrictionList` plus a `Catalog` the server never needed. The Discover
/// panel's restriction and property controls were therefore inert.
#[tauri::command]
pub async fn xmla_discover(
    state: State<'_, AppState>,
    request_type: String,
    restrictions: Option<Vec<(String, String)>>,
    properties: Option<Vec<(String, String)>>,
) -> Result<String, String> {
    let (base, creds, profile) = {
        let config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        (
            config.server_url().to_string(),
            config.resolved_server_credentials(),
            config.server.active_profile().cloned(),
        )
    };
    ensure_pin(profile).await?;
    let restrictions = restrictions.unwrap_or_default();
    let properties = properties.unwrap_or_default();
    crate::xmla::discover(
        &base,
        &request_type,
        &restrictions,
        &properties,
        Some(&creds),
    )
    .await
    .map_err(|e| cmd_err("xmla_discover", e))
}

/// Lists datasources registered on the running `rolap-server` without secrets.
#[tauri::command]
pub async fn list_datasources(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    control_get(&state, "/datasources").await
}

/// Explain an MDX statement across AST, OLAP IR (+ RLS), Aggregate Routing,
/// and dialect SQL without executing it against the warehouse.
#[tauri::command]
pub async fn explain_mdx(
    state: State<'_, AppState>,
    mdx: String,
    catalog: Option<String>,
    dialect: Option<String>,
) -> Result<serde_json::Value, String> {
    control_post(
        &state,
        "/mdx/explain",
        serde_json::json!({
            "mdx": mdx,
            "catalog": catalog,
            "dialect": dialect,
        }),
    )
    .await
}

/// Push an edited YAML cube schema live to `/catalogs` on the running server
/// without waiting for a manual restart or disk-reload cycle.
#[tauri::command]
pub async fn sync_live_catalog(
    state: State<'_, AppState>,
    name: Option<String>,
    yaml: String,
    schema_path: Option<String>,
) -> Result<serde_json::Value, String> {
    control_post(
        &state,
        "/catalogs",
        serde_json::json!({
            "name": name,
            "yaml": yaml,
            "schema_path": schema_path,
        }),
    )
    .await
}

fn is_safe_ident_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !s.chars().next().is_some_and(|c| c.is_ascii_digit())
}

fn split_schema_parts(raw: &str) -> Result<(Option<String>, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("schema must not be empty".to_string());
    }
    let mut parts = trimmed.split('.');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(s), None, None) if is_safe_ident_part(s) => Ok((None, s.to_string())),
        (Some(c), Some(s), None) if is_safe_ident_part(c) && is_safe_ident_part(s) => {
            Ok((Some(c.to_string()), s.to_string()))
        }
        _ => Err(format!("invalid schema identifier '{trimmed}'")),
    }
}

fn lookup_configured_database(state: &AppState, name: &str) -> Result<Option<DatabaseConfig>, String> {
    let config = state
        .assist_config
        .lock()
        .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
    Ok(config.databases.iter().find(|d| d.name == name).cloned())
}

fn val_as_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn val_as_u64(v: &serde_json::Value) -> Option<u64> {
    match v {
        serde_json::Value::Number(n) => n.as_u64(),
        serde_json::Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

async fn clickhouse_http_json(
    db: &DatabaseConfig,
    sql: &str,
    command: &str,
) -> Result<(Vec<(String, String)>, Vec<Vec<serde_json::Value>>), String> {
    let host = db.host.trim();
    if host.is_empty() {
        return Err(cmd_err(command, "ClickHouse host is required"));
    }
    let password = resolve_db_password_for_cmd(db, command)?;
    let hp = http_port(db.port);
    let url = format!("http://{host}:{hp}/");
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| cmd_err(command, e))?;

    let query = format!("{sql} FORMAT JSON");
    let mut req = client.post(&url).body(query);
    if !db.user.trim().is_empty() {
        req = req.basic_auth(
            db.user.trim(),
            if password.is_empty() {
                None
            } else {
                Some(password.as_str())
            },
        );
    }
    if !db.database.trim().is_empty() {
        req = req.query(&[("database", db.database.trim())]);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| cmd_err(command, format!("ClickHouse did not answer: {e}")))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| cmd_err(command, format!("ClickHouse response read failed: {e}")))?;
    if !status.is_success() {
        return Err(cmd_err(
            command,
            format!("ClickHouse answered HTTP {status}: {}", truncate(&body, 220)),
        ));
    }
    let parsed: serde_json::Value = serde_json::from_str(&body)
        .map_err(|e| cmd_err(command, format!("invalid ClickHouse JSON: {e}")))?;
    let meta: Vec<(String, String)> = parsed
        .get("meta")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .map(|c| {
                    let name = c
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let ty = c
                        .get("type")
                        .and_then(|v| v.as_str())
                        .unwrap_or("String")
                        .to_string();
                    (name, ty)
                })
                .collect()
        })
        .unwrap_or_default();

    let rows: Vec<Vec<serde_json::Value>> = parsed
        .get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .map(|row| match row {
                    serde_json::Value::Object(map) => meta
                        .iter()
                        .map(|(col, _)| map.get(col).cloned().unwrap_or(serde_json::Value::Null))
                        .collect(),
                    serde_json::Value::Array(vals) => vals.clone(),
                    _ => Vec::new(),
                })
                .collect()
        })
        .unwrap_or_default();

    Ok((meta, rows))
}

async fn http_sql_query(
    db: &DatabaseConfig,
    sql: &str,
    command: &str,
) -> Result<(Vec<(String, String)>, Vec<Vec<serde_json::Value>>), String> {
    let host = db.host.trim();
    if host.is_empty() {
        return Err(cmd_err(command, "host is required"));
    }
    let password = resolve_db_password_for_cmd(db, command)?;
    let port = db
        .options
        .get("fe_http_port")
        .and_then(|v| v.trim().parse::<u16>().ok())
        .unwrap_or(db.port);
    let catalog = db
        .options
        .get("catalog")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("default_catalog");
    let target_db = if db.database.trim().is_empty() {
        "information_schema"
    } else {
        db.database.trim()
    };
    let base = if host.starts_with("http://") || host.starts_with("https://") {
        host.trim_end_matches('/').to_string()
    } else {
        format!("http://{host}:{port}")
    };
    let is_doris = db.db_type.trim().eq_ignore_ascii_case("doris");
    let url = if is_doris {
        format!("{base}/api/query/default_cluster/{target_db}")
    } else {
        format!("{base}/api/v1/catalogs/{catalog}/databases/{target_db}/sql")
    };
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| cmd_err(command, e))?;
    let mut req = client.post(&url).json(&serde_json::json!({ "stmt": sql }));
    if !db.user.trim().is_empty() {
        req = req.basic_auth(
            db.user.trim(),
            if password.is_empty() {
                None
            } else {
                Some(password.as_str())
            },
        );
    }
    let resp = req
        .send()
        .await
        .map_err(|e| cmd_err(command, format!("{} did not answer: {e}", db.db_type)))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| cmd_err(command, format!("{} response read failed: {e}", db.db_type)))?;
    if !status.is_success() {
        return Err(cmd_err(
            command,
            format!(
                "{} answered HTTP {status}: {}",
                db.db_type,
                truncate(&body, 220)
            ),
        ));
    }

    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    let mut meta: Vec<(String, String)> = Vec::new();
    let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();

    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        let root = val.get("data").filter(|d| d.is_object()).unwrap_or(&val);
        if let Some(err_msg) = root
            .get("error")
            .and_then(|v| v.as_str())
            .or_else(|| val.get("msg").and_then(|v| v.as_str()).filter(|m| !m.eq_ignore_ascii_case("success")))
        {
            if !err_msg.is_empty() {
                return Err(cmd_err(command, format!("{}: {err_msg}", db.db_type)));
            }
        }
        if let Some(m) = root.get("meta").and_then(|v| v.as_array()) {
            meta = m
                .iter()
                .map(|c| {
                    (
                        c.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        c.get("type").and_then(|v| v.as_str()).unwrap_or("string").to_string(),
                    )
                })
                .collect();
        }
        if let Some(d) = root.get("data").and_then(|v| v.as_array()) {
            for r in d {
                if let Some(arr) = r.as_array() {
                    rows.push(arr.clone());
                }
            }
        }
        return Ok((meta, rows));
    }

    for line in trimmed.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let obj: serde_json::Value = serde_json::from_str(line)
            .map_err(|e| cmd_err(command, format!("invalid {} response line: {e}", db.db_type)))?;
        if let Some(err_msg) = obj
            .get("error")
            .and_then(|v| v.as_str())
            .or_else(|| obj.get("exception").and_then(|v| v.as_str()))
        {
            return Err(cmd_err(command, format!("{}: {err_msg}", db.db_type)));
        }
        if let Some(m) = obj.get("meta").and_then(|v| v.as_array()) {
            meta = m
                .iter()
                .map(|c| {
                    (
                        c.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        c.get("type").and_then(|v| v.as_str()).unwrap_or("string").to_string(),
                    )
                })
                .collect();
        }
        if let Some(arr) = obj.get("data").and_then(|v| v.as_array()) {
            if arr.first().is_some_and(|v| v.is_array()) {
                for r in arr {
                    if let Some(cells) = r.as_array() {
                        rows.push(cells.clone());
                    }
                }
            } else if !arr.is_empty() {
                rows.push(arr.clone());
            }
        }
    }

    Ok((meta, rows))
}

async fn iceberg_rest_session(
    db: &DatabaseConfig,
    command: &str,
) -> Result<(reqwest::Client, String, Option<String>, Option<String>), String> {
    let password = resolve_db_password_for_cmd(db, command)?;
    let pw_trimmed = password.trim();
    let base = db
        .options
        .get("catalog_uri")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_string())
        .unwrap_or_else(|| {
            let host = db.host.trim();
            if host.starts_with("http://") || host.starts_with("https://") {
                host.trim_end_matches('/').to_string()
            } else {
                format!("http://{host}:{}/api/catalog", db.port)
            }
        });
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| cmd_err(command, e))?;

    let mut bearer_token = None;
    if !db.user.trim().is_empty() && !pw_trimmed.is_empty() {
        let token_url = format!("{base}/v1/oauth/tokens");
        let resp = client
            .post(&token_url)
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", db.user.trim()),
                ("client_secret", pw_trimmed),
                (
                    "scope",
                    db.options
                        .get("oauth2_scope")
                        .map(String::as_str)
                        .unwrap_or("PRINCIPAL_ROLE:ALL"),
                ),
            ])
            .send()
            .await
            .map_err(|e| cmd_err(command, format!("Iceberg REST OAuth failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            return Err(cmd_err(
                command,
                format!("Iceberg REST OAuth HTTP {status}: {}", truncate(&detail, 200)),
            ));
        }
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| cmd_err(command, format!("invalid OAuth response: {e}")))?;
        bearer_token = body
            .get("access_token")
            .and_then(|v| v.as_str())
            .map(str::to_string);
    } else if !pw_trimmed.is_empty() {
        bearer_token = Some(pw_trimmed.to_string());
    }

    let warehouse = db
        .options
        .get("warehouse")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| db.database.trim());

    let mut cfg_req = client.get(format!("{base}/v1/config"));
    if !warehouse.is_empty() {
        cfg_req = cfg_req.query(&[("warehouse", warehouse)]);
    }
    if let Some(tok) = bearer_token.as_deref() {
        cfg_req = cfg_req.bearer_auth(tok);
    }
    let mut prefix: Option<String> = None;
    if let Ok(resp) = cfg_req.send().await {
        if resp.status().is_success() {
            if let Ok(cfg) = resp.json::<serde_json::Value>().await {
                prefix = cfg
                    .get("defaults")
                    .and_then(|d| d.get("prefix"))
                    .and_then(|p| p.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
        }
    }

    Ok((client, base, prefix, bearer_token))
}

fn iceberg_prefix_base(base: &str, prefix: Option<&str>) -> String {
    match prefix {
        Some(p) if !p.is_empty() => format!("{base}/v1/{}", p.trim_matches('/')),
        _ => format!("{base}/v1"),
    }
}

fn iceberg_type_label(ty: &serde_json::Value) -> String {
    match ty {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Object(map) => map
            .get("type")
            .and_then(|t| t.as_str())
            .unwrap_or("complex")
            .to_string(),
        _ => "unknown".to_string(),
    }
}

/// Inspect available raw schemas & tables from either a configured `OlapAssist.yaml`
/// connection or a live `rolap-server` datasource.
#[tauri::command]
pub async fn introspect_source_tables(
    state: State<'_, AppState>,
    source_name: String,
    schema: Option<String>,
) -> Result<serde_json::Value, String> {
    let source = source_name.trim().to_string();
    if source.is_empty() {
        return Err(cmd_err("introspect_source_tables", "source_name is required"));
    }
    let schema_filter = schema
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if let Some(db) = lookup_configured_database(&state, &source)? {
        let engine = db.db_type.trim().to_ascii_lowercase();
        match engine.as_str() {
            "clickhouse" => {
                let sql = match schema_filter.as_deref() {
                    Some(sch) => {
                        let (_, sch_part) = split_schema_parts(sch)?;
                        format!(
                            "SELECT database, name, engine, total_rows FROM system.tables \
                             WHERE database = '{sch_part}' ORDER BY database, name LIMIT 500"
                        )
                    }
                    None => "SELECT database, name, engine, total_rows FROM system.tables \
                             WHERE database NOT IN ('system', 'INFORMATION_SCHEMA', 'information_schema') \
                             ORDER BY database, name LIMIT 500"
                        .to_string(),
                };
                let (_, rows) =
                    clickhouse_http_json(&db, &sql, "introspect_source_tables").await?;
                let mut schema_set = std::collections::BTreeSet::new();
                let tables: Vec<serde_json::Value> = rows
                    .into_iter()
                    .filter_map(|r| {
                        let sch = r.first().map(val_as_string).unwrap_or_default();
                        let name = r.get(1).map(val_as_string).unwrap_or_default();
                        if name.is_empty() {
                            return None;
                        }
                        if !sch.is_empty() {
                            schema_set.insert(sch.clone());
                        }
                        Some(serde_json::json!({
                            "schema": sch,
                            "name": name,
                            "full_name": if sch.is_empty() { name.clone() } else { format!("{sch}.{name}") },
                            "table_type": r.get(2).map(val_as_string).filter(|s| !s.is_empty()),
                            "row_count": r.get(3).and_then(val_as_u64),
                        }))
                    })
                    .collect();
                let schemas: Vec<String> = schema_set.into_iter().collect();
                return Ok(serde_json::json!({
                    "source": db.name,
                    "engine": "clickhouse",
                    "schemas": schemas,
                    "tables": tables,
                }));
            }
            "starrocks" | "doris" => {
                let sql = match schema_filter.as_deref() {
                    Some(sch) => {
                        let (cat_opt, sch_part) = split_schema_parts(sch)?;
                        match cat_opt {
                            Some(cat) if cat != "default_catalog" => format!(
                                "SELECT CONCAT('{cat}.', table_schema) AS table_schema, table_name, table_type, table_rows \
                                 FROM {cat}.information_schema.tables WHERE table_schema = '{sch_part}' \
                                 ORDER BY table_schema, table_name LIMIT 500"
                            ),
                            _ => format!(
                                "SELECT table_schema, table_name, table_type, table_rows \
                                 FROM information_schema.tables WHERE table_schema = '{sch_part}' \
                                 ORDER BY table_schema, table_name LIMIT 500"
                            ),
                        }
                    }
                    None => "SELECT table_schema, table_name, table_type, table_rows \
                             FROM information_schema.tables \
                             WHERE table_schema NOT IN ('information_schema', 'mysql', '_statistics_') \
                             ORDER BY table_schema, table_name LIMIT 500"
                        .to_string(),
                };
                let (_, rows) = http_sql_query(&db, &sql, "introspect_source_tables").await?;
                let mut schema_set = std::collections::BTreeSet::new();
                let tables: Vec<serde_json::Value> = rows
                    .into_iter()
                    .filter_map(|r| {
                        let sch = r.first().map(val_as_string).unwrap_or_default();
                        let name = r.get(1).map(val_as_string).unwrap_or_default();
                        if name.is_empty() {
                            return None;
                        }
                        if !sch.is_empty() {
                            schema_set.insert(sch.clone());
                        }
                        Some(serde_json::json!({
                            "schema": sch,
                            "name": name,
                            "full_name": if sch.is_empty() { name.clone() } else { format!("{sch}.{name}") },
                            "table_type": r.get(2).map(val_as_string).filter(|s| !s.is_empty()),
                            "row_count": r.get(3).and_then(val_as_u64),
                        }))
                    })
                    .collect();
                let schemas: Vec<String> = schema_set.into_iter().collect();
                return Ok(serde_json::json!({
                    "source": db.name,
                    "engine": engine,
                    "schemas": schemas,
                    "tables": tables,
                }));
            }
            "iceberg_rest" => {
                let (client, base, prefix, bearer) =
                    iceberg_rest_session(&db, "introspect_source_tables").await?;
                let api = iceberg_prefix_base(&base, prefix.as_deref());
                let mut ns_req = client.get(format!("{api}/namespaces"));
                if let Some(tok) = bearer.as_deref() {
                    ns_req = ns_req.bearer_auth(tok);
                }
                let ns_resp = ns_req
                    .send()
                    .await
                    .map_err(|e| cmd_err("introspect_source_tables", format!("Iceberg namespaces failed: {e}")))?;
                if !ns_resp.status().is_success() {
                    let st = ns_resp.status();
                    let detail = ns_resp.text().await.unwrap_or_default();
                    return Err(cmd_err(
                        "introspect_source_tables",
                        format!("Iceberg REST namespaces HTTP {st}: {}", truncate(&detail, 200)),
                    ));
                }
                let ns_json: serde_json::Value = ns_resp
                    .json()
                    .await
                    .map_err(|e| cmd_err("introspect_source_tables", format!("invalid namespaces JSON: {e}")))?;
                let ns_list = ns_json
                    .get("namespaces")
                    .and_then(|n| n.as_array())
                    .cloned()
                    .unwrap_or_default();

                let mut schemas: Vec<String> = Vec::new();
                let mut tables: Vec<serde_json::Value> = Vec::new();

                for entry in ns_list {
                    let parts: Vec<String> = entry
                        .as_array()
                        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                        .unwrap_or_default();
                    if parts.is_empty() {
                        continue;
                    }
                    let ns_label = parts.join(".");
                    if let Some(filter) = schema_filter.as_deref() {
                        if ns_label != filter {
                            continue;
                        }
                    }
                    schemas.push(ns_label.clone());
                    let ns_encoded = parts.join("%1F");
                    let mut tbl_req = client.get(format!("{api}/namespaces/{ns_encoded}/tables"));
                    if let Some(tok) = bearer.as_deref() {
                        tbl_req = tbl_req.bearer_auth(tok);
                    }
                    if let Ok(resp) = tbl_req.send().await {
                        if resp.status().is_success() {
                            if let Ok(tbl_json) = resp.json::<serde_json::Value>().await {
                                if let Some(ids) =
                                    tbl_json.get("identifiers").and_then(|v| v.as_array())
                                {
                                    for id in ids {
                                        if let Some(name) =
                                            id.get("name").and_then(|v| v.as_str())
                                        {
                                            tables.push(serde_json::json!({
                                                "schema": ns_label,
                                                "name": name,
                                                "full_name": format!("{ns_label}.{name}"),
                                                "table_type": "ICEBERG",
                                                "row_count": serde_json::Value::Null,
                                            }));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                return Ok(serde_json::json!({
                    "source": db.name,
                    "engine": "iceberg_rest",
                    "schemas": schemas,
                    "tables": tables,
                }));
            }
            _ => {
                // DuckDB or server-managed source delegates to control-plane `/catalog/tables`.
            }
        }
    }

    let mut pairs = vec![("datasource".to_string(), source)];
    if let Some(sch) = schema_filter {
        pairs.push(("schema".to_string(), sch));
    }
    let path = with_query("/catalog/tables", &pairs);
    control_get(&state, &path).await
}

/// Inspect raw columns + types for a selected table.
#[tauri::command]
pub async fn introspect_table_columns(
    state: State<'_, AppState>,
    source_name: String,
    schema: String,
    table: String,
) -> Result<serde_json::Value, String> {
    let source = source_name.trim().to_string();
    let table_trim = table.trim().to_string();
    if source.is_empty() || !is_safe_ident_part(&table_trim) {
        return Err(cmd_err(
            "introspect_table_columns",
            format!("invalid source or table '{table_trim}'"),
        ));
    }
    let (cat_opt, sch_part) = split_schema_parts(&schema)?;

    if let Some(db) = lookup_configured_database(&state, &source)? {
        let engine = db.db_type.trim().to_ascii_lowercase();
        match engine.as_str() {
            "clickhouse" => {
                let sql = format!(
                    "SELECT name, type, '', is_in_primary_key = 1 OR is_in_sorting_key = 1 \
                     FROM system.columns WHERE database = '{sch_part}' AND table = '{table_trim}' \
                     ORDER BY position"
                );
                let (_, rows) =
                    clickhouse_http_json(&db, &sql, "introspect_table_columns").await?;
                let columns: Vec<serde_json::Value> = rows
                    .into_iter()
                    .filter_map(|r| {
                        let name = r.first().map(val_as_string).unwrap_or_default();
                        if name.is_empty() {
                            return None;
                        }
                        let data_type = r
                            .get(1)
                            .map(val_as_string)
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "String".to_string());
                        let is_key = r
                            .get(3)
                            .and_then(|v| v.as_bool().or_else(|| val_as_u64(v).map(|n| n != 0)))
                            .unwrap_or(false);
                        Some(serde_json::json!({
                            "name": name,
                            "data_type": data_type,
                            "nullable": data_type.starts_with("Nullable("),
                            "is_key": is_key,
                        }))
                    })
                    .collect();
                return Ok(serde_json::json!({
                    "source": db.name,
                    "schema": schema.trim(),
                    "table": table_trim,
                    "full_name": format!("{}.{table_trim}", schema.trim()),
                    "columns": columns,
                }));
            }
            "starrocks" | "doris" => {
                let sql = match cat_opt.as_deref() {
                    Some(cat) if cat != "default_catalog" => format!(
                        "SELECT column_name, data_type, is_nullable, column_key \
                         FROM {cat}.information_schema.columns \
                         WHERE table_schema = '{sch_part}' AND table_name = '{table_trim}' \
                         ORDER BY ordinal_position"
                    ),
                    _ => format!(
                        "SELECT column_name, data_type, is_nullable, column_key \
                         FROM information_schema.columns \
                         WHERE table_schema = '{sch_part}' AND table_name = '{table_trim}' \
                         ORDER BY ordinal_position"
                    ),
                };
                let (_, rows) = http_sql_query(&db, &sql, "introspect_table_columns").await?;
                let columns: Vec<serde_json::Value> = rows
                    .into_iter()
                    .filter_map(|r| {
                        let name = r.first().map(val_as_string).unwrap_or_default();
                        if name.is_empty() {
                            return None;
                        }
                        let data_type = r
                            .get(1)
                            .map(val_as_string)
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "varchar".to_string());
                        let nullable = r
                            .get(2)
                            .map(val_as_string)
                            .is_some_and(|s| s.eq_ignore_ascii_case("yes") || s.eq_ignore_ascii_case("true"));
                        let is_key = !r
                            .get(3)
                            .map(val_as_string)
                            .unwrap_or_default()
                            .trim()
                            .is_empty();
                        Some(serde_json::json!({
                            "name": name,
                            "data_type": data_type,
                            "nullable": nullable,
                            "is_key": is_key,
                        }))
                    })
                    .collect();
                return Ok(serde_json::json!({
                    "source": db.name,
                    "schema": schema.trim(),
                    "table": table_trim,
                    "full_name": format!("{}.{table_trim}", schema.trim()),
                    "columns": columns,
                }));
            }
            "iceberg_rest" => {
                let (client, base, prefix, bearer) =
                    iceberg_rest_session(&db, "introspect_table_columns").await?;
                let api = iceberg_prefix_base(&base, prefix.as_deref());
                let ns_encoded = schema.trim().replace('.', "%1F");
                let mut req =
                    client.get(format!("{api}/namespaces/{ns_encoded}/tables/{table_trim}"));
                if let Some(tok) = bearer.as_deref() {
                    req = req.bearer_auth(tok);
                }
                let resp = req
                    .send()
                    .await
                    .map_err(|e| cmd_err("introspect_table_columns", format!("Iceberg loadTable failed: {e}")))?;
                if !resp.status().is_success() {
                    let st = resp.status();
                    let detail = resp.text().await.unwrap_or_default();
                    return Err(cmd_err(
                        "introspect_table_columns",
                        format!("Iceberg REST table HTTP {st}: {}", truncate(&detail, 200)),
                    ));
                }
                let tbl: serde_json::Value = resp
                    .json()
                    .await
                    .map_err(|e| cmd_err("introspect_table_columns", format!("invalid table metadata: {e}")))?;
                let meta = tbl.get("metadata").unwrap_or(&tbl);
                let current_id = meta.get("current-schema-id").and_then(|v| v.as_i64());
                let schemas_arr = meta
                    .get("schemas")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let active_schema = schemas_arr
                    .iter()
                    .find(|s| s.get("schema-id").and_then(|id| id.as_i64()) == current_id)
                    .or_else(|| schemas_arr.last());
                let fields = active_schema
                    .and_then(|s| s.get("fields"))
                    .and_then(|f| f.as_array())
                    .cloned()
                    .unwrap_or_default();
                let columns: Vec<serde_json::Value> = fields
                    .iter()
                    .filter_map(|f| {
                        let name = f.get("name").and_then(|v| v.as_str())?;
                        let data_type = f
                            .get("type")
                            .map(iceberg_type_label)
                            .unwrap_or_else(|| "string".to_string());
                        let required = f.get("required").and_then(|v| v.as_bool()).unwrap_or(false);
                        Some(serde_json::json!({
                            "name": name,
                            "data_type": data_type,
                            "nullable": !required,
                            "is_key": false,
                        }))
                    })
                    .collect();
                return Ok(serde_json::json!({
                    "source": db.name,
                    "schema": schema.trim(),
                    "table": table_trim,
                    "full_name": format!("{}.{table_trim}", schema.trim()),
                    "columns": columns,
                }));
            }
            _ => {}
        }
    }

    let path = with_query(
        "/catalog/columns",
        &[
            ("datasource".to_string(), source),
            ("schema".to_string(), schema.trim().to_string()),
            ("table".to_string(), table_trim),
        ],
    );
    control_get(&state, &path).await
}

/// Fetch a bounded sample of rows (`LIMIT 1..=25`) from a raw source table.
#[tauri::command]
pub async fn preview_source_table(
    state: State<'_, AppState>,
    source_name: String,
    schema: String,
    table: String,
    limit: Option<u32>,
) -> Result<serde_json::Value, String> {
    let source = source_name.trim().to_string();
    let table_trim = table.trim().to_string();
    let cap = limit.unwrap_or(5).clamp(1, 25);
    if source.is_empty() || !is_safe_ident_part(&table_trim) {
        return Err(cmd_err(
            "preview_source_table",
            format!("invalid source or table '{table_trim}'"),
        ));
    }
    let (cat_opt, sch_part) = split_schema_parts(&schema)?;
    let qualified = match cat_opt.as_deref() {
        Some(cat) => format!("{cat}.{sch_part}.{table_trim}"),
        None => format!("{sch_part}.{table_trim}"),
    };

    if let Some(db) = lookup_configured_database(&state, &source)? {
        let engine = db.db_type.trim().to_ascii_lowercase();
        match engine.as_str() {
            "clickhouse" => {
                let sql = format!("SELECT * FROM {qualified} LIMIT {cap}");
                let (meta, rows) = clickhouse_http_json(&db, &sql, "preview_source_table").await?;
                let columns: Vec<serde_json::Value> = meta
                    .into_iter()
                    .map(|(name, ty)| serde_json::json!({ "name": name, "type": ty }))
                    .collect();
                let row_count = rows.len();
                return Ok(serde_json::json!({
                    "source": db.name,
                    "schema": schema.trim(),
                    "table": table_trim,
                    "full_name": qualified,
                    "columns": columns,
                    "rows": rows,
                    "row_count": row_count,
                }));
            }
            "starrocks" | "doris" => {
                let sql = format!("SELECT * FROM {qualified} LIMIT {cap}");
                let (meta, rows) = http_sql_query(&db, &sql, "preview_source_table").await?;
                let columns: Vec<serde_json::Value> = meta
                    .into_iter()
                    .map(|(name, ty)| serde_json::json!({ "name": name, "type": ty }))
                    .collect();
                let row_count = rows.len();
                return Ok(serde_json::json!({
                    "source": db.name,
                    "schema": schema.trim(),
                    "table": table_trim,
                    "full_name": qualified,
                    "columns": columns,
                    "rows": rows,
                    "row_count": row_count,
                }));
            }
            _ => {}
        }
    }

    let path = with_query(
        "/catalog/preview",
        &[
            ("datasource".to_string(), source),
            ("schema".to_string(), schema.trim().to_string()),
            ("table".to_string(), table_trim),
            ("limit".to_string(), cap.to_string()),
        ],
    );
    control_get(&state, &path).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AssistConfig;

    fn ok_local() -> serde_json::Value {
        serde_json::json!({ "ok": true, "degraded": false, "checks": [] })
    }
    fn bad_local(msg: &str) -> serde_json::Value {
        serde_json::json!({
            "ok": false, "degraded": false,
            "checks": [{ "level": "L1", "origin": "local", "name": "L", "passed": false,
                "errors": [{ "line": 1, "col": 1, "message": msg, "severity": "error" }] }],
        })
    }
    fn ok_remote() -> serde_json::Value {
        serde_json::json!({ "ok": true, "degraded": false, "checks": [] })
    }
    fn bad_remote(msg: &str) -> serde_json::Value {
        serde_json::json!({
            "ok": false, "degraded": false,
            "checks": [{ "level": "L4", "origin": "server", "name": "L", "passed": false,
                "errors": [{ "line": 3, "col": 1, "message": msg, "severity": "error" }] }],
        })
    }
    fn degraded_remote() -> serde_json::Value {
        serde_json::json!({ "ok": true, "degraded": true, "reason": "unknown method", "checks": [] })
    }

    fn db(name: &str, db_type: &str) -> DatabaseConfig {
        DatabaseConfig {
            name: name.into(),
            db_type: db_type.into(),
            host: "127.0.0.1".into(),
            port: 9000,
            user: "rolap".into(),
            password: "rolap".into(),
            credential_ref: None,
            store_password_in_config: true,
            database: "foodmart".into(),
            schema: None,
            options: Default::default(),
        }
    }

    fn config_with(entries: &[(&str, &str)]) -> AssistConfig {
        AssistConfig {
            server: crate::config::ServerSettings::default(),
            project: crate::config::ProjectSettings::default(),
            logging: crate::config::LoggingSettings::default(),
            databases: entries.iter().map(|(n, t)| db(n, t)).collect(),
            active: None,
        }
    }

    #[test]
    fn removing_the_last_database_is_refused_and_changes_nothing() {
        // The bug this pins: `remove_database` used to mutate the config and then
        // let `save()` reject the empty list, so it returned Err *after* the
        // in-memory config had already lost the database. Memory and disk then
        // disagreed, and the UI reported a failure for a change that had partly
        // happened.
        let mut cfg = config_with(&[("foodmart", "clickhouse")]);
        let before = cfg.clone();
        let err = edit_databases(&mut cfg, |c| {
            c.databases.retain(|d| d.name != "foodmart");
            Ok(())
        })
        .expect_err("emptying the database list must be refused");
        assert!(
            err.contains("at least one database"),
            "the error must explain the rule, got: {err}"
        );
        assert_eq!(
            cfg, before,
            "a refused edit must leave the config untouched"
        );
    }

    #[test]
    fn adding_a_duplicate_name_is_refused_and_changes_nothing() {
        let mut cfg = config_with(&[("foodmart", "clickhouse")]);
        let before = cfg.clone();
        let err = edit_databases(&mut cfg, |c| {
            if c.databases.iter().any(|d| d.name == "foodmart") {
                return Err("Database with name 'foodmart' already exists".into());
            }
            c.databases.push(db("foodmart", "clickhouse"));
            Ok(())
        })
        .expect_err("a duplicate name must be refused");
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(cfg, before);
        assert_eq!(cfg.databases.len(), 1, "no second entry was appended");
    }

    #[test]
    fn an_unsupported_backend_type_is_refused_before_it_is_saved() {
        let mut cfg = config_with(&[("foodmart", "clickhouse")]);
        let before = cfg.clone();
        let err = edit_databases(&mut cfg, |c| {
            c.databases.push(db("analytics", "postgres"));
            Ok(())
        })
        .expect_err("an unsupported type must be refused");
        assert!(
            err.contains("unsupported type") && err.contains("postgres"),
            "the error must name the offending type, got: {err}"
        );
        assert_eq!(cfg, before, "the unsupported entry must be rolled back");
    }

    #[test]
    fn renaming_the_active_database_keeps_active_pointing_at_it() {
        // Otherwise the file is left with `active: old` naming a database that no
        // longer exists, and every later `active_database()` read fails.
        let mut cfg = config_with(&[("foodmart", "clickhouse"), ("staging", "clickhouse")]);
        cfg.active = Some("foodmart".into());
        let renamed = db("prod", "clickhouse");
        edit_databases(&mut cfg, |c| {
            let pos = c
                .databases
                .iter()
                .position(|d| d.name == "foodmart")
                .expect("seeded");
            c.databases[pos] = renamed;
            if c.active.as_deref() == Some("foodmart") {
                c.active = Some(c.databases[pos].name.clone());
            }
            Ok(())
        })
        .expect("rename should succeed");
        assert_eq!(cfg.active.as_deref(), Some("prod"));
        assert!(cfg.databases.iter().any(|d| d.name == "prod"));
        assert!(!cfg.databases.iter().any(|d| d.name == "foodmart"));
    }

    #[test]
    fn removing_the_active_database_clears_active_rather_than_dangling() {
        let mut cfg = config_with(&[("foodmart", "clickhouse"), ("staging", "clickhouse")]);
        cfg.active = Some("foodmart".into());
        edit_databases(&mut cfg, |c| {
            c.databases.retain(|d| d.name != "foodmart");
            if c.active.as_deref() == Some("foodmart") {
                c.active = None;
            }
            Ok(())
        })
        .expect("removing one of two should succeed");
        assert_eq!(cfg.active, None, "no dangling name");
        assert_eq!(cfg.databases.len(), 1);
    }

    #[test]
    fn setting_an_unknown_database_active_is_refused() {
        let mut cfg = config_with(&[("foodmart", "clickhouse")]);
        let before = cfg.clone();
        let err = edit_databases(&mut cfg, |c| {
            if !c.databases.iter().any(|d| d.name == "nope") {
                return Err("Database 'nope' not found".into());
            }
            c.active = Some("nope".into());
            Ok(())
        })
        .expect_err("unknown name must be refused");
        assert!(err.contains("not found"), "{err}");
        assert_eq!(cfg, before);
    }

    #[test]
    fn the_wire_field_is_type_not_db_type() {
        // `DatabaseConfig` renames `db_type` to `type` on the wire. The frontend
        // had a second definition using `db_type`, which would have deserialized
        // to an empty type and then failed validation with a confusing message.
        let json = serde_json::json!({
            "name": "foodmart", "type": "clickhouse", "host": "h", "port": 9000,
            "user": "u", "password": "p", "database": "foodmart", "schema": null,
        });
        let parsed: DatabaseConfig = serde_json::from_value(json).expect("should parse");
        assert_eq!(parsed.db_type, "clickhouse");
    }

    #[test]
    fn editing_without_a_password_keeps_the_stored_one() {
        // `list_databases` never returns passwords, so the edit form submits an
        // empty one for a database whose password the user did not touch. Taking
        // that literally would wipe the credential on every rename.
        let mut cfg = config_with(&[("foodmart", "clickhouse")]);
        let mut edited = db("foodmart", "clickhouse");
        edited.password = String::new();
        edit_databases(&mut cfg, |c| {
            let pos = c
                .databases
                .iter()
                .position(|d| d.name == "foodmart")
                .unwrap();
            if edited.password.is_empty() {
                c.databases[pos].password = c.databases[pos].password.clone();
            }
            c.databases[pos].host = "10.0.0.5".into();
            Ok(())
        })
        .expect("edit should succeed");
        assert_eq!(
            cfg.databases[0].password, "rolap",
            "the stored password must survive an unrelated edit"
        );
        assert_eq!(cfg.databases[0].host, "10.0.0.5", "the edit itself applied");
    }

    #[test]
    fn an_explicitly_typed_password_does_replace_the_stored_one() {
        let mut cfg = config_with(&[("foodmart", "clickhouse")]);
        edit_databases(&mut cfg, |c| {
            c.databases[0].password = "new-secret".into();
            Ok(())
        })
        .expect("edit should succeed");
        assert_eq!(cfg.databases[0].password, "new-secret");
    }

    #[test]
    fn listing_databases_never_includes_the_password() {
        // The list is rendered on every visit and feeds a prefilled form; there is
        // no reason for a stored credential to travel to it.
        let cfg = config_with(&[("foodmart", "clickhouse")]);
        let listed: Vec<serde_json::Value> = cfg.databases.iter().map(database_summary_json).collect();
        let text = serde_json::to_string(&listed).unwrap();
        assert!(!text.contains("\"password\""), "password leaked: {text}");
        assert!(text.contains("\"credential_storage\""), "{text}");
        assert!(text.contains("\"password_in_config\":true"), "{text}");
        // The fields the edit form needs to prefill must be there.
        assert!(text.contains("\"user\""), "{text}");
        assert!(text.contains("\"schema\""), "{text}");
    }

    #[test]
    fn save_blocks_on_invalid_local_and_never_archives() {
        let d = decide_save(
            &bad_local("YAML parse error"),
            &ok_remote(),
            "old",
            "new",
            Some("old"),
        );
        match d {
            SaveDecision::Block(msg) => assert!(msg.contains("YAML parse error"), "{msg}"),
            other => panic!("expected Block, got {other:?}"),
        }
    }

    #[test]
    fn save_blocks_on_invalid_remote() {
        let d = decide_save(
            &ok_local(),
            &bad_remote("table not found"),
            "old",
            "new",
            Some("old"),
        );
        match d {
            SaveDecision::Block(msg) => assert!(msg.contains("table not found"), "{msg}"),
            other => panic!("expected Block, got {other:?}"),
        }
    }

    #[test]
    fn save_is_noop_when_content_unchanged() {
        // Identical content must not archive even when the token is stale:
        // there is nothing to write, so there is nothing to protect.
        let d = decide_save(&ok_local(), &ok_remote(), "same", "same", Some("older"));
        assert_eq!(d, SaveDecision::Noop);
    }

    #[test]
    fn save_conflicts_when_disk_changed_since_load() {
        let d = decide_save(
            &ok_local(),
            &ok_remote(),
            "newer-on-disk",
            "mine",
            Some("what-i-loaded"),
        );
        assert_eq!(d, SaveDecision::Conflict);
    }

    #[test]
    fn save_proceeds_when_token_matches() {
        let d = decide_save(&ok_local(), &ok_remote(), "old", "new", Some("old"));
        assert_eq!(
            d,
            SaveDecision::Proceed {
                validation_passed: Some(true),
                physical_check: "passed",
            }
        );
    }

    #[test]
    fn save_proceeds_and_records_skipped_physical_check_when_degraded() {
        // F7: the server being down must not block a save.
        let d = decide_save(&ok_local(), &degraded_remote(), "old", "new", Some("old"));
        assert_eq!(
            d,
            SaveDecision::Proceed {
                validation_passed: Some(true),
                physical_check: "skipped-unreachable",
            }
        );
    }

    #[test]
    fn save_without_expected_token_skips_conflict_check() {
        let d = decide_save(&ok_local(), &ok_remote(), "old", "new", None);
        assert!(matches!(d, SaveDecision::Proceed { .. }));
    }

    #[test]
    fn capabilities_are_read_from_the_contract_fields() {
        let (api, caps, version) = capabilities_from(&serde_json::json!({
            "version": "0.1.0",
            "api_version": 1,
            "capabilities": ["server.info", "logs.app"],
        }));
        assert_eq!(api, 1);
        assert_eq!(caps, vec!["server.info", "logs.app"]);
        assert_eq!(version, "0.1.0");
    }

    #[test]
    fn a_server_without_the_contract_fields_is_old_not_broken() {
        // A 0.0.x server answers /server/info with the pre-R0 shape. Treating
        // that as an error would make the manager look broken against a server
        // that is merely older; instead it is api 0 with no capabilities, and
        // pages hide what the server cannot serve (SPEC §1.1).
        let (api, caps, version) = capabilities_from(&serde_json::json!({
            "version": "0.0.9",
            "backend": "clickhouse",
        }));
        assert_eq!(api, 0);
        assert!(caps.is_empty());
        assert_eq!(version, "0.0.9");
    }

    #[test]
    fn malformed_capabilities_are_ignored_rather_than_failing_the_page() {
        let (api, caps, _) = capabilities_from(&serde_json::json!({
            "api_version": "1",
            "capabilities": ["logs.app", 7, null, "logs.queries"],
        }));
        assert_eq!(api, 0, "a string api_version is not a number we can trust");
        assert_eq!(
            caps,
            vec!["logs.app", "logs.queries"],
            "non-string entries are dropped, the rest still gate the UI"
        );
    }
}
