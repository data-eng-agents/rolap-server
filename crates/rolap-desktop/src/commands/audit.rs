//! Centralized audit events, summary, active query cancellation, and cache controls.
//!
//! Desktop side of `/logs/events`, `/logs/summary`, `/queries/active`,
//! `/queries/{request_id}/cancel`, `/cache/stats`, and `/cache/invalidate`
//! (ADR-0019). Everything goes through the authenticated control-plane HTTP
//! helpers in [`super`].

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;

use super::query_log::{filter_pairs, QueryHistoryFilter};
use super::{
    cmd_err, cmd_fault, control_delete, control_get, control_get_text, control_post, ensure_pin,
    with_query,
};
use crate::AppState;

/// Filter payload for `GET /tasks`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskListFilter {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, alias = "task_type")]
    pub task_type: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default, alias = "page_size")]
    pub page_size: Option<usize>,
}

/// Payload for `GET /logs/queries/export` & `GET /logs/events/export`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFormatOptions {
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

fn task_filter_pairs(filter: &TaskListFilter) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    if let Some(status) = filter.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        pairs.push(("status".to_string(), status.to_string()));
    }
    if let Some(tt) = filter
        .task_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        pairs.push(("task_type".to_string(), tt.to_string()));
    }
    if let Some(page) = filter.page {
        pairs.push(("page".to_string(), page.to_string()));
    }
    if let Some(ps) = filter.page_size {
        pairs.push(("page_size".to_string(), ps.to_string()));
    }
    pairs
}

/// Filter payload for `GET /logs/events`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventHistoryFilter {
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default, alias = "event_type")]
    pub event_type: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, alias = "request_id")]
    pub request_id: Option<String>,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default, alias = "page_size")]
    pub page_size: Option<usize>,
}

/// Cleanup scope for `DELETE /logs/events`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventPurgeRequest {
    #[serde(default, alias = "older_than_days")]
    pub older_than_days: Option<i64>,
    #[serde(default)]
    pub all: bool,
}

/// Optional target scope for `POST /cache/invalidate`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheInvalidateRequest {
    #[serde(default)]
    pub catalog: Option<String>,
    #[serde(default)]
    pub cube: Option<String>,
}

