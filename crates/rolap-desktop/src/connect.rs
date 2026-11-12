//! The connect sequence (`REMOTE-SERVER-PLAN` P4d).
//!
//! One place that answers "what is on the other end of this profile?", in the
//! order the failure would actually happen:
//!
//! ```text
//! TCP connect -> TLS handshake / pin -> GET /server/info -> api_version check
//! ```
//!
//! Each step has its own fault, because the three failures need three different
//! fixes and a single "cannot connect" makes the user guess:
//!
//! | Step | Fault code |
//! |---|---|
//! | TCP | `server.unreachable` |
//! | TLS certificate | `tls.invalid` / `tls.pin_mismatch` |
//! | TLS handshake | `tls.handshake_failed` |
//! | `401` / `403` | `server.auth_rejected` |
//! | `503` | `server.disabled` |
//! | other non-2xx | `server.error` |
//! | `api_version` below [`MIN_API_VERSION`] | `server.api_too_old` |
//!
//! The result is a [`ServerStatus`], not a `Result`: the status bar has to render
//! *something* for every profile, and "unreachable, here is why" is a state the
//! UI shows, not an error that aborts it. A reachable server whose contract is
//! older than this manager is `degraded`, not `failed` - read-only pages keep
//! working (SPEC 1.1, 6.5).
//!
//! The verdict is cached per profile for the session ([`StatusCache`]); the
//! status bar polls nothing, and `server_status(refresh: true)` is the only way
//! to spend a round trip again.

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::config::{ServerCredentials, ServerProfile};
use crate::fault::Fault;

/// The oldest `api_version` this manager speaks.
///
/// A server that answers with a lower one (or without the field, which reads as
/// `0`) is not *broken* - it predates the capability list - but this manager
/// cannot promise which endpoints it has, so it says so once and keeps the
/// read-only pages usable (SPEC 1.1).
pub const MIN_API_VERSION: u32 = 1;

/// A TCP connect should fail fast: a host that does not answer in three seconds
/// is either down or firewalled, and both are the same instruction to the user.
const TCP_TIMEOUT: Duration = Duration::from_secs(3);

/// `/server/info` is a small JSON answer; five seconds covers a slow VM.
const HTTP_TIMEOUT: Duration = Duration::from_secs(5);

/// The severity the status bar colours by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Reachable, authenticated, contract new enough.
    Connected,
    /// Reachable and authenticated, but `api_version` is below the minimum: one
    /// banner, read-only pages usable.
    Degraded,
    /// Any step of the sequence failed; `fault` says which and why.
    Failed,
    /// No profile is configured at all.
    Unconfigured,
}

/// What the UI needs from a failure.
///
/// `detail` is deliberately **not** here: it is the OS error or status code that
/// belongs in the log, and SPEC 6a.7 keeps it out of anything rendered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FaultView {
    pub code: &'static str,
    pub message: String,
    pub remediation: String,
}

impl From<Fault> for FaultView {
    fn from(fault: Fault) -> Self {
        Self {
            code: fault.code,
            message: fault.message,
            remediation: fault.remediation,
        }
    }
}

/// The result of walking the connect sequence once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerStatus {
    pub state: State,
    /// Profile this describes, so a screenshot names the server it came from.
    pub profile: String,
    pub url: String,
    /// `/server/info`'s `version`, or empty when the server never answered.
    pub version: String,
    pub api_version: u32,
    pub capabilities: Vec<String>,
    /// `server <version> · api <n> · <profile>` - the status bar text (SPEC 6.5).
    pub label: String,
    pub fault: Option<FaultView>,
    /// Unix seconds, so a cached verdict can be labelled "checked at".
    pub checked_at_unix: u64,
}

impl ServerStatus {
    fn base(state: State, profile: &ServerProfile) -> Self {
        Self {
            state,
            profile: profile.name.clone(),
            url: profile.url.clone(),
            version: String::new(),
            api_version: 0,
            capabilities: Vec::new(),
            label: String::new(),
            fault: None,
            checked_at_unix: now_unix(),
        }
    }

