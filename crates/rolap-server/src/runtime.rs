//! The serving half of the binary: everything that happens after the
//! configuration is resolved.
//!
//! It lives in the library rather than in `main.rs` so the Windows service
//! dispatcher can call exactly the same startup path as a console run. A service
//! that took a subtly different route through startup (no log file, different
//! bind policy) would be a second implementation to keep in step, and the first
//! thing an operator would find is that the two disagree.

use axum::{routing::get, Router};
use rolap_audit::{QueryLogSink, TursoSink};
use rolap_xmla::routes;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::config::{bind_policy, load_tls_config, Settings, TlsMode};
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
    tracing::info!(
        target: "config",
        bind = %bind,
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
        "resolved configuration"
    );

    // Default control-plane store: embedded Turso, single file, no server
    // process — see docs/OBSERVABILITY.md §2 for why this is the default
    // and docs/ARCHITECTURE.md §3.4 for the Postgres HA upgrade path.
    let query_log: Arc<dyn QueryLogSink> = match TursoSink::open(&settings.db_path).await {
        Ok(sink) => {
            tracing::info!(path = %settings.db_path, "opened embedded query log (Turso)");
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
    let state = pipeline::app_state_at(&schema)?.with_query_log(query_log);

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
        // The same path `rolap_logging::init` returned above, which is the
        // directory the file is actually in.
        log_dir,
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
