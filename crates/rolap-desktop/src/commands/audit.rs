//! Centralized audit events, summary, active query cancellation, and cache controls.
//!
//! Desktop side of `/logs/events`, `/logs/summary`, `/queries/active`,
//! `/queries/{request_id}/cancel`, `/cache/stats`, and `/cache/invalidate`
//! (ADR-0019). Everything goes through the authenticated control-plane HTTP
//! helpers in [`super`].

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;

use super::{cmd_err, control_delete, control_get, control_post, with_query};
use crate::AppState;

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
}