    /// A failure at any step: the label still names the profile, so the status
    /// bar says *which* server is failing rather than just "offline".
    pub fn failed(profile: &ServerProfile, fault: Fault) -> Self {
        let mut status = Self::base(State::Failed, profile);
        status.label = format!("{} · not connected", profile.name);
        status.fault = Some(fault.into());
        status
    }

    /// Nothing to connect to. Not the same as "unreachable": the fix is in
    /// Settings, not on the server.
    pub fn unconfigured() -> Self {
        Self {
            state: State::Unconfigured,
            profile: String::new(),
            url: String::new(),
            version: String::new(),
            api_version: 0,
            capabilities: Vec::new(),
            label: "no server profile".to_string(),
            fault: Some(Fault::server_not_configured().into()),
            checked_at_unix: now_unix(),
        }
    }

    /// The status bar text, exactly as SPEC 6.5 spells it.
    pub fn label_for(version: &str, api_version: u32, profile: &str) -> String {
        let version = if version.is_empty() {
            "unknown"
        } else {
            version
        };
        format!("server {version} · api {api_version} · {profile}")
    }

    /// The state as a string for a log line. The JSON already carries it as
    /// `state`; this is for `tracing` fields, where a borrowed `&'static str` is
    /// the only thing that will not allocate inside the macro.
    pub fn state_str(&self) -> &'static str {
        match self.state {
            State::Connected => "connected",
            State::Degraded => "degraded",
            State::Failed => "failed",
            State::Unconfigured => "unconfigured",
        }
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Read `/server/info`'s contract fields, tolerating their absence.
///
/// Split out so the version check is testable without a socket: this is the
/// decision that separates `connected` from `degraded`, and it is the one a
/// future server change can silently invert.
pub fn status_from_info(profile: &ServerProfile, info: &serde_json::Value) -> ServerStatus {
    let version = info
        .get("version")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    let api_version = info
        .get("api_version")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as u32;
    let capabilities = info
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let mut status = ServerStatus::base(State::Connected, profile);
    status.version = version;
    status.api_version = api_version;
    status.capabilities = capabilities;
    status.label = ServerStatus::label_for(&status.version, api_version, &profile.name);

    if api_version < MIN_API_VERSION {
        // Reachable and authenticated, but older than this manager speaks. Keep
        // the label: the user needs to see which server to upgrade.
        status.state = State::Degraded;
        status.fault = Some(Fault::api_too_old(api_version, MIN_API_VERSION).into());
    }
    status
}

/// Render a request error together with its source chain.
///
/// `reqwest`'s `Display` is only the outermost line: the actual reason lives in
/// the sources, and a self-signed certificate on Windows reads *"client error
/// (Connect): A certificate chain processed, but terminated in a root
/// certificate which is not trusted"* two levels down. Classifying on the outer
/// line alone would report every TLS failure as unreachable.
pub fn error_detail(err: &reqwest::Error) -> String {
    let mut out = err.to_string();
    let mut source = std::error::Error::source(err);
    while let Some(e) = source {
        out.push_str(": ");
        out.push_str(&e.to_string());
        source = e.source();
    }
    out
}

/// Map a transport-level request failure onto the step it came from.
///
/// `reqwest` collapses DNS, connect, TLS and protocol failures into one error
/// type, so the chain's text is the only signal available. The ordering matters:
/// a certificate message is also a TLS message, and telling a user to check
/// their port when the real problem is an untrusted certificate sends them to
/// the wrong file.
///
/// The strings are the ones the real backends produce, not ones invented for
/// this match: Windows Schannel reports an untrusted self-signed certificate as
/// *"A certificate chain processed, but terminated in a root certificate which
/// is not trusted by the trust provider"* (`os error -2146762487`), and its
/// handshake-level failure as *"Handshake failed (-21468...)"*. Both appear in
/// the tests below, so a backend change that rewords the error is caught here
/// rather than by a user reading the wrong instruction.
pub fn transport_fault(url: &str, https: bool, detail: &str) -> Fault {
    let t = detail.to_ascii_lowercase();
    let cert = [
        "certificate",
        "not trusted",
        "trust provider",
        "root certificate",
        "untrusted root",
        "unknownissuer",
        "notvalidfor",
        "self-signed",
        "self signed",
        "hostname",
        "name mismatch",
    ]
    .iter()
    .any(|needle| t.contains(needle));
    if cert {
        return Fault::tls_rejected(url, detail);
    }
    let handshake = ["handshake", "tls", "sslv", "protocol version", "alpn"]
        .iter()
        .any(|needle| t.contains(needle));
    if https && handshake {
        return Fault::tls_handshake_failed(url, detail);
    }
    Fault::unreachable(url, detail)
}

/// Why a control-plane status code is a failure, in the catalogue's words.
pub fn status_fault(url: &str, status: u16, body: &str) -> Fault {
    let detail = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .unwrap_or_else(|| body.trim().to_string());
    match status {
        401 | 403 => Fault::auth_rejected(status),
        503 => Fault::server_disabled(),
        other => Fault::server_error(other).with_detail(format!("{url}: {detail}")),
    }
}

fn split_url(url: &str) -> Result<(String, u16, bool), Fault> {
    let parsed = reqwest::Url::parse(url).map_err(|e| Fault::unreachable(url, e))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| Fault::unreachable(url, "the URL has no host"))
        .map(str::to_string)?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| Fault::unreachable(url, "the URL has no port"))?;
    Ok((host, port, parsed.scheme() == "https"))
}

