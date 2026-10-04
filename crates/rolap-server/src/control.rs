//! Control-plane HTTP routes (DESKTOP_SPEC.md §3).
//!
//! All four routes sit behind Basic Auth and fail closed when the server has no
//! credentials configured. `/xmla` lives in a different router but behind the
//! same gate (`auth::verify`, applied in `main`): it used to be the one
//! unauthenticated endpoint, which was backlog B11 / SPEC A2.9.

use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rolap_xmla::routes::AppState;
use serde_json::{json, Value};

use crate::auth::{self, AuthOutcome};
use crate::pipeline;
use crate::validate::{validate_content, PhysicalCatalog};

/// State shared by the control router.
#[derive(Clone)]
pub struct ControlState {
    pub app: AppState,
    /// Cache for `system.*` lookups; None means "build from the app connector".
    pub catalog: Arc<PhysicalCatalog>,
}

/// Build the authenticated control router.
pub fn router(state: ControlState) -> Router {
    Router::new()
        .route("/schema/validate", post(validate_schema))
        .route("/schema/reload", post(reload_schema))
        .route("/schema/list", get(list_schemas))
        .route("/server/info", get(server_info))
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
                .into_response()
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
                .into_response()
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
        "backend": "clickhouse",
        "uptime": format!("{}s", state.app.uptime().as_secs()),
        "schema_path": state.app.schema_path().display().to_string(),
        "cube_count": state.app.model_snapshot().cubes().len(),
    }))
    .into_response()
}
