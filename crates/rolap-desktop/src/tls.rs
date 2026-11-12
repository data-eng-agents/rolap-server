//! Certificate pinning for a server profile (R5 P4c).
//!
//! The rule the plan states: **trust is the system store by default**, and a pin
//! is an *additional* check the user opts into after confirming the fingerprint
//! out of band. This module is the whole of it:
//!
//! - [`fingerprint`] turns DER leaf bytes into `AA:BB:…` (SHA-256, uppercase,
//!   colon separated) — the same string `openssl x509 -fingerprint -sha256`
//!   prints, so a fingerprint read off the server can be compared by eye;
//! - [`presented_fingerprint`] opens one TLS connection and reports the leaf the
//!   server actually presented, **without** deciding whether to trust it;
//! - [`ensure_trusted`] is the gate the control plane calls: no pin means "the
//!   system store decides", a matching pin means "go", and a changed pin is a
//!   [`Fault`] carrying both values.
//!
//! Why a separate connection rather than reading the certificate off the
//! request the app is about to make: `reqwest` in this crate uses the platform
//! TLS backend (schannel on Windows), which validates against the OS store and
//! never hands the peer certificate back. Pinning through it would mean
//! replacing the platform trust store, which is the opposite of "system store by
//! default". So the probe is a plain `rustls` handshake whose *only* job is to
//! record the leaf; the real request then proceeds under the normal trust rules.
//! A pin that matches does not make an untrusted certificate trusted — it adds a
//! check, it does not remove one.
//!
//! The verdict is cached for the session ([`PinCache`]). A pin is verified on
//! the first control-plane call after a profile's pin, URL or app run changes;
//! re-probing on every poll would add a TLS handshake to each 1.5 s live-log
//! refresh. A renewed certificate means a restarted server, and this app
//! re-verifies on the next start.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::config::ServerProfile;
use crate::fault::Fault;

/// How long a fingerprint probe may take, per socket operation.
///
/// Short on purpose: this runs before a user-visible action, and a server that
/// needs longer than this is unreachable in every sense that matters.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// SHA-256 of a DER certificate, formatted as `AA:BB:…` (95 characters).
pub fn fingerprint(der: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(der);
    let mut out = String::with_capacity(95);
    for (index, byte) in digest.iter().enumerate() {
        if index > 0 {
            out.push(':');
        }
        // Writing into a String cannot fail; the result is ignored deliberately
        // rather than unwrapped, so this stays infallible in signature.
        let _ = write!(out, "{byte:02X}");
    }
    out
}

/// Canonical form of a fingerprint a human typed, pasted or stored.
///
/// Returns `None` for anything that is not 32 bytes of hex: accepting a
/// truncated value would silently pin less than the user thinks, which is worse
/// than refusing to pin at all.
pub fn normalize_fingerprint(raw: &str) -> Option<String> {
    let hex: String = raw
        .chars()
        .filter(|c| !matches!(c, ':' | ' ' | '-' | '\t' | '\n' | '\r'))
        .collect();
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let upper = hex.to_ascii_uppercase();
    Some(
        upper
            .as_bytes()
            .chunks(2)
            .map(|pair| std::str::from_utf8(pair).expect("hex pairs are ASCII"))
            .collect::<Vec<_>>()
            .join(":"),
    )
}

