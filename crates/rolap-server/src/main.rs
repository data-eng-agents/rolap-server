//! Composition root for the `rolap-server` binary.
//!
//! Wires together the XMLA endpoint, semantic model, connectors, cache,
//! governor, license checks, and query-log sink into a single running
//! process. See `docs/ARCHITECTURE.md#2-system-topology` and
//! `docs/OBSERVABILITY.md` for the full picture.
//!
//! Phase 3 Step 3.5: the `/xmla` route is the real `rolap_xmla::routes::router`
//! (Discover + Execute), and the query-log sink is attached to `AppState` so every
//! Execute lands in the `query_log` table.

use axum::{routing::get, Router};
use rolap_audit::{QueryLogSink, TursoSink};
use rolap_server::{control, pipeline};
use rolap_xmla::routes;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Centralized logging first, so everything after this point is recorded.
    // The server has no OlapAssist.yaml, so it takes the shared default:
    // ROLAP_LOG_DIR, else ~/OlapAssistant/logs, else %TEMP%\olap-assist.
    let log_dir = rolap_logging::init(
        Some(&rolap_logging::default_log_dir()),
        rolap_logging::DEFAULT_RETENTION_DAYS,
    );
    // Route any Rust panic into the same log file so a crash leaves a trace
    // instead of vanishing silently (a C segfault still can't be caught here,
    // but this catches anything Rust-side).
    std::panic::set_hook(Box::new(|info| {
        let loc = info.location();
        let loc_str = loc.map_or("<unknown>".to_string(), |l| format!("{}:{}", l.file(), l.line()));
        let payload = info.payload();
        if let Some(s) = payload.downcast_ref::<&str>() {
            tracing::error!(target: "panic", location = %loc_str, panic = %s, "server panic");
        } else if let Some(s) = payload.downcast_ref::<String>() {
            tracing::error!(target: "panic", location = %loc_str, panic = %s, "server panic");
        } else {
            tracing::error!(target: "panic", location = %loc_str, panic = "non-string payload", "server panic");
        }
    }));
    tracing::info!(
        target: "startup",
        log_dir = %log_dir.display(),
        schema = %rolap_xmla::routes::default_schema_path().display(),
        "rolap-server starting"
    );

    // Default control-plane store: embedded Turso, single file, no server
    // process — see docs/OBSERVABILITY.md §2 for why this is the default
    // and docs/ARCHITECTURE.md §3.4 for the Postgres HA upgrade path.
    let db_path = std::env::var("ROLAP_DB_PATH").unwrap_or_else(|_| "rolap.db".to_string());
    let query_log: Arc<dyn QueryLogSink> = match TursoSink::open(&db_path).await {
        Ok(sink) => {
            tracing::info!(path = %db_path, "opened embedded query log (Turso)");
            Arc::new(sink)
        }
        Err(err) => {
            tracing::warn!(%err, "failed to open embedded query log; falling back to noop (not persisted)");
            Arc::new(rolap_audit::NoopSink)
        }
    };

    // Build the XMLA app state (schema + connector). Failing fast here is
    // preferable to serving 500s on every request. The audit sink is attached
    // here: it used to be built and then dropped on the floor, which left the
    // `query_log` table — `compiled_sql` column included — permanently empty.
    let state = crate::pipeline::app_state()?.with_query_log(query_log);

    // Read credentials once: the warning below and the gate further down must not be
    // able to disagree about whether the server is enabled.
    let creds = rolap_server::auth::configured();

    // Warn loudly when nothing will be reachable: both planes fail closed.
    if creds.is_none() {
        tracing::warn!(
            "server disabled: set ROLAP_USERNAME and ROLAP_PASSWORD to enable /xmla, \
             /schema/validate, /schema/reload, /schema/list and /server/info"
        );
    }

    let catalog = control::catalog_for(&state);
    let control_state = control::ControlState {
        app: state.clone(),
        catalog,
    };

    // One gate on both planes. `/xmla` was deliberately left open while the
    // control plane was gated, which meant anyone who could reach the port could
    // run arbitrary MDX (backlog B11). Excel and Power BI both offer username and
    // password, so requiring them costs those clients nothing.
    let gate = |creds: Option<(String, String)>| {
        axum::middleware::from_fn_with_state(creds, rolap_server::auth::verify)
    };

    let app = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .merge(routes::router(state.clone()).layer(gate(creds.clone())))
        .merge(control::router(control_state).layer(gate(creds.clone())));

    let port: u16 = std::env::var("ROLAP_SERVER_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8081);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!("rolap-server listening on http://0.0.0.0:{port} (xmla endpoint at /xmla)");
    axum::serve(listener, app).await?;
    Ok(())
}
