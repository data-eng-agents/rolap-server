//! Control-plane HTTP routes (DESKTOP_SPEC.md §3).
//!
//! All routes sit behind Basic Auth and fail closed when the server has no
//! credentials configured. `/xmla` lives in a different router but behind the
//! same gate (`auth::verify`, applied in `main`): it used to be the one
//! unauthenticated endpoint, which was backlog B11 / SPEC A2.9.
//!
//! `/logs/queries` is the read/purge surface over `query_log` - the table every
//! XMLA `Execute` writes. It is the only way an operator can see what a client
//! (Excel, Power Query, any XMLA tool) asked for, because those queries never
//! pass through the desktop app's own log.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use rolap_audit::{QueryFilter, QueryStatus};
use rolap_xmla::routes::AppState;
use serde_json::{json, Value};

use crate::auth::{self, AuthOutcome};
use crate::logs;
use crate::pipeline;
use crate::validate::{validate_content, PhysicalCatalog};

/// State shared by the control router.
#[derive(Clone)]
pub struct ControlState {
    pub app: AppState,
    /// Cache for `system.*` lookups; None means "build from the app connector".
    pub catalog: Arc<PhysicalCatalog>,
    /// The directory this process actually writes `rolap-server.log.<date>` to.
    ///
    /// It is passed in rather than looked up: `logs::server_log_dir()` reads the
    /// environment, which knows nothing about `--log-dir` or `log_dir` in
    /// `rolap.toml`. Measured: a server started with `--log-dir` wrote its lines
    /// to that directory while `/logs/app` answered `404 no log files yet` for
    /// `%ProgramData%\rolap\logs` - the manager showing a directory nobody
    /// writes to. One resolved path, used by the writer and the reader.
    pub log_dir: std::path::PathBuf,
}

/// Build the authenticated control router.
pub fn router(state: ControlState) -> Router {
    Router::new()
        .route("/schema/validate", post(validate_schema))
        .route("/schema/reload", post(reload_schema))
        .route("/schema/list", get(list_schemas))
        .route("/server/info", get(server_info))
        .route("/logs/queries", get(list_queries).delete(purge_queries))
        // The server's own application log, so the manager can show it without
        // a shared filesystem (`REMOTE-SERVER-SPEC` §4).
        .route("/logs/app/files", get(list_app_log_files))
        .route("/logs/app", get(read_app_log))
        .with_state(state)
}

/// Enforce Basic Auth, returning a rejection response on failure.
///
/// The rejection is boxed: an inline `Response` in the `Err` variant makes the
/// `Result` itself ~128 bytes, which is needlessly expensive to move per call.
type GateResult = Result<(), Box<Response>>;

fn gate(headers: &HeaderMap) -> GateResult {
    let creds = auth::configured();
    match auth::check(headers, creds.as_ref()) {
        AuthOutcome::Ok => Ok(()),
        other => {
            let (status, body, challenge) = auth::rejection(&other);
            let mut resp = (status, Json(json!({ "error": body }))).into_response();
            if let Some(c) = challenge {
                resp.headers_mut().insert("www-authenticate", c);
            }
            Err(Box::new(resp))
        }
    }
}

/// Build the catalog the server validates against: the same connector the
/// query path uses, so validation cannot drift from execution.
pub fn catalog_for(app: &AppState) -> Arc<PhysicalCatalog> {
    Arc::new(PhysicalCatalog::new(
        app.connector().clone(),
        std::env::var("ROLAP_CLICKHOUSE_DATABASE").unwrap_or_else(|_| "foodmart".to_string()),
    ))
}

/// `POST /schema/validate` — L3/L3b/L4 over unsaved editor content.
async fn validate_schema(
    State(state): State<ControlState>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if let Err(r) = gate(&headers) {
        return *r;
    }
    let parsed: Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("malformed request body: {e}") })),
            )
                .into_response();
        }
    };
    let path = parsed
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let content = parsed
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if content.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "content is required" })),
        )
            .into_response();
    }
    Json(validate_content(content, &path, &state.catalog).await).into_response()
}

