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
use std::net::SocketAddr;
use std::sync::Arc;

/// Distinct from the desktop app's `app.log`: a server line must never be
/// mistaken for a UI line, and the two processes usually run as different users.
const SERVER_LOG_PREFIX: &str = "rolap-server.log";
/// Per-file cap for a single day. Two files at most before a new one starts.
const SERVER_LOG_MAX_BYTES: u64 = 100 * 1024 * 1024;

/// How the server should listen: plaintext HTTP or TLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TlsMode {
    Plain,
    Tls,
}

/// Default listen address: loopback only.
///
/// The old default was `0.0.0.0:8081`, which exposed an unauthenticated-by-
/// default XMLA port to every network the host was on. Loopback is the safe
/// default; exposing the server is now an explicit `ROLAP_BIND` (with TLS).
const DEFAULT_BIND: &str = "127.0.0.1:8081";

/// Resolve the listen address from the environment.
///
/// Precedence, highest first:
/// 1. `ROLAP_BIND` — full `addr:port`, and the only way to bind a non-loopback
///    address.
/// 2. `ROLAP_SERVER_PORT` — port only, kept working for every script and
///    deployment written before `ROLAP_BIND` existed. It binds **loopback**;
///    it is deliberately not a sneaky way to expose the port, because exposing
///    requires TLS and a port number carries no certificate.
/// 3. [`DEFAULT_BIND`].
///
/// A set-but-empty variable is treated as unset, so a shell that exported
/// `ROLAP_BIND=` does not fail the whole server on startup.
fn resolve_bind(bind_var: Option<&str>, port_var: Option<&str>) -> anyhow::Result<SocketAddr> {
    if let Some(raw) = bind_var.map(str::trim).filter(|s| !s.is_empty()) {
        return raw
            .parse()
            .map_err(|e| anyhow::anyhow!("invalid ROLAP_BIND `{raw}`: {e}"));
    }
    if let Some(raw) = port_var.map(str::trim).filter(|s| !s.is_empty()) {
        let port: u16 = raw
            .parse()
            .map_err(|e| anyhow::anyhow!("invalid ROLAP_SERVER_PORT `{raw}`: {e}"))?;
        return Ok(SocketAddr::from(([127, 0, 0, 1], port)));
    }
    DEFAULT_BIND
        .parse()
        .map_err(|e| anyhow::anyhow!("invalid DEFAULT_BIND `{DEFAULT_BIND}`: {e}"))
}

/// Decide whether a bind address may serve plaintext or requires TLS.
///
/// Loopback is the only place cleartext is allowed: that is a developer run on
/// the same machine. Any non-loopback address must have a certificate, and a
/// certificate without its key (or the reverse) is a misconfiguration rather
/// than a hint.
///
/// `trust_proxy` exists for a reverse proxy on the *same host*: it only changes
/// the refusal message, because a loopback bind already needs no TLS config.
/// It is deliberately not an escape hatch — `ROLAP_TRUST_PROXY=1` plus a
/// non-loopback bind is still refused.
fn bind_policy(
    bind: SocketAddr,
    cert: Option<&str>,
    key: Option<&str>,
    trust_proxy: bool,
) -> anyhow::Result<TlsMode> {
    let has_cert = cert.is_some();
    let has_key = key.is_some();

    // Both or neither: a lone cert or key is a misconfiguration, not a hint.
    if has_cert != has_key {
        anyhow::bail!(
            "both ROLAP_TLS_CERT and ROLAP_TLS_KEY are required \
             (got only {}); HTTPS cannot start with half a pair",
            if has_cert {
                "ROLAP_TLS_CERT"
            } else {
                "ROLAP_TLS_KEY"
            }
        );
    }

    let is_loopback = bind.ip().is_loopback();

    match (is_loopback, has_cert) {
        // Developer loopback run without TLS: allowed, expected.
        (true, false) => Ok(TlsMode::Plain),
        // Loopback with TLS: fine, encrypts even local traffic.
        (true, true) => Ok(TlsMode::Tls),
        // Remote bind with TLS: required and satisfied.
        (false, true) => Ok(TlsMode::Tls),
        // Remote bind without TLS: refused. A reverse proxy on the same host
        // terminates TLS and forwards to a loopback bind; it is not a licence
        // to speak cleartext on a network interface.
        (false, false) => {
            let proxy_note = if trust_proxy {
                " ROLAP_TRUST_PROXY=1 does not change this: put the proxy on this \
                 host and bind it to loopback."
            } else {
                ""
            };
            anyhow::bail!(
                "refusing to serve cleartext on {bind}: \
                 set ROLAP_TLS_CERT and ROLAP_TLS_KEY, \
                 or bind loopback with ROLAP_BIND=127.0.0.1:8081.{proxy_note}"
            )
        }
    }
}

