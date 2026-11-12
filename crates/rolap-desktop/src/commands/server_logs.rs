//! The **server's** application log, over the authenticated control plane.
//!
//! This is the half of `REMOTE-SERVER-SPEC` §4/§5 that the manager needs: the
//! Logs page's local read (`commands::logs::read_logs`) only knows about this
//! client process, while a server installed as a service on another machine
//! writes `rolap-server.log.<date>` where nobody can see it from a desktop.
//!
//! Two rules shape everything here:
//!
//! - **HTTP only.** The remote log is never read through a shared filesystem,
//!   a UNC path or a shell command (§5.9) — those turn "show me the log" into
//!   an authenticated-file-share problem and stop working the moment the server
//!   is on the other side of a firewall.
//! - **The shell builds the request, the page only names a filter.** Credentials
//!   travel in the `Authorization` header that `control_get` attaches; nothing
//!   secret is ever placed in the query string (§4.7), which is why the only
//!   parameters built here are the ones the server documents.
//!
//! The server keeps path safety entirely on its side: a name it would not have
//! written is a `400` before any filesystem access (`logs::parse_own_log_name`).
//! This module passes the name through unchanged rather than trying to validate
//! it a second time — two validators that disagree are worse than one.

use serde::Deserialize;
use serde_json::Value;
use tauri::State;

use super::{control_get, with_query};
use crate::AppState;

/// What to read from the server's application log.
///
/// Field names are camelCase on the wire (`pageSize`), matching the TypeScript
/// store; [`server_log_pairs`] turns them into the server's snake_case query
/// parameters, so a rename cannot silently become an ignored filter.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerLogFilter {
    /// One file this server owns, `rolap-server.log.<YYYY-MM-DD>[.<n>]`.
    /// Absent or blank means "the newest file", which is what the page shows
    /// before it has listed anything.
    #[serde(default)]
    pub file: Option<String>,
    /// Levels to keep, comma-separated (`ERROR,WARN`) or a single name.
    ///
    /// The page's "Errors + warnings" default is one request, not two merged in
    /// the client: `total`, `has_next` and the page boundaries must describe a
    /// single filter or the pager lies.
    #[serde(default)]
    pub levels: Option<String>,
    /// Case-insensitive substring of the raw line.
    #[serde(default)]
    pub search: Option<String>,
    /// RFC 3339 lower bound. Used by the Live refresh so a poll asks for what
    /// is new rather than re-reading what the table already shows.
    #[serde(default)]
    pub since: Option<String>,
    /// 0-based page index, like `/logs/queries`.
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub page_size: Option<usize>,
}

/// Query parameters for `GET /logs/app`, in the server's spelling.
///
/// Blank values are omitted rather than sent empty: the server treats an empty
/// string as "no filter", but not sending them keeps the request log readable
/// when something goes wrong.
pub fn server_log_pairs(filter: &ServerLogFilter) -> Vec<(String, String)> {
    let push = |pairs: &mut Vec<(String, String)>, key: &str, value: Option<&String>| {
        if let Some(value) = value.map(|v| v.trim()).filter(|v| !v.is_empty()) {
            pairs.push((key.to_string(), value.to_string()));
        }
    };

    let mut pairs = Vec::new();
    push(&mut pairs, "file", filter.file.as_ref());
    push(&mut pairs, "level", filter.levels.as_ref());
    push(&mut pairs, "search", filter.search.as_ref());
    push(&mut pairs, "since", filter.since.as_ref());
    if let Some(page) = filter.page {
        pairs.push(("page".to_string(), page.to_string()));
    }
    if let Some(size) = filter.page_size {
        pairs.push(("page_size".to_string(), size.to_string()));
    }
    pairs
}

/// `GET /logs/app/files` — the log files the server owns, newest first.
///
/// An empty list is not an error: a fresh install has not written a line yet.
/// The page renders "no log files on the server", not a red banner.
#[tauri::command]
pub async fn list_server_log_files(state: State<'_, AppState>) -> Result<Value, String> {
    control_get(&state, "/logs/app/files").await
}

/// `GET /logs/app` — one page of the server's log, newest line first.
#[tauri::command]
pub async fn read_server_logs(
    state: State<'_, AppState>,
    filter: ServerLogFilter,
) -> Result<Value, String> {
    let path = with_query("/logs/app", &server_log_pairs(&filter));
    control_get(&state, &path).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_omit_blank_filters_and_keep_server_spelling() {
        let pairs = server_log_pairs(&ServerLogFilter {
            file: Some("  rolap-server.log.2026-11-10  ".into()),
            levels: Some("ERROR,WARN".into()),
            search: Some("clickhouse".into()),
            since: None,
            page: Some(2),
            page_size: Some(50),
        });
        assert_eq!(
            pairs,
            vec![
                (
                    "file".to_string(),
                    "rolap-server.log.2026-11-10".to_string()
                ),
                ("level".to_string(), "ERROR,WARN".to_string()),
                ("search".to_string(), "clickhouse".to_string()),
                ("page".to_string(), "2".to_string()),
                ("page_size".to_string(), "50".to_string()),
            ],
            "blank values are not sent; `levels` is the server's `level`"
        );
    }

    #[test]
    fn an_empty_filter_is_the_newest_page_with_no_query_string() {
        let pairs = server_log_pairs(&ServerLogFilter::default());
        assert!(pairs.is_empty());
        assert_eq!(with_query("/logs/app", &pairs), "/logs/app");
    }

    #[test]
    fn values_are_percent_encoded() {
        let pairs = server_log_pairs(&ServerLogFilter {
            search: Some("Product & Brand".into()),
            ..Default::default()
        });
        assert_eq!(
            with_query("/logs/app", &pairs),
            "/logs/app?search=Product+%26+Brand"
        );
    }

    /// SPEC §4.7: credentials travel only in the `Authorization` header, so the
    /// path this module builds contains exactly the documented parameters and
    /// no auth material — a proxy log or a browser history entry can show the
    /// whole URL without leaking anything.
    #[test]
    fn the_request_path_carries_only_documented_parameters() {
        let pairs = server_log_pairs(&ServerLogFilter {
            file: Some("rolap-server.log.2026-11-10".into()),
            levels: Some("ERROR,WARN".into()),
            search: Some("clickhouse".into()),
            since: Some("2026-11-10T00:00:00Z".into()),
            page: Some(0),
            page_size: Some(50),
        });
        let path = with_query("/logs/app", &pairs);

        let query = path.split_once('?').map(|(_, q)| q).unwrap_or_default();
        let keys: Vec<&str> = query
            .split('&')
            .filter_map(|pair| pair.split_once('=').map(|(k, _)| k))
            .collect();
        assert_eq!(
            keys,
            vec!["file", "level", "search", "since", "page", "page_size"],
            "an added key is an added way to leak: {path}"
        );
        assert!(
            !path.contains("Authorization") && !path.contains("Basic "),
            "no auth material in the path: {path}"
        );
    }
}