/// Whether two fingerprint strings name the same certificate.
///
/// Case and separators do not matter — a pin pasted from `openssl` (lowercase,
/// colons) must match one this app stored (uppercase). Anything unparseable is
/// a mismatch: "cannot compare" must never mean "trust it".
pub fn fingerprints_match(left: &str, right: &str) -> bool {
    match (normalize_fingerprint(left), normalize_fingerprint(right)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// The fingerprint the server at `url` presents right now.
///
/// This deliberately does **not** validate the chain: reporting the presented
/// certificate is the point, and refusing to look at an untrusted one would make
/// the pin flow impossible to use with exactly the self-signed certificates it
/// exists for. Trust is decided by the caller ([`ensure_trusted`]) and by the
/// system store when the real request is made.
pub fn presented_fingerprint(url: &str) -> Result<String, Fault> {
    let parsed = reqwest::Url::parse(url).map_err(|e| Fault::unreachable(url, e))?;
    if parsed.scheme() != "https" {
        return Err(Fault::pin_not_applicable(url));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| Fault::unreachable(url, "the URL has no host"))?;
    let port = parsed.port_or_known_default().unwrap_or(443);
    let leaf = capture_leaf(url, host, port)?;
    Ok(fingerprint(&leaf))
}

/// Connect, complete a TLS handshake, and hand back the leaf certificate.
fn capture_leaf(url: &str, host: &str, port: u16) -> Result<Vec<u8>, Fault> {
    let addresses: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|e| Fault::unreachable(url, e))?
        .collect();
    if addresses.is_empty() {
        return Err(Fault::unreachable(url, "the host did not resolve"));
    }
    let mut last_error: Option<String> = None;
    let mut socket = None;
    for address in &addresses {
        match TcpStream::connect_timeout(address, PROBE_TIMEOUT) {
            Ok(stream) => {
                socket = Some(stream);
                break;
            }
            Err(e) => last_error = Some(e.to_string()),
        }
    }
    let socket = socket.ok_or_else(|| {
        Fault::unreachable(url, last_error.unwrap_or_else(|| "connect failed".into()))
    })?;
    // A server that completes TCP and then says nothing must not hang the probe
    // forever; the read timeout is what turns it into a fault a user can act on.
    let _ = socket.set_read_timeout(Some(PROBE_TIMEOUT));
    let _ = socket.set_write_timeout(Some(PROBE_TIMEOUT));

    let leaf: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    // The provider is named explicitly rather than through
    // `ClientConfig::builder()`: that call panics when more than one provider is
    // compiled in, which is the case here (`ring` and `aws-lc-rs` both arrive
    // through the workspace). `rolap-server` names the same one.
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| Fault::tls_handshake_failed(url, e))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(RecordingVerifier {
            leaf: leaf.clone(),
            provider,
        }))
        .with_no_client_auth();
    let server_name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|e| Fault::tls_handshake_failed(url, format!("invalid host name: {e}")))?;
    let mut connection = rustls::ClientConnection::new(Arc::new(config), server_name)
        .map_err(|e| Fault::tls_handshake_failed(url, e))?;

    let mut socket = socket;
    while connection.is_handshaking() {
        connection
            .complete_io(&mut socket)
            .map_err(|e| Fault::tls_handshake_failed(url, e))?;
    }

    let recorded = leaf
        .lock()
        .map_err(|_| Fault::tls_handshake_failed(url, "the certificate recorder was poisoned"))?;
    recorded
        .clone()
        .ok_or_else(|| Fault::tls_handshake_failed(url, "the server presented no certificate"))
}