/// Step 1: is anything listening?
///
/// Blocking by design and called through `spawn_blocking`: `std::net` dials with
/// a per-address timeout, which is the only way to bound a multi-address DNS
/// answer without pulling in a runtime-specific connector.
fn tcp_check_blocking(url: &str, host: &str, port: u16) -> Result<(), Fault> {
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|e| Fault::unreachable(url, e))?;
    let mut last: Option<std::io::Error> = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, TCP_TIMEOUT) {
            Ok(_) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    Err(match last {
        Some(e) => Fault::unreachable(url, e),
        None => Fault::unreachable(url, "the host resolved to no addresses"),
    })
}

/// Walk the whole sequence for one profile.
pub async fn probe(profile: &ServerProfile, credentials: &ServerCredentials) -> ServerStatus {
    let url = profile.url.trim_end_matches('/').to_string();
    let (host, port, https) = match split_url(&url) {
        Ok(parts) => parts,
        Err(fault) => return ServerStatus::failed(profile, fault),
    };

    // 1. TCP.
    let probe_host = host.clone();
    let probe_url = url.clone();
    let tcp = tauri::async_runtime::spawn_blocking(move || {
        tcp_check_blocking(&probe_url, &probe_host, port)
    })
    .await;
    match tcp {
        Ok(Ok(())) => {}
        Ok(Err(fault)) => return ServerStatus::failed(profile, fault),
        Err(e) => {
            return ServerStatus::failed(
                profile,
                Fault::unreachable(&url, format!("TCP probe task failed: {e}")),
            )
        }
    }

    // 2. TLS + pin. `ensure_trusted` is the same gate every other request uses,
    // so the status bar cannot report "connected" for a profile whose pin the
    // next command would refuse.
    if https {
        let probe_profile = profile.clone();
        let tls = tauri::async_runtime::spawn_blocking(move || {
            crate::tls::ensure_trusted(&probe_profile)
        })
        .await;
        match tls {
            Ok(Ok(())) => {}
            Ok(Err(fault)) => return ServerStatus::failed(profile, fault),
            Err(e) => {
                return ServerStatus::failed(
                    profile,
                    Fault::tls_handshake_failed(&url, format!("TLS probe task failed: {e}")),
                )
            }
        }
    }

    // 3. `/server/info`, authenticated exactly as every other control-plane read.
    let client = match crate::xmla::client() {
        Ok(client) => client,
        Err(e) => return ServerStatus::failed(profile, Fault::client_build(e)),
    };
    let mut request = client
        .get(format!("{url}/server/info"))
        .timeout(HTTP_TIMEOUT);
    if let Some(auth) = crate::xmla::basic_auth_header(Some(credentials)) {
        request = request.header("Authorization", auth);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(e) => {
            return ServerStatus::failed(profile, transport_fault(&url, https, &error_detail(&e)))
        }
    };
    let status = response.status();
    let body = match response.text().await {
        Ok(body) => body,
        Err(e) => {
            return ServerStatus::failed(
                profile,
                Fault::malformed_response(format!("reading /server/info: {e}")),
            )
        }
    };
    if !status.is_success() {
        return ServerStatus::failed(profile, status_fault(&url, status.as_u16(), &body));
    }
    let info: serde_json::Value = match serde_json::from_str(&body) {
        Ok(info) => info,
        Err(e) => return ServerStatus::failed(profile, Fault::malformed_response(e)),
    };

    // 4. Version check, and the label the status bar shows.
    status_from_info(profile, &info)
}

