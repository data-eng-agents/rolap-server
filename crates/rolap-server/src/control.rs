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

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Instant;

use arrow::array::{Array, RecordBatch};
use arrow::datatypes::DataType;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use rolap_audit::{
    CentralAuditManager, EventDispatcher, EventFilter, EventStatus, EventType, QueryFilter,
    QueryLogEntry, QueryStatus, SharedReportSink, StoredPivotReport, SystemEvent,
};
use rolap_cache::CacheManager;
use rolap_semantic::rbac::UserPrincipal;
use rolap_xmla::routes::{AppState, ExecutionPath};
use serde_json::{json, Value};

use crate::auth::{self, AuthConfig, AuthOutcome};
use crate::logs;
use crate::pipeline;
use crate::validate::{validate_content, PhysicalCatalog};

/// Thread-safe store for shared Pivot report definitions backed by
/// [`SharedReportSink`] when configured (falling back to in-memory for tests).
///
/// Stores query layout metadata ONLY — zero cached result rows — so every
/// user opening a share link re-evaluates the underlying MDX under their own
/// RLS role (ADR-0001).
#[derive(Clone, Default)]
pub struct SharedReportStore {
    memory: Arc<tokio::sync::RwLock<BTreeMap<String, PivotReportRecord>>>,
    sink: Option<Arc<dyn SharedReportSink>>,
}

impl SharedReportStore {
    pub fn with_sink(sink: Arc<dyn SharedReportSink>) -> Self {
        Self {
            memory: Arc::new(tokio::sync::RwLock::new(BTreeMap::new())),
            sink: Some(sink),
        }
    }

    pub async fn insert(&self, record: PivotReportRecord) -> Result<(), String> {
        if let Some(sink) = &self.sink {
            let config_json = serde_json::to_string(&record.config)
                .map_err(|e| format!("serialize pivot report config: {e}"))?;
            let stored = StoredPivotReport {
                id: record.id.clone(),
                name: record.name.clone(),
                catalog: record.config.catalog.clone(),
                cube: record.config.cube.clone(),
                role: record.config.role.clone(),
                config_json,
                created_at: record.created_at,
            };
            sink.save_report(&stored)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.memory.write().await.insert(record.id.clone(), record);
        Ok(())
    }

    pub async fn get(&self, id: &str) -> Result<Option<PivotReportRecord>, String> {
        if let Some(cached) = self.memory.read().await.get(id).cloned() {
            return Ok(Some(cached));
        }
        if let Some(sink) = &self.sink {
            if let Some(stored) = sink.get_report(id).await.map_err(|e| e.to_string())? {
                let config: PivotReportConfig = serde_json::from_str(&stored.config_json)
                    .map_err(|e| format!("decode stored pivot report config: {e}"))?;
                let record = PivotReportRecord {
                    id: stored.id,
                    name: stored.name,
                    config,
                    created_at: stored.created_at,
                };
                self.memory
                    .write()
                    .await
                    .insert(record.id.clone(), record.clone());
                return Ok(Some(record));
            }
        }
        Ok(None)
    }

    pub async fn list(&self) -> Result<Vec<PivotReportRecord>, String> {
        if let Some(sink) = &self.sink {
            let stored_list = sink.list_reports().await.map_err(|e| e.to_string())?;
            let mut items = Vec::with_capacity(stored_list.len());
            for stored in stored_list {
                let config: PivotReportConfig = serde_json::from_str(&stored.config_json)
                    .map_err(|e| format!("decode stored pivot report config: {e}"))?;
                items.push(PivotReportRecord {
                    id: stored.id,
                    name: stored.name,
                    config,
                    created_at: stored.created_at,
                });
            }
            items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            return Ok(items);
        }
        let guard = self.memory.read().await;
        let mut items: Vec<PivotReportRecord> = guard.values().cloned().collect();
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(items)
    }
}

/// State shared by the control router.
#[derive(Clone)]
pub struct ControlState {
    pub app: AppState,
    /// Cache for `system.*` lookups; None means "build from the app connector".
    pub catalog: Arc<PhysicalCatalog>,
    /// The directory this process actually writes `rolap-server.log.<date>` to.
    pub log_dir: std::path::PathBuf,
    /// Centralized log/event/query audit manager (ADR-0019).
    pub audit: Arc<CentralAuditManager>,
    /// Central Event Dispatcher uniting ring buffer, live broadcast & audit persistence (ADR-0022).
    pub dispatcher: Arc<EventDispatcher>,
    /// Four-tier in-process cache manager (L0-L3 moka).
    pub cache: Arc<CacheManager>,
    /// Governed pivot report definitions (query definition only, RLS-evaluated on open).
    pub shared_reports: SharedReportStore,
    /// Authentication store (multi-user Basic, JWT Bearer, or legacy env creds).
    pub auth: AuthConfig,
    /// Evaluated commercial entitlement state (informational / enterprise gating only; ADR-0025).
    pub license: rolap_license::LicenseEvaluation,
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
        // Centralized audit events, summary, active query cancellation & cache stats.
        .route("/logs/events", get(list_events).delete(purge_events))
        .route("/logs/events/recent", get(recent_events))
        .route("/logs/events/stream", get(stream_events))
        .route("/logs/summary", get(audit_summary))
        .route("/queries/active", get(list_active_queries))
        .route("/queries/{request_id}/cancel", post(cancel_active_query))
        .route("/cache/stats", get(cache_stats))
        .route("/cache/invalidate", post(cache_invalidate))
        .route("/catalogs", get(list_catalogs))
        .route("/datasources", get(list_datasources))
        .route("/catalog/tables", get(list_catalog_tables))
        .route("/catalog/columns", get(list_catalog_columns))
        .route("/catalog/preview", get(preview_catalog_table))
        .route("/semantic/query", post(semantic_query))
        .route("/semantic/drillthrough", post(semantic_drillthrough))
        .route("/pivot/reports", get(list_pivot_reports).post(create_pivot_report))
        .route("/pivot/reports/{id}", get(get_pivot_report))
        .route("/mcp", post(mcp_rpc))
        .with_state(state)
}

/// Enforce Basic Auth, returning a rejection response on failure.
///
/// The rejection is boxed: an inline `Response` in the `Err` variant makes the
/// `Result` itself ~128 bytes, which is needlessly expensive to move per call.
type GateResult = Result<(), Box<Response>>;

fn effective_auth(state: &ControlState) -> std::borrow::Cow<'_, AuthConfig> {
    if state.auth.has_credentials() {
        std::borrow::Cow::Borrowed(&state.auth)
    } else {
        std::borrow::Cow::Owned(AuthConfig::from_legacy(auth::configured()))
    }
}

fn gate_principal(
    state: &ControlState,
    headers: &HeaderMap,
    principal_ext: Option<axum::Extension<UserPrincipal>>,
) -> Result<UserPrincipal, Box<Response>> {
    if let Some(axum::Extension(principal)) = principal_ext {
        return Ok(principal);
    }
    let auth_cfg = effective_auth(state);
    match auth_cfg.check_request(headers) {
        Ok(principal) => Ok(principal),
        Err(other) => {
            let (status, body, challenge) = auth::rejection(&other);
            let mut resp = (status, Json(json!({ "error": body }))).into_response();
            if let Some(c) = challenge {
                resp.headers_mut().insert("www-authenticate", c);
            }
            Err(Box::new(resp))
        }
    }
}

fn gate_state(state: &ControlState, headers: &HeaderMap) -> GateResult {
    gate_principal(state, headers, None).map(|_| ())
}

/// Build the catalog the server validates against: the same connector the
/// query path uses plus all registered datasources, so multi-backend L4
/// validation works across ClickHouse, StarRocks, Doris, Iceberg REST, and DuckDB.
pub fn catalog_for(app: &AppState) -> Arc<PhysicalCatalog> {
    let summaries = app.datasource_summaries();
    let allowed: Vec<String> = summaries.iter().map(|s| s.name.clone()).collect();
    let default_db = match app.connector().name() {
        "starrocks" => std::env::var("ROLAP_STARROCKS_DATABASE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                summaries
                    .iter()
                    .find(|s| s.dialect == "starrocks" && !s.database.is_empty())
                    .map(|s| s.database.clone())
            })
            .unwrap_or_else(|| "rolap_sales".to_string()),
        "doris" => std::env::var("ROLAP_DORIS_DATABASE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                summaries
                    .iter()
                    .find(|s| s.dialect == "doris" && !s.database.is_empty())
                    .map(|s| s.database.clone())
            })
            .unwrap_or_else(|| "rolap_sales".to_string()),
        "duckdb" => std::env::var("ROLAP_DUCKDB_DATABASE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                summaries
                    .iter()
                    .find(|s| s.is_lakehouse && !s.database.is_empty())
                    .map(|s| s.database.clone())
            })
            .unwrap_or_else(|| "main".to_string()),
        _ => std::env::var("ROLAP_CLICKHOUSE_DATABASE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "foodmart".to_string()),
    };
    Arc::new(
        PhysicalCatalog::new(app.connector().clone(), default_db)
            .with_allowed_datasources(allowed),
    )
}

/// `POST /schema/validate` — L3/L3b/L4 over unsaved editor content.
async fn validate_schema(
    State(state): State<ControlState>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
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
    let report = validate_content(content, &path, &state.catalog).await;
    if report.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        state
            .dispatcher
            .dispatch_and_persist(
                SystemEvent::new(EventType::SchemaValidationFailed, EventStatus::Warn)
                    .actor("control_plane")
                    .target(path.clone())
                    .detail("schema validation failed"),
            )
            .await;
    }
    Json(report).into_response()
}