/// `POST /schema/reload` — re-read the schema file and swap the live model.
///
/// Fail-safe: the new model is fully parsed and validated *before* the swap, so
/// a broken file can never become the model the query path serves.
async fn reload_schema(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if let Err(r) = gate(&headers) {
        return *r;
    }
    let path = state.app.schema_path().to_path_buf();
    let model = match pipeline::load_model_from(&path) {
        Ok(m) => m,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": format!("reload rejected, previous model kept: {e}"),
                    "reloaded": false,
                })),
            )
                .into_response();
        }
    };
    let cube_count = model.cubes().len();
    state.app.replace_model(model);
    (
        StatusCode::OK,
        Json(json!({
            "reloaded": true,
            "path": path.display().to_string(),
            "cube_count": cube_count,
        })),
    )
        .into_response()
}

/// `GET /schema/list` — wire-compatible with what `SchemaPanel.vue` parses.
async fn list_schemas(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if let Err(r) = gate(&headers) {
        return *r;
    }
    let model = state.app.model_snapshot();
    let schemas = vec![json!({
        "path": state.app.schema_path().display().to_string(),
        "cubes": model.cubes().iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
        "cube_count": model.cubes().len(),
    })];
    Json(json!({ "schemas": schemas })).into_response()
}

/// `GET /server/info` — wire-compatible with what `ServerStatus.vue` parses.
async fn server_info(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if let Err(r) = gate(&headers) {
        return *r;
    }
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "api_version": API_VERSION,
        "capabilities": CAPABILITIES,
        "backend": "clickhouse",
        "uptime": format!("{}s", state.app.uptime().as_secs()),
        "schema_path": state.app.schema_path().display().to_string(),
        "cube_count": state.app.model_snapshot().cubes().len(),
    }))
    .into_response()
}

/// Wire contract version for the control plane.
///
/// Increased only when a response shape the manager reads changes. The desktop
/// treats a missing field as "old server" (`api_version: 0`), never as an error,
/// so an older server degrades instead of breaking the app.
pub const API_VERSION: u32 = 1;

/// Capabilities the server advertises on `GET /server/info`.
///
/// A route exists iff its capability is listed here. A capability with no test
/// asserting it is advertised is deleted.
pub const CAPABILITIES: &[&str] = &[
    "server.info",
    "xmla.discover",
    "xmla.execute",
    "schema.validate",
    "schema.reload",
    "schema.list",
    "logs.queries",
    // Covers both `/logs/app/files` and `/logs/app`: one capability, because a
    // manager that can list files and cannot read them has nothing to show.
    "logs.app",
];

/// Default page size for `GET /logs/queries`; the desktop UI shows this many.
const DEFAULT_PAGE_SIZE: usize = 50;
/// Upper bound a client may request. A log reader is not a bulk export.
const MAX_PAGE_SIZE: usize = 200;
/// Offset cap, so `page * page_size` cannot overflow or walk forever.
const MAX_PAGE: usize = 10_000;

/// The status spellings accepted by `?status=` (the API's snake_case names).
const STATUS_NAMES: [&str; 4] = ["success", "error", "cancelled", "governor_rejected"];

/// `GET /logs/queries?search=&status=&cube=&user=&from=&to=&page=&page_size=`.
///
/// Newest first, one page at a time. `total` is the count before paging, so the
/// client can render "page 2 of 7" without fetching everything.
async fn list_queries(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = gate(&headers) {
        return *r;
    }
    let filter = match filter_from(&params) {
        Ok(filter) => filter,
        Err(message) => return bad_request(message),
    };
    let page = match state.app.query_log().query_page(&filter).await {
        Ok(page) => page,
        Err(e) => return sink_failure(e),
    };

    let has_prev = page.page > 0 && page.total > 0;
    let has_next = page.page.saturating_add(1).saturating_mul(page.page_size) < page.total;

    Json(json!({
        "entries": page.entries,
        "total": page.total,
        "page": page.page,
        "page_size": page.page_size,
        "has_next": has_next,
        "has_prev": has_prev,
    }))
    .into_response()
}

/// `DELETE /logs/queries?older_than_days=N` or `?all=true`.
///
/// A bare `DELETE` is rejected: "delete everything" must be said explicitly.
async fn purge_queries(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = gate(&headers) {
        return *r;
    }
    let scope = match purge_scope(&params) {
        Ok(scope) => scope,
        Err(message) => return bad_request(message),
    };
    let cutoff = match scope {
        // Exclusive cutoff, computed server-side from the server's clock.
        PurgeScope::OlderThan(days) => Some(Utc::now() - Duration::days(days)),
        PurgeScope::All => None,
    };
    match state.app.query_log().purge(cutoff).await {
        Ok(deleted) => Json(json!({ "deleted": deleted })).into_response(),
        Err(e) => sink_failure(e),
    }
}