/// Load a rustls server config from PEM certificate and private key files.
///
/// The crypto provider is named explicitly instead of using
/// `ServerConfig::builder()`: that call panics when more than one provider is
/// linked, and `aws-lc-sys` is already in the graph through
/// `clickhouse-arrow`'s rustls — `axum-server`'s `tls-rustls` feature turns the
/// same provider on for us, so naming it costs no extra build.
///
/// ALPN advertises HTTP/1.1 only. Excel/MSOLAP and Power BI connect over
/// HTTP/1.1, and restricting ALPN means a client cannot negotiate h2 and then
/// meet a code path nothing in this repository has exercised.
///
/// Errors name the file *path* and the rustls/IO error. The key bytes are never
/// part of a message (SPEC §2.6).
fn load_tls_config(cert_path: &str, key_path: &str) -> anyhow::Result<Arc<rustls::ServerConfig>> {
    let cert_file = std::fs::File::open(cert_path)
        .map_err(|e| anyhow::anyhow!("cannot open ROLAP_TLS_CERT {cert_path}: {e}"))?;
    let mut cert_reader = std::io::BufReader::new(cert_file);
    let certs: Vec<rustls::pki_types::CertificateDer<'static>> =
        rustls_pemfile::certs(&mut cert_reader)
            .map(|r| r.map_err(|e| anyhow::anyhow!("cannot parse cert: {e}")))
            .collect::<anyhow::Result<Vec<_>>>()?;
    if certs.is_empty() {
        anyhow::bail!("ROLAP_TLS_CERT {cert_path} contains no certificates");
    }

    let key_file = std::fs::File::open(key_path)
        .map_err(|e| anyhow::anyhow!("cannot open ROLAP_TLS_KEY {key_path}: {e}"))?;
    let mut key_reader = std::io::BufReader::new(key_file);
    let key = rustls_pemfile::private_key(&mut key_reader)
        .map_err(|e| anyhow::anyhow!("cannot parse ROLAP_TLS_KEY {key_path}: {e}"))?
        .ok_or_else(|| anyhow::anyhow!("ROLAP_TLS_KEY {key_path} contains no private key"))?;

    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| anyhow::anyhow!("invalid TLS protocol versions: {e}"))?
    .with_no_client_auth()
    .with_single_cert(certs, key)
    .map_err(|e| anyhow::anyhow!("invalid TLS certificate/key pair ({cert_path}): {e}"))?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// Where the server writes its log.
