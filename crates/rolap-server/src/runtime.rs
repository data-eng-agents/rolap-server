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

use crate::auth::AuthConfig;
use crate::config::{bind_policy, load_pgwire_tls_config, load_tls_config, Settings, TlsMode};
use crate::logs::{server_log_dir, SERVER_LOG_MAX_BYTES, SERVER_LOG_PREFIX};
use crate::{control, pipeline};

struct ServerFlightAuthenticator(AuthConfig);

#[async_trait::async_trait]
impl rolap_flight::FlightAuthenticator for ServerFlightAuthenticator {
    fn authenticate_basic(
        &self,
        username: &str,
        password: &str,
    ) -> Option<rolap_semantic::rbac::UserPrincipal> {
        self.0.authenticate_basic(username, password)
    }

    async fn authenticate_bearer(
        &self,
        token: &str,
    ) -> Option<rolap_semantic::rbac::UserPrincipal> {
        self.0.authenticate_bearer_async(token).await
    }
}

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
    let flight_bind: Option<std::net::SocketAddr> = match settings.effective_flight_bind() {
        Some(raw) => Some(
            raw.parse()
                .map_err(|e| anyhow::anyhow!("invalid ROLAP_FLIGHT_BIND `{raw}`: {e}"))?,
        ),
        None => None,
    };
    let tls_mode = bind_policy(
        bind,
        settings.tls_cert.as_deref(),
        settings.tls_key.as_deref(),
        settings.trust_proxy,
    )?;
    let pgwire_tls_mode = match pgwire_bind {
        Some(pg_addr) => Some(bind_policy(
            pg_addr,
            settings.tls_cert.as_deref(),
            settings.tls_key.as_deref(),
            settings.trust_proxy,
        )?),
        None => None,
    };
    let flight_tls_mode = match flight_bind {
        Some(fl_addr) => Some(bind_policy(
            fl_addr,
            settings.tls_cert.as_deref(),
            settings.tls_key.as_deref(),
            settings.trust_proxy,
        )?),
        None => None,
    };

    // The schema path is resolved once, from the config, so the log line, the
    // loader and `check-config` cannot disagree about which model is served.
    let schema = settings.schema_path();

    // Read credentials once: the warning below and the gate further down must not be
    // able to disagree about whether the server is enabled.
    let auth_config = crate::auth::AuthConfig::from_settings(settings)?;

    // SPEC §3.3 asks for one resolved-configuration line at startup. Credentials
    // are reported as present/absent and never by value: this line is copied into
    // bug reports.
    let pgwire_label = pgwire_bind.map(|a| a.to_string());
    let flight_label = flight_bind.map(|a| a.to_string());
    tracing::info!(
        target: "config",
        bind = %bind,
        pgwire_bind = pgwire_label.as_deref().unwrap_or("off"),
        flight_bind = flight_label.as_deref().unwrap_or("off"),
        tabular_enabled = settings.tabular_enabled,
        tls = match tls_mode {
            TlsMode::Plain => "off",
            TlsMode::Tls => "on",
        },
        cert = settings.tls_cert.as_deref().unwrap_or("-"),
        db_path = %settings.db_path,
        log_dir = %log_dir.display(),
        trust_proxy = settings.trust_proxy,
        credentials = if auth_config.has_credentials() { "configured" } else { "missing" },
        schema = %schema.display(),
        backend = %settings.backend,
        retention_days = ?settings.audit_retention_days,
        "resolved configuration"
    );

    let sql_tagging = sql_tagging_enabled();

    // Default control-plane store: embedded Turso, single file, no server
    // process — see docs/OBSERVABILITY.md §2 and ADR-0019.
    let (audit, shared_report_sink, trial_ledger_sink): (
        Arc<CentralAuditManager>,
        Option<Arc<dyn rolap_audit::SharedReportSink>>,
        Option<Arc<dyn rolap_audit::TrialLedgerSink>>,
    ) = match TursoSink::open(&settings.db_path).await {
        Ok(sink) => {
            tracing::info!(path = %settings.db_path, "opened embedded query & event audit store (Turso)");
            let shared = Arc::new(sink);
            let report_sink: Arc<dyn rolap_audit::SharedReportSink> = shared.clone();
            let ledger_sink: Arc<dyn rolap_audit::TrialLedgerSink> = shared.clone();
            let manager = Arc::new(
                CentralAuditManager::new(shared.clone(), shared.clone())
                    .with_task_sink(shared)
                    .with_sql_tagging(sql_tagging),
            );
            (manager, Some(report_sink), Some(ledger_sink))
        }
        Err(err) => {
            tracing::warn!(%err, "failed to open embedded audit store; falling back to noop (not persisted)");
            (
                Arc::new(CentralAuditManager::noop().with_sql_tagging(sql_tagging)),
                None,
                None,
            )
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
    let license = rolap_license::evaluate_from_env();
    if let Some(reason) = license.reason.as_deref() {
        tracing::warn!(
            target: "license",
            tier = %license.effective_tier(),
            status = %license.status.as_str(),
            reason = %reason,
            "license evaluation fell back; core engine remains fully active"
        );
    } else {
        tracing::info!(
            target: "license",
            tier = %license.effective_tier(),
            status = %license.status.as_str(),
            "evaluated license state"
        );
    }

    // Build the XMLA app state (primary + additional catalogs, datasources, and
    // DuckDB federation). Failing fast here is preferable to serving 500s on
    // every request.
    let dispatcher = EventDispatcher::new(audit.clone());

    match audit.recover_stale_tasks(None).await {
        Ok(recovered) if !recovered.is_empty() => {
            tracing::warn!(
                target: "tasks",
                count = recovered.len(),
                "recovered stale in-flight durable tasks after previous shutdown/crash"
            );
            for task in recovered {
                let mut ev = SystemEvent::new(EventType::TaskRecovered, EventStatus::Warn)
                    .actor("system")
                    .target(task.target.clone().unwrap_or_else(|| task.task_type.clone()))
                    .detail(format!(
                        "task_id={} task_type={} status=stale_recovered",
                        task.task_id, task.task_type
                    ));
                if let Some(req_id) = task.request_id {
                    ev = ev.request_id(req_id);
                }
                dispatcher.dispatch_and_persist(ev).await;
            }
        }
        Ok(_) => {}
        Err(err) => {
            tracing::warn!(target: "tasks", %err, "failed startup stale task recovery check");
        }
    }

    let _retention_handle = settings.audit_retention_days.filter(|&d| d > 0).map(|days| {
        let audit_bg = audit.clone();
        let handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(6 * 3600));
            // Skip immediate first tick since startup retention already ran above.
            interval.tick().await;
            loop {
                interval.tick().await;
                if let Err(err) = audit_bg.enforce_retention(days).await {
                    tracing::warn!(
                        target: "audit",
                        %err,
                        retention_days = days,
                        "periodic audit retention sweep failed"
                    );
                }
            }
        });
        struct AbortOnDrop(tokio::task::AbortHandle);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        AbortOnDrop(handle.abort_handle())
    });

    let state = pipeline::app_state_from_settings(settings)?
        .with_query_log(audit.query_sink().clone())
        .with_cache(cache.clone())
        .with_directory_users(auth_config.users.iter().map(|u| u.principal.clone()));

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
    if !auth_config.has_credentials() {
        tracing::warn!(
            "server disabled: configure ROLAP_USERNAME/ROLAP_PASSWORD, ROLAP_USERS_JSON, \
             ROLAP_JWT_SECRET, or [[users]] to enable /xmla and the control plane"
        );
    }

    let pg_dispatcher = dispatcher.clone();
    let flight_dispatcher = dispatcher.clone();
    let catalog = control::catalog_for(&state);
    let shared_reports = match shared_report_sink {
        Some(sink) => control::SharedReportStore::with_sink(sink),
        None => control::SharedReportStore::default(),
    };
    let license_store = match trial_ledger_sink {
        Some(sink) => control::LicenseStore::with_sink(
            rolap_license::default_license_state_dir(),
            license,
            sink,
        ),
        None => control::LicenseStore::new(rolap_license::default_license_state_dir(), license),
    };
    let flight_metrics = Arc::new(rolap_flight::FlightMetrics::new(
        flight_bind.map(|a| a.to_string()),
        matches!(flight_tls_mode, Some(TlsMode::Tls)),
        flight_bind.is_some(),
    ));
    let control_state = control::ControlState {
        app: state.clone(),
        catalog,
        // The same path `rolap_logging::init` returned above, which is the
        // directory the file is actually in.
        log_dir,
        audit,
        dispatcher,
        cache,
        shared_reports,
        auth: auth_config.clone(),
        license: license_store,
        flight: flight_metrics.clone(),
    };

    // One gate on both planes. `/xmla` was deliberately left open while the
    // control plane was gated, which meant anyone who could reach the port could
    // run arbitrary MDX (backlog B11). Excel and Power BI both offer username and
    // password, so requiring them costs those clients nothing.
    let gate = |cfg: crate::auth::AuthConfig| {
        axum::middleware::from_fn_with_state(cfg, crate::auth::verify_with_config)
    };

    let app = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .merge(routes::router(state.clone()).layer(gate(auth_config.clone())))
        .merge(control::router(control_state).layer(gate(auth_config.clone())));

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

    if let Some(fl_addr) = flight_bind {
        let flight_tls = if matches!(flight_tls_mode, Some(TlsMode::Tls)) {
            let cert_path = settings
                .tls_cert
                .as_deref()
                .expect("bind_policy guarantees cert is present");
            let key_path = settings
                .tls_key
                .as_deref()
                .expect("bind_policy guarantees key is present");
            let cert = std::fs::read(cert_path)
                .map_err(|e| anyhow::anyhow!("cannot read flight TLS cert {cert_path}: {e}"))?;
            let key = std::fs::read(key_path)
                .map_err(|e| anyhow::anyhow!("cannot read flight TLS key {key_path}: {e}"))?;
            Some((cert, key))
        } else {
            None
        };
        let fl_state = state.clone();
        let fl_auth = Arc::new(ServerFlightAuthenticator(auth_config.clone()));
        let fl_metrics = flight_metrics.clone();
        tokio::spawn(async move {
            if let Err(err) = rolap_flight::serve_with_metrics(
                fl_addr,
                fl_state,
                fl_auth,
                Some(flight_dispatcher),
                flight_tls,
                fl_metrics,
            )
            .await
            {
                tracing::error!(target: "flight", bind = %fl_addr, %err, "Arrow Flight SQL listener stopped");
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

    #[derive(Debug)]
    struct TestAcceptAnyCert(Arc<rustls::crypto::CryptoProvider>);

    impl rustls::client::danger::ServerCertVerifier for TestAcceptAnyCert {
        fn verify_server_cert(
            &self,
            _end_entity: &rustls::pki_types::CertificateDer<'_>,
            _intermediates: &[rustls::pki_types::CertificateDer<'_>],
            _server_name: &rustls::pki_types::ServerName<'_>,
            _ocsp_response: &[u8],
            _now: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &rustls::pki_types::CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(
                message,
                cert,
                dss,
                &self.0.signature_verification_algorithms,
            )
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &rustls::pki_types::CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(
                message,
                cert,
                dss,
                &self.0.signature_verification_algorithms,
            )
        }

        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            self.0
                .signature_verification_algorithms
                .supported_schemes()
        }
    }

    struct DummyConnector;

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for DummyConnector {
        fn name(&self) -> &str {
            "clickhouse"
        }

        fn capabilities(&self) -> rolap_connector::Capabilities {
            rolap_connector::Capabilities::default()
        }

        async fn execute(
            &self,
            _sql: &str,
            _query_id: &str,
        ) -> Result<Vec<arrow::record_batch::RecordBatch>, rolap_connector::ConnectorError> {
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn pgwire_tls_sslrequest_handshake_and_cleartext_query_over_tls() {
        use sha2::{Digest, Sha256};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = std::env::temp_dir().join(format!("rolap-pgwire-tls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pair = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
        let cert_path = dir.join("cert.pem");
        let key_path = dir.join("key.pem");
        std::fs::write(&cert_path, pair.cert.pem()).unwrap();
        std::fs::write(&key_path, pair.key_pair.serialize_pem()).unwrap();

        let pg_tls = load_pgwire_tls_config(
            &cert_path.to_string_lossy(),
            &key_path.to_string_lossy(),
        )
        .expect("pgwire TLS config loads");
        let _ = std::fs::remove_dir_all(&dir);

        let schema_yaml = r#"
schema:
  name: TlsModel
cubes:
  - name: Sales
    fact_table: fact_sales
    measures:
      - name: Store Sales
        column: store_sales
        aggregation: sum
"#;
        let model = rolap_semantic::SemanticModel::load_str(schema_yaml, "tls.yaml").unwrap();
        let app = rolap_xmla::routes::AppState::new(
            model,
            Arc::new(DummyConnector),
            rolap_governor::Limits::default(),
        );
        let pass = "tls-pass-123";
        let mut digest_hex = String::new();
        for b in Sha256::digest(pass.as_bytes()) {
            digest_hex.push_str(&format!("{b:02x}"));
        }

        let server = rolap_pgwire::PgWireServer::new(app, None, None)
            .with_users(vec![rolap_pgwire::PgWireUser {
                principal: rolap_semantic::rbac::UserPrincipal::admin("pgadmin"),
                secret: rolap_pgwire::PgSecret::Sha256Hex(digest_hex),
            }])
            .with_tls(pg_tls, true);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = server.serve(listener).await;
        });

        let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        // Send SSLRequest (len=8, code=80877103)
        let mut ssl_req = Vec::new();
        ssl_req.extend_from_slice(&8i32.to_be_bytes());
        ssl_req.extend_from_slice(&80877103i32.to_be_bytes());
        tcp.write_all(&ssl_req).await.unwrap();
        tcp.flush().await.unwrap();

        let mut reply = [0u8; 1];
        tcp.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply, b"S", "PG-Wire server must accept TLS upgrade");

        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let client_cfg = Arc::new(
            rustls::ClientConfig::builder_with_provider(provider.clone())
                .with_safe_default_protocol_versions()
                .unwrap()
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(TestAcceptAnyCert(provider)))
                .with_no_client_auth(),
        );
        let server_name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let mut conn = rustls::ClientConnection::new(client_cfg, server_name).unwrap();

        while conn.is_handshaking() {
            let mut out = Vec::new();
            while conn.wants_write() {
                conn.write_tls(&mut out).unwrap();
            }
            if !out.is_empty() {
                tcp.write_all(&out).await.unwrap();
                tcp.flush().await.unwrap();
            }
            if conn.wants_read() {
                let mut tmp = [0u8; 8192];
                let r = tcp.read(&mut tmp).await.unwrap();
                assert!(r > 0, "unexpected EOF during TLS handshake");
                let mut cur = std::io::Cursor::new(&tmp[..r]);
                while (cur.position() as usize) < r {
                    if conn.read_tls(&mut cur).unwrap() == 0 {
                        break;
                    }
                    conn.process_new_packets().unwrap();
                }
            }
        }

        // Write PostgreSQL StartupMessage over TLS.
        let mut startup_body = Vec::new();
        startup_body.extend_from_slice(&196608i32.to_be_bytes());
        startup_body.extend_from_slice(b"user\0pgadmin\0\0");
        let mut startup = Vec::new();
        startup.extend_from_slice(&((startup_body.len() + 4) as i32).to_be_bytes());
        startup.extend_from_slice(&startup_body);
        std::io::Write::write_all(&mut conn.writer(), &startup).unwrap();
        let mut enc_out = Vec::new();
        while conn.wants_write() {
            conn.write_tls(&mut enc_out).unwrap();
        }
        tcp.write_all(&enc_out).await.unwrap();
        tcp.flush().await.unwrap();

        async fn tls_read_pkt(
            tcp: &mut tokio::net::TcpStream,
            conn: &mut rustls::ClientConnection,
        ) -> (u8, Vec<u8>) {
            use tokio::io::AsyncReadExt;
            async fn tls_read_exact(
                tcp: &mut tokio::net::TcpStream,
                conn: &mut rustls::ClientConnection,
                buf: &mut [u8],
            ) {
                let mut got = 0usize;
                while got < buf.len() {
                    match std::io::Read::read(&mut conn.reader(), &mut buf[got..]) {
                        Ok(n) if n > 0 => got += n,
                        Ok(_) => panic!("TLS EOF"),
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            let mut tmp = [0u8; 8192];
                            let r = tcp.read(&mut tmp).await.unwrap();
                            assert!(r > 0, "unexpected TCP EOF");
                            let mut cur = std::io::Cursor::new(&tmp[..r]);
                            while (cur.position() as usize) < r {
                                if conn.read_tls(&mut cur).unwrap() == 0 {
                                    break;
                                }
                                conn.process_new_packets().unwrap();
                            }
                        }
                        Err(e) => panic!("{e}"),
                    }
                }
            }
            let mut hdr = [0u8; 5];
            tls_read_exact(tcp, conn, &mut hdr).await;
            let len = i32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize - 4;
            let mut body = vec![0u8; len];
            tls_read_exact(tcp, conn, &mut body).await;
            (hdr[0], body)
        }

        async fn tls_write_bytes(
            tcp: &mut tokio::net::TcpStream,
            conn: &mut rustls::ClientConnection,
            bytes: &[u8],
        ) {
            use tokio::io::AsyncWriteExt;
            std::io::Write::write_all(&mut conn.writer(), bytes).unwrap();
            let mut enc = Vec::new();
            while conn.wants_write() {
                conn.write_tls(&mut enc).unwrap();
            }
            if !enc.is_empty() {
                tcp.write_all(&enc).await.unwrap();
                tcp.flush().await.unwrap();
            }
        }

        // Expect AuthenticationCleartextPassword (tag 'R', code 3) over TLS.
        let (auth_tag, auth_body) = tls_read_pkt(&mut tcp, &mut conn).await;
        assert_eq!(auth_tag, b'R');
        assert_eq!(
            i32::from_be_bytes([auth_body[0], auth_body[1], auth_body[2], auth_body[3]]),
            3
        );

        // Send password message ('p') over TLS.
        let mut pw_pkt = Vec::new();
        pw_pkt.push(b'p');
        pw_pkt.extend_from_slice(&((pass.len() + 5) as i32).to_be_bytes());
        pw_pkt.extend_from_slice(pass.as_bytes());
        pw_pkt.push(0);
        tls_write_bytes(&mut tcp, &mut conn, &pw_pkt).await;

        loop {
            let (tag, _) = tls_read_pkt(&mut tcp, &mut conn).await;
            assert_ne!(tag, b'E', "TLS auth must succeed");
            if tag == b'Z' {
                break;
            }
        }

        // Send Simple Query `SELECT 1` over TLS and verify RowDescription/DataRow/ReadyForQuery.
        let sql = b"SELECT 1\0";
        let mut q_pkt = Vec::new();
        q_pkt.push(b'Q');
        q_pkt.extend_from_slice(&((sql.len() + 4) as i32).to_be_bytes());
        q_pkt.extend_from_slice(sql);
        tls_write_bytes(&mut tcp, &mut conn, &q_pkt).await;

        assert_eq!(tls_read_pkt(&mut tcp, &mut conn).await.0, b'T');
        assert_eq!(tls_read_pkt(&mut tcp, &mut conn).await.0, b'D');
        assert_eq!(tls_read_pkt(&mut tcp, &mut conn).await.0, b'C');
        assert_eq!(tls_read_pkt(&mut tcp, &mut conn).await.0, b'Z');
    }
}