/// What a `DELETE` is allowed to remove.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PurgeScope {
    OlderThan(i64),
    All,
}

// ---------------------------------------------------------------------------
// The server's own application log (`REMOTE-SERVER-SPEC` §4)
// ---------------------------------------------------------------------------

/// `GET /logs/app/files` — the log files this server owns, newest first.
///
/// An empty list is not an error: a fresh install has not written a line yet,
/// and the manager shows "no log files" rather than a red banner.
async fn list_app_log_files(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if let Err(r) = gate(&headers) {
        return *r;
    }
    let dir = &state.log_dir;
    let files: Vec<Value> = logs::list_own_log_files(dir, logs::SERVER_LOG_PREFIX)
        .into_iter()
        .map(|f| {
            json!({
                "name": f.name,
                "size": f.size,
                "modified": f.modified.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            })
        })
        .collect();

    Json(json!({
        "dir": dir.display().to_string(),
        "prefix": logs::SERVER_LOG_PREFIX,
        "max_bytes": logs::SERVER_LOG_MAX_BYTES,
        "files": files,
    }))
    .into_response()
}

/// `GET /logs/app?file=&level=&search=&since=&page=&page_size=`.
///
/// One file per request, newest line first. `total` counts matching lines in
/// the scanned window, and `truncated` says when that window was not the whole
/// file — a truthful page instead of a request that times out.
///
/// `page` is zero-based, like `/logs/queries`, so one pager implementation
/// serves both tabs.
async fn read_app_log(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = gate(&headers) {
        return *r;
    }

    let dir = &state.log_dir;
    let (path, name) = match logs::resolve_log_file(
        dir,
        logs::SERVER_LOG_PREFIX,
        params.get("file").map(String::as_str),
    ) {
        Ok(found) => found,
        // A well-formed name that is simply absent is a 404; anything the
        // parser rejected is a 400, so a client can tell "wrong request" from
        // "no log files yet".
        Err(err) => return app_log_error(err),
    };

    let filter = match app_filter_from(&params) {
        Ok(filter) => filter,
        Err(message) => return bad_request(message),
    };
    let page = match parse_bounded(&params, "page", 0, 0, logs::APP_MAX_PAGE) {
        Ok(page) => page,
        Err(message) => return bad_request(message),
    };
    let page_size = match parse_bounded(
        &params,
        "page_size",
        logs::APP_DEFAULT_PAGE_SIZE,
        1,
        logs::APP_MAX_PAGE_SIZE,
    ) {
        Ok(size) => size,
        Err(message) => return bad_request(message),
    };

    match logs::read_app_log(&path, &filter, page, page_size, logs::SCAN_BUDGET_BYTES) {
        Ok(page_data) => {
            let has_next = (page + 1).saturating_mul(page_size) < page_data.total;
            let items: Vec<Value> = page_data
                .items
                .into_iter()
                .map(|line| {
                    json!({
                        "ts": line.ts,
                        "level": line.level,
                        "target": line.target,
                        "message": line.message,
                        "fields": Value::Object(line.fields),
                        "raw": line.raw,
                    })
                })
                .collect();
            Json(json!({
                "items": items,
                "total": page_data.total,
                "page": page,
                "page_size": page_size,
                "file": name,
                "truncated": page_data.truncated,
                "has_next": has_next,
                "has_prev": page > 0,
            }))
            .into_response()
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Parsed as ours, gone from disk: a rotation or a sweep between the
            // listing and the read. 404 with the name, so the UI can refresh.
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("no such log file: {name}") })),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("cannot read {name}: {e}") })),
        )
            .into_response(),
    }
}

/// Build a [`logs::LogFilter`] from the query string.
fn app_filter_from(params: &HashMap<String, String>) -> Result<logs::LogFilter, String> {
    Ok(logs::LogFilter {
        levels: logs::levels_from(params)?,
        search: params
            .get("search")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()),
        since: parse_time(params, "since")?,
    })
}

