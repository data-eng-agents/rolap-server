//! Server-side query history over the control plane.
//!
//! This is the desktop half of `GET`/`DELETE /logs/queries`. It exists because
//! the app's own **Errors & Logs** page reads `app.log` - the *client* process
//! log - which never sees a query executed by `rolap-server` on behalf of
//! Excel, Power Query or any other XMLA client. The durable `query_log` table is
//! the only place those are recorded.
//!
//! The desktop never opens `rolap.db` itself: the embedded store is
//! single-writer-per-file, and a second process is exactly the failure the
//! audit sink's module docs warn about (AGENTS.md, ADR-0003). Every read and
//! purge goes through the authenticated HTTP route.

use serde::Deserialize;
use serde_json::Value;
use tauri::State;

use super::{cmd_err, control_delete, control_get};
use crate::AppState;

/// What to read from the server's query log.
///
/// Field names are camelCase on the wire (`pageSize`), matching what the
/// TypeScript store sends. They are turned into the server's snake_case query
/// parameters in [`filter_pairs`], so neither side has to guess.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryHistoryFilter {
    /// Case-insensitive substring of MDX, generated SQL, cube or error text.
    #[serde(default)]
    pub search: Option<String>,
    /// `success`, `error`, `cancelled` or `governor_rejected`.
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub cube: Option<String>,
    #[serde(default)]
    pub user: Option<String>,
    /// RFC 3339 bounds.
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    /// 0-based page index.
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub page_size: Option<usize>,
}

/// One cleanup request: either "older than N days" or "everything".
///
/// They are distinct rather than a magic `0`, so "delete it all" can only be
/// said deliberately - the same rule the server enforces.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PurgeRequest {
    #[serde(default)]
    pub older_than_days: Option<i64>,
    #[serde(default)]
    pub all: bool,
}

/// Query parameters for `GET /logs/queries`, in server spelling.
///
/// Absent or blank optional fields are omitted rather than sent empty: the
/// server treats an empty string as "no filter", but not sending them keeps the
/// URL readable in the log when something goes wrong.
fn filter_pairs(filter: &QueryHistoryFilter) -> Vec<(String, String)> {
    let push = |pairs: &mut Vec<(String, String)>, key: &str, value: Option<&String>| {
        if let Some(value) = value.map(|v| v.trim()).filter(|v| !v.is_empty()) {
            pairs.push((key.to_string(), value.to_string()));
        }
    };

    let mut pairs = Vec::new();
    push(&mut pairs, "search", filter.search.as_ref());
    push(&mut pairs, "status", filter.status.as_ref());
    push(&mut pairs, "cube", filter.cube.as_ref());
    push(&mut pairs, "user", filter.user.as_ref());
    push(&mut pairs, "from", filter.from.as_ref());
    push(&mut pairs, "to", filter.to.as_ref());
    if let Some(page) = filter.page {
        pairs.push(("page".to_string(), page.to_string()));
    }
    if let Some(size) = filter.page_size {
        pairs.push(("page_size".to_string(), size.to_string()));
    }
    pairs
}

/// Query parameters for `DELETE /logs/queries`.
///
/// Rejecting an ambiguous or empty scope here means the user sees a clear
/// message without a round trip, and the server still enforces the same rule
/// for any other client.
fn purge_pairs(request: &PurgeRequest) -> Result<Vec<(String, String)>, String> {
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

/// Append query parameters to a path, percent-encoding values.
fn with_query(path: &str, pairs: &[(String, String)]) -> String {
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

/// One page of server-side query history, newest first.
#[tauri::command]
pub async fn query_history(
    state: State<'_, AppState>,
    filter: QueryHistoryFilter,
) -> Result<Value, String> {
    let path = with_query("/logs/queries", &filter_pairs(&filter));
    control_get(&state, &path).await
}

/// Delete old query-log rows and report how many were removed.
#[tauri::command]
pub async fn purge_query_history(
    state: State<'_, AppState>,
    request: PurgeRequest,
) -> Result<Value, String> {
    let pairs = purge_pairs(&request).map_err(|e| cmd_err("purge_query_history", e))?;
    let path = with_query("/logs/queries", &pairs);
    control_delete(&state, &path).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter() -> QueryHistoryFilter {
        QueryHistoryFilter {
            search: Some("  brand ".into()),
            status: Some("error".into()),
            cube: None,
            user: None,
            from: None,
            to: None,
            page: Some(2),
            page_size: Some(50),
        }
    }

    #[test]
    fn history_pairs_omit_blank_filters_and_trim_the_rest() {
        let pairs = filter_pairs(&filter());
        assert_eq!(
            pairs,
            vec![
                ("search".to_string(), "brand".to_string()),
                ("status".to_string(), "error".to_string()),
                ("page".to_string(), "2".to_string()),
                ("page_size".to_string(), "50".to_string()),
            ],
            "blank fields are not sent; present ones keep the server's spelling"
        );
    }

    #[test]
    fn empty_filter_sends_no_query_string() {
        let path = with_query(
            "/logs/queries",
            &filter_pairs(&QueryHistoryFilter::default()),
        );
        assert_eq!(path, "/logs/queries");
    }

    #[test]
    fn values_are_percent_encoded() {
        let pairs = filter_pairs(&QueryHistoryFilter {
            search: Some("Product & Brand".into()),
            ..Default::default()
        });
        let path = with_query("/logs/queries", &pairs);
        assert_eq!(path, "/logs/queries?search=Product+%26+Brand");
    }

    #[test]
    fn purge_requires_exactly_one_explicit_scope() {
        assert_eq!(
            purge_pairs(&PurgeRequest {
                older_than_days: Some(30),
                all: false
            })
            .unwrap(),
            vec![("older_than_days".to_string(), "30".to_string())]
        );
        assert_eq!(
            purge_pairs(&PurgeRequest {
                older_than_days: None,
                all: true
            })
            .unwrap(),
            vec![("all".to_string(), "true".to_string())]
        );

        assert!(purge_pairs(&PurgeRequest::default()).is_err(), "no scope");
        assert!(
            purge_pairs(&PurgeRequest {
                older_than_days: Some(30),
                all: true
            })
            .is_err(),
            "ambiguous scope"
        );
        for days in [0, -1] {
            assert!(
                purge_pairs(&PurgeRequest {
                    older_than_days: Some(days),
                    all: false
                })
                .is_err(),
                "{days} days is not a positive window"
            );
        }
    }
}