/// Validate canonical UUID format (`8-4-4-4-12` hex digits) without pulling
/// another crate into `rolap-desktop`.
pub fn normalize_uuid(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 36 {
        return Err(format!("request_id must be a canonical UUID (got '{trimmed}')"));
    }
    for (idx, &b) in bytes.iter().enumerate() {
        let expect_dash = matches!(idx, 8 | 13 | 18 | 23);
        if expect_dash {
            if b != b'-' {
                return Err(format!("request_id must be a canonical UUID (got '{trimmed}')"));
            }
        } else if !b.is_ascii_hexdigit() {
            return Err(format!("request_id must be a canonical UUID (got '{trimmed}')"));
        }
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Query parameters for `GET /logs/events`, in server snake_case spelling.
pub fn event_filter_pairs(filter: &EventHistoryFilter) -> Result<Vec<(String, String)>, String> {
    let push = |pairs: &mut Vec<(String, String)>, key: &str, value: Option<&String>| {
        if let Some(value) = value.map(|v| v.trim()).filter(|v| !v.is_empty()) {
            pairs.push((key.to_string(), value.to_string()));
        }
    };

    let mut pairs = Vec::new();
    push(&mut pairs, "search", filter.search.as_ref());
    push(&mut pairs, "event_type", filter.event_type.as_ref());
    push(&mut pairs, "status", filter.status.as_ref());
    if let Some(req) = filter
        .request_id
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        pairs.push(("request_id".to_string(), normalize_uuid(req)?));
    }
    push(&mut pairs, "from", filter.from.as_ref());
    push(&mut pairs, "to", filter.to.as_ref());
    if let Some(page) = filter.page {
        pairs.push(("page".to_string(), page.to_string()));
    }
    if let Some(size) = filter.page_size {
        pairs.push(("page_size".to_string(), size.to_string()));
    }
    Ok(pairs)
}

/// Query parameters for `DELETE /logs/events`.
pub fn event_purge_pairs(request: &EventPurgeRequest) -> Result<Vec<(String, String)>, String> {
    match (request.older_than_days, request.all) {
        (Some(_), true) => {
            Err("choose either 'older than N days' or 'everything', not both".to_string())
        }
        (None, true) => Ok(vec![("all".to_string(), "true".to_string())]),
        (None, false) => Err("choose 'older than N days' or 'everything'".to_string()),
        (Some(days), false) if days > 0 => {
            Ok(vec![("older_than_days".to_string(), days.to_string())])
        }
        (Some(days), false) => Err(format!(
            "older_than_days must be a positive number of days (got {days})"
        )),
    }
}

/// One page of server-side system & governance events, newest first.
#[tauri::command]
pub async fn list_system_events(
    state: State<'_, AppState>,
    filter: EventHistoryFilter,
) -> Result<Value, String> {
    let pairs = event_filter_pairs(&filter).map_err(|e| cmd_err("list_system_events", e))?;
    let path = with_query("/logs/events", &pairs);
    control_get(&state, &path).await
}

/// Purge old `system_events` rows.
#[tauri::command]
pub async fn purge_system_events(
    state: State<'_, AppState>,
    request: EventPurgeRequest,
) -> Result<Value, String> {
    let pairs = event_purge_pairs(&request).map_err(|e| cmd_err("purge_system_events", e))?;
    let path = with_query("/logs/events", &pairs);
    control_delete(&state, &path).await
}

/// Combined server audit summary (`audit`, `active_queries`, `cache`).
#[tauri::command]
pub async fn get_audit_summary(state: State<'_, AppState>) -> Result<Value, String> {
    control_get(&state, "/logs/summary").await
}

/// List currently executing XMLA queries tracked by the server.
#[tauri::command]
pub async fn list_active_queries(state: State<'_, AppState>) -> Result<Value, String> {
    control_get(&state, "/queries/active").await
}

/// Cancel an in-flight XMLA query by canonical `request_id`.
#[tauri::command]
pub async fn cancel_running_query(
    state: State<'_, AppState>,
    request_id: String,
) -> Result<Value, String> {
    let uuid = normalize_uuid(&request_id).map_err(|e| cmd_err("cancel_running_query", e))?;
    let path = format!("/queries/{uuid}/cancel");
    control_post(&state, &path, json!({})).await
}

/// Snapshot L0-L3 cache statistics from `rolap-server`.
#[tauri::command]
pub async fn get_cache_stats(state: State<'_, AppState>) -> Result<Value, String> {
    control_get(&state, "/cache/stats").await
}

/// Invalidate cache entries (optionally scoped to `catalog` / `cube`).
#[tauri::command]
pub async fn invalidate_cache(
    state: State<'_, AppState>,
    request: Option<CacheInvalidateRequest>,
) -> Result<Value, String> {
    let req = request.unwrap_or_default();
    let payload = json!({
        "catalog": req.catalog.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        "cube": req.cube.as_deref().map(str::trim).filter(|s| !s.is_empty()),
    });
    control_post(&state, "/cache/invalidate", payload).await
}

/// Execute a governed `DRILLTHROUGH` query via `POST /semantic/drillthrough`.
#[tauri::command]
pub async fn semantic_drillthrough(
    state: State<'_, AppState>,
    payload: Value,
) -> Result<Value, String> {
    control_post(&state, "/semantic/drillthrough", payload).await
}

/// Persist a shareable pivot layout definition via `POST /pivot/reports`.
#[tauri::command]
pub async fn create_pivot_report(
    state: State<'_, AppState>,
    payload: Value,
) -> Result<Value, String> {
    control_post(&state, "/pivot/reports", payload).await
}

/// Retrieve a shared pivot layout definition by canonical UUID via `GET /pivot/reports/{id}`.
#[tauri::command]
pub async fn get_pivot_report(
    state: State<'_, AppState>,
    id: String,
) -> Result<Value, String> {
    let uuid = normalize_uuid(&id).map_err(|e| cmd_err("get_pivot_report", e))?;
    let path = format!("/pivot/reports/{uuid}");
    control_get(&state, &path).await
}

/// List saved/shared pivot report definitions via `GET /pivot/reports`.
#[tauri::command]
pub async fn list_pivot_reports(state: State<'_, AppState>) -> Result<Value, String> {
    control_get(&state, "/pivot/reports").await
}

/// List durable background operational tasks (`GET /tasks`).
#[tauri::command]
pub async fn list_tasks(
    state: State<'_, AppState>,
    filter: Option<TaskListFilter>,
) -> Result<Value, String> {
    let pairs = task_filter_pairs(&filter.unwrap_or_default());
    let path = with_query("/tasks", &pairs);
    control_get(&state, &path).await
}

/// Cancel an active durable task (`POST /tasks/{task_id}/cancel`).
#[tauri::command]
pub async fn cancel_task(
    state: State<'_, AppState>,
    task_id: String,
    reason: Option<String>,
) -> Result<Value, String> {
    let uuid = normalize_uuid(&task_id).map_err(|e| cmd_err("cancel_task", e))?;
    let path = format!("/tasks/{uuid}/cancel");
    let payload = json!({
        "reason": reason.as_deref().map(str::trim).filter(|s| !s.is_empty()),
    });
    control_post(&state, &path, payload).await
}

fn normalize_export_format(raw: Option<&str>) -> Result<&'static str, String> {
    match raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        None | Some("csv") => Ok("csv"),
        Some("jsonl") | Some("ndjson") => Ok("jsonl"),
        Some(other) => Err(format!(
            "unsupported export format '{other}'; expected 'csv' or 'jsonl'"
        )),
    }
}