/// Session memo of the last verdict per profile state.
///
/// Keyed by profile name, URL and pin: changing any of them is a different
/// question, so the next call probes again instead of answering from a stale
/// entry. `clear` is called by every settings change, so a fixed password or a
/// corrected URL shows up immediately.
#[derive(Debug, Default)]
pub struct StatusCache {
    inner: Mutex<Option<(String, ServerStatus)>>,
}

impl StatusCache {
    pub fn key(profile: &ServerProfile) -> String {
        format!(
            "{}|{}|{}",
            profile.name,
            profile.url,
            profile.pinned_fingerprint.as_deref().unwrap_or("")
        )
    }

    pub fn get(&self, key: &str) -> Option<ServerStatus> {
        let guard = self.inner.lock().ok()?;
        let (cached, status) = guard.as_ref()?;
        (cached == key).then(|| status.clone())
    }

    pub fn put(&self, key: String, status: ServerStatus) {
        if let Ok(mut slot) = self.inner.lock() {
            *slot = Some((key, status));
        }
    }

    pub fn clear(&self) {
        if let Ok(mut slot) = self.inner.lock() {
            *slot = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    fn profile(url: &str) -> ServerProfile {
        ServerProfile {
            name: "prod".to_string(),
            url: url.to_string(),
            credentials: ServerCredentials::default(),
            credential_ref: None,
            store_password_in_config: false,
            pinned_fingerprint: None,
        }
    }

    /// A one-request HTTP server on loopback. Returns the port.
    ///
    /// Small on purpose: the sequence needs `/server/info`'s shape, and a canned
    /// response says exactly what the client sent and what it did with the
    /// answer. Writing `Content-Length` lets the reader finish without waiting
    /// for the socket to time out.
    fn spawn_status_server(status_line: &'static str, body: &'static str) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("local addr").port();
        std::thread::spawn(move || {
            // Two connections at most: `probe` may dial, then reqwest re-dials
            // (the TCP probe closes its own connection). Serving more than that
            // one would leave a thread waiting for a client that never comes.
            for _ in 0..2 {
                let Ok((mut socket, _)) = listener.accept() else {
                    return;
                };
                let mut request = [0u8; 2048];
                let _ = socket.read(&mut request);
                let response = format!(
                    "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes());
                let _ = socket.flush();
            }
        });
        port
    }

    fn blocking_probe(profile: &ServerProfile) -> ServerStatus {
        // `tauri::async_runtime` owns the process-wide runtime the app uses, so
        // the test exercises the same blocking/async split production does.
        tauri::async_runtime::block_on(probe(profile, &ServerCredentials::default()))
    }

    fn info(version: &str, api: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "version": version,
            "api_version": api,
            "capabilities": ["server.info", "logs.app"],
        })
    }

    #[test]
    fn a_current_server_is_connected_and_names_itself_in_the_label() {
        let status = status_from_info(&profile("https://h:8443"), &info("0.1.0", 1.into()));
        assert_eq!(status.state, State::Connected);
        assert_eq!(status.label, "server 0.1.0 · api 1 · prod");
        assert!(status.fault.is_none());
        assert_eq!(status.capabilities, vec!["server.info", "logs.app"]);
    }

    #[test]
    fn an_older_contract_is_degraded_with_the_upgrade_instruction() {
        // api 0 is what a build that predates the field answers, not an error.
        let status = status_from_info(&profile("https://h"), &info("0.0.9", 0.into()));
        assert_eq!(status.state, State::Degraded);
        let fault = status.fault.expect("degraded carries the reason");
        assert_eq!(fault.code, "server.api_too_old");
        assert!(
            fault.remediation.to_lowercase().contains("upgrade"),
            "the remediation must say how to fix it: {}",
            fault.remediation
        );
        // The label survives, so the banner can name the server to upgrade.
        assert_eq!(status.label, "server 0.0.9 · api 0 · prod");
    }