/// `POST /schema/reload` — re-read the schema file and swap the live model.
///
/// Fail-safe: the new model is fully parsed and validated *before* the swap, so
/// a broken file can never become the model the query path serves.
async fn reload_schema(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let path = state.app.schema_path().to_path_buf();
    let model = match pipeline::load_model_from(&path) {
        Ok(m) => m,
        Err(e) => {
            let safe_err = rolap_logging::redact_secret(&e.to_string());
            state
                .dispatcher
                .dispatch_and_persist(
                    SystemEvent::new(EventType::SchemaReloaded, EventStatus::Error)
                        .actor("control_plane")
                        .target(path.display().to_string())
                        .detail(safe_err.clone()),
                )
                .await;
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
    state.cache.clear_all();
    state
        .dispatcher
        .dispatch_and_persist(
            SystemEvent::new(EventType::SchemaReloaded, EventStatus::Ok)
                .actor("control_plane")
                .target(path.display().to_string())
                .detail(format!("reloaded {cube_count} cube(s); cache invalidated")),
        )
        .await;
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
    if let Err(r) = gate_state(&state, &headers) {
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
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "api_version": API_VERSION,
        "capabilities": CAPABILITIES,
        "backend": state.app.connector().name(),
        "catalogs": state.app.catalog_names(),
        "uptime": format!("{}s", state.app.uptime().as_secs()),
        "schema_path": state.app.schema_path().display().to_string(),
        "cube_count": state.app.model_snapshot().cubes().len(),
        "active_queries": state.app.in_flight().count(),
        "license": state.license.summary(),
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
    // Covers both `/logs/app/files` and `/logs/app`.
    "logs.app",
    "logs.events",
    "logs.events.recent",
    "logs.events.stream",
    "logs.summary",
    "queries.manage",
    "cache.manage",
    "catalogs.list",
    "datasources.list",
    "catalog.introspect",
    "semantic.query",
    "semantic.drillthrough",
    "pivot.reports",
    "mcp.tools",
    "pgwire.sql",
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
    if let Err(r) = gate_state(&state, &headers) {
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
    if let Err(r) = gate_state(&state, &headers) {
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
        Ok(deleted) => {
            state
                .dispatcher
                .dispatch_and_persist(
                    SystemEvent::new(EventType::AuditPurged, EventStatus::Ok)
                        .actor("control_plane")
                        .target("query_log")
                        .detail(format!("deleted {deleted} row(s)")),
                )
                .await;
            Json(json!({ "deleted": deleted })).into_response()
        }
        Err(e) => sink_failure(e),
    }
}

// ---------------------------------------------------------------------------
// Centralized audit events, summary, query cancellation & cache controls
// ---------------------------------------------------------------------------

const EVENT_STATUS_NAMES: [&str; 3] = ["ok", "warn", "error"];

fn parse_event_status(raw: &str) -> Result<EventStatus, String> {
    EventStatus::parse(raw).ok_or_else(|| {
        format!(
            "unknown event status '{raw}'; expected one of {}",
            EVENT_STATUS_NAMES.join(", ")
        )
    })
}

fn event_filter_from(params: &HashMap<String, String>) -> Result<EventFilter, String> {
    let text = |key: &str| {
        params
            .get(key)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let status = match text("status") {
        Some(raw) => Some(parse_event_status(&raw)?),
        None => None,
    };
    let request_id = match text("request_id") {
        Some(raw) => Some(
            uuid::Uuid::parse_str(&raw)
                .map_err(|e| format!("request_id must be a UUID (got '{raw}'): {e}"))?,
        ),
        None => None,
    };
    let filter = EventFilter {
        search: text("search"),
        event_type: text("event_type"),
        status,
        request_id,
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

/// `GET /logs/events?search=&event_type=&status=&request_id=&from=&to=&page=&page_size=`.
async fn list_events(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let filter = match event_filter_from(&params) {
        Ok(f) => f,
        Err(message) => return bad_request(message),
    };
    let page = match state.audit.list_events(&filter).await {
        Ok(p) => p,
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

/// `GET /logs/events/recent?limit=&event_type=&status=` — O(1) recent ring buffer snapshot.
async fn recent_events(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let limit = match parse_bounded(&params, "limit", 50, 1, 500) {
        Ok(n) => n,
        Err(msg) => return bad_request(msg),
    };
    let status = match params
        .get("status")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        Some(raw) => match parse_event_status(raw) {
            Ok(st) => Some(st),
            Err(msg) => return bad_request(msg),
        },
        None => None,
    };
    let event_type = params
        .get("event_type")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let entries = state.dispatcher.recent(limit, event_type, status);
    Json(json!({
        "entries": entries,
        "count": entries.len(),
        "stats": state.dispatcher.stats(),
    }))
    .into_response()
}

/// `GET /logs/events/stream?limit=&wait_ms=` — SSE frame of recent + live dispatched events.
async fn stream_events(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let limit = match parse_bounded(&params, "limit", 20, 0, 200) {
        Ok(n) => n,
        Err(msg) => return bad_request(msg),
    };
    let wait_ms = match parse_bounded(&params, "wait_ms", 250, 0, 15_000) {
        Ok(n) => n,
        Err(msg) => return bad_request(msg),
    };
    let mut rx = state.dispatcher.subscribe();
    let mut sse_body = String::from("retry: 2000\n\n");
    if limit > 0 {
        for ev in state.dispatcher.recent(limit, None, None).into_iter().rev() {
            if let Ok(payload) = serde_json::to_string(&ev) {
                sse_body.push_str(&format!(
                    "id: {}\nevent: {}\ndata: {payload}\n\n",
                    ev.event_id,
                    ev.event_type.as_str()
                ));
            }
        }
    }
    if wait_ms > 0 {
        if let Ok(Ok(ev)) =
            tokio::time::timeout(std::time::Duration::from_millis(wait_ms as u64), rx.recv()).await
        {
            if let Ok(payload) = serde_json::to_string(&ev) {
                sse_body.push_str(&format!(
                    "id: {}\nevent: {}\ndata: {payload}\n\n",
                    ev.event_id,
                    ev.event_type.as_str()
                ));
            }
        }
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache")
        .body(axum::body::Body::from(sse_body))
        .unwrap()
}

/// `DELETE /logs/events?older_than_days=N` or `?all=true`.
async fn purge_events(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let scope = match purge_scope(&params) {
        Ok(s) => s,
        Err(message) => return bad_request(message),
    };
    let cutoff = match scope {
        PurgeScope::OlderThan(days) => Some(Utc::now() - Duration::days(days)),
        PurgeScope::All => None,
    };
    match state.audit.purge_events(cutoff).await {
        Ok(deleted) => Json(json!({ "deleted": deleted })).into_response(),
        Err(e) => sink_failure(e),
    }
}

/// `GET /logs/summary` — combined query + system_events + active queries + cache stats.
async fn audit_summary(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let summary = match state.audit.summary().await {
        Ok(s) => s,
        Err(e) => return sink_failure(e),
    };
    Json(json!({
        "audit": summary,
        "active_queries": state.app.in_flight().count(),
        "cache": state.cache.stats(),
        "dispatcher": state.dispatcher.stats(),
    }))
    .into_response()
}

/// `GET /queries/active` — currently executing XMLA queries.
async fn list_active_queries(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let active = state.app.in_flight().list();
    Json(json!({
        "active": active,
        "count": active.len(),
    }))
    .into_response()
}

/// `POST /queries/{request_id}/cancel` — issue backend cancel and record event.
async fn cancel_active_query(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Path(request_id): Path<String>,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let uuid = match uuid::Uuid::parse_str(request_id.trim()) {
        Ok(u) => u,
        Err(e) => return bad_request(format!("request_id must be a UUID: {e}")),
    };
    let active = state.app.in_flight().get(uuid);
    let Some(entry) = active else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("no active query with request_id {uuid}") })),
        )
            .into_response();
    };
    let target_conn = state
        .app
        .in_flight()
        .connector_for(uuid)
        .unwrap_or_else(|| state.app.connector().clone());
    let cancel_result = target_conn.cancel(&uuid.to_string()).await;
    state.app.in_flight().remove(uuid);
    match cancel_result {
        Ok(()) => {
            state
                .dispatcher
                .dispatch_and_persist(
                    SystemEvent::new(EventType::QueryCancelled, EventStatus::Warn)
                        .actor("control_plane")
                        .target(entry.cube)
                        .request_id(uuid)
                        .detail("cancelled via control plane"),
                )
                .await;
            Json(json!({ "cancelled": true, "request_id": uuid })).into_response()
        }
        Err(err) => {
            let safe_err = rolap_logging::redact_secret(&err.to_string());
            state
                .dispatcher
                .dispatch_and_persist(
                    SystemEvent::new(EventType::QueryCancelled, EventStatus::Error)
                        .actor("control_plane")
                        .target(entry.cube)
                        .request_id(uuid)
                        .detail(safe_err.clone()),
                )
                .await;
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({
                    "cancelled": false,
                    "request_id": uuid,
                    "error": safe_err,
                })),
            )
                .into_response()
        }
    }
}

/// `GET /cache/stats` — snapshot L0-L3 cache statistics.
async fn cache_stats(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    Json(state.cache.stats()).into_response()
}

/// `POST /cache/invalidate` — optionally `{ "catalog": "...", "cube": "..." }` else clear all.
async fn cache_invalidate(
    State(state): State<ControlState>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let parsed: Value = if body.trim().is_empty() {
        json!({})
    } else {
        match serde_json::from_str(&body) {
            Ok(v) => v,
            Err(e) => return bad_request(format!("malformed request body: {e}")),
        }
    };
    let catalog = parsed
        .get("catalog")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let cube = parsed
        .get("cube")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (scope, removed) = match (catalog, cube) {
        (Some(cat), Some(c)) => (format!("{cat}.{c}"), state.cache.invalidate_cube(cat, c)),
        (Some(cat), None) => (cat.to_string(), state.cache.invalidate_catalog(cat)),
        (None, Some(c)) => {
            state.cache.clear_all();
            (format!("all (requested cube {c})"), 0)
        }
        (None, None) => {
            state.cache.clear_all();
            ("all".to_string(), 0)
        }
    };

    state
        .dispatcher
        .dispatch_and_persist(
            SystemEvent::new(EventType::CacheInvalidated, EventStatus::Ok)
                .actor("control_plane")
                .target(scope.clone())
                .detail(format!("removed={removed}")),
        )
        .await;

    Json(json!({
        "invalidated": true,
        "scope": scope,
        "removed": removed,
    }))
    .into_response()
}

fn catalogs_payload(app: &AppState) -> Value {
    let primary = app.catalogs().primary_name();
    let catalogs: Vec<Value> = app
        .catalogs()
        .list()
        .into_iter()
        .map(|entry| {
            let cubes: Vec<String> = entry
                .model
                .cubes()
                .iter()
                .map(|c| c.name.clone())
                .collect();
            json!({
                "name": entry.name,
                "primary": entry.name == primary,
                "schema_path": entry.schema_path.map(|p| p.display().to_string()),
                "cube_count": cubes.len(),
                "cubes": cubes,
            })
        })
        .collect();
    json!({
        "primary": primary,
        "catalogs": catalogs,
        "count": catalogs.len(),
    })
}

fn datasources_payload(app: &AppState) -> Value {
    let datasources: Vec<_> = app
        .datasource_summaries()
        .into_iter()
        .map(|mut s| {
            s.endpoint = rolap_logging::redact_connection_string(&s.endpoint);
            s
        })
        .collect();
    json!({
        "datasources": datasources,
        "count": datasources.len(),
    })
}

/// `GET /catalogs` — list registered XMLA catalogs and their cubes.
async fn list_catalogs(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    Json(catalogs_payload(&state.app)).into_response()
}

/// `GET /datasources` — list registered datasources without credential secrets.
async fn list_datasources(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    Json(datasources_payload(&state.app)).into_response()
}

fn is_safe_catalog_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !s.chars().next().is_some_and(|c| c.is_ascii_digit())
}

fn split_catalog_schema(raw: &str) -> Result<(Option<&str>, &str), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("schema must not be empty".to_string());
    }
    let mut parts = trimmed.split('.');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(schema), None, None) if is_safe_catalog_part(schema) => Ok((None, schema)),
        (Some(catalog), Some(schema), None)
            if is_safe_catalog_part(catalog) && is_safe_catalog_part(schema) =>
        {
            Ok((Some(catalog), schema))
        }
        _ => Err(format!("invalid schema identifier: '{trimmed}'")),
    }
}

fn quote_ident_path(parts: &[&str]) -> String {
    parts.join(".")
}

