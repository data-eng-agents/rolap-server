//! Composition root for the `rolap-server` binary.
//!
//! Wires together the XMLA endpoint, semantic model, connectors, cache,
//! governor, license checks, and query-log sink into a single running
//! process. See `docs/ARCHITECTURE.md#2-system-topology` and
//! `docs/OBSERVABILITY.md` for the full picture.
//!
//! Scaffold only: serves a health check on `/healthz`, stubs the `/xmla`
//! route, and opens the default query-log sink so the wiring point exists
//! before `rolap-xmla` has anything to log. Real wiring lands per
//! `docs/ROADMAP.md`.

use axum::{routing::get, Router};
use rolap_audit::{QueryLogSink, TursoSink};
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();

    // Default control-plane store: embedded Turso, single file, no server
    // process — see docs/OBSERVABILITY.md §2 for why this is the default
    // and docs/ARCHITECTURE.md §3.4 for the Postgres HA upgrade path.
    let db_path =
        std::env::var("ROLAP_DB_PATH").unwrap_or_else(|_| "rolap.db".to_string());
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
    let _ = query_log; // TODO: pass into rolap-xmla's request handler once Execute is implemented

    let app = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route(
            "/xmla",
            get(|| async { "rolap: /xmla endpoint not yet implemented (see docs/ROADMAP.md)" }),
        );

    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await?;
    tracing::info!("rolap-server listening on http://0.0.0.0:8080 (xmla endpoint at /xmla)");
    axum::serve(listener, app).await?;
    Ok(())
}