/// Export filtered `query_log` rows as CSV or JSONL via `GET /logs/queries/export`.
#[tauri::command]
pub async fn export_query_logs(
    state: State<'_, AppState>,
    filter: QueryHistoryFilter,
    options: Option<ExportFormatOptions>,
) -> Result<Value, String> {
    let opts = options.unwrap_or_default();
    let format = normalize_export_format(opts.format.as_deref())
        .map_err(|e| cmd_err("export_query_logs", e))?;
    let mut pairs = filter_pairs(&filter);
    pairs.push(("format".to_string(), format.to_string()));
    if let Some(limit) = opts.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    let path = with_query("/logs/queries/export", &pairs);
    let (content_type, content) = control_get_text(&state, &path).await?;
    Ok(json!({
        "filename": format!("rolap-query-log.{format}"),
        "contentType": content_type,
        "content": content,
    }))
}

/// Export filtered `system_events` rows as CSV or JSONL via `GET /logs/events/export`.
#[tauri::command]
pub async fn export_system_events(
    state: State<'_, AppState>,
    filter: EventHistoryFilter,
    options: Option<ExportFormatOptions>,
) -> Result<Value, String> {
    let opts = options.unwrap_or_default();
    let format = normalize_export_format(opts.format.as_deref())
        .map_err(|e| cmd_err("export_system_events", e))?;
    let mut pairs = event_filter_pairs(&filter).map_err(|e| cmd_err("export_system_events", e))?;
    pairs.push(("format".to_string(), format.to_string()));
    if let Some(limit) = opts.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    let path = with_query("/logs/events/export", &pairs);
    let (content_type, content) = control_get_text(&state, &path).await?;
    Ok(json!({
        "filename": format!("rolap-system-events.{format}"),
        "contentType": content_type,
        "content": content,
    }))
}