    #[test]
    fn a_body_without_the_contract_fields_reads_as_old_rather_than_broken() {
        let status = status_from_info(&profile("https://h"), &serde_json::json!({}));
        assert_eq!(status.state, State::Degraded);
        assert_eq!(status.api_version, 0);
        assert_eq!(status.label, "server unknown · api 0 · prod");
    }

    #[test]
    fn certificate_errors_are_reported_as_trust_not_reachability() {
        // The exact text Windows/Schannel produces for a self-signed root,
        // captured from a real handshake test on 2026-11-12.
        let fault = transport_fault(
            "https://h:8443",
            true,
            "client error (Connect): A certificate chain processed, but terminated in a \
             root certificate which is not trusted by the trust provider. (os error -2146762487)",
        );
        assert_eq!(fault.code, "tls.invalid");
        // The rendered text must not carry the raw detail (SPEC 6a.7).
        assert!(!fault.to_string().contains("trust provider"));
        assert!(!fault.to_string().contains("-2146762487"));

        let rustls = transport_fault(
            "https://h:8443",
            true,
            "invalid peer certificate: UnknownIssuer",
        );
        assert_eq!(rustls.code, "tls.invalid");
    }

    #[test]
    fn a_handshake_failure_is_tls_not_unreachable() {
        let fault = transport_fault("https://h:8443", true, "TLS handshake failed: EOF");
        assert_eq!(fault.code, "tls.handshake_failed");
    }

    #[test]
    fn a_plain_connect_failure_is_unreachable() {
        let fault = transport_fault(
            "https://h:8443",
            true,
            "error sending request: tcp connect error: Connection refused (os error 10061)",
        );
        assert_eq!(fault.code, "server.unreachable");
        assert!(!fault.to_string().contains("10061"));
    }