fn json_cell_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn json_cell_to_u64(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

/// `GET /catalog/tables?datasource=&schema=` — inspect raw tables on a connected datasource.
async fn list_catalog_tables(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let datasource = params
        .get("datasource")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let schema_filter = params
        .get("schema")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let parsed_schema = match schema_filter {
        Some(raw) => match split_catalog_schema(raw) {
            Ok(parts) => Some(parts),
            Err(msg) => return bad_request(msg),
        },
        None => None,
    };

    let connector = state.app.connector_for_datasource(datasource);
    let engine = connector.name().to_string();

    let sql = match engine.as_str() {
        "starrocks" | "doris" => match parsed_schema {
            Some((Some(cat), sch)) if cat != "default_catalog" => format!(
                "SELECT CONCAT('{cat}.', table_schema) AS schema_name, table_name, table_type, table_rows \
                 FROM {cat}.information_schema.tables \
                 WHERE table_schema = '{sch}' \
                 ORDER BY table_schema, table_name LIMIT 500"
            ),
            Some((_, sch)) => format!(
                "SELECT table_schema AS schema_name, table_name, table_type, table_rows \
                 FROM information_schema.tables \
                 WHERE table_schema = '{sch}' \
                 ORDER BY table_schema, table_name LIMIT 500"
            ),
            None => "SELECT table_schema AS schema_name, table_name, table_type, table_rows \
                     FROM information_schema.tables \
                     WHERE table_schema NOT IN ('information_schema', 'mysql', '_statistics_') \
                     ORDER BY table_schema, table_name LIMIT 500"
                .to_string(),
        },
        "duckdb" => {
            let filter_clause = match parsed_schema {
                Some((Some(cat), sch)) => {
                    format!(" AND database_name = '{cat}' AND schema_name = '{sch}'")
                }
                Some((None, sch)) => format!(" AND schema_name = '{sch}'"),
                None => String::new(),
            };
            format!(
                "SELECT CASE WHEN database_name IS NOT NULL AND database_name != 'memory' \
                 THEN database_name || '.' || schema_name ELSE schema_name END AS schema_name, \
                 table_name, CASE WHEN temporary THEN 'TEMPORARY' ELSE 'BASE TABLE' END AS table_type, \
                 estimated_size \
                 FROM duckdb_tables() \
                 WHERE schema_name NOT IN ('information_schema', 'pg_catalog'){filter_clause} \
                 ORDER BY schema_name, table_name LIMIT 500"
            )
        }
        _ => match parsed_schema {
            Some((_, sch)) => format!(
                "SELECT database AS schema_name, name AS table_name, engine AS table_type, total_rows \
                 FROM system.tables \
                 WHERE database = '{sch}' \
                 ORDER BY database, name LIMIT 500"
            ),
            None => "SELECT database AS schema_name, name AS table_name, engine AS table_type, total_rows \
                     FROM system.tables \
                     WHERE database NOT IN ('system', 'INFORMATION_SCHEMA', 'information_schema') \
                     ORDER BY database, name LIMIT 500"
                .to_string(),
        },
    };

    match connector.execute(&sql).await {
        Ok(batches) => {
            let (_, rows) = batches_to_table(&batches, Some(500));
            let mut schema_set = std::collections::BTreeSet::new();
            let tables: Vec<Value> = rows
                .into_iter()
                .filter_map(|row| {
                    let sch = row.first().map(json_cell_to_string).unwrap_or_default();
                    let name = row.get(1).map(json_cell_to_string).unwrap_or_default();
                    if name.is_empty() {
                        return None;
                    }
                    if !sch.is_empty() {
                        schema_set.insert(sch.clone());
                    }
                    let full_name = if sch.is_empty() {
                        name.clone()
                    } else {
                        format!("{sch}.{name}")
                    };
                    let table_type = row
                        .get(2)
                        .map(json_cell_to_string)
                        .filter(|s| !s.is_empty());
                    let row_count = row.get(3).and_then(json_cell_to_u64);
                    Some(json!({
                        "schema": sch,
                        "name": name,
                        "full_name": full_name,
                        "table_type": table_type,
                        "row_count": row_count,
                    }))
                })
                .collect();
            let schemas: Vec<String> = schema_set.into_iter().collect();
            Json(json!({
                "source": datasource.unwrap_or(&engine),
                "engine": engine,
                "schemas": schemas,
                "tables": tables,
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": format!("failed to list tables: {e}") })),
        )
            .into_response(),
    }
}

/// `GET /catalog/columns?datasource=&schema=&table=` — inspect columns for a raw table.
async fn list_catalog_columns(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let datasource = params
        .get("datasource")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let schema_raw = params.get("schema").map(String::as_str).unwrap_or("");
    let table_raw = params.get("table").map(String::as_str).unwrap_or("").trim();

    let (cat_opt, sch) = match split_catalog_schema(schema_raw) {
        Ok(parts) => parts,
        Err(msg) => return bad_request(msg),
    };
    if !is_safe_catalog_part(table_raw) {
        return bad_request(format!("invalid table identifier: '{table_raw}'"));
    }

    let connector = state.app.connector_for_datasource(datasource);
    let engine = connector.name().to_string();

    let sql = match engine.as_str() {
        "starrocks" | "doris" => match cat_opt {
            Some(cat) if cat != "default_catalog" => format!(
                "SELECT column_name, data_type, is_nullable, column_key \
                 FROM {cat}.information_schema.columns \
                 WHERE table_schema = '{sch}' AND table_name = '{table_raw}' \
                 ORDER BY ordinal_position"
            ),
            _ => format!(
                "SELECT column_name, data_type, is_nullable, column_key \
                 FROM information_schema.columns \
                 WHERE table_schema = '{sch}' AND table_name = '{table_raw}' \
                 ORDER BY ordinal_position"
            ),
        },
        "duckdb" => match cat_opt {
            Some(cat) => format!(
                "SELECT column_name, data_type, is_nullable, '' AS column_key \
                 FROM duckdb_columns() \
                 WHERE database_name = '{cat}' AND schema_name = '{sch}' AND table_name = '{table_raw}' \
                 ORDER BY column_index"
            ),
            None => format!(
                "SELECT column_name, data_type, is_nullable, '' AS column_key \
                 FROM duckdb_columns() \
                 WHERE schema_name = '{sch}' AND table_name = '{table_raw}' \
                 ORDER BY column_index"
            ),
        },
        _ => format!(
            "SELECT name AS column_name, type AS data_type, '' AS is_nullable, \
             CASE WHEN is_in_primary_key = 1 OR is_in_sorting_key = 1 THEN 'PRI' ELSE '' END AS column_key \
             FROM system.columns \
             WHERE database = '{sch}' AND table = '{table_raw}' \
             ORDER BY position"
        ),
    };

    match connector.execute(&sql).await {
        Ok(batches) => {
            let (_, rows) = batches_to_table(&batches, Some(500));
            let columns: Vec<Value> = rows
                .into_iter()
                .filter_map(|row| {
                    let name = row.first().map(json_cell_to_string).unwrap_or_default();
                    if name.is_empty() {
                        return None;
                    }
                    let data_type = row
                        .get(1)
                        .map(json_cell_to_string)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "unknown".to_string());
                    let nullable_str = row.get(2).map(json_cell_to_string).unwrap_or_default();
                    let nullable = nullable_str.eq_ignore_ascii_case("yes")
                        || nullable_str.eq_ignore_ascii_case("true")
                        || data_type.starts_with("Nullable(");
                    let key_str = row.get(3).map(json_cell_to_string).unwrap_or_default();
                    let is_key = !key_str.trim().is_empty();
                    Some(json!({
                        "name": name,
                        "data_type": data_type,
                        "nullable": nullable,
                        "is_key": is_key,
                    }))
                })
                .collect();
            let full_name = format!("{}.{table_raw}", schema_raw.trim());
            Json(json!({
                "source": datasource.unwrap_or(&engine),
                "schema": schema_raw.trim(),
                "table": table_raw,
                "full_name": full_name,
                "columns": columns,
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": format!("failed to inspect columns: {e}") })),
        )
            .into_response(),
    }
}

/// `GET /catalog/preview?datasource=&schema=&table=&limit=` — fetch a bounded sample of rows.
async fn preview_catalog_table(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let datasource = params
        .get("datasource")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let schema_raw = params.get("schema").map(String::as_str).unwrap_or("");
    let table_raw = params.get("table").map(String::as_str).unwrap_or("").trim();
    let limit = params
        .get("limit")
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(5)
        .clamp(1, 25);

    let (cat_opt, sch) = match split_catalog_schema(schema_raw) {
        Ok(parts) => parts,
        Err(msg) => return bad_request(msg),
    };
    if !is_safe_catalog_part(table_raw) {
        return bad_request(format!("invalid table identifier: '{table_raw}'"));
    }

    let qualified = match cat_opt {
        Some(cat) => quote_ident_path(&[cat, sch, table_raw]),
        None => quote_ident_path(&[sch, table_raw]),
    };

    let connector = state.app.connector_for_datasource(datasource);
    let sql = format!("SELECT * FROM {qualified} LIMIT {limit}");
    match connector.execute(&sql).await {
        Ok(batches) => {
            let (columns, rows) = batches_to_table(&batches, Some(limit));
            let row_count = rows.len();
            Json(json!({
                "source": datasource.unwrap_or(connector.name()),
                "schema": schema_raw.trim(),
                "table": table_raw,
                "full_name": qualified,
                "columns": columns,
                "rows": rows,
                "row_count": row_count,
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": format!("failed to preview table {qualified}: {e}") })),
        )
            .into_response(),
    }
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct SemanticDimensionRef {
    pub dimension: String,
    #[serde(default)]
    pub hierarchy: Option<String>,
    pub level: String,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct SemanticFilterRef {
    pub member: String,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct PivotReportConfig {
    #[serde(default)]
    pub catalog: Option<String>,
    pub cube: String,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub rows: Vec<SemanticDimensionRef>,
    #[serde(default)]
    pub columns: Vec<SemanticDimensionRef>,
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub filters: Vec<SemanticFilterRef>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct CreatePivotReportRequest {
    pub name: String,
    #[serde(flatten)]
    pub config: PivotReportConfig,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PivotReportRecord {
    pub id: String,
    pub name: String,
    pub config: PivotReportConfig,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct SemanticQueryRequest {
    #[serde(default)]
    catalog: Option<String>,
    cube: String,
    #[serde(default)]
    role: Option<String>,
    measures: Vec<String>,
    #[serde(default)]
    dimensions: Vec<SemanticDimensionRef>,
    #[serde(default)]
    filters: Vec<SemanticFilterRef>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    server_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SemanticOutputFormat {
    Json,
    Csv,
    PowerQueryM,
}

impl SemanticOutputFormat {
    fn parse(raw: Option<&str>) -> Result<Self, String> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None => Ok(Self::Json),
            Some(v) if v.eq_ignore_ascii_case("json") => Ok(Self::Json),
            Some(v) if v.eq_ignore_ascii_case("csv") => Ok(Self::Csv),
            Some(v) if v.eq_ignore_ascii_case("powerquery_m") => Ok(Self::PowerQueryM),
            Some(other) => Err(format!(
                "unsupported format '{other}'; expected json, csv, or powerquery_m"
            )),
        }
    }
}

fn sanitize_mdx_segment(raw: &str, field: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed)
        .trim();
    if unbracketed.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if unbracketed.contains('[')
        || unbracketed.contains(']')
        || unbracketed.chars().any(char::is_control)
    {
        return Err(format!(
            "{field} contains forbidden bracket or control characters: '{raw}'"
        ));
    }
    Ok(unbracketed.to_string())
}

fn format_mdx_measure(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("[Measures].")
        .or_else(|| trimmed.strip_prefix("[measures]."))
        .unwrap_or(trimmed);
    let name = sanitize_mdx_segment(stripped, "measure")?;
    Ok(format!("[Measures].[{name}]"))
}

fn format_mdx_member_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("filter member must not be empty".to_string());
    }
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() < 2 {
        return Err(format!(
            "filter member '{raw}' must include at least dimension and member (e.g. [Dim].[Val])"
        ));
    }
    let mut formatted = Vec::with_capacity(parts.len());
    for part in parts {
        let seg = sanitize_mdx_segment(part, "filter.member")?;
        formatted.push(format!("[{seg}]"));
    }
    Ok(formatted.join("."))
}

fn build_semantic_mdx(req: &SemanticQueryRequest) -> Result<(String, String), String> {
    let cube = sanitize_mdx_segment(&req.cube, "cube")?;
    if req.measures.is_empty() {
        return Err("measures must contain at least one measure".to_string());
    }
    let measures: Vec<String> = req
        .measures
        .iter()
        .map(|m| format_mdx_measure(m))
        .collect::<Result<Vec<_>, _>>()?;
    let cols_axis = format!("{{{}}} ON COLUMNS", measures.join(", "));

    let mut axes = vec![cols_axis];
    if !req.dimensions.is_empty() {
        let mut dim_sets = Vec::with_capacity(req.dimensions.len());
        for d in &req.dimensions {
            let dim = sanitize_mdx_segment(&d.dimension, "dimension")?;
            let level = sanitize_mdx_segment(&d.level, "level")?;
            let expr = match d.hierarchy.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(h) => {
                    let hier = sanitize_mdx_segment(h, "hierarchy")?;
                    format!("[{dim}].[{hier}].[{level}].Members")
                }
                None => format!("[{dim}].[{level}].Members"),
            };
            dim_sets.push(expr);
        }
        let rows_set = if dim_sets.len() == 1 {
            dim_sets.into_iter().next().unwrap()
        } else {
            format!("CrossJoin({})", dim_sets.join(", "))
        };
        axes.push(format!("NON EMPTY {rows_set} ON ROWS"));
    }

    let where_clause = if req.filters.is_empty() {
        String::new()
    } else {
        let members: Vec<String> = req
            .filters
            .iter()
            .map(|f| format_mdx_member_path(&f.member))
            .collect::<Result<Vec<_>, _>>()?;
        if members.len() == 1 {
            format!(" WHERE {}", members[0])
        } else {
            format!(" WHERE ({})", members.join(", "))
        }
    };

    let mdx = format!("SELECT {} FROM [{cube}]{where_clause}", axes.join(", "));
    Ok((cube, mdx))
}

fn escape_powerquery_string(raw: &str) -> String {
    raw.replace('"', "\"\"")
}

fn render_powerquery_m(server_url: &str, cube: &str, req: &SemanticQueryRequest) -> String {
    let base = server_url.trim().trim_end_matches('/');
    let endpoint = if base.is_empty() {
        "http://127.0.0.1:8081/semantic/query".to_string()
    } else {
        format!("{base}/semantic/query")
    };
    let payload = json!({
        "catalog": req.catalog,
        "cube": cube,
        "role": req.role,
        "measures": req.measures,
        "dimensions": req.dimensions,
        "filters": req.filters,
        "limit": req.limit,
        "format": "json",
    });
    let payload_str = payload.to_string();
    format!(
        "let\n\
         \x20\x20\x20\x20Url = \"{}\",\n\
         \x20\x20\x20\x20Body = Text.ToBinary(\"{}\"),\n\
         \x20\x20\x20\x20Response = Json.Document(\n\
         \x20\x20\x20\x20\x20\x20\x20\x20Web.Contents(\n\
         \x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20Url,\n\
         \x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20[\n\
         \x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20Headers = [#\"Content-Type\" = \"application/json\", #\"Accept\" = \"application/json\"],\n\
         \x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20Content = Body\n\
         \x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20]\n\
         \x20\x20\x20\x20\x20\x20\x20\x20)\n\
         \x20\x20\x20\x20),\n\
         \x20\x20\x20\x20ColumnNames = List.Transform(Response[columns], each [name]),\n\
         \x20\x20\x20\x20ResultTable = Table.FromRows(Response[rows], ColumnNames)\n\
         in\n\
         \x20\x20\x20\x20ResultTable\n",
        escape_powerquery_string(&endpoint),
        escape_powerquery_string(&payload_str)
    )
}

fn arrow_cell_to_json(array: &dyn Array, row: usize) -> Value {
    if array.is_null(row) {
        return Value::Null;
    }
    match array.data_type() {
        DataType::Boolean => array
            .as_any()
            .downcast_ref::<arrow::array::BooleanArray>()
            .map(|a| Value::Bool(a.value(row)))
            .unwrap_or(Value::Null),
        DataType::Int8 => array
            .as_any()
            .downcast_ref::<arrow::array::Int8Array>()
            .map(|a| json!(a.value(row)))
            .unwrap_or(Value::Null),
        DataType::Int16 => array
            .as_any()
            .downcast_ref::<arrow::array::Int16Array>()
            .map(|a| json!(a.value(row)))
            .unwrap_or(Value::Null),
        DataType::Int32 => array
            .as_any()
            .downcast_ref::<arrow::array::Int32Array>()
            .map(|a| json!(a.value(row)))
            .unwrap_or(Value::Null),
        DataType::Int64 => array
            .as_any()
            .downcast_ref::<arrow::array::Int64Array>()
            .map(|a| json!(a.value(row)))
            .unwrap_or(Value::Null),
        DataType::UInt8 => array
            .as_any()
            .downcast_ref::<arrow::array::UInt8Array>()
            .map(|a| json!(a.value(row)))
            .unwrap_or(Value::Null),
        DataType::UInt16 => array
            .as_any()
            .downcast_ref::<arrow::array::UInt16Array>()
            .map(|a| json!(a.value(row)))
            .unwrap_or(Value::Null),
        DataType::UInt32 => array
            .as_any()
            .downcast_ref::<arrow::array::UInt32Array>()
            .map(|a| json!(a.value(row)))
            .unwrap_or(Value::Null),
        DataType::UInt64 => array
            .as_any()
            .downcast_ref::<arrow::array::UInt64Array>()
            .map(|a| json!(a.value(row)))
            .unwrap_or(Value::Null),
        DataType::Float32 => array
            .as_any()
            .downcast_ref::<arrow::array::Float32Array>()
            .and_then(|a| serde_json::Number::from_f64(f64::from(a.value(row))))
            .map(Value::Number)
            .unwrap_or(Value::Null),
        DataType::Float64 => array
            .as_any()
            .downcast_ref::<arrow::array::Float64Array>()
            .and_then(|a| serde_json::Number::from_f64(a.value(row)))
            .map(Value::Number)
            .unwrap_or(Value::Null),
        DataType::Utf8 => array
            .as_any()
            .downcast_ref::<arrow::array::StringArray>()
            .map(|a| Value::String(a.value(row).to_string()))
            .unwrap_or(Value::Null),
        DataType::LargeUtf8 => array
            .as_any()
            .downcast_ref::<arrow::array::LargeStringArray>()
            .map(|a| Value::String(a.value(row).to_string()))
            .unwrap_or(Value::Null),
        DataType::Utf8View => array
            .as_any()
            .downcast_ref::<arrow::array::StringViewArray>()
            .map(|a| Value::String(a.value(row).to_string()))
            .unwrap_or(Value::Null),
        DataType::Binary => array
            .as_any()
            .downcast_ref::<arrow::array::BinaryArray>()
            .map(|a| Value::String(String::from_utf8_lossy(a.value(row)).to_string()))
            .unwrap_or(Value::Null),
        DataType::LargeBinary => array
            .as_any()
            .downcast_ref::<arrow::array::LargeBinaryArray>()
            .map(|a| Value::String(String::from_utf8_lossy(a.value(row)).to_string()))
            .unwrap_or(Value::Null),
        DataType::BinaryView => array
            .as_any()
            .downcast_ref::<arrow::array::BinaryViewArray>()
            .map(|a| Value::String(String::from_utf8_lossy(a.value(row)).to_string()))
            .unwrap_or(Value::Null),
        DataType::Dictionary(_, _) => {
            use arrow::array::DictionaryArray;
            use arrow::datatypes::{
                Int16Type, Int32Type, Int64Type, Int8Type, UInt16Type, UInt32Type, UInt64Type,
                UInt8Type,
            };
            macro_rules! dict_lookup {
                ($K:ty) => {
                    if let Some(d) = array.as_any().downcast_ref::<DictionaryArray<$K>>() {
                        let key = d.keys().value(row) as usize;
                        let values = d.values();
                        if key < values.len() {
                            return arrow_cell_to_json(values.as_ref(), key);
                        }
                        return Value::Null;
                    }
                };
            }
            dict_lookup!(Int8Type);
            dict_lookup!(Int16Type);
            dict_lookup!(Int32Type);
            dict_lookup!(Int64Type);
            dict_lookup!(UInt8Type);
            dict_lookup!(UInt16Type);
            dict_lookup!(UInt32Type);
            dict_lookup!(UInt64Type);
            Value::Null
        }
        _ => arrow::util::display::array_value_to_string(array, row)
            .map(Value::String)
            .unwrap_or(Value::Null),
    }
}

fn batches_to_table(
    batches: &[RecordBatch],
    limit: Option<usize>,
) -> (Vec<Value>, Vec<Vec<Value>>) {
    let mut columns: Vec<Value> = Vec::new();
    let mut rows: Vec<Vec<Value>> = Vec::new();
    let cap = limit.unwrap_or(usize::MAX);

    for batch in batches {
        if columns.is_empty() {
            columns = batch
                .schema()
                .fields()
                .iter()
                .map(|f| {
                    json!({
                        "name": f.name(),
                        "type": format!("{:?}", f.data_type()),
                    })
                })
                .collect();
        }
        if rows.len() >= cap {
            break;
        }
        for row_idx in 0..batch.num_rows() {
            if rows.len() >= cap {
                break;
            }
            let mut row = Vec::with_capacity(batch.num_columns());
            for col_idx in 0..batch.num_columns() {
                row.push(arrow_cell_to_json(batch.column(col_idx).as_ref(), row_idx));
            }
            rows.push(row);
        }
    }
    (columns, rows)
}

fn csv_escape_field(raw: &str) -> String {
    let safe = match raw.chars().next() {
        Some('=' | '+' | '-' | '@' | '\t' | '\r') => std::borrow::Cow::Owned(format!("'{raw}")),
        _ => std::borrow::Cow::Borrowed(raw),
    };
    if safe.contains(',') || safe.contains('"') || safe.contains('\n') || safe.contains('\r') {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe.into_owned()
    }
}

fn table_to_csv(columns: &[Value], rows: &[Vec<Value>]) -> String {
    let mut out = String::new();
    let headers: Vec<String> = columns
        .iter()
        .map(|c| {
            csv_escape_field(
                c.get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default(),
            )
        })
        .collect();
    out.push_str(&headers.join(","));
    out.push('\n');

    for row in rows {
        let cells: Vec<String> = row
            .iter()
            .map(|v| match v {
                Value::Null => String::new(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                Value::String(s) => csv_escape_field(s),
                other => csv_escape_field(&other.to_string()),
            })
            .collect();
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    out
}

/// `POST /semantic/query` — Power Query / Power BI HTTP bridge.
///
/// Translates structured `{ cube, measures, dimensions, filters, limit, format }`
/// requests into MDX, executes them through `rolap-ir` (enforcing ADR-0001 row
/// security) -> `rolap-sql` -> `rolap-governor` -> `CentralAuditManager`
/// `query_log`, and returns JSON tables, RFC 4180 CSV, or a ready-to-paste
/// Power Query M script.
async fn semantic_query(
    State(state): State<ControlState>,
    headers: HeaderMap,
    principal_ext: Option<axum::Extension<UserPrincipal>>,
    body: String,
) -> Response {
    let principal = match gate_principal(&state, &headers, principal_ext) {
        Ok(p) => p,
        Err(r) => return *r,
    };
    execute_semantic_query(&state, &principal, &body).await
}

async fn execute_semantic_query(
    state: &ControlState,
    principal: &UserPrincipal,
    body: &str,
) -> Response {
    let req: SemanticQueryRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => return bad_request(format!("malformed semantic query payload: {e}")),
    };
    let format = match SemanticOutputFormat::parse(req.format.as_deref()) {
        Ok(f) => f,
        Err(msg) => return bad_request(msg),
    };
    let (cube_name, mdx) = match build_semantic_mdx(&req) {
        Ok(pair) => pair,
        Err(msg) => return bad_request(msg),
    };

    let catalog_name = req
        .catalog
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| state.app.catalogs().primary_name());

    let model = match state.app.model_for_catalog(req.catalog.as_deref()) {
        Some(m) => m,
        None => return bad_request(format!("unknown catalog '{catalog_name}'")),
    };
    if model.cube(&cube_name).is_none() {
        return bad_request(format!(
            "unknown cube '{cube_name}' in catalog '{catalog_name}'"
        ));
    }

    if format == SemanticOutputFormat::PowerQueryM {
        let server_url = req
            .server_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("http://127.0.0.1:8081");
        let powerquery_m = render_powerquery_m(server_url, &cube_name, &req);
        return Json(json!({
            "catalog": catalog_name,
            "cube": cube_name,
            "mdx": mdx,
            "endpoint": "/semantic/query",
            "powerquery_m": powerquery_m,
        }))
        .into_response();
    }

    let requested_role = req
        .role
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty());

    let request_id = uuid::Uuid::new_v4();
    let query_id = request_id.to_string();
    let started_at = Utc::now();
    let started = Instant::now();

    let (connector, exec_path) = state.app.resolve_execution_target(&model, Some(&cube_name));
    let backend = match &exec_path {
        Some(ExecutionPath::DuckDbFederation { .. }) => "duckdb".to_string(),
        _ => connector.name().to_string(),
    };

    let session_map = BTreeMap::new();
    // Authorize BEFORE any L3 cache lookup (`ADR-0001`): unauthorized or
    // omitted-role requests fail closed and never probe cached results.
    let scope = match rolap_xmla::execute::authorize_and_scope(
        &model,
        &catalog_name,
        &mdx,
        principal,
        requested_role,
        &session_map,
        "semantic_tabular",
        req.limit,
        Some(state.cache.as_ref()),
    ) {
        Ok((_ir, scope)) => scope,
        Err(err) => {
            rolap_xmla::audit::record(rolap_xmla::audit::ExecuteAudit {
                sink: state.app.query_log(),
                user_id: state.app.audit_user(),
                tenant_id: state.app.audit_tenant(),
                backend: Some(backend),
                request_id,
                mdx: &mdx,
                started_at,
                started,
                outcome: Err(&err),
            })
            .await;
            return semantic_execute_error_response(&err, request_id, &query_id);
        }
    };

    let rkey = rolap_cache::ResultCacheKey {
        catalog: catalog_name.clone(),
        cube: scope.cube_name.clone(),
        mdx_hash: scope.mdx_hash,
        role: scope.role_scope.clone(),
        backend: backend.clone(),
    };
    if let Some(cached) = state.cache.get_result(&rkey) {
        if let Ok(table) = serde_json::from_str::<CachedSemanticTable>(&cached.cellset_xml) {
            rolap_xmla::audit::record_success(
                state.app.query_log(),
                state.app.audit_user(),
                state.app.audit_tenant(),
                Some(backend.clone()),
                request_id,
                scope.cube_name.clone(),
                &mdx,
                table.sql.clone(),
                started_at,
                started,
                table.row_count,
            )
            .await;
            return render_semantic_table_response(
                format,
                request_id,
                &query_id,
                &catalog_name,
                &cube_name,
                &backend,
                &mdx,
                table.sql,
                table.columns,
                table.rows,
                table.row_count,
            );
        }
    }

    let _in_flight_guard = state.app.in_flight().register_with_connector(
        request_id,
        cube_name.clone(),
        Some(backend.clone()),
        &mdx,
        connector.clone(),
    );

    let outcome = rolap_xmla::execute::run_mdx_for_principal(
        &model,
        connector.as_ref(),
        &mdx,
        principal,
        requested_role,
        &session_map,
        state.app.limits(),
        &query_id,
    )
    .await;
    drop(_in_flight_guard);

    rolap_xmla::audit::record(rolap_xmla::audit::ExecuteAudit {
        sink: state.app.query_log(),
        user_id: state.app.audit_user(),
        tenant_id: state.app.audit_tenant(),
        backend: Some(backend.clone()),
        request_id,
        mdx: &mdx,
        started_at,
        started,
        outcome: outcome.as_ref(),
    })
    .await;

    match outcome {
        Ok(result) => {
            let (columns, rows) = batches_to_table(&result.batches, req.limit);
            let row_count = rows.len();
            let table = CachedSemanticTable {
                columns,
                rows,
                row_count,
                sql: result.sql,
            };
            if let Ok(encoded) = serde_json::to_string(&table) {
                state.cache.put_result(
                    rkey,
                    rolap_cache::CachedQueryResult::from_xml(
                        encoded,
                        table.sql.clone(),
                        table.row_count,
                    ),
                );
            }
            render_semantic_table_response(
                format,
                request_id,
                &query_id,
                &catalog_name,
                &cube_name,
                &backend,
                &mdx,
                table.sql,
                table.columns,
                table.rows,
                table.row_count,
            )
        }
        Err(err) => semantic_execute_error_response(&err, request_id, &query_id),
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CachedSemanticTable {
    columns: Vec<Value>,
    rows: Vec<Vec<Value>>,
    row_count: usize,
    sql: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn render_semantic_table_response(
    format: SemanticOutputFormat,
    request_id: uuid::Uuid,
    query_id: &str,
    catalog_name: &str,
    cube_name: &str,
    backend: &str,
    mdx: &str,
    sql: Option<String>,
    columns: Vec<Value>,
    rows: Vec<Vec<Value>>,
    row_count: usize,
) -> Response {
    match format {
        SemanticOutputFormat::Csv => {
            let csv = table_to_csv(&columns, &rows);
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/csv; charset=utf-8")
                .header(rolap_xmla::audit::REQUEST_ID_HEADER, query_id)
                .body(axum::body::Body::from(csv))
                .unwrap()
        }
        SemanticOutputFormat::Json => {
            let mut resp = Json(json!({
                "request_id": query_id,
                "catalog": catalog_name,
                "cube": cube_name,
                "dialect": backend,
                "mdx": mdx,
                "sql": sql,
                "columns": columns,
                "rows": rows,
                "row_count": row_count,
            }))
            .into_response();
            if let Ok(hdr_val) = request_id.to_string().parse() {
                resp.headers_mut()
                    .insert(rolap_xmla::audit::REQUEST_ID_HEADER, hdr_val);
            }
            resp
        }
        SemanticOutputFormat::PowerQueryM => unreachable!("handled above"),
    }
}

fn semantic_execute_error_response(
    err: &rolap_xmla::execute::ExecuteError,
    request_id: uuid::Uuid,
    query_id: &str,
) -> Response {
    let status = match err {
        rolap_xmla::execute::ExecuteError::Parse(_)
        | rolap_xmla::execute::ExecuteError::Resolve(_)
        | rolap_xmla::execute::ExecuteError::Lower(_)
        | rolap_xmla::execute::ExecuteError::Governance(_) => StatusCode::BAD_REQUEST,
        rolap_xmla::execute::ExecuteError::Compile(_)
        | rolap_xmla::execute::ExecuteError::Execute(_)
        | rolap_xmla::execute::ExecuteError::Materialize(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    let mut resp = (
        status,
        Json(json!({
            "error": err.to_string(),
            "request_id": query_id,
        })),
    )
        .into_response();
    if let Ok(hdr_val) = request_id.to_string().parse() {
        resp.headers_mut()
            .insert(rolap_xmla::audit::REQUEST_ID_HEADER, hdr_val);
    }
    resp
}

#[derive(Debug, Clone, serde::Deserialize)]
struct SemanticDrillthroughRequest {
    #[serde(default)]
    catalog: Option<String>,
    cube: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    measures: Vec<String>,
    #[serde(default)]
    dimensions: Vec<SemanticDimensionRef>,
    #[serde(default)]
    filters: Vec<SemanticFilterRef>,
    /// Cell coordinate member paths (`"[Dim].[Member]"`) added to the slicer.
    #[serde(default)]
    coordinates: Vec<String>,
    #[serde(default)]
    max_rows: Option<u32>,
    /// Optional explicit `DRILLTHROUGH ...` MDX query.
    #[serde(default)]
    mdx: Option<String>,
}

fn build_drillthrough_mdx(req: &SemanticDrillthroughRequest) -> Result<(String, String, u32), String> {
    let cube = sanitize_mdx_segment(&req.cube, "cube")?;
    let max_rows = req.max_rows.unwrap_or(1_000).clamp(1, 10_000);

    if let Some(raw_mdx) = req.mdx.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let parsed = rolap_mdx::parse_mdx_statement(raw_mdx)
            .map_err(|e| format!("invalid DRILLTHROUGH MDX: {e:?}"))?;
        let effective_rows = match parsed {
            rolap_mdx::MdxStatement::Drillthrough(dt) => dt.max_rows.unwrap_or(max_rows).clamp(1, 10_000),
            rolap_mdx::MdxStatement::Select(_) => max_rows,
        };
        return Ok((cube, raw_mdx.to_string(), effective_rows));
    }

    let measures = if req.measures.is_empty() {
        vec![]
    } else {
        req.measures
            .iter()
            .map(|m| format_mdx_measure(m))
            .collect::<Result<Vec<_>, _>>()?
    };
    let cols_axis = if measures.is_empty() {
        "{} ON COLUMNS".to_string()
    } else {
        format!("{{{}}} ON COLUMNS", measures.join(", "))
    };

    let mut axes = vec![cols_axis];
    if !req.dimensions.is_empty() {
        let mut dim_sets = Vec::with_capacity(req.dimensions.len());
        for d in &req.dimensions {
            let dim = sanitize_mdx_segment(&d.dimension, "dimension")?;
            let level = sanitize_mdx_segment(&d.level, "level")?;
            let expr = match d.hierarchy.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(h) => {
                    let hier = sanitize_mdx_segment(h, "hierarchy")?;
                    format!("[{dim}].[{hier}].[{level}].Members")
                }
                None => format!("[{dim}].[{level}].Members"),
            };
            dim_sets.push(expr);
        }
        let rows_set = if dim_sets.len() == 1 {
            dim_sets.into_iter().next().unwrap()
        } else {
            format!("CrossJoin({})", dim_sets.join(", "))
        };
        axes.push(format!("NON EMPTY {rows_set} ON ROWS"));
    }

    let mut slicer_members: Vec<String> = Vec::new();
    for f in &req.filters {
        slicer_members.push(format_mdx_member_path(&f.member)?);
    }
    for coord in &req.coordinates {
        let formatted = format_mdx_member_path(coord)?;
        if !slicer_members.contains(&formatted) {
            slicer_members.push(formatted);
        }
    }
    let where_clause = if slicer_members.is_empty() {
        String::new()
    } else if slicer_members.len() == 1 {
        format!(" WHERE {}", slicer_members[0])
    } else {
        format!(" WHERE ({})", slicer_members.join(", "))
    };

    let mdx = format!(
        "DRILLTHROUGH MAXROWS {max_rows} SELECT {} FROM [{cube}]{where_clause}",
        axes.join(", ")
    );
    Ok((cube, mdx, max_rows))
}

/// `POST /semantic/drillthrough` — governed unaggregated detail retrieval.
async fn semantic_drillthrough(
    State(state): State<ControlState>,
    headers: HeaderMap,
    principal_ext: Option<axum::Extension<UserPrincipal>>,
    body: String,
) -> Response {
    let principal = match gate_principal(&state, &headers, principal_ext) {
        Ok(p) => p,
        Err(r) => return *r,
    };
    execute_semantic_drillthrough(&state, &principal, &body).await
}

async fn execute_semantic_drillthrough(
    state: &ControlState,
    principal: &UserPrincipal,
    body: &str,
) -> Response {
    let req: SemanticDrillthroughRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => return bad_request(format!("malformed drillthrough payload: {e}")),
    };
    let (cube_name, mdx, effective_max_rows) = match build_drillthrough_mdx(&req) {
        Ok(triple) => triple,
        Err(msg) => return bad_request(msg),
    };

    let catalog_name = req
        .catalog
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| state.app.catalogs().primary_name());

    let model = match state.app.model_for_catalog(req.catalog.as_deref()) {
        Some(m) => m,
        None => return bad_request(format!("unknown catalog '{catalog_name}'")),
    };
    if model.cube(&cube_name).is_none() {
        return bad_request(format!(
            "unknown cube '{cube_name}' in catalog '{catalog_name}'"
        ));
    }

    let requested_role = req
        .role
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty());

    let request_id = uuid::Uuid::new_v4();
    let query_id = request_id.to_string();
    let started_at = Utc::now();
    let started = Instant::now();

    let (connector, exec_path) = state.app.resolve_execution_target(&model, Some(&cube_name));
    let backend = match &exec_path {
        Some(ExecutionPath::DuckDbFederation { .. }) => "duckdb".to_string(),
        _ => connector.name().to_string(),
    };

    let _in_flight_guard = state.app.in_flight().register_with_connector(
        request_id,
        cube_name.clone(),
        Some(backend.clone()),
        &mdx,
        connector.clone(),
    );

    let session_map = BTreeMap::new();
    let outcome = rolap_xmla::execute::run_drillthrough_for_principal(
        &model,
        connector.as_ref(),
        &mdx,
        principal,
        requested_role,
        &session_map,
        state.app.limits(),
        &query_id,
    )
    .await;
    drop(_in_flight_guard);

    let duration_ms = started.elapsed().as_millis() as i64;
    let audit_entry = match &outcome {
        Ok(tab) => QueryLogEntry {
            request_id,
            user_id: state.app.audit_user(),
            tenant_id: state.app.audit_tenant(),
            cube: tab.cube.clone(),
            mdx_text: mdx.clone(),
            compiled_sql: tab.sql.clone(),
            backend: Some(backend.clone()),
            started_at,
            duration_ms: Some(duration_ms),
            row_count: Some(tab.row_count as i64),
            status: QueryStatus::Success,
            error_message: None,
        },
        Err(err) => QueryLogEntry {
            request_id,
            user_id: state.app.audit_user(),
            tenant_id: state.app.audit_tenant(),
            cube: cube_name.clone(),
            mdx_text: mdx.clone(),
            compiled_sql: None,
            backend: Some(backend.clone()),
            started_at,
            duration_ms: Some(duration_ms),
            row_count: None,
            status: match err {
                rolap_xmla::execute::ExecuteError::Governance(_) => QueryStatus::GovernorRejected,
                _ => QueryStatus::Error,
            },
            error_message: Some(err.to_string()),
        },
    };
    let _ = state.app.query_log().record(&audit_entry).await;

    match outcome {
        Ok(tab) => {
            state
                .dispatcher
                .dispatch_and_persist(
                    SystemEvent::new(EventType::DrillthroughExecuted, EventStatus::Ok)
                        .actor("control_plane")
                        .target(format!("{catalog_name}.{cube_name}"))
                        .request_id(request_id)
                        .detail(format!(
                            "rows={} max_rows={} truncated={}",
                            tab.row_count, effective_max_rows, tab.truncated
                        )),
                )
                .await;
            let mut resp = Json(json!({
                "request_id": query_id,
                "catalog": catalog_name,
                "cube": tab.cube,
                "dialect": backend,
                "mdx": mdx,
                "sql": tab.sql,
                "columns": tab.columns,
                "rows": tab.rows,
                "row_count": tab.row_count,
                "truncated": tab.truncated,
                "max_rows": effective_max_rows,
            }))
            .into_response();
            if let Ok(hdr_val) = request_id.to_string().parse() {
                resp.headers_mut()
                    .insert(rolap_xmla::audit::REQUEST_ID_HEADER, hdr_val);
            }
            resp
        }
        Err(err) => {
            state
                .dispatcher
                .dispatch_and_persist(
                    SystemEvent::new(EventType::DrillthroughExecuted, EventStatus::Error)
                        .actor("control_plane")
                        .target(format!("{catalog_name}.{cube_name}"))
                        .request_id(request_id)
                        .detail(err.to_string()),
                )
                .await;
            let status = match &err {
                rolap_xmla::execute::ExecuteError::Parse(_)
                | rolap_xmla::execute::ExecuteError::Resolve(_)
                | rolap_xmla::execute::ExecuteError::Lower(_)
                | rolap_xmla::execute::ExecuteError::Governance(_) => StatusCode::BAD_REQUEST,
                rolap_xmla::execute::ExecuteError::Compile(_)
                | rolap_xmla::execute::ExecuteError::Execute(_)
                | rolap_xmla::execute::ExecuteError::Materialize(_) => {
                    StatusCode::INTERNAL_SERVER_ERROR
                }
            };
            let mut resp = (
                status,
                Json(json!({
                    "error": err.to_string(),
                    "request_id": query_id,
                })),
            )
                .into_response();
            if let Ok(hdr_val) = request_id.to_string().parse() {
                resp.headers_mut()
                    .insert(rolap_xmla::audit::REQUEST_ID_HEADER, hdr_val);
            }
            resp
        }
    }
}

async fn execute_create_pivot_report(state: &ControlState, body: &str) -> Response {
    let req: CreatePivotReportRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => return bad_request(format!("malformed pivot report payload: {e}")),
    };
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return bad_request("name must not be empty".to_string());
    }
    let cube = match sanitize_mdx_segment(&req.config.cube, "cube") {
        Ok(c) => c,
        Err(msg) => return bad_request(msg),
    };
    if req.config.values.is_empty() {
        return bad_request("values must contain at least one measure".to_string());
    }

    let model = match state.app.model_for_catalog(req.config.catalog.as_deref()) {
        Some(m) => m,
        None => return bad_request("unknown catalog".to_string()),
    };
    if model.cube(&cube).is_none() {
        return bad_request(format!("unknown cube '{cube}'"));
    }

    let id = uuid::Uuid::new_v4().to_string();
    let mut config = req.config;
    config.cube = cube.clone();
    let record = PivotReportRecord {
        id: id.clone(),
        name: name.clone(),
        config,
        created_at: Utc::now(),
    };
    if let Err(err) = state.shared_reports.insert(record.clone()).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("failed to persist pivot report: {err}") })),
        )
            .into_response();
    }

    state
        .dispatcher
        .dispatch_and_persist(
            SystemEvent::new(EventType::PivotReportShared, EventStatus::Ok)
                .actor("control_plane")
                .target(format!("{cube}:{id}"))
                .detail(format!("name={name}")),
        )
        .await;

    (StatusCode::CREATED, Json(record)).into_response()
}

/// `POST /pivot/reports` — persist a shareable pivot layout definition (zero cached rows).
async fn create_pivot_report(
    State(state): State<ControlState>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    execute_create_pivot_report(&state, &body).await
}

/// `GET /pivot/reports` — list saved/shared pivot report definitions.
async fn list_pivot_reports(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let reports = match state.shared_reports.list().await {
        Ok(r) => r,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("failed to list pivot reports: {err}") })),
            )
                .into_response();
        }
    };
    Json(json!({
        "reports": reports,
        "count": reports.len(),
    }))
    .into_response()
}