///
/// Deliberately *not* `%TEMP%`: a Windows service running as `LocalSystem` has
/// `%TEMP%` = `C:\Windows\Temp`, which an administrator never looks in and
/// cleanup may empty. A service writes beside its data instead. `ROLAP_LOG_DIR`
/// wins, then the platform data directory, and `%TEMP%` remains the last resort
/// so an unprivileged developer run still logs somewhere rather than nowhere.
fn server_log_dir() -> std::path::PathBuf {
    if let Some(dir) = std::env::var_os("ROLAP_LOG_DIR") {
        let path = std::path::PathBuf::from(dir);
        if !path.as_os_str().is_empty() {
            return path;
        }
    }

    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    #[cfg(windows)]
    if let Some(program_data) = std::env::var_os("ProgramData") {
        candidates.push(
            std::path::PathBuf::from(program_data)
                .join("rolap")
                .join("logs"),
        );
    }
    #[cfg(not(windows))]
    candidates.push(std::path::PathBuf::from("/var/log/rolap"));

    for candidate in candidates {
        // Unwritable for this account (a normal user on Windows, a non-root
        // run on Linux) - try the next, and never fail startup over logging.
        if std::fs::create_dir_all(&candidate).is_ok() {
            return candidate;
        }
    }
    std::env::temp_dir()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Centralized logging first, so everything after this point is recorded.
    // The server has no OlapAssist.yaml, so it resolves its own directory (see
    // `server_log_dir`) with a distinct prefix, so its logs never collide with
    // the desktop app's app.log. The size cap keeps one busy day bounded.
    let log_dir = rolap_logging::init(
        Some(&server_log_dir()),
        SERVER_LOG_PREFIX,
        Some(SERVER_LOG_MAX_BYTES),
        rolap_logging::DEFAULT_RETENTION_DAYS,
    );
    // Route any Rust panic into the same log file so a crash leaves a trace
    // instead of vanishing silently (a C segfault still can't be caught here,
    // but this catches anything Rust-side).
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

    // Bind policy: ROLAP_BIND (full addr:port), else ROLAP_SERVER_PORT on
    // loopback, else loopback:8081. TLS is required for non-loopback binds.
    let bind_env = std::env::var("ROLAP_BIND").ok();
    let port_env = std::env::var("ROLAP_SERVER_PORT").ok();
    if port_env.as_deref().is_some_and(|p| !p.trim().is_empty())
        && bind_env.as_deref().is_none_or(|b| b.trim().is_empty())
    {
        tracing::info!(
            "ROLAP_SERVER_PORT binds loopback only; set ROLAP_BIND=addr:port (+ ROLAP_TLS_CERT/KEY) to expose the server"
        );
    }
    let bind = resolve_bind(bind_env.as_deref(), port_env.as_deref())?;
    let cert = std::env::var("ROLAP_TLS_CERT").ok();
    let key = std::env::var("ROLAP_TLS_KEY").ok();
    let trust_proxy = std::env::var("ROLAP_TRUST_PROXY")
        .map(|v| v.trim() == "1")
        .unwrap_or(false);

    let tls_mode = bind_policy(bind, cert.as_deref(), key.as_deref(), trust_proxy)?;
    if trust_proxy {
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
            axum::serve(listener, app).await?;
        }
        TlsMode::Tls => {
            let cert_path = cert.as_deref().expect("bind_policy ensures cert is Some");
            let key_path = key.as_deref().expect("bind_policy ensures key is Some");
            let tls_config = load_tls_config(cert_path, key_path)?;
            tracing::info!(
                bind = %bind,
                tls = "on",
                cert = %cert_path,
                "rolap-server listening on https://{bind} (xmla endpoint at /xmla)"
            );
            let config = axum_server::tls_rustls::RustlsConfig::from_config(tls_config);
            axum_server::bind_rustls(bind, config)
                .serve(app.into_make_service())
                .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(s: &str) -> SocketAddr {
        s.parse().expect("test address parses")
    }

    // -- listen address resolution -----------------------------------------

    #[test]
    fn bind_wins_then_port_then_the_loopback_default() {
        assert_eq!(
            resolve_bind(Some("10.0.0.5:9000"), Some("1234")).expect("bind wins"),
            addr("10.0.0.5:9000"),
            "ROLAP_BIND is the full address and must beat ROLAP_SERVER_PORT"
        );
        assert_eq!(
            resolve_bind(None, Some("1234")).expect("port"),
            addr("127.0.0.1:1234"),
            "the legacy port keeps working"
        );
        assert_eq!(
            resolve_bind(None, None).expect("default"),
            addr(DEFAULT_BIND),
            "the default is loopback, not 0.0.0.0"
        );
    }

    /// A shell that exports `ROLAP_BIND=` (or a service unit that substitutes an
    /// empty value) must fall through to the next source, not kill the server.
    #[test]
    fn empty_variables_are_treated_as_unset() {
        assert_eq!(
            resolve_bind(Some("   "), Some("1234")).expect("port after blank bind"),
            addr("127.0.0.1:1234")
        );
        assert_eq!(
            resolve_bind(Some(""), Some(" ")).expect("default after two blanks"),
            addr(DEFAULT_BIND)
        );
    }

    /// The legacy port variable must never be a way to expose the server: a port
    /// carries no certificate, so it can only mean loopback.
    #[test]
    fn legacy_port_binds_loopback_only() {
        let bind = resolve_bind(None, Some("8081")).expect("port");
        assert!(
            bind.ip().is_loopback(),
            "ROLAP_SERVER_PORT must not produce a network bind, got {bind}"
        );
    }

    #[test]
    fn invalid_values_name_the_variable_they_came_from() {
        let bind_err = resolve_bind(Some("not-an-addr"), None)
            .expect_err("bad ROLAP_BIND")
            .to_string();
        assert!(
            bind_err.contains("ROLAP_BIND") && bind_err.contains("not-an-addr"),
            "{bind_err}"
        );

        let port_err = resolve_bind(None, Some("99999"))
            .expect_err("out-of-range port")
            .to_string();
        assert!(
            port_err.contains("ROLAP_SERVER_PORT") && port_err.contains("99999"),
            "{port_err}"
        );
    }

    // -- bind policy matrix (SPEC §2.3) -------------------------------------

    #[test]
    fn loopback_without_tls_is_plain() {
        for bind in ["127.0.0.1:8081", "[::1]:8081"] {
            assert_eq!(
                bind_policy(addr(bind), None, None, false).expect("plain loopback"),
                TlsMode::Plain,
                "{bind}"
            );
        }
    }

    #[test]
    fn any_bind_with_a_certificate_is_tls() {
        for bind in ["127.0.0.1:8081", "0.0.0.0:8081", "192.168.1.10:8081"] {
            assert_eq!(
                bind_policy(addr(bind), Some("c.pem"), Some("k.pem"), false).expect("tls"),
                TlsMode::Tls,
                "{bind}"
            );
        }
    }

    /// SPEC §2.4: the refusal must name the address, both variables, and the
    /// loopback alternative. A bare "TLS required" is not enough.
    #[test]
    fn cleartext_off_loopback_is_refused_with_an_actionable_message() {
        let err = bind_policy(addr("0.0.0.0:8081"), None, None, false)
            .expect_err("must refuse")
            .to_string();
        assert!(err.contains("0.0.0.0:8081"), "names the address: {err}");
        assert!(err.contains("ROLAP_TLS_CERT"), "names the cert var: {err}");
        assert!(err.contains("ROLAP_TLS_KEY"), "names the key var: {err}");
        assert!(
            err.contains("127.0.0.1"),
            "names the loopback alternative: {err}"
        );
    }

    /// SPEC §2.5: `ROLAP_TRUST_PROXY=1` does not waive TLS off loopback.
    #[test]
    fn trust_proxy_does_not_waive_tls_off_loopback() {
        let err = bind_policy(addr("0.0.0.0:8081"), None, None, true)
            .expect_err("still refused")
            .to_string();
        assert!(
            err.contains("ROLAP_TRUST_PROXY"),
            "the refusal must say why the flag did not help: {err}"
        );
        // ...and it changes nothing about the loopback case either.
        assert_eq!(
            bind_policy(addr("127.0.0.1:8081"), None, None, true).expect("plain"),
            TlsMode::Plain
        );
    }

    #[test]
    fn half_a_certificate_pair_is_refused_and_names_the_missing_half() {
        let only_cert = bind_policy(addr("127.0.0.1:8081"), Some("c.pem"), None, false)
            .expect_err("cert without key")
            .to_string();
        assert!(
            only_cert.contains("ROLAP_TLS_CERT") && only_cert.contains("ROLAP_TLS_KEY"),
            "{only_cert}"
        );

        let only_key = bind_policy(addr("127.0.0.1:8081"), None, Some("k.pem"), false)
            .expect_err("key without cert")
            .to_string();
        assert!(
            only_key.contains("ROLAP_TLS_CERT") && only_key.contains("ROLAP_TLS_KEY"),
            "{only_key}"
        );
    }

    // -- TLS material loading ----------------------------------------------

    /// A scratch directory per test, so two tests never share PEM files.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rolap-tls-{}-{}-{name}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// SPEC §2.6: a load failure reports the path and the error, never the PEM.
    #[test]
    fn a_missing_certificate_file_names_the_variable_and_path() {
        let dir = scratch("missing");
        let missing = dir.join("nope.pem");
        let err = load_tls_config(&missing.to_string_lossy(), &missing.to_string_lossy())
            .expect_err("missing file")
            .to_string();
        assert!(err.contains("ROLAP_TLS_CERT"), "{err}");
        assert!(err.contains("nope.pem"), "names the path: {err}");
        assert!(!err.contains("BEGIN"), "never echoes PEM: {err}");
    }

    #[test]
    fn a_certificate_file_without_certificates_is_an_error() {
        let dir = scratch("empty");
        let cert = dir.join("cert.pem");
        let key = dir.join("key.pem");
        std::fs::write(&cert, b"# nothing here\n").expect("write cert");
        std::fs::write(&key, b"# nothing here\n").expect("write key");
        let err = load_tls_config(&cert.to_string_lossy(), &key.to_string_lossy())
            .expect_err("no certificates")
            .to_string();
        assert!(err.contains("no certificates"), "{err}");
    }

    #[test]
    fn a_generated_self_signed_pair_loads_and_advertises_http11_only() {
        let dir = scratch("pair");
        let pair = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])
            .expect("generate self-signed pair");
        let cert = dir.join("cert.pem");
        let key = dir.join("key.pem");
        std::fs::write(&cert, pair.cert.pem()).expect("write cert");
        std::fs::write(&key, pair.key_pair.serialize_pem()).expect("write key");

        let config = load_tls_config(&cert.to_string_lossy(), &key.to_string_lossy())
            .expect("valid pair loads");
        assert_eq!(
            config.alpn_protocols,
            vec![b"http/1.1".to_vec()],
            "ALPN must not offer a protocol this server has never served"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