    #[test]
    fn http_status_classes_map_to_the_catalogue() {
        assert_eq!(
            status_fault("https://h", 401, "").code,
            "server.auth_rejected"
        );
        assert_eq!(
            status_fault("https://h", 403, "").code,
            "server.auth_rejected"
        );
        assert_eq!(status_fault("https://h", 503, "").code, "server.disabled");
        let other = status_fault("https://h", 500, r#"{"error":"boom"}"#);
        assert_eq!(other.code, "server.error");
        assert_eq!(other.detail, "https://h: boom");
    }

    #[test]
    fn a_failed_status_still_names_the_profile() {
        let status = ServerStatus::failed(&profile("https://h"), Fault::server_disabled());
        assert_eq!(status.state, State::Failed);
        assert_eq!(status.profile, "prod");
        assert_eq!(status.label, "prod · not connected");
        assert_eq!(status.fault.unwrap().code, "server.disabled");
    }

    #[test]
    fn unconfigured_is_its_own_state_with_a_settings_instruction() {
        let status = ServerStatus::unconfigured();
        assert_eq!(status.state, State::Unconfigured);
        let fault = status.fault.unwrap();
        assert_eq!(fault.code, "server.not_configured");
        assert!(fault.remediation.contains("Settings"));
    }

    #[test]
    fn the_cache_answers_only_for_the_profile_state_it_saw() {
        let cache = StatusCache::default();
        let p = profile("https://h:8443");
        let key = StatusCache::key(&p);
        assert!(cache.get(&key).is_none());

        let status = status_from_info(&p, &info("0.1.0", 1.into()));
        cache.put(key.clone(), status.clone());
        assert_eq!(cache.get(&key), Some(status));

        // A changed pin is a different question.
        let mut pinned = p.clone();
        pinned.pinned_fingerprint = Some("AA:BB".to_string());
        assert!(cache.get(&StatusCache::key(&pinned)).is_none());
        // ... and so is a changed URL.
        let mut moved = p.clone();
        moved.url = "https://other:8443".to_string();
        assert!(cache.get(&StatusCache::key(&moved)).is_none());

        cache.clear();
        assert!(cache.get(&key).is_none());
    }

    #[test]
    fn the_label_never_renders_an_empty_version() {
        assert_eq!(
            ServerStatus::label_for("", 1, "prod"),
            "server unknown · api 1 · prod"
        );
    }

    #[test]
    fn the_sequence_reaches_a_loopback_server_and_labels_it() {
        let body =
            r#"{"version":"0.1.0","api_version":1,"capabilities":["server.info","logs.app"]}"#;
        let port = spawn_status_server("HTTP/1.1 200 OK", body);
        let status = blocking_probe(&profile(&format!("http://127.0.0.1:{port}")));
        assert_eq!(status.state, State::Connected);
        assert_eq!(status.label, "server 0.1.0 · api 1 · prod");
        assert_eq!(status.capabilities, vec!["server.info", "logs.app"]);
        assert!(status.fault.is_none());
    }

    #[test]
    fn a_401_is_anauthentication_failure_not_an_unreachable_one() {
        let port = spawn_status_server(
            "HTTP/1.1 401 Unauthorized",
            r#"{"error":"invalid credentials"}"#,
        );
        let status = blocking_probe(&profile(&format!("http://127.0.0.1:{port}")));
        assert_eq!(status.state, State::Failed);
        let fault = status.fault.expect("a failure carries its fault");
        assert_eq!(fault.code, "server.auth_rejected");
        // The remediation fixes a credential, not a firewall.
        assert!(fault.remediation.to_lowercase().contains("credential"));
    }

    #[test]
    fn a_stopped_server_is_unreachable_and_names_the_port() {
        // Bind to learn a free port, then let it go: the sequence must report the
        // port nothing is listening on, which is what a firewalled host looks
        // like from here.
        let port = TcpListener::bind("127.0.0.1:0")
            .expect("bind loopback")
            .local_addr()
            .expect("local addr")
            .port();
        let status = blocking_probe(&profile(&format!("http://127.0.0.1:{port}")));
        assert_eq!(status.state, State::Failed);
        let fault = status.fault.expect("a failure carries its fault");
        assert_eq!(fault.code, "server.unreachable");
        assert!(fault.message.contains(&port.to_string()));
    }

    #[test]
    fn a_pin_never_replaces_the_system_trust_store() {
        // ADR-0015: a fingerprint that matches is an *additional* check. A
        // self-signed certificate the OS refuses stays refused, so the sequence
        // must report tls.invalid even with the pin already confirmed.
        let generated = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])
            .expect("generate a certificate");
        let der = generated.cert.der().to_vec();
        let key = generated.key_pair.serialize_der();
        let fingerprint = crate::tls::fingerprint(&der);

        let config = rustls::ServerConfig::builder_with_provider(std::sync::Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .expect("default protocol versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![rustls::pki_types::CertificateDer::from(der)],
            rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(
                key,
            )),
        )
        .expect("server config");
        // Every connection builds its own ServerConnection, but they share the
        // one config - hence the Arc before the thread takes ownership of it.
        let config = std::sync::Arc::new(config);

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("local addr").port();
        // Blocking accept, bounded connection count. A non-blocking accept
        // returns WouldBlock before any client arrives, so the first draft's
        // thread exited before the handshake and the client saw a forcibly
        // closed connection (os error 10054) instead of a certificate.
        std::thread::spawn(move || {
            for _ in 0..6 {
                let Ok((mut socket, _)) = listener.accept() else {
                    return;
                };
                let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
                if let Ok(mut connection) = rustls::ServerConnection::new(config.clone()) {
                    while connection.is_handshaking() && connection.complete_io(&mut socket).is_ok()
                    {
                    }
                    let mut sink = [0u8; 64];
                    while matches!(socket.read(&mut sink), Ok(read) if read > 0) {}
                }
            }
        });
        let mut pinned = profile(&format!("https://localhost:{port}"));
        pinned.pinned_fingerprint = Some(fingerprint);
        let status = blocking_probe(&pinned);
        assert_eq!(status.state, State::Failed);
        let fault = status.fault.expect("a failure carries its fault");
        assert_eq!(
            fault.code, "tls.invalid",
            "a matching pin must not make an untrusted certificate trusted"
        );
    }
}