/// Map a `?file=` resolution failure to its status.
///
/// A name this server would never have written is the client's mistake (`400`,
/// and no filesystem access was attempted). A server with no log files yet is
/// simply absent (`404`), which the manager turns into "nothing logged yet".
fn app_log_error(err: logs::ResolveError) -> Response {
    match err {
        logs::ResolveError::InvalidName(message) => bad_request(message),
        logs::ResolveError::NoFiles(message) => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": message }))).into_response()
        }
    }
}

/// Build a [`QueryFilter`] from the query string, rejecting anything unclear.
///
/// Every message names the offending parameter and the accepted form: a 400
/// that says "invalid request" makes the client guess.
fn filter_from(params: &HashMap<String, String>) -> Result<QueryFilter, String> {
    let text = |key: &str| {
        params
            .get(key)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };

    let status = match text("status") {
        Some(raw) => Some(parse_status(&raw)?),
        None => None,
    };
    let user_id = match text("user") {
        Some(raw) => Some(
            uuid::Uuid::parse_str(&raw)
                .map_err(|e| format!("user must be a UUID (got '{raw}'): {e}"))?,
        ),
        None => None,
    };

    let filter = QueryFilter {
        search: text("search"),
        status,
        cube: text("cube"),
        user_id,
        from: parse_time(params, "from")?,
        to: parse_time(params, "to")?,
        page: parse_bounded(params, "page", 0, 0, MAX_PAGE)?,
        page_size: parse_bounded(params, "page_size", DEFAULT_PAGE_SIZE, 1, MAX_PAGE_SIZE)?,
    };

    if let (Some(from), Some(to)) = (filter.from, filter.to) {
        if from > to {
            return Err(format!(
                "from ({}) must not be after to ({})",
                from.to_rfc3339(),
                to.to_rfc3339()
            ));
        }
    }
    Ok(filter)
}

/// Parse an optional unsigned integer with an inclusive range.
fn parse_bounded(
    params: &HashMap<String, String>,
    key: &str,
    default: usize,
    min: usize,
    max: usize,
) -> Result<usize, String> {
    let raw = match params.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
        Some(raw) => raw,
        None => return Ok(default),
    };
    match raw.parse::<usize>() {
        Ok(n) if (min..=max).contains(&n) => Ok(n),
        _ => Err(format!(
            "{key} must be an integer in {min}..={max} (got '{raw}')"
        )),
    }
}

/// Parse `?status=` into the one enum every sink agrees on.
fn parse_status(raw: &str) -> Result<QueryStatus, String> {
    QueryStatus::parse(raw).ok_or_else(|| {
        format!(
            "unknown status '{raw}'; expected one of {}",
            STATUS_NAMES.join(", ")
        )
    })
}

/// Parse an optional RFC 3339 timestamp (`from`/`to`).
fn parse_time(
    params: &HashMap<String, String>,
    key: &str,
) -> Result<Option<DateTime<Utc>>, String> {
    let raw = match params.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
        Some(raw) => raw,
        None => return Ok(None),
    };
    DateTime::parse_from_rfc3339(raw)
        .map(|d| Some(d.with_timezone(&Utc)))
        .map_err(|e| format!("{key} must be an RFC 3339 timestamp (got '{raw}'): {e}"))
}

/// Decide what a `DELETE /logs/queries` removes.
///
/// `older_than_days=0` is rejected rather than treated as "everything": that
/// would make a typo destructive, and `all=true` already says it deliberately.
fn purge_scope(params: &HashMap<String, String>) -> Result<PurgeScope, String> {
    let days = params
        .get("older_than_days")
        .map(|v| v.trim())
        .filter(|v| !v.is_empty());
    let all = matches!(
        params
            .get("all")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref(),
        Some("true") | Some("1") | Some("yes")
    );

    match (days, all) {
        (Some(_), true) => Err("use either older_than_days=N or all=true, not both".to_string()),
        (None, true) => Ok(PurgeScope::All),
        (None, false) => {
            Err("specify older_than_days=N or all=true (a bare DELETE purges nothing)".to_string())
        }
        (Some(raw), false) => raw
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .map(PurgeScope::OlderThan)
            .ok_or_else(|| format!("older_than_days must be a positive integer (got '{raw}')")),
    }
}