/// Inspect Iceberg / DuckDB lakehouse tables (`GET /lakehouse/iceberg/tables`).
#[tauri::command]
pub async fn list_iceberg_tables(
    state: State<'_, AppState>,
    datasource: Option<String>,
) -> Result<Value, String> {
    let mut pairs = Vec::new();
    if let Some(ds) = datasource.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        pairs.push(("datasource".to_string(), ds.to_string()));
    }
    let path = with_query("/lakehouse/iceberg/tables", &pairs);
    control_get(&state, &path).await
}

/// Inspect Iceberg snapshots for a table (`GET /lakehouse/iceberg/snapshots`).
#[tauri::command]
pub async fn list_iceberg_snapshots(
    state: State<'_, AppState>,
    datasource: Option<String>,
    table: String,
) -> Result<Value, String> {
    let trimmed = table.trim();
    if trimmed.is_empty() {
        return Err(cmd_err(
            "list_iceberg_snapshots",
            "table reference must not be empty",
        ));
    }
    let mut pairs = vec![("table".to_string(), trimmed.to_string())];
    if let Some(ds) = datasource.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        pairs.push(("datasource".to_string(), ds.to_string()));
    }
    let path = with_query("/lakehouse/iceberg/snapshots", &pairs);
    control_get(&state, &path).await
}

/// Preview (dry_run=true) or execute (dry_run=false, confirm=true) guarded Iceberg maintenance.
#[tauri::command]
pub async fn run_iceberg_maintenance(
    state: State<'_, AppState>,
    payload: Value,
) -> Result<Value, String> {
    control_post(&state, "/lakehouse/iceberg/maintenance", payload).await
}

enum LicenseHttpResult {
    Ok(Value),
    Offline,
}

async fn send_license_control(
    state: &AppState,
    method: reqwest::Method,
    path: &str,
    payload: Option<Value>,
) -> Result<LicenseHttpResult, String> {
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
    if base.trim().is_empty() {
        return Ok(LicenseHttpResult::Offline);
    }
    ensure_pin(profile)
        .await
        .map_err(|fault| cmd_fault("license", fault))?;
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let client = crate::xmla::client().map_err(|fault| cmd_fault("license", fault))?;
    let mut req = client.request(method, &url);
    if let Some(auth) = crate::xmla::basic_auth_header(Some(&creds)) {
        req = req.header("Authorization", auth);
    }
    if let Some(body) = payload {
        req = req.json(&body);
    }
    let Ok(resp) = req.send().await else {
        return Ok(LicenseHttpResult::Offline);
    };
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if status.is_success() {
        let parsed: Value = serde_json::from_str(&text)
            .map_err(|e| cmd_fault("license", crate::fault::Fault::malformed_response(e)))?;
        return Ok(LicenseHttpResult::Ok(parsed));
    }
    if matches!(status.as_u16(), 401 | 403) {
        return Err(cmd_fault(
            "license",
            crate::fault::Fault::auth_rejected(status.as_u16()),
        ));
    }
    if status.as_u16() == 503 {
        return Ok(LicenseHttpResult::Offline);
    }
    let msg = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("License request failed (HTTP {})", status.as_u16()));
    Err(cmd_err("license", msg))
}

fn local_license_snapshot() -> rolap_license::LicenseSnapshot {
    let dir = rolap_license::default_license_state_dir();
    let env_eval = rolap_license::evaluate_from_env();
    let (_, snap) = rolap_license::evaluate_license_snapshot(
        &dir,
        &env_eval,
        false,
        rolap_license::current_unix_seconds(),
    );
    snap
}

/// Resolve authoritative license snapshot (server control plane first, falling
/// back cleanly to `~/.olap-assist` when offline) and gate non-ClickHouse engines.
pub(crate) async fn ensure_engine_licensed(state: &AppState, db_type: &str) -> Result<(), String> {
    let trimmed = db_type.trim();
    if trimmed.eq_ignore_ascii_case("clickhouse") {
        return Ok(());
    }
    let snap = match send_license_control(state, reqwest::Method::GET, "/license", None).await? {
        LicenseHttpResult::Ok(val) => val
            .get("license")
            .cloned()
            .and_then(|v| serde_json::from_value::<rolap_license::LicenseSnapshot>(v).ok())
            .unwrap_or_else(local_license_snapshot),
        LicenseHttpResult::Offline => local_license_snapshot(),
    };
    if let Err(denial) = rolap_license::check_engine_entitlement(
        snap.tier,
        snap.is_trial,
        snap.trial_eligible,
        trimmed,
    ) {
        return Err(cmd_fault(
            "add_database",
            crate::fault::Fault::license_required(
                &denial.engine,
                denial.required_plan.display_name(),
                denial.trial_eligible,
            ),
        ));
    }
    Ok(())
}

