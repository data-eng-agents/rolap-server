//! The serving half of the binary: everything that happens after the
//! configuration is resolved.
//!
//! It lives in the library rather than in `main.rs` so the Windows service
//! dispatcher can call exactly the same startup path as a console run. A service
//! that took a subtly different route through startup (no log file, different
//! bind policy) would be a second implementation to keep in step, and the first
//! thing an operator would find is that the two disagree.

use axum::{routing::get, Router};
use rolap_audit::{
    CentralAuditManager, EventDispatcher, EventStatus, EventType, SystemEvent, TursoSink,
};
use rolap_cache::CacheManager;
use rolap_xmla::routes;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::config::{bind_policy, load_pgwire_tls_config, load_tls_config, Settings, TlsMode};
use crate::logs::{server_log_dir, SERVER_LOG_MAX_BYTES, SERVER_LOG_PREFIX};
use crate::{control, pipeline};

/// Seconds a graceful shutdown waits for in-flight requests.
///
/// Long enough for an Excel refresh to finish, short enough that `systemctl
/// restart` does not look hung. A connection that outlives this is closed.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);

/// Start the server and run until `shutdown` completes.
pub async fn serve(
    settings: &Settings,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    // Centralized logging first, so everything after this point is recorded.
    // A configured directory wins over the platform default, which is what makes
    // a systemd unit's `ReadWritePaths=` and the directory in the log agree.
    let log_dir = settings
        .log_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(server_log_dir);
    let log_dir = rolap_logging::init(
        Some(&log_dir),
        SERVER_LOG_PREFIX,
        Some(SERVER_LOG_MAX_BYTES),
        rolap_logging::DEFAULT_RETENTION_DAYS,
    );
    // Route any Rust panic into the same log file so a crash leaves a trace
    // instead of vanishing silently (a C segfault still can't be caught here,
    // but this catches anything Rust-side). This matters more under a service
    // manager, where stderr goes somewhere nobody reads.
    std::panic::set_hook(Box::new(|info| {
        let loc = info.location();
        let loc_str = loc.map_or("<unknown>".to_string(), |l| {
            format!("{}:{}", l.file(), l.line())
        });
        let payload = info.payload();
        if let Some(s) = payload.downcast_ref::<&str>() {
            tracing::error!(target: "panic", location = %loc_str, panic = %s, "server panic");
        } else if let Some(s) = payload.downcast_ref::<String>() {
            tracing::error!(target: "panic", location = %loc_str, panic = %s, "server panic");
        } else {
            tracing::error!(target: "panic", location = %loc_str, panic = "non-string payload", "server panic");
        }
    }));

    // Bind policy first: refusing to serve cleartext on a network interface is a
    // startup decision, and it must happen before the database is opened so a
    // misconfigured service leaves no state behind.
    let bind = settings.bind_addr()?;
    let pgwire_bind: Option<std::net::SocketAddr> = match settings.pgwire_bind.as_deref() {
        Some(raw) => Some(
            raw.parse()
                .map_err(|e| anyhow::anyhow!("invalid ROLAP_PGWIRE_BIND `{raw}`: {e}"))?,
        ),
        None => None,
    };
    let tls_mode = bind_policy(
        bind,
        settings.tls_cert.as_deref(),
        settings.tls_key.as_deref(),
        settings.trust_proxy,
    )?;

    // The schema path is resolved once, from the config, so the log line, the
    // loader and `check-config` cannot disagree about which model is served.
    let schema = settings.schema_path();

    // Read credentials once: the warning below and the gate further down must not be
    // able to disagree about whether the server is enabled.
    let creds = crate::auth::configured();

    // SPEC §3.3 asks for one resolved-configuration line at startup. Credentials
    // are reported as present/absent and never by value: this line is copied into
    // bug reports.
    let pgwire_label = pgwire_bind.map(|a| a.to_string());
    tracing::info!(
        target: "config",
        bind = %bind,
        pgwire_bind = pgwire_label.as_deref().unwrap_or("off"),
        tls = match tls_mode {
            TlsMode::Plain => "off",
            TlsMode::Tls => "on",
        },
        cert = settings.tls_cert.as_deref().unwrap_or("-"),
        db_path = %settings.db_path,
        log_dir = %log_dir.display(),
        trust_proxy = settings.trust_proxy,
        credentials = if creds.is_some() { "configured" } else { "missing" },
        schema = %schema.display(),
        backend = %settings.backend,
        retention_days = ?settings.audit_retention_days,
        "resolved configuration"
    );

    let sql_tagging = sql_tagging_enabled();

    // Default control-plane store: embedded Turso, single file, no server
    // process — see docs/OBSERVABILITY.md §2 and ADR-0019.
    let audit = match TursoSink::open(&settings.db_path).await {
        Ok(sink) => {
            tracing::info!(path = %settings.db_path, "opened embedded query & event audit store (Turso)");
            let shared = Arc::new(sink);
            Arc::new(CentralAuditManager::new(shared.clone(), shared).with_sql_tagging(sql_tagging))
        }
        Err(err) => {
            tracing::warn!(%err, "failed to open embedded audit store; falling back to noop (not persisted)");
            Arc::new(CentralAuditManager::noop().with_sql_tagging(sql_tagging))
        }
    };

    if let Some(days) = settings.audit_retention_days.filter(|&d| d > 0) {
        match audit.enforce_retention(days).await {
            Ok(report) => {
                tracing::info!(
                    target: "audit",
                    retention_days = report.retention_days,
                    deleted_queries = report.deleted_queries,
                    deleted_events = report.deleted_events,
                    "enforced startup audit retention policy"
                );
            }
            Err(err) => {
                tracing::warn!(
                    target: "audit",
                    %err,
                    retention_days = days,
                    "failed to enforce startup audit retention policy"
                );
            }
        }
    }

    let cache = Arc::new(CacheManager::default());

    // Build the XMLA app state (primary + additional catalogs, datasources, and
    // DuckDB federation). Failing fast here is preferable to serving 500s on
    // every request.
    let dispatcher = EventDispatcher::new(audit.clone());

    let state =
        pipeline::app_state_from_settings(settings)?.with_query_log(audit.query_sink().clone());

    dispatcher
        .dispatch_and_persist(
            SystemEvent::new(EventType::ServerStarted, EventStatus::Ok)
                .actor("system")
                .target(bind.to_string())
                .detail(format!(
                    "schema={} backend={} catalogs={}",
                    schema.display(),
                    state.connector().name(),
                    state.catalog_names().len()
                )),
        )
        .await;

    // Warn loudly when nothing will be reachable: both planes fail closed.
    if creds.is_none() {
        tracing::warn!(
            "server disabled: set ROLAP_USERNAME and ROLAP_PASSWORD to enable /xmla, \
             /schema/validate, /schema/reload, /schema/list and /server/info"
        );
    }

    let pg_dispatcher = dispatcher.clone();
    let catalog = control::catalog_for(&state);
    let control_state = control::ControlState {
        app: state.clone(),
        catalog,
        // The same path `rolap_logging::init` returned above, which is the
        // directory the file is actually in.
        log_dir,
        audit,
        dispatcher,
        cache,
        shared_reports: control::SharedReportStore::default(),
    };

    // One gate on both planes. `/xmla` was deliberately left open while the
    // control plane was gated, which meant anyone who could reach the port could
    // run arbitrary MDX (backlog B11). Excel and Power BI both offer username and
    // password, so requiring them costs those clients nothing.
    let gate = |creds: Option<(String, String)>| {
        axum::middleware::from_fn_with_state(creds, crate::auth::verify)
    };

    let app = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .merge(routes::router(state.clone()).layer(gate(creds.clone())))
        .merge(control::router(control_state).layer(gate(creds.clone())));

    if let Some(pg_addr) = pgwire_bind {
        let pg_users: Vec<rolap_pgwire::PgWireUser> = auth_config
            .users
            .iter()
            .map(|u| rolap_pgwire::PgWireUser {
                principal: u.principal.clone(),
                secret: match &u.secret {
                    crate::auth::StoredSecret::Plain(p) => {
                        rolap_pgwire::PgSecret::Plain(p.clone())
                    }
                    crate::auth::StoredSecret::Sha256Hex(h) => {
                        rolap_pgwire::PgSecret::Sha256Hex(h.clone())
                    }
                },
            })
            .collect();
        let mut pg_server =
            rolap_pgwire::PgWireServer::new(state.clone(), Some(pg_dispatcher), None)
                .with_users(pg_users)
                .with_default_principal(rolap_semantic::rbac::UserPrincipal::restricted(
                    "pgwire-anonymous",
                    Vec::new(),
                    None,
                ));
        if let (Some(cert_path), Some(key_path)) =
            (settings.tls_cert.as_deref(), settings.tls_key.as_deref())
        {
            let pg_tls = load_pgwire_tls_config(cert_path, key_path)?;
            let require_tls = matches!(pgwire_tls_mode, Some(TlsMode::Tls))
                && !pg_addr.ip().is_loopback();
            pg_server = pg_server.with_tls(pg_tls, require_tls);
        } else if !auth_config.has_credentials() {
            tracing::warn!(
                target: "pgwire",
                bind = %pg_addr,
                "PG-Wire configured with zero user credentials; cube queries will fail closed"
            );
        }
        tokio::spawn(async move {
            if let Err(err) = pg_server.listen(pg_addr).await {
                tracing::error!(target: "pgwire", bind = %pg_addr, %err, "pgwire listener stopped");
            }
        });
    }

    if settings.trust_proxy {
        tracing::warn!(
            "ROLAP_TRUST_PROXY=1 is set; it permits nothing beyond the bind policy \
             (a loopback bind needs no certificate, a network bind still needs TLS)"
        );
    }

    match tls_mode {
        TlsMode::Plain => {
            let listener = tokio::net::TcpListener::bind(bind).await?;
            tracing::info!(
                bind = %bind,
                tls = "off",
                "rolap-server listening on http://{bind} (xmla endpoint at /xmla)"
            );
            axum::serve(listener, app)
                .with_graceful_shutdown(shutdown)
                .await?;
        }
        TlsMode::Tls => {
            let cert_path = settings
                .tls_cert
                .as_deref()
                .expect("bind_policy ensures cert is Some");
            let key_path = settings
                .tls_key
                .as_deref()
                .expect("bind_policy ensures key is Some");
            let tls_config = load_tls_config(cert_path, key_path)?;
            tracing::info!(
                bind = %bind,
                tls = "on",
                cert = %cert_path,
                "rolap-server listening on https://{bind} (xmla endpoint at /xmla)"
            );
            let handle = axum_server::Handle::new();
            let stop = handle.clone();
            tokio::spawn(async move {
                shutdown.await;
                // A second signal after the grace window is the operator saying
                // "now", so the listener stops accepting either way.
                stop.graceful_shutdown(Some(SHUTDOWN_GRACE));
            });
            let config = axum_server::tls_rustls::RustlsConfig::from_config(tls_config);
            axum_server::bind_rustls(bind, config)
                .handle(handle)
                .serve(app.into_make_service())
                .await?;
        }
    }

    tracing::info!(target: "shutdown", "rolap-server stopped");
    Ok(())
}

/// Resolves when the process should stop.
///
/// Ctrl-C on the console, SIGTERM under systemd (`ctrl_c` covers both on Unix),
/// or the service control manager asking for a stop. Keeping it in one function
/// means every way of running the server shuts down the same way.
pub async fn console_shutdown() {
    match tokio::signal::ctrl_c().await {
        Ok(()) => tracing::info!(target: "shutdown", "interrupt received, draining requests"),
        Err(err) => {
            tracing::warn!(%err, "cannot listen for an interrupt; the process stops only when killed")
        }
    }
}

fn parse_sql_tagging(raw: Option<&str>) -> bool {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) if matches!(v.to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off") => {
            false
        }
        _ => true,
    }
}

fn sql_tagging_enabled() -> bool {
    parse_sql_tagging(std::env::var("ROLAP_SQL_REQUEST_TAGGING").ok().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_tagging_defaults_on_and_honors_explicit_opt_out() {
        assert!(parse_sql_tagging(None));
        assert!(parse_sql_tagging(Some("")));
        assert!(parse_sql_tagging(Some("true")));
        assert!(!parse_sql_tagging(Some("0")));
        assert!(!parse_sql_tagging(Some("false")));
        assert!(!parse_sql_tagging(Some("OFF")));
    }
}