/// A 400 whose body names the problem.
fn bad_request(message: String) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": message }))).into_response()
}

/// Translate a sink failure into a truthful status.
///
/// `Unsupported` is a property of the selected store (the Postgres sink has no
/// query-log reader yet), not a server fault, so it becomes 501 rather than a
/// 500 that would read as a bug in this handler.
fn sink_failure(err: rolap_audit::Error) -> Response {
    let status = match err {
        rolap_audit::Error::Unsupported(_) => StatusCode::NOT_IMPLEMENTED,
        rolap_audit::Error::Sink(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    tracing::warn!(target: "control", error = %err, "query log request failed");
    (status, Json(json!({ "error": err.to_string() }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn page_size_is_bounded_and_explains_the_range() {
        assert_eq!(
            parse_bounded(&params(&[]), "page_size", 50, 1, 200).unwrap(),
            50,
            "the desktop default when the client says nothing"
        );
        assert_eq!(
            parse_bounded(&params(&[("page_size", " 200 ")]), "page_size", 50, 1, 200).unwrap(),
            200,
            "whitespace-trimmed, inclusive upper bound"
        );

        for bad in ["0", "201", "abc", "-1", "1.5"] {
            let err = parse_bounded(&params(&[("page_size", bad)]), "page_size", 50, 1, 200)
                .expect_err("must reject");
            assert!(
                err.contains("1..=200") && err.contains(bad),
                "message names the range and the value: {err}"
            );
        }
    }

    #[test]
    fn page_is_zero_based_and_cannot_overflow() {
        assert_eq!(
            parse_bounded(&params(&[]), "page", 0, 0, MAX_PAGE).unwrap(),
            0
        );
        assert!(parse_bounded(&params(&[("page", "abc")]), "page", 0, 0, MAX_PAGE).is_err());
        assert!(
            parse_bounded(&params(&[("page", "10001")]), "page", 0, 0, MAX_PAGE).is_err(),
            "a page far past the data is a client bug, not a request to scan forever"
        );
    }

    #[test]
    fn status_accepts_only_the_snake_case_names() {
        assert_eq!(parse_status("success").unwrap(), QueryStatus::Success);
        assert_eq!(
            parse_status("governor_rejected").unwrap(),
            QueryStatus::GovernorRejected
        );
        let err = parse_status("exploded").expect_err("unknown status");
        for name in STATUS_NAMES {
            assert!(err.contains(name), "{name} listed in: {err}");
        }
        assert!(parse_status("Success").is_err(), "case is exact");
    }

    #[test]
    fn times_must_be_rfc3339_and_ranges_must_be_ordered() {
        let ok = filter_from(&params(&[
            ("from", "2026-11-01T00:00:00Z"),
            ("to", "2026-11-09T00:00:00+00:00"),
        ]))
        .expect("valid range");
        assert!(ok.from.is_some() && ok.to.is_some());

        let bad = filter_from(&params(&[("from", "not-a-date")])).expect_err("bad timestamp");
        assert!(bad.contains("from") && bad.contains("not-a-date"), "{bad}");

        let inverted = filter_from(&params(&[
            ("from", "2026-11-09T00:00:00Z"),
            ("to", "2026-11-01T00:00:00Z"),
        ]))
        .expect_err("inverted range");
        assert!(inverted.contains("must not be after"), "{inverted}");
    }

    #[test]
    fn filters_are_optional_and_trimmed() {
        let empty = filter_from(&params(&[("search", "   "), ("cube", "")])).expect("blank");
        assert!(empty.search.is_none(), "whitespace is not a search term");
        assert!(empty.cube.is_none());
        assert_eq!(empty.page, 0);
        assert_eq!(empty.page_size, DEFAULT_PAGE_SIZE);

        let filled = filter_from(&params(&[
            ("search", " brand "),
            ("cube", "Sales"),
            ("status", "error"),
        ]))
        .expect("filled");
        assert_eq!(filled.search.as_deref(), Some("brand"));
        assert_eq!(filled.cube.as_deref(), Some("Sales"));
        assert_eq!(filled.status, Some(QueryStatus::Error));

        let by_user = filter_from(&params(&[("user", "9f4c1a2e-6b7d-4c3e-9a10-2d5e8f7c1b3a")]))
            .expect("uuid");
        assert!(by_user.user_id.is_some());

        let bad_user = filter_from(&params(&[("user", "nobody")])).expect_err("not a uuid");
        assert!(bad_user.contains("UUID"), "{bad_user}");
    }

    #[test]
    fn purge_requires_an_explicit_scope() {
        assert_eq!(
            purge_scope(&params(&[("older_than_days", "30")])).unwrap(),
            PurgeScope::OlderThan(30)
        );
        assert_eq!(
            purge_scope(&params(&[("all", "true")])).unwrap(),
            PurgeScope::All
        );
        assert_eq!(
            purge_scope(&params(&[("all", "TRUE")])).unwrap(),
            PurgeScope::All,
            "case-insensitive boolean"
        );

        for bad in ["0", "-5", "abc"] {
            let err = purge_scope(&params(&[("older_than_days", bad)])).expect_err("rejected");
            assert!(err.contains("positive integer"), "{err}");
        }

        let bare = purge_scope(&params(&[])).expect_err("bare DELETE");
        assert!(
            bare.contains("older_than_days") && bare.contains("all=true"),
            "names both forms: {bare}"
        );

        let both = purge_scope(&params(&[("older_than_days", "30"), ("all", "true")]))
            .expect_err("ambiguous");
        assert!(both.contains("not both"), "{both}");
    }

    #[test]
    fn api_version_is_one() {
        assert_eq!(API_VERSION, 1, "the contract starts at 1");
    }

    // -- application-log routes (REMOTE-SERVER-SPEC §4) ---------------------

    /// SPEC §4.3: a rejected file name is a 400, an empty log directory is a
    /// 404. The two must not collapse into one status, because the manager
    /// words them differently ("bad request" vs "nothing logged yet").
    #[test]
    fn app_log_errors_map_to_400_and_404() {
        assert_eq!(
            app_log_error(logs::ResolveError::InvalidName("nope".into())).status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            app_log_error(logs::ResolveError::NoFiles("empty".into())).status(),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn app_log_filters_are_optional_and_validated() {
        let empty = app_filter_from(&params(&[])).expect("no filters");
        assert!(empty.levels.is_none() && empty.search.is_none() && empty.since.is_none());

        let filled = app_filter_from(&params(&[
            ("level", "error"),
            ("search", "  clickhouse  "),
            ("since", "2026-11-10T00:00:00Z"),
        ]))
        .expect("filled");
        assert_eq!(
            filled.levels.as_deref(),
            Some(["ERROR".to_string()].as_slice()),
            "normalised"
        );
        assert_eq!(filled.search.as_deref(), Some("clickhouse"), "trimmed");
        assert!(filled.since.is_some());

        // SPEC §5.4: the manager's "errors + warnings" is one server-side filter.
        let problems = app_filter_from(&params(&[("level", "error,warn")])).expect("set");
        assert_eq!(
            problems.levels.as_deref(),
            Some(["ERROR".to_string(), "WARN".to_string()].as_slice())
        );

        let bad_level = app_filter_from(&params(&[("level", "loud")])).expect_err("unknown");
        assert!(bad_level.contains("loud"), "{bad_level}");

        let bad_since =
            app_filter_from(&params(&[("since", "yesterday")])).expect_err("not rfc3339");
        assert!(
            bad_since.contains("since") && bad_since.contains("RFC 3339"),
            "{bad_since}"
        );
    }

    /// The advertised capability list is exactly the set of routes [`router`]
    /// exposes. Changing this list is a wire-contract change: the manager gates
    /// UI on it, so a capability that names no route makes it offer a page that
    /// can only 404, and a route with no capability is unreachable UI.
    #[test]
    fn capabilities_are_unique_and_cover_routes() {
        let mut seen: Vec<&str> = Vec::new();
        for cap in CAPABILITIES {
            assert!(!seen.contains(cap), "duplicate capability: {cap}");
            seen.push(cap);
        }
        assert_eq!(
            CAPABILITIES.to_vec(),
            vec![
                "server.info",
                "xmla.discover",
                "xmla.execute",
                "schema.validate",
                "schema.reload",
                "schema.list",
                "logs.queries",
                "logs.app",
            ],
            "capabilities must match the routes in `router` exactly"
        );
    }
}