/// Fetch active license status, unlocked engines, trial lock flag, and pricing plans.
#[tauri::command]
pub async fn get_license_status(state: State<'_, AppState>) -> Result<Value, String> {
    match send_license_control(&state, reqwest::Method::GET, "/license", None).await? {
        LicenseHttpResult::Ok(val) => Ok(val),
        LicenseHttpResult::Offline => Ok(json!({
            "license": local_license_snapshot(),
            "plans": rolap_license::pricing_catalog(),
            "offlineLocal": true,
        })),
    }
}

/// Activate a commercial key (`OLAP-PRO-...` / `OLAP-ENT-...`), `OLAP1.` token,
/// trial promo key, or signed `.lic` JSON certificate.
#[tauri::command]
pub async fn activate_license_key(
    state: State<'_, AppState>,
    license_key: String,
    licensed_to: Option<String>,
    seats: Option<u32>,
) -> Result<Value, String> {
    let payload = json!({
        "license_key": license_key,
        "licensed_to": licensed_to,
        "seats": seats,
    });
    match send_license_control(&state, reqwest::Method::POST, "/license/activate", Some(payload))
        .await?
    {
        LicenseHttpResult::Ok(val) => Ok(val),
        LicenseHttpResult::Offline => {
            let dir = rolap_license::default_license_state_dir();
            rolap_license::activate_license_input(
                &dir,
                &license_key,
                licensed_to.as_deref(),
                seats,
                false,
                rolap_license::current_unix_seconds(),
            )
            .map_err(|e| cmd_err("activate_license_key", e))?;
            Ok(json!({
                "activated": true,
                "license": local_license_snapshot(),
                "offlineLocal": true,
            }))
        }
    }
}

/// Claim the one-time 14-day free trial (locked permanently across emails & keys).
#[tauri::command]
pub async fn start_trial_license(
    state: State<'_, AppState>,
    email: String,
    trial_key: Option<String>,
) -> Result<Value, String> {
    let payload = json!({
        "email": email,
        "trial_key": trial_key,
    });
    match send_license_control(&state, reqwest::Method::POST, "/license/trial", Some(payload))
        .await?
    {
        LicenseHttpResult::Ok(val) => Ok(val),
        LicenseHttpResult::Offline => {
            let dir = rolap_license::default_license_state_dir();
            rolap_license::activate_trial_with_lock(
                &dir,
                &email,
                trial_key.as_deref(),
                false,
                rolap_license::current_unix_seconds(),
            )
            .map_err(|e| cmd_err("start_trial_license", e))?;
            Ok(json!({
                "activated": true,
                "license": local_license_snapshot(),
                "offlineLocal": true,
            }))
        }
    }
}

/// Deactivate current license back to Community (`trial.lock` remains preserved).
#[tauri::command]
pub async fn deactivate_license(state: State<'_, AppState>) -> Result<Value, String> {
    match send_license_control(
        &state,
        reqwest::Method::POST,
        "/license/deactivate",
        Some(json!({})),
    )
    .await?
    {
        LicenseHttpResult::Ok(val) => Ok(val),
        LicenseHttpResult::Offline => {
            let dir = rolap_license::default_license_state_dir();
            rolap_license::clear_stored_license(&dir).map_err(|e| cmd_err("deactivate_license", e))?;
            Ok(json!({
                "deactivated": true,
                "license": local_license_snapshot(),
                "offlineLocal": true,
            }))
        }
    }
}