/// Records the leaf certificate and accepts every chain.
///
/// Accepting is not trust: the value it records is compared against the pin, and
/// the connection it made is thrown away. The *real* request still goes through
/// the platform TLS stack, so an untrusted certificate is still an error.
#[derive(Debug)]
struct RecordingVerifier {
    leaf: Arc<Mutex<Option<Vec<u8>>>>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl rustls::client::danger::ServerCertVerifier for RecordingVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if let Ok(mut slot) = self.leaf.lock() {
            *slot = Some(end_entity.to_vec());
        }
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
            &self.provider.signature_verification_algorithms,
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
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Session memo of pins already verified, so the Live log poll does not pay a
/// handshake per request.
#[derive(Debug, Default)]
pub struct PinCache {
    verified: Mutex<Vec<(String, String, String)>>,
    /// How many times the probe actually ran. Tests read it to prove the cache
    /// works; production never looks at it.
    probes: AtomicUsize,
}

impl PinCache {
    /// Verify `profile`'s pin, calling `probe` at most once per profile state.
    ///
    /// `probe` is a parameter rather than a direct call to
    /// [`presented_fingerprint`] so the cache and the comparison can be tested
    /// without a TLS server.
    pub fn verify(
        &self,
        profile: &ServerProfile,
        probe: impl Fn(&str) -> Result<String, Fault>,
    ) -> Result<(), Fault> {
        let pinned = match profile.pinned_fingerprint.as_deref() {
            Some(pinned) => pinned,
            // The default: the system trust store decides, nothing to check.
            None => return Ok(()),
        };
        if !profile
            .url
            .trim()
            .to_ascii_lowercase()
            .starts_with("https://")
        {
            // A pin on an http URL is a configuration mistake, not a pass. Saying
            // so is better than silently not pinning what the user believes is
            // pinned.
            return Err(Fault::pin_not_applicable(&profile.url));
        }
        let key = (
            profile.name.clone(),
            profile.url.clone(),
            normalize_fingerprint(pinned).unwrap_or_else(|| pinned.to_string()),
        );
        if self
            .verified
            .lock()
            .map(|keys| keys.contains(&key))
            .unwrap_or(false)
        {
            return Ok(());
        }
        let presented = probe(&profile.url)?;
        self.probes.fetch_add(1, Ordering::Relaxed);
        if !fingerprints_match(pinned, &presented) {
            return Err(Fault::pin_mismatch(&profile.name, pinned, &presented));
        }
        if let Ok(mut keys) = self.verified.lock() {
            keys.push(key);
        }
        Ok(())
    }

    /// Drop every cached verdict for `profile`, so the next call re-probes.
    pub fn forget(&self, profile: &str) {
        if let Ok(mut keys) = self.verified.lock() {
            keys.retain(|(name, _, _)| name != profile);
        }
    }

    /// How many probes ran. Test-only: it is the assertion that a matching pin
    /// is not re-probed on every request, which is otherwise invisible.
    #[cfg(test)]
    pub fn probes(&self) -> usize {
        self.probes.load(Ordering::Relaxed)
    }
}

/// The process-wide cache.
fn cache() -> &'static PinCache {
    static CACHE: OnceLock<PinCache> = OnceLock::new();
    CACHE.get_or_init(PinCache::default)
}

/// The gate: does this profile's pin match the certificate the server presents?
///
/// A `None` pin is `Ok`, which is what keeps "system store by default" true. A
/// mismatch is [`Fault::pin_mismatch`] — loud, with both values, and no
/// automatic re-pin, because a changed certificate is either an operator's
/// renewal or an attack and only a human can tell which.
pub fn ensure_trusted(profile: &ServerProfile) -> Result<(), Fault> {
    cache().verify(profile, presented_fingerprint)
}

