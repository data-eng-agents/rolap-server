//! Reading the centralized log for the UI (log viewer + error page).
//!
//! Logs are JSON lines written by `rolap-logging`. This command is the only
//! way the frontend sees them, so both the header bug-icon viewer and the
//! full error page read through here and cannot disagree.
//!
//! Pagination is offset-based over a *tail* of the file: logs are read newest
//! first, and only the last `MAX_TAIL_LINES` lines are considered. That keeps
//! the work bounded no matter how large the file grows.

use std::path::{Path, PathBuf};

use rolap_logging::{current_dir, FILE_PREFIX, RETENTION_SWEEP_DAYS};
use serde_json::{json, Value};

use super::cmd_err;

/// Most recent lines considered for a page. Older entries stay on disk and are
/// reachable with the CLI; the UI is for "what just went wrong".
pub const MAX_TAIL_LINES: usize = 5000;
/// Default page size for the error page.
pub const DEFAULT_PAGE_SIZE: usize = 50;

/// One parsed log line, flattened for table display.
fn entry_from_line(raw: &str, file: &str, index: usize) -> Option<Value> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let fields = v.get("fields").cloned().unwrap_or_else(|| json!({}));
    // `message` normally lives in fields.message; keep any other field
    // visible rather than dropping it silently.
    let message = fields
        .get("message")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let extra: Vec<String> = fields
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, _)| k.as_str() != "message")
                .map(|(k, v)| format!("{k}={}", render_scalar(v)))
                .collect()
        })
        .unwrap_or_default();
    Some(json!({
        "id": format!("{file}#{index}"),
        "timestamp": v.get("timestamp").and_then(|t| t.as_str()).unwrap_or(""),
        "level": v.get("level").and_then(|l| l.as_str()).unwrap_or("").to_lowercase(),
        // `target` is the module/submodule the event came from.
        "target": v.get("target").and_then(|t| t.as_str()).unwrap_or(""),
        "message": message,
        "extra": extra.join("  "),
        "raw": raw,
    }))
}

fn render_scalar(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// True when a line should appear for the requested level filter.
fn matches_level(level: &str, filter: &str) -> bool {
    match filter {
        "" | "all" => true,
        "error" => level == "error",
        // "problems" is what the bug icon shows: errors and warnings.
        "problems" => level == "error" || level == "warn" || level == "warning",
        other => level == other,
    }
}

/// Existing `app.log.<date>` files, newest first.
fn log_files(dir: &Path) -> Vec<PathBuf> {
    let prefix = format!("{FILE_PREFIX}.");
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with(&prefix))
                })
                .collect()
        })
        .unwrap_or_default();
    // The date suffix sorts lexicographically, so this is chronological.
    files.sort();
    files.reverse();
    files
}

/// Read the tail of the newest log file.
fn tail_lines(file: &Path, max: usize) -> std::io::Result<Vec<String>> {
    let text = std::fs::read_to_string(file)?;
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if lines.len() > max {
        lines = lines.split_off(lines.len() - max);
    }
    Ok(lines)
}

/// One page of log entries, newest first.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogQuery {
    /// `""`/`"all"`, `"error"`, `"warn"`, `"problems"`, …
    #[serde(default)]
    pub level: String,
    /// 0-based page index.
    #[serde(default)]
    pub page: usize,
    #[serde(default = "default_page_size")]
    pub page_size: usize,
    /// Free-text filter over message/target/extra.
    #[serde(default)]
    pub search: String,
}

fn default_page_size() -> usize {
    DEFAULT_PAGE_SIZE
}

/// Read a page of log entries, newest first.
#[tauri::command]
pub fn read_logs(query: LogQuery) -> Result<Value, String> {
    let dir = current_dir();
    let page_size = query.page_size.clamp(1, 500);
    let files = log_files(&dir);

    let needle = query.search.trim().to_lowercase();
    let mut all: Vec<Value> = Vec::new();

    for file in &files {
        let name = file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let lines = tail_lines(file, MAX_TAIL_LINES)
            .map_err(|e| cmd_err("read_logs", format!("cannot read {}: {e}", file.display())))?;
        // Parse in reverse so `all` ends up newest-first.
        for (i, raw) in lines.iter().rev().enumerate() {
            let Some(entry) = entry_from_line(raw, &name, i) else {
                continue;
            };
            if !matches_level(entry["level"].as_str().unwrap_or(""), &query.level) {
                continue;
            }
            if !needle.is_empty() {
                let hay = format!(
                    "{} {} {} {}",
                    entry["message"].as_str().unwrap_or(""),
                    entry["target"].as_str().unwrap_or(""),
                    entry["extra"].as_str().unwrap_or(""),
                    entry["level"].as_str().unwrap_or("")
                )
                .to_lowercase();
                if !hay.contains(&needle) {
                    continue;
                }
            }
            all.push(entry);
        }
        // A page is satisfied from the newest file; older ones only fill gaps.
        if all.len() >= (query.page + 1) * page_size {
            break;
        }
    }

    let total = all.len();
    let start = query.page.saturating_mul(page_size).min(total);
    let end = (start + page_size).min(total);
    let entries: Vec<Value> = all[start..end].to_vec();

    // Counts for the header badge, computed over what we parsed.
    let error_count = all.iter().filter(|e| e["level"] == "error").count();
    let warn_count = all
        .iter()
        .filter(|e| e["level"] == "warn" || e["level"] == "warning")
        .count();

    Ok(json!({
        "entries": entries,
        "total": total,
        "page": query.page,
        "page_size": page_size,
        "has_next": end < total,
        "has_prev": start > 0,
        "error_count": error_count,
        "warn_count": warn_count,
        "log_dir": dir.display().to_string(),
        "files": files
            .iter()
            .map(|f| f.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string())
            .collect::<Vec<String>>(),
    }))
}