/// `GET /pivot/reports/{id}` — retrieve a pivot report definition by id.
async fn get_pivot_report(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = gate_state(&state, &headers) {
        return *r;
    }
    let trimmed = id.trim();
    if uuid::Uuid::parse_str(trimmed).is_err() {
        return bad_request(format!("report id must be a canonical UUID (got '{trimmed}')"));
    }
    match state.shared_reports.get(trimmed).await {
        Ok(Some(record)) => Json(record).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("pivot report '{trimmed}' not found") })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("failed to load pivot report: {err}") })),
        )
            .into_response(),
    }
}

/// `POST /mcp` — governed Model Context Protocol JSON-RPC 2.0 endpoint (`ADR-0024`).
async fn mcp_rpc(
    State(state): State<ControlState>,
    headers: HeaderMap,
    principal_ext: Option<axum::Extension<UserPrincipal>>,
    body: String,
) -> Response {
    let principal = match gate_principal(&state, &headers, principal_ext) {
        Ok(p) => p,
        Err(r) => return *r,
    };
    let req: Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": {
                        "code": -32700,
                        "message": format!("parse error: {e}")
                    }
                })),
            )
                .into_response();
        }
    };
    let mcp = rolap_mcp::McpServer::new(state.app.clone(), Some(state.dispatcher.clone()));
    let reply = mcp.handle_jsonrpc_for_principal(req, &principal).await;
    (StatusCode::OK, Json(reply)).into_response()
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
    if let Err(r) = gate_state(&state, &headers) {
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
    if let Err(r) = gate_state(&state, &headers) {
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

    #[test]
    fn event_filters_parse_cleanly_and_reject_invalid_values() {
        let ok = event_filter_from(&params(&[
            ("event_type", "schema_reloaded"),
            ("status", "warn"),
            ("request_id", "9f4c1a2e-6b7d-4c3e-9a10-2d5e8f7c1b3a"),
        ]))
        .expect("valid event filter");
        assert_eq!(ok.event_type.as_deref(), Some("schema_reloaded"));
        assert_eq!(ok.status, Some(EventStatus::Warn));
        assert!(ok.request_id.is_some());

        let bad_status = event_filter_from(&params(&[("status", "panic")])).expect_err("bad status");
        assert!(bad_status.contains("panic"));

        let bad_req =
            event_filter_from(&params(&[("request_id", "not-uuid")])).expect_err("bad request_id");
        assert!(bad_req.contains("UUID"));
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
                "logs.events",
                "logs.events.recent",
                "logs.events.stream",
                "logs.summary",
                "queries.manage",
                "cache.manage",
                "catalogs.list",
                "datasources.list",
                "catalog.introspect",
                "semantic.query",
                "semantic.drillthrough",
                "pivot.reports",
                "mcp.tools",
                "pgwire.sql",
            ],
            "capabilities must match the routes in `router` exactly"
        );
    }

    struct StubConnector(&'static str);

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for StubConnector {
        async fn execute(
            &self,
            _sql: &str,
        ) -> Result<Vec<arrow::record_batch::RecordBatch>, rolap_connector::Error> {
            Ok(Vec::new())
        }
        fn capabilities(&self) -> rolap_connector::Capabilities {
            rolap_connector::Capabilities {
                dialect_id: self.0,
                ..rolap_connector::Capabilities::default()
            }
        }
        fn name(&self) -> &'static str {
            self.0
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    #[test]
    fn catalogs_and_datasources_payloads_redact_secrets() {
        let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("schemas")
            .join("examples")
            .join("foodmart_cube.yaml");
        let model = crate::pipeline::load_model_from(&schema_path).unwrap();
        let app = AppState::new(Arc::new(model.clone()), Arc::new(StubConnector("clickhouse")));
        app.register_catalog("Finance", model, Some(schema_path));
        app.register_datasource(
            rolap_semantic::DatasourceConfig {
                name: "doris_fin".to_string(),
                kind: rolap_semantic::DatasourceKind::Doris,
                endpoint: "http://rolap:supersecret@doris.internal:8030".to_string(),
                database: "finance".to_string(),
                username: "rolap".to_string(),
                password_ref: Some("env:DORIS_PASS".to_string()),
                options: Default::default(),
            },
            Some(Arc::new(StubConnector("doris"))),
        );

        let cats = catalogs_payload(&app);
        assert_eq!(cats["count"], 2);
        assert_eq!(cats["primary"], "FoodMart");

        let ds = datasources_payload(&app);
        assert_eq!(ds["count"], 1);
        let serialized = serde_json::to_string(&ds).unwrap();
        assert!(!serialized.contains("supersecret"), "{serialized}");
        assert!(!serialized.contains("env:DORIS_PASS"), "{serialized}");
        assert_eq!(ds["datasources"][0]["has_password_ref"], true);
        assert_eq!(ds["datasources"][0]["dialect"], "doris");
    }

    #[test]
    fn in_flight_connector_lookup_prefers_executing_engine() {
        let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("schemas")
            .join("examples")
            .join("foodmart_cube.yaml");
        let model = crate::pipeline::load_model_from(&schema_path).unwrap();
        let app = AppState::new(Arc::new(model), Arc::new(StubConnector("clickhouse")));
        let req_id = uuid::Uuid::new_v4();
        let doris_conn: Arc<dyn rolap_connector::DatabaseConnector + Send + Sync> =
            Arc::new(StubConnector("doris"));
        let _guard = app.in_flight().register_with_connector(
            req_id,
            "Finance".into(),
            Some("doris".into()),
            "SELECT 1",
            doris_conn,
        );
        let found = app
            .in_flight()
            .connector_for(req_id)
            .expect("registered connector");
        assert_eq!(found.name(), "doris");
    }

    #[test]
    fn build_semantic_mdx_generates_valid_mdx_and_rejects_bracket_injection() {
        let req = SemanticQueryRequest {
            catalog: None,
            cube: "Sales".to_string(),
            role: None,
            measures: vec!["Unit Sales".to_string(), "[Measures].[Store Sales]".to_string()],
            dimensions: vec![
                SemanticDimensionRef {
                    dimension: "Time".to_string(),
                    hierarchy: None,
                    level: "Year".to_string(),
                },
                SemanticDimensionRef {
                    dimension: "Store".to_string(),
                    hierarchy: Some("Region".to_string()),
                    level: "Country".to_string(),
                },
            ],
            filters: vec![SemanticFilterRef {
                member: "[Store].[Country].[USA]".to_string(),
            }],
            limit: Some(100),
            format: Some("json".to_string()),
            server_url: None,
        };
        let (cube, mdx) = build_semantic_mdx(&req).expect("valid MDX");
        assert_eq!(cube, "Sales");
        assert_eq!(
            mdx,
            "SELECT {[Measures].[Unit Sales], [Measures].[Store Sales]} ON COLUMNS, NON EMPTY CrossJoin([Time].[Year].Members, [Store].[Region].[Country].Members) ON ROWS FROM [Sales] WHERE [Store].[Country].[USA]"
        );
        rolap_mdx::parse_mdx(&mdx).expect("synthesized MDX must parse cleanly");

        let bad_req = SemanticQueryRequest {
            cube: "Sales]; DROP TABLE x".to_string(),
            ..req
        };
        assert!(build_semantic_mdx(&bad_req).is_err());
    }

    struct TabularStubConnector {
        batches: Vec<RecordBatch>,
    }

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for TabularStubConnector {
        async fn execute(
            &self,
            _sql: &str,
        ) -> Result<Vec<arrow::record_batch::RecordBatch>, rolap_connector::Error> {
            Ok(self.batches.clone())
        }
        fn capabilities(&self) -> rolap_connector::Capabilities {
            rolap_connector::Capabilities {
                dialect_id: "clickhouse",
                ..rolap_connector::Capabilities::default()
            }
        }
        fn name(&self) -> &'static str {
            "clickhouse"
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn semantic_query_requires_auth_and_renders_m_json_and_csv() {
        use arrow::array::{Float64Array, StringArray};
        use arrow::datatypes::{Field, Schema};
        use axum::body::Body;
        use axum::http::Request;
        use http_body_util::BodyExt;
        use tower::ServiceExt;

        let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("schemas")
            .join("examples")
            .join("foodmart_cube.yaml");
        let model = crate::pipeline::load_model_from(&schema_path).unwrap();

        let arrow_schema = Arc::new(Schema::new(vec![
            Field::new("Time_Year", DataType::Utf8, true),
            Field::new("Unit_Sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            arrow_schema,
            vec![
                Arc::new(StringArray::from(vec!["1997", "1998"])),
                Arc::new(Float64Array::from(vec![125.5, 250.0])),
            ],
        )
        .unwrap();

        let conn: Arc<dyn rolap_connector::DatabaseConnector + Send + Sync> =
            Arc::new(TabularStubConnector {
                batches: vec![batch],
            });
        let audit = Arc::new(CentralAuditManager::noop());
        let dispatcher = EventDispatcher::new(audit.clone());
        let app = AppState::new(Arc::new(model), conn).with_query_log(audit.clone());
        let state = ControlState {
            catalog: catalog_for(&app),
            app,
            log_dir: std::env::temp_dir(),
            audit,
            dispatcher,
            cache: Arc::new(CacheManager::default()),
            shared_reports: SharedReportStore::default(),
            auth: AuthConfig::default(),
            license: rolap_license::LicenseEvaluation::default(),
        };
        let app_router = router(state);

        // 1. Fail-closed without Basic Auth when no credentials configured.
        let unauth_resp = app_router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/semantic/query")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            unauth_resp.status() == StatusCode::UNAUTHORIZED
                || unauth_resp.status() == StatusCode::SERVICE_UNAVAILABLE
        );
        let unauth_bytes = unauth_resp.into_body().collect().await.unwrap().to_bytes();
        let unauth_json: Value = serde_json::from_slice(&unauth_bytes).unwrap();
        assert!(unauth_json.get("error").is_some());

        // Rebuild state cleanly to exercise execute_semantic_query across all formats.
        let model2 = crate::pipeline::load_model_from(&schema_path).unwrap();
        let arrow_schema2 = Arc::new(Schema::new(vec![
            Field::new("d0", DataType::Utf8, true),
            Field::new("m0", DataType::Float64, true),
        ]));
        let batch2 = RecordBatch::try_new(
            arrow_schema2,
            vec![
                Arc::new(StringArray::from(vec!["1997", "1998"])),
                Arc::new(Float64Array::from(vec![125.5, 250.0])),
            ],
        )
        .unwrap();
        let conn2: Arc<dyn rolap_connector::DatabaseConnector + Send + Sync> =
            Arc::new(TabularStubConnector {
                batches: vec![batch2],
            });
        let audit2 = Arc::new(CentralAuditManager::noop());
        let dispatcher2 = EventDispatcher::new(audit2.clone());
        let app2 = AppState::new(Arc::new(model2), conn2).with_query_log(audit2.clone());
        let state2 = ControlState {
            catalog: catalog_for(&app2),
            app: app2,
            log_dir: std::env::temp_dir(),
            audit: audit2,
            dispatcher: dispatcher2,
            cache: Arc::new(CacheManager::default()),
            shared_reports: SharedReportStore::default(),
            auth: AuthConfig::default(),
            license: rolap_license::LicenseEvaluation::default(),
        };
        let admin = UserPrincipal::admin("test");

        // 2. Power Query M generation
        let m_body = json!({
            "cube": "Sales",
            "measures": ["Unit Sales"],
            "dimensions": [{ "dimension": "Time", "level": "Year" }],
            "limit": 1,
            "format": "powerquery_m",
            "server_url": "http://localhost:8081"
        })
        .to_string();
        let m_resp = execute_semantic_query(&state2, &admin, &m_body).await;
        assert_eq!(m_resp.status(), StatusCode::OK);
        let m_bytes = m_resp.into_body().collect().await.unwrap().to_bytes();
        let m_json: Value = serde_json::from_slice(&m_bytes).unwrap();
        assert_eq!(m_json["cube"], "Sales");
        assert!(m_json["powerquery_m"]
            .as_str()
            .unwrap()
            .contains("http://localhost:8081/semantic/query"));

        // 3. JSON execution with limit
        let json_body = json!({
            "cube": "Sales",
            "measures": ["Unit Sales"],
            "dimensions": [{ "dimension": "Time", "level": "Year" }],
            "limit": 1,
            "format": "json"
        })
        .to_string();
        let json_resp = execute_semantic_query(&state2, &admin, &json_body).await;
        assert_eq!(json_resp.status(), StatusCode::OK);
        let json_bytes = json_resp.into_body().collect().await.unwrap().to_bytes();
        let json_val: Value = serde_json::from_slice(&json_bytes).unwrap();
        assert_eq!(json_val["cube"], "Sales");
        assert_eq!(json_val["row_count"], 1);
        assert_eq!(json_val["rows"][0][0], "1997");

        // 4. CSV execution
        let csv_body = json!({
            "cube": "Sales",
            "measures": ["Unit Sales"],
            "dimensions": [{ "dimension": "Time", "level": "Year" }],
            "format": "csv"
        })
        .to_string();
        let csv_resp = execute_semantic_query(&state2, &admin, &csv_body).await;
        assert_eq!(csv_resp.status(), StatusCode::OK);
        let csv_bytes = csv_resp.into_body().collect().await.unwrap().to_bytes();
        let csv_text = String::from_utf8(csv_bytes.to_vec()).unwrap();
        assert!(csv_text.starts_with("d0,m0\n1997,125.5\n1998,250\n"));

        // 5. Unknown catalog & unknown cube return 400
        let bad_cube_resp = execute_semantic_query(
            &state2,
            &admin,
            &json!({ "cube": "DoesNotExist", "measures": ["Unit Sales"] }).to_string(),
        )
        .await;
        assert_eq!(bad_cube_resp.status(), StatusCode::BAD_REQUEST);

        // 6. Client role escalation and omitted role on RLS cube fail closed.
        let restricted = UserPrincipal::restricted("alice", Vec::new(), None);
        let escal_resp = execute_semantic_query(
            &state2,
            &restricted,
            &json!({
                "cube": "Sales",
                "role": "RegionalManager",
                "measures": ["Unit Sales"]
            })
            .to_string(),
        )
        .await;
        assert_eq!(escal_resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn semantic_drillthrough_returns_tabular_rows_and_dispatches_event() {
        use arrow::array::{Float64Array, StringArray};
        use arrow::datatypes::{Field, Schema};
        use http_body_util::BodyExt;

        let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("schemas")
            .join("examples")
            .join("foodmart_cube.yaml");
        let model = crate::pipeline::load_model_from(&schema_path).unwrap();

        let arrow_schema = Arc::new(Schema::new(vec![
            Field::new("product_id", DataType::Utf8, true),
            Field::new("store_sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            arrow_schema,
            vec![
                Arc::new(StringArray::from(vec!["SKU-1", "SKU-2", "SKU-3"])),
                Arc::new(Float64Array::from(vec![10.5, 22.0, 5.25])),
            ],
        )
        .unwrap();

        let conn: Arc<dyn rolap_connector::DatabaseConnector + Send + Sync> =
            Arc::new(TabularStubConnector {
                batches: vec![batch],
            });
        let audit = Arc::new(CentralAuditManager::noop());
        let dispatcher = EventDispatcher::new(audit.clone());
        let app = AppState::new(Arc::new(model), conn).with_query_log(audit.clone());
        let state = ControlState {
            catalog: catalog_for(&app),
            app,
            log_dir: std::env::temp_dir(),
            audit,
            dispatcher: dispatcher.clone(),
            cache: Arc::new(CacheManager::default()),
            shared_reports: SharedReportStore::default(),
            auth: AuthConfig::default(),
            license: rolap_license::LicenseEvaluation::default(),
        };

        let body = json!({
            "cube": "Sales",
            "measures": ["Unit Sales"],
            "coordinates": ["[Product].[Brand].[Acme]"],
            "max_rows": 2,
        })
        .to_string();
        let resp = execute_semantic_drillthrough(&state, &UserPrincipal::admin("test"), &body).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let val: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(val["cube"], "Sales");
        assert_eq!(val["row_count"], 2);
        assert_eq!(val["truncated"], true);
        assert_eq!(val["columns"][0], "product_id");
        assert!(val["mdx"]
            .as_str()
            .unwrap()
            .contains("DRILLTHROUGH MAXROWS 2"));

        let events = dispatcher.recent(10, Some("drillthrough_executed"), None);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].status, EventStatus::Ok);
    }

    #[tokio::test]
    async fn pivot_report_share_stores_definition_only_and_dispatches_event() {
        use http_body_util::BodyExt;

        let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("schemas")
            .join("examples")
            .join("foodmart_cube.yaml");
        let model = crate::pipeline::load_model_from(&schema_path).unwrap();
        let conn: Arc<dyn rolap_connector::DatabaseConnector + Send + Sync> =
            Arc::new(StubConnector("clickhouse"));
        let audit = Arc::new(CentralAuditManager::noop());
        let dispatcher = EventDispatcher::new(audit.clone());
        let app = AppState::new(Arc::new(model), conn).with_query_log(audit.clone());
        let state = ControlState {
            catalog: catalog_for(&app),
            app,
            log_dir: std::env::temp_dir(),
            audit,
            dispatcher: dispatcher.clone(),
            cache: Arc::new(CacheManager::default()),
            shared_reports: SharedReportStore::default(),
            auth: AuthConfig::default(),
            license: rolap_license::LicenseEvaluation::default(),
        };

        let payload = json!({
            "name": "Regional Unit Sales",
            "cube": "Sales",
            "rows": [{ "dimension": "Store", "level": "Country" }],
            "columns": [{ "dimension": "Time", "level": "Year" }],
            "values": ["Unit Sales"],
            "filters": [{ "member": "[Product].[Brand].[Acme]" }],
        })
        .to_string();

        let created = execute_create_pivot_report(&state, &payload).await;
        assert_eq!(created.status(), StatusCode::CREATED);
        let bytes = created.into_body().collect().await.unwrap().to_bytes();
        let val: Value = serde_json::from_slice(&bytes).unwrap();
        let id = val["id"].as_str().unwrap().to_string();
        assert_eq!(val["name"], "Regional Unit Sales");
        assert_eq!(val["config"]["cube"], "Sales");
        assert!(val.get("rows").is_none(), "shared link stores definition only, no cached result rows");

        let fetched = state
            .shared_reports
            .get(&id)
            .await
            .expect("get succeeds")
            .expect("stored report");
        assert_eq!(fetched.config.values, vec!["Unit Sales".to_string()]);
        assert_eq!(
            state.shared_reports.list().await.expect("list succeeds").len(),
            1
        );

        let events = dispatcher.recent(10, Some("pivot_report_shared"), None);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].status, EventStatus::Ok);
    }

    #[tokio::test]
    async fn semantic_query_caches_l3_isolates_roles_and_respects_cache_invalidate() {
        use arrow::array::{Float64Array, StringArray};
        use arrow::datatypes::{Field, Schema};
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingTabularStubConnector {
            batches: Vec<RecordBatch>,
            calls: Arc<AtomicUsize>,
        }

        #[async_trait::async_trait]
        impl rolap_connector::DatabaseConnector for CountingTabularStubConnector {
            async fn execute(
                &self,
                _sql: &str,
            ) -> Result<Vec<arrow::record_batch::RecordBatch>, rolap_connector::Error> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Ok(self.batches.clone())
            }
            fn capabilities(&self) -> rolap_connector::Capabilities {
                rolap_connector::Capabilities {
                    dialect_id: "clickhouse",
                    ..rolap_connector::Capabilities::default()
                }
            }
            fn name(&self) -> &'static str {
                "clickhouse"
            }
            async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
                Ok(())
            }
        }

        let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("schemas")
            .join("examples")
            .join("foodmart_cube.yaml");
        let model = crate::pipeline::load_model_from(&schema_path).unwrap();
        let arrow_schema = Arc::new(Schema::new(vec![
            Field::new("Time_Year", DataType::Utf8, true),
            Field::new("Unit_Sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            arrow_schema,
            vec![
                Arc::new(StringArray::from(vec!["1997"])),
                Arc::new(Float64Array::from(vec![125.5])),
            ],
        )
        .unwrap();

        let calls = Arc::new(AtomicUsize::new(0));
        let conn: Arc<dyn rolap_connector::DatabaseConnector + Send + Sync> =
            Arc::new(CountingTabularStubConnector {
                batches: vec![batch],
                calls: calls.clone(),
            });
        let audit = Arc::new(CentralAuditManager::noop());
        let dispatcher = EventDispatcher::new(audit.clone());
        let cache = Arc::new(CacheManager::default());
        let app = AppState::new(Arc::new(model), conn)
            .with_query_log(audit.clone())
            .with_cache(cache.clone());
        let catalog_name = app.primary_catalog_name();
        let state = ControlState {
            catalog: catalog_for(&app),
            app,
            log_dir: std::env::temp_dir(),
            audit,
            dispatcher,
            cache: cache.clone(),
            shared_reports: SharedReportStore::default(),
            auth: AuthConfig::default(),
            license: rolap_license::LicenseEvaluation::default(),
        };

        let body = json!({
            "cube": "Sales",
            "measures": ["Unit Sales"],
            "dimensions": [{ "dimension": "Time", "level": "Year" }],
            "format": "json"
        })
        .to_string();

        let admin = UserPrincipal::admin("admin");
        let reg = UserPrincipal::with_role("reg", "RegionalManager");

        // 1. Admin miss -> executes once.
        let r1 = execute_semantic_query(&state, &admin, &body).await;
        assert_eq!(r1.status(), StatusCode::OK);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 2. Admin repeat -> hits L3 cache (no connector execution).
        let r2 = execute_semantic_query(&state, &admin, &body).await;
        assert_eq!(r2.status(), StatusCode::OK);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 3. RegionalManager must NOT read Admin's L3 entry -> executes again.
        let r3 = execute_semantic_query(&state, &reg, &body).await;
        assert_eq!(r3.status(), StatusCode::OK);
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // 4. RegionalManager repeat -> hits its own L3 entry.
        let r4 = execute_semantic_query(&state, &reg, &body).await;
        assert_eq!(r4.status(), StatusCode::OK);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(cache.stats().l3_results.hits, 2);

        // 5. Cube cache invalidation clears L3 -> next admin query re-executes.
        cache.invalidate_cube(&catalog_name, "Sales");
        let r5 = execute_semantic_query(&state, &admin, &body).await;
        assert_eq!(r5.status(), StatusCode::OK);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn shared_report_store_persists_across_reopen() {
        let mut dir = std::env::temp_dir();
        dir.push(format!("rolap-server-reports-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("control.db");
        let db_str = db_path.to_string_lossy().to_string();

        let record_id = uuid::Uuid::new_v4().to_string();
        let record = PivotReportRecord {
            id: record_id.clone(),
            name: "Weekly Regional Revenue".to_string(),
            config: PivotReportConfig {
                catalog: Some("FoodMart".to_string()),
                cube: "Sales".to_string(),
                role: Some("RegionalManager".to_string()),
                rows: vec![SemanticDimensionRef {
                    dimension: "Store".to_string(),
                    hierarchy: None,
                    level: "Store Country".to_string(),
                }],
                columns: Vec::new(),
                values: vec!["Unit Sales".to_string()],
                filters: Vec::new(),
            },
            created_at: Utc::now(),
        };

        {
            let sink = Arc::new(
                rolap_audit::TursoSink::open(&db_str)
                    .await
                    .expect("open turso sink"),
            );
            let store = SharedReportStore::with_sink(sink);
            store.insert(record.clone()).await.expect("insert report");
        }

        // Simulate server restart with a fresh empty memory map backed by the same DB.
        {
            let sink2 = Arc::new(
                rolap_audit::TursoSink::open(&db_str)
                    .await
                    .expect("reopen turso sink"),
            );
            let store2 = SharedReportStore::with_sink(sink2);
            let loaded = store2
                .get(&record_id)
                .await
                .expect("get after reopen")
                .expect("report must survive restart");
            assert_eq!(loaded.name, "Weekly Regional Revenue");
            assert_eq!(loaded.config.cube, "Sales");
            assert_eq!(loaded.config.role.as_deref(), Some("RegionalManager"));
            let all = store2.list().await.expect("list after reopen");
            assert_eq!(all.len(), 1);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mcp_route_handles_initialize_and_tools_list() {
        let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("schemas")
            .join("examples")
            .join("foodmart_cube.yaml");
        let model = crate::pipeline::load_model_from(&schema_path).unwrap();
        let conn: Arc<dyn rolap_connector::DatabaseConnector + Send + Sync> =
            Arc::new(StubConnector("clickhouse"));
        let audit = Arc::new(CentralAuditManager::noop());
        let dispatcher = EventDispatcher::new(audit.clone());
        let app = AppState::new(Arc::new(model), conn).with_query_log(audit.clone());

        let mcp = rolap_mcp::McpServer::new(app, Some(dispatcher.clone()));
        let init = mcp
            .handle_jsonrpc(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }))
            .await;
        assert_eq!(init["result"]["serverInfo"]["name"], "olapassist-mcp");

        let tools = mcp
            .handle_jsonrpc(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
            .await;
        let arr = tools["result"]["tools"].as_array().unwrap();
        assert_eq!(arr.len(), 4);
    }
}