/// Forget the cached verdict for a profile, so a changed pin is checked again.
pub fn forget_pin(profile: &str) {
    cache().forget(profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ServerCredentials;

    fn profile(url: &str, pin: Option<&str>) -> ServerProfile {
        ServerProfile {
            name: "prod".to_string(),
            url: url.to_string(),
            credentials: ServerCredentials::default(),
            credential_ref: None,
            store_password_in_config: false,
            pinned_fingerprint: pin.map(str::to_string),
        }
    }

    const FPR: &str = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89";

    /// The empty-input SHA-256 is a published constant, so this asserts the
    /// digest *and* the formatting rule in one go: a fingerprint that is not
    /// grouped and uppercased cannot be compared with what openssl prints.
    #[test]
    fn fingerprint_is_sha256_in_uppercase_colon_groups() {
        let hex = fingerprint(b"");
        assert_eq!(
            hex,
            "E3:B0:C4:42:98:FC:1C:14:9A:FB:F4:C8:99:6F:B9:24:27:AE:41:E4:64:9B:93:4C:A4:95:99:1B:78:52:B8:55"
        );
        assert_eq!(hex.len(), 95, "32 bytes plus 31 separators");
    }

    /// One byte changes the whole fingerprint. This is the property pinning
    /// relies on, spelled out because it is the only reason a 32-byte comparison
    /// can stand in for a certificate.
    #[test]
    fn fingerprint_changes_with_the_certificate() {
        assert_ne!(fingerprint(b"certificate-a"), fingerprint(b"certificate-b"));
    }

    /// A pasted fingerprint is normalised, not compared as typed: a pin stored
    /// uppercase with colons must match the lowercase output of `openssl`.
    #[test]
    fn normalization_accepts_case_and_separator_variants() {
        let upper = normalize_fingerprint(FPR).expect("valid");
        assert_eq!(upper, FPR);
        let lower = FPR.to_ascii_lowercase();
        assert_eq!(normalize_fingerprint(&lower).as_deref(), Some(FPR));
        let spaced = FPR.replace(':', " ");
        assert_eq!(normalize_fingerprint(&spaced).as_deref(), Some(FPR));
        let bare = FPR.replace(':', "");
        assert_eq!(normalize_fingerprint(&bare).as_deref(), Some(FPR));
    }

    /// A truncated or non-hex value is refused rather than pinned: pinning half
    /// a hash is worse than pinning nothing, because the user believes it is
    /// protected.
    #[test]
    fn invalid_fingerprints_are_refused() {
        assert_eq!(normalize_fingerprint(""), None);
        assert_eq!(normalize_fingerprint("AB:CD"), None);
        assert_eq!(normalize_fingerprint(&FPR[..FPR.len() - 3]), None);
        assert_eq!(
            normalize_fingerprint(&"ZZ".repeat(32)),
            None,
            "not hex digits"
        );
        assert!(!fingerprints_match("nonsense", FPR));
    }

    /// No pin means the system store decides. This is the default and the reason
    /// the feature is opt-in.
    #[test]
    fn an_unpinned_profile_does_not_probe_at_all() {
        let cache = PinCache::default();
        let p = profile("https://h:8443", None);
        cache
            .verify(&p, |_| {
                panic!("an unpinned profile must not open a connection")
            })
            .expect("no pin, no check");
        assert_eq!(cache.probes(), 0);
    }

    /// The mismatch is the whole feature: it must name both values and it must
    /// not be remembered as verified.
    #[test]
    fn a_changed_certificate_faults_with_both_values() {
        let cache = PinCache::default();
        let p = profile("https://h:8443", Some(FPR));
        let fault = cache
            .verify(&p, |_| Ok("00:11:22:33".to_string()))
            .expect_err("changed certificate");
        assert_eq!(fault.code, "tls.pin_mismatch");
        assert!(fault.message.contains(FPR), "{}", fault.message);
        assert!(fault.message.contains("00:11:22:33"), "{}", fault.message);
        assert_eq!(cache.probes(), 1);
        // Still not trusted: a second call probes again rather than inheriting a
        // verdict the first call never reached.
        let _ = cache.verify(&p, |_| Ok("00:11:22:33".to_string()));
        assert_eq!(cache.probes(), 2);
    }

    /// A match is cached, because otherwise every Live log poll would pay for a
    /// TLS handshake. Re-pinning or clearing the pin drops the verdict.
    #[test]
    fn a_match_is_cached_until_the_pin_changes() {
        let cache = PinCache::default();
        let p = profile("https://h:8443", Some(FPR));
        let calls = AtomicUsize::new(0);
        let probe = |_url: &str| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(FPR.to_string())
        };
        cache.verify(&p, probe).expect("matching certificate");
        cache.verify(&p, probe).expect("cached");
        assert_eq!(
            calls.load(Ordering::Relaxed),
            1,
            "second call must be cached"
        );

        cache.forget("prod");
        cache.verify(&p, probe).expect("re-probed after forget");
        assert_eq!(calls.load(Ordering::Relaxed), 2);

        // A different pin is a different key: it must not inherit the verdict,
        // and it is checked against what the server presents now.
        let changed_pin = FPR.replace("AB", "AC");
        let changed = profile("https://h:8443", Some(&changed_pin));
        cache
            .verify(&changed, |_| Ok(changed_pin.clone()))
            .expect("new pin verified");
        assert_eq!(
            cache.probes(),
            3,
            "the changed pin was checked rather than inheriting the old verdict"
        );
    }

    /// A pin on an http URL is a configuration mistake, and it must be reported
    /// rather than silently ignored: the user believes the connection is pinned.
    #[test]
    fn a_pin_on_an_http_url_is_a_fault_not_a_pass() {
        let cache = PinCache::default();
        let p = profile("http://h:8081", Some(FPR));
        let fault = cache
            .verify(&p, |_| panic!("must not probe plaintext"))
            .expect_err("pin cannot apply to http");
        assert_eq!(fault.code, "tls.pin_not_applicable");
        assert!(fault.remediation.contains("https"), "{}", fault.remediation);
    }

    /// The probe refuses plaintext for the same reason, and says how to fix it.
    #[test]
    fn presented_fingerprint_refuses_a_non_tls_url() {
        let fault = presented_fingerprint("http://127.0.0.1:8081").expect_err("not https");
        assert_eq!(fault.code, "tls.pin_not_applicable");
    }

    /// A URL with no host is a fault before any network work happens.
    #[test]
    fn presented_fingerprint_rejects_a_hostless_url() {
        let fault = presented_fingerprint("https:///xmla").expect_err("no host");
        assert_eq!(fault.code, "server.unreachable");
    }

    /// An unreachable port is the fault a user can act on, not a panic and not a
    /// hang. Port 1 on loopback refuses immediately on every OS we ship to.
    #[test]
    fn an_unreachable_port_is_a_fault() {
        let fault = presented_fingerprint("https://127.0.0.1:1").expect_err("nothing listening");
        assert_eq!(fault.code, "server.unreachable");
    }

    /// The one test that exercises the real handshake: a rustls server on a
    /// loopback port with a generated certificate, and the probe must report
    /// *that* certificate's fingerprint.
    ///
    /// This is what proves the probe records the leaf rather than an
    /// intermediate, an empty slot, or nothing at all — a unit test over a
    /// closure cannot. The certificate is self-signed on purpose: the probe must
    /// read it without trusting it, because trusting it is the system store's
    /// job and pinning a CA-signed certificate is the case that needs no pin.
    #[test]
    fn presented_fingerprint_reads_the_leaf_of_a_real_handshake() {
        use std::net::TcpListener;
        use std::time::Instant;

        let generated = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])
            .expect("generate a certificate");
        let der = generated.cert.der().to_vec();
        let key = generated.key_pair.serialize_der();

        let config = rustls::ServerConfig::builder_with_provider(std::sync::Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .expect("default protocol versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![rustls::pki_types::CertificateDer::from(der.clone())],
            rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(
                key,
            )),
        )
        .expect("server config");

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("local addr").port();
        // Non-blocking accept with a deadline: a failing assertion on the client
        // side must not leave this thread blocked forever, which would hang the
        // whole test binary instead of reporting one failure.
        listener.set_nonblocking(true).expect("non-blocking");
        let server = std::thread::spawn(move || {
            use std::io::Read as _;
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        // Windows inherits the listener's non-blocking mode into
                        // the accepted socket; rustls then reads `WouldBlock` and
                        // aborts. The deadline applies to `accept`, not to the
                        // handshake a real client drives.
                        let _ = socket.set_nonblocking(false);
                        let _ = socket.set_read_timeout(Some(Duration::from_secs(5)));
                        if let Ok(mut connection) =
                            rustls::ServerConnection::new(std::sync::Arc::new(config))
                        {
                            while connection.is_handshaking()
                                && connection.complete_io(&mut socket).is_ok()
                            {
                            }
                            // Stay open the way a real listener does - it waits
                            // for a request. Dropping the socket the instant the
                            // handshake finished reset the client mid-read, which
                            // is what made this test fail the first time.
                            let mut sink = [0u8; 64];
                            while matches!(socket.read(&mut sink), Ok(read) if read > 0) {}
                        }
                        return;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() > deadline {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => return,
                }
            }
        });

        let reported = presented_fingerprint(&format!("https://127.0.0.1:{port}"))
            .expect("probe a live TLS server");
        let _ = server.join();
        assert_eq!(reported, fingerprint(&der), "the leaf, not something else");
    }
}