/// Optional payload for `POST /flight/probe`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightProbeRequest {
    #[serde(default)]
    pub sql: Option<String>,
    #[serde(default)]
    pub catalog: Option<String>,
    #[serde(default)]
    pub cube: Option<String>,
}

/// Snapshot Arrow Flight SQL stream latencies, throughput & stage breakdown (`GET /flight/diagnostics`).
#[tauri::command]
pub async fn get_flight_diagnostics(state: State<'_, AppState>) -> Result<Value, String> {
    control_get(&state, "/flight/diagnostics").await
}

/// Execute an instrumented Arrow Flight SQL stream latency probe (`POST /flight/probe`).
#[tauri::command]
pub async fn run_flight_stream_probe(
    state: State<'_, AppState>,
    request: Option<FlightProbeRequest>,
) -> Result<Value, String> {
    let req = request.unwrap_or_default();
    let payload = json!({
        "sql": req.sql.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        "catalog": req.catalog.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        "cube": req.cube.as_deref().map(str::trim).filter(|s| !s.is_empty()),
    });
    control_post(&state, "/flight/probe", payload).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_validator_accepts_canonical_and_rejects_traversal() {
        let valid = normalize_uuid(" 8F6C2A51-6F0E-4B1D-9F0A-1C2D3E4F5A6B ").unwrap();
        assert_eq!(valid, "8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b");

        for bad in [
            "",
            "not-a-uuid",
            "8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b/../info",
            "8f6c2a516f0e4b1d9f0a1c2d3e4f5a6b",
            "8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6z",
        ] {
            assert!(normalize_uuid(bad).is_err(), "expected rejection for {bad}");
        }
    }

    #[test]
    fn event_filter_pairs_map_camel_or_snake_and_omit_blanks() {
        let pairs = event_filter_pairs(&EventHistoryFilter {
            search: Some("  schema  ".into()),
            event_type: Some("schema_reloaded".into()),
            status: Some("ok".into()),
            request_id: Some("8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b".into()),
            from: None,
            to: Some("   ".into()),
            page: Some(1),
            page_size: Some(25),
        })
        .unwrap();

        assert_eq!(
            pairs,
            vec![
                ("search".to_string(), "schema".to_string()),
                ("event_type".to_string(), "schema_reloaded".to_string()),
                ("status".to_string(), "ok".to_string()),
                (
                    "request_id".to_string(),
                    "8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b".to_string()
                ),
                ("page".to_string(), "1".to_string()),
                ("page_size".to_string(), "25".to_string()),
            ]
        );
    }

    #[test]
    fn event_purge_requires_explicit_scope() {
        assert_eq!(
            event_purge_pairs(&EventPurgeRequest {
                older_than_days: Some(14),
                all: false
            })
            .unwrap(),
            vec![("older_than_days".to_string(), "14".to_string())]
        );
        assert!(event_purge_pairs(&EventPurgeRequest::default()).is_err());
        assert!(event_purge_pairs(&EventPurgeRequest {
            older_than_days: Some(7),
            all: true,
        })
        .is_err());
    }

    #[test]
    fn task_filter_pairs_and_export_format_validation() {
        let pairs = task_filter_pairs(&TaskListFilter {
            status: Some(" running ".into()),
            task_type: Some("iceberg_compact_data_files".into()),
            page: Some(0),
            page_size: Some(20),
        });
        assert_eq!(
            pairs,
            vec![
                ("status".to_string(), "running".to_string()),
                ("task_type".to_string(), "iceberg_compact_data_files".to_string()),
                ("page".to_string(), "0".to_string()),
                ("page_size".to_string(), "20".to_string()),
            ]
        );
        assert_eq!(normalize_export_format(None).unwrap(), "csv");
        assert_eq!(normalize_export_format(Some(" JSONL ")).unwrap(), "jsonl");
        assert!(normalize_export_format(Some("xlsx")).is_err());
    }
}