/// Where logs are being written, plus the defaults a Settings page can offer.
#[tauri::command]
pub fn get_logging_settings(state: tauri::State<'_, crate::AppState>) -> Result<Value, String> {
    let (project_root, configured) = {
        let config = state.assist_config.lock().map_err(|e| {
            crate::commands::cmd_err("logs.get_settings", format!("lock failed: {e}"))
        })?;
        (
            config.project.root.clone().unwrap_or_default(),
            config.default_log_dir().display().to_string(),
        )
    };
    let default_dir = rolap_logging::default_dir().display().to_string();
    Ok(json!({
        "dir": current_dir().display().to_string(),
        // What the config alone implies, before the env var is applied.
        "configured_dir": configured,
        "project_root": project_root,
        "project_log_dir": rolap_logging::project_dir(if project_root.is_empty() {
            None
        } else {
            Some(std::path::Path::new(&project_root))
        })
        .map(|p| p.display().to_string()),
        // The %TEMP%/%TMP% fallback.
        "temp_dir": default_dir,
        "temp_dir_source": rolap_logging::temp_dir_source(),
        "retention_days": RETENTION_SWEEP_DAYS,
        "file_prefix": FILE_PREFIX,
        "env_override": std::env::var("ROLAP_LOG_DIR").ok(),
    }))
}

/// Point the log at a new directory, and remember the choice in
/// `OlapAssist.yaml` so it survives a restart.
#[tauri::command]
pub fn set_log_dir(state: tauri::State<'_, crate::AppState>, dir: String) -> Result<Value, String> {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return Err("log directory must not be empty".to_string());
    }
    let path = PathBuf::from(trimmed);
    {
        let mut config = state
            .assist_config
            .lock()
            .map_err(|e| cmd_err("config.lock", format!("lock failed: {e}")))?;
        config.logging.dir = Some(trimmed.to_string());
        config.save()?;
    }
    let now = rolap_logging::set_dir(&path);
    tracing::info!(target: "logging", log_dir = %now.display(), "log directory set from Settings");
    Ok(json!({ "dir": now.display().to_string() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(level: &str, target: &str, message: &str) -> String {
        json!({
            "timestamp": "2026-10-01T12:00:00.000Z",
            "level": level,
            "target": target,
            "fields": { "message": message, "extra": 7 },
        })
        .to_string()
    }

    #[test]
    fn parses_a_line_into_flat_fields() {
        let e = entry_from_line(&line("ERROR", "sql", "boom"), "app.log.x", 3).unwrap();
        assert_eq!(e["level"], "error");
        assert_eq!(e["target"], "sql");
        assert_eq!(e["message"], "boom");
        assert_eq!(e["id"], "app.log.x#3");
        // Non-message fields are preserved for the detail view.
        assert!(e["extra"].as_str().unwrap().contains("extra=7"));
    }

    #[test]
    fn skips_malformed_lines_without_failing() {
        assert!(entry_from_line("not json", "f", 0).is_none());
    }

    #[test]
    fn level_filter_selects_errors_and_problems() {
        assert!(matches_level("error", "error"));
        assert!(!matches_level("info", "error"));
        assert!(matches_level("error", "problems"));
        assert!(matches_level("warn", "problems"));
        assert!(!matches_level("info", "problems"));
        assert!(matches_level("debug", "all"));
    }

    #[test]
    fn tail_keeps_only_the_last_lines() {
        let dir = std::env::temp_dir().join(format!("rolap-logs-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("app.log.2026-10-01");
        let body = (0..10)
            .map(|i| line("INFO", "t", &format!("m{i}")))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&file, body).unwrap();
        let lines = tail_lines(&file, 3).unwrap();
        assert_eq!(lines.len(), 3);
        assert!(lines[2].contains("m9"), "should keep the newest");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
