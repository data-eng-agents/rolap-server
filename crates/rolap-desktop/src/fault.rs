//! Faults: a failure the user has to act on, with the action attached.
//!
//! Why this exists instead of `Result<T, String>`: `cmd_err` used to log a bare
//! `"command failed"` with the raw error text and hand that text to a toast. So
//! the log said *that* something failed and the user saw a sentence with no
//! next step - "cannot read keychain" with no way to know that the fix is to
//! unlock the keyring or opt into config storage. Every fault here therefore
//! carries three things:
//!
//! - `code` - a stable identifier, so a support conversation and a grep can
//!   both find it without matching on prose;
//! - `message` - what happened, in the user's terms;
//! - `remediation` - what to do about it, specific enough to be the next line
//!   of the conversation.
//!
//! `detail` (the OS error, status code, path) goes to the log only: it is what
//! an engineer needs and what a user does not, and putting it in the toast is
//! how messages become unreadable.
//!
//! The [`Display`] rendering is `message` followed by `How to fix: remediation`,
//! which is what a command returns to the UI. Keeping it one string means no
//! command signature changes and no frontend breakage; a UI that wants the two
//! halves separately splits on that marker.

use std::fmt;

/// A failure with the instruction that resolves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    /// Stable identifier, e.g. `keychain.unavailable`. Never localised, never
    /// reworded - it is the handle a log search or a bug report latches onto.
    pub code: &'static str,
    /// What happened, in the user's terms.
    pub message: String,
    /// What to do about it. Required: a fault without a next step is a
    /// reworded panic.
    pub remediation: String,
    /// Technical detail for the log. May be empty; never the primary message.
    pub detail: String,
}

/// The line the UI splits on to render the fix as its own row.
pub const REMEDIATION_MARKER: &str = "How to fix: ";

impl Fault {
    /// Build a fault. `detail` starts empty and is filled in by [`Fault::detail`]
    /// when there is something technical worth keeping.
    pub fn new(
        code: &'static str,
        message: impl Into<String>,
        remediation: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            remediation: remediation.into(),
            detail: String::new(),
        }
    }

    /// Attach the technical detail that belongs in the log, not the toast.
    pub fn with_detail(mut self, detail: impl fmt::Display) -> Self {
        self.detail = detail.to_string();
        self
    }

    /// Log this fault with all four fields, then return what the user sees.
    ///
    /// One function so that a fault cannot reach the UI without also being
    /// findable in `app.log`: the log entry and the message are the same
    /// object, which is the property that stops them disagreeing.
    pub fn log_and_render(self, command: &str) -> String {
        let rendered = self.to_string();
        tracing::error!(
            target: "command",
            command = command,
            code = self.code,
            message = %self.message,
            remediation = %self.remediation,
            detail = %self.detail,
            "{}",
            self.message
        );
        rendered
    }
}

/// `message`, then the fix on its own line.
///
/// The marker is a constant rather than an `if` so the frontend and this crate
/// cannot drift apart about what separates them.
impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        if !self.remediation.is_empty() {
            write!(f, "{REMEDIATION_MARKER}{}", self.remediation)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// The catalogue.
//
// Constructors rather than inline literals so every site that can produce a
// given failure produces the *same* remediation. A second, differently-worded
// "keychain unavailable" is how a product ends up with five ways to say the
// same thing and none of them actionable.
// ---------------------------------------------------------------------------

impl Fault {
    /// The keychain exists but refused: locked, absent, or the desktop is
    /// running headless (no D-Bus Secret Service in a container).
    pub fn keychain_unavailable(detail: impl fmt::Display) -> Self {
        Self::new(
            "keychain.unavailable",
            "The system keychain could not be used to store or read this password.",
            "Unlock your keyring (Windows: Credential Manager; macOS: Keychain \
             Access; Linux: a running Secret Service such as gnome-keyring), or \
             in Settings choose 'Store in config file' for this profile - it is \
             less protected and the profile will be badged.",
        )
        .with_detail(detail)
    }

    /// The profile points at a `credential_ref` whose keychain entry is gone:
    /// the user deleted it, or renamed the profile without moving the entry.
    pub fn credential_missing(profile: &str) -> Self {
        Self::new(
            "keychain.missing_credential",
            format!("No saved password was found for server profile '{profile}'."),
            "Re-enter the password in Settings -> Server for this profile. If the \
             profile was renamed, the saved password stayed under the old name.",
        )
    }

    /// Neither source has a usable password: no keychain entry and no config
    /// fallback.
    pub fn credential_not_configured() -> Self {
        Self::new(
            "credential.not_configured",
            "This server has no username and password configured.",
            "Set both in Settings -> Server. The server answers 503 on every \
             route until its own ROLAP_USERNAME and ROLAP_PASSWORD are set, so \
             check the server's log if the credentials look right here.",
        )
    }

    /// A database connection points at a `credential_ref` whose OS keychain entry is gone.
    pub fn db_credential_missing(database: &str) -> Self {
        Self::new(
            "keychain.missing_db_credential",
            format!("No saved password was found in the OS keychain for database '{database}'."),
            "Re-enter the password for this connection in Connections, or switch to an \
             env:VAR_NAME reference.",
        )
    }

    /// A database connection references `env:VAR_NAME` that is unset or empty.
    pub fn env_secret_missing(database: &str, var_name: &str) -> Self {
        let label = if var_name.trim().is_empty() {
            "<empty>"
        } else {
            var_name.trim()
        };
        Self::new(
            "credential.env_var_missing",
            format!(
                "Environment variable '{label}' referenced by database '{database}' is not set."
            ),
            format!(
                "Set '{label}' in the environment before launching OlapAssist Studio, or \
                 re-enter the password in Connections to store it in the OS keychain."
            ),
        )
    }

    /// The server refused the credentials (HTTP 401).
    pub fn auth_rejected(status: u16) -> Self {
        Self::new(
            "server.auth_rejected",
            format!("The server rejected the username or password (HTTP {status})."),
            "Check the username and password in Settings -> Server. If they are \
             right, clear the stale entry for this host in Windows Credential \
             Manager and in Power Query's data-source permissions, then re-enter \
             them: a cached wrong password makes Excel retry in a tight loop.",
        )
        .with_detail(format!("status {status}"))
    }

    /// The server is up but answering 503 because it has no credentials of its
    /// own. Distinct from `auth_rejected`: this one is fixed on the server.
    pub fn server_disabled() -> Self {
        Self::new(
            "server.disabled",
            "The server is running but reports itself as disabled.",
            "On the server, set ROLAP_USERNAME and ROLAP_PASSWORD in its service \
             environment and restart it. The server's own log says 'server \
             disabled' on the first line - Logs -> Application shows it.",
        )
    }

    /// Nothing listening, DNS failure, or a firewall in the way.
    pub fn unreachable(url: &str, detail: impl fmt::Display) -> Self {
        Self::new(
            "server.unreachable",
            format!("Cannot reach the server at {url}."),
            "Check the URL and port in Settings -> Server, confirm the server is \
             running (`systemctl status rolap-server` or `sc.exe query \
             rolap-server`), and that the port is open through any firewall.",
        )
        .with_detail(detail)
    }

    /// TLS failed: the certificate is not trusted, or its name does not match.
    pub fn tls_rejected(url: &str, detail: impl fmt::Display) -> Self {
        Self::new(
            "tls.invalid",
            format!("The TLS certificate presented by {url} was not accepted."),
            "Trust the issuing CA on this machine, or - for a self-signed \
             staging certificate - import it into Trusted Root Certification \
             Authorities. The certificate's SAN must contain the host name you \
             typed, not just its IP address.",
        )
        .with_detail(detail)
    }

    /// The pinned fingerprint no longer matches what the server presents.
    ///
    /// Never auto-re-pins: a changed certificate is either an attack or an
    /// operator's renewal, and only a human can tell which.
    pub fn pin_mismatch(profile: &str, expected: &str, actual: &str) -> Self {
        Self::new(
            "tls.pin_mismatch",
            format!(
                "Server profile '{profile}' is pinned to a different certificate \
                 than the server presented.\n  pinned:   {expected}\n  presented: {actual}"
            ),
            "Confirm with the server's operator that the certificate was \
             deliberately renewed. If it was, clear the pin in Settings -> Server \
             to trust the new one. If it was not, do not connect.",
        )
    }

    /// A pin is configured, but the profile's URL is plaintext, so it cannot be
    /// checked. Ignoring it would be the silent failure the whole feature exists
    /// to prevent.
    pub fn pin_not_applicable(url: &str) -> Self {
        Self::new(
            "tls.pin_not_applicable",
            format!(
                "Certificate pinning needs an https:// server URL, but this profile uses {url}."
            ),
            "Either change the server URL to https:// (docs/DEPLOYMENT.md, 'TLS') and \
             pin the certificate it presents, or clear the pin in Settings -> Server. \
             A pin that is not being checked is worse than no pin at all.",
        )
        .with_detail(format!("url {url}"))
    }

    /// The TLS handshake itself failed, before any certificate could be judged.
    ///
    /// Distinct from `tls.invalid`: that one is a certificate the system store
    /// refused, this one is a connection that never became TLS (plaintext on the
    /// TLS port, a proxy in the way, an incompatible protocol version).
    pub fn tls_handshake_failed(url: &str, detail: impl fmt::Display) -> Self {
        Self::new(
            "tls.handshake_failed",
            format!("The TLS handshake with {url} failed."),
            format!(
                "Check that the server is serving HTTPS on that port and that nothing \
                 between here and it is intercepting the connection: `curl -vk {url}` \
                 (or `openssl s_client -connect host:port`) shows the same handshake \
                 without this app in the way."
            ),
        )
        .with_detail(detail)
    }

    /// A fingerprint that is not 32 bytes of hex. Pinning a truncated value
    /// would protect less than the user believes.
    pub fn pin_invalid(value: &str) -> Self {
        Self::new(
            "tls.pin_invalid",
            "That does not look like a SHA-256 certificate fingerprint.",
            "Click 'Show certificate' and pin the value it shows. A SHA-256 \
             fingerprint is 64 hex digits, usually written as 32 groups separated \
             by colons.",
        )
        .with_detail(format!("got {value:?}"))
    }

    /// The certificate changed between being displayed and being pinned.
    ///
    /// Says so with both values and does not store the pin: a human confirmed
    /// the first one, and this app must not silently accept the second.
    pub fn pin_changed_while_confirming(profile: &str, confirmed: &str, presented: &str) -> Self {
        Self::new(
            "tls.pin_changed_while_confirming",
            format!(
                "The certificate at '{profile}' changed while it was being confirmed.\n  \
                 confirmed: {confirmed}\n  now:       {presented}"
            ),
            "Do not pin a certificate that changes while you are looking at it. \
             Show it again; if the value keeps changing, something between this \
             machine and the server may be intercepting the connection - stop and \
             check the certificate on the server itself.",
        )
    }

    /// The server answered, but with a status this build cannot interpret.
    ///
    /// Distinct from `auth_rejected` and `server_disabled` because the fix is
    /// different: those two are the user's credentials and the server's config,
    /// this one is usually a version mismatch or a server-side error, and the
    /// log detail is the only place the actual body lives.
    pub fn server_error(status: u16) -> Self {
        Self::new(
            "server.error",
            format!("The server answered HTTP {status}."),
            "Check the server's own log (Logs -> Application) for the failure \
             behind this status. A 5xx is the server's problem, not the \
             connection's; a 404 usually means this app and the server are \
             different versions.",
        )
        .with_detail(format!("status {status}"))
    }

    /// The server answered 200, but the body is not the JSON this build expects
    /// (or the connection broke mid-body).
    pub fn malformed_response(detail: impl fmt::Display) -> Self {
        Self::new(
            "server.malformed_response",
            "The server answered, but its response could not be read.",
            "This is usually a version mismatch between this app and \
             rolap-server: compare the two versions in the status bar and \
             upgrade whichever is older (docs/DEPLOYMENT.md, 'Upgrades'). If \
             they match, the server's log says what it tried to send.",
        )
        .with_detail(detail)
    }

    /// The server speaks an API version this build cannot use.
    pub fn api_too_old(actual: u32, required: u32) -> Self {
        Self::new(
            "server.api_too_old",
            format!(
                "The server speaks API version {actual}, but this app needs {required} or \
                 newer."
            ),
            "Upgrade rolap-server on that host (see docs/DEPLOYMENT.md, \
             'Upgrades'). Until then the read-only pages keep working and this \
             app will not send requests the server cannot understand.",
        )
    }

    /// No profile exists, so the connect sequence has nothing to walk.
    ///
    /// Distinct from [`Fault::unreachable`]: the fix is in this app's Settings,
    /// not on a server.
    pub fn server_not_configured() -> Self {
        Self::new(
            "server.not_configured",
            "No server profile is configured, so there is nothing to connect to.",
            "Open Settings -> Server and add a profile with the server's URL and \
             credentials. The status bar shows the active profile once one exists.",
        )
    }

    /// The HTTP client itself could not be built (a process-level failure, not a
    /// server one - there is nothing on the server to fix).
    pub fn client_build(detail: impl fmt::Display) -> Self {
        Self::new(
            "client.build",
            "This app could not create its HTTP client, so no server can be reached.",
            "Restart ROLAP Manager. If it repeats, attach the log file (Logs -> \
             This machine) to a bug report - the client build error is in it.",
        )
        .with_detail(detail)
    }

    /// Paid datasource connector requires Pro/Enterprise license or 14-day trial.
    pub fn license_required(engine: &str, required_plan: &str, trial_eligible: bool) -> Self {
        let trial_action = if trial_eligible {
            "Start your one-time 14-day free trial or activate a license key in Plans & Licensing."
        } else {
            "Activate a Pro or Enterprise license key in Plans & Licensing (ClickHouse remains free forever)."
        };
        Self::new(
            "license.engine_locked",
            format!("Engine '{engine}' requires OlapAssist {required_plan}."),
            trial_action,
        )
        .with_detail(format!("engine={engine} required_plan={required_plan}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole point: a fault the user cannot act on is a bug, so every
    /// catalogue entry must carry a non-empty remediation that says what to do.
    #[test]
    fn every_catalogue_fault_carries_a_remediation() {
        let faults = vec![
            Fault::keychain_unavailable("os error 5"),
            Fault::credential_missing("prod"),
            Fault::db_credential_missing("analytics"),
            Fault::credential_not_configured(),
            Fault::env_secret_missing("analytics", "CH_PASS"),
            Fault::auth_rejected(401),
            Fault::server_disabled(),
            Fault::unreachable("http://h:8081", "connection refused"),
            Fault::tls_rejected("https://h:8443", "unknown issuer"),
            Fault::pin_mismatch("prod", "AA:BB", "CC:DD"),
            Fault::pin_not_applicable("http://h:8081"),
            Fault::tls_handshake_failed("https://h:8443", "unexpected eof"),
            Fault::pin_invalid("AB:CD"),
            Fault::pin_changed_while_confirming("prod", "AA:BB", "CC:DD"),
            Fault::server_error(500),
            Fault::malformed_response("bad json"),
            Fault::api_too_old(1, 3),
            Fault::server_not_configured(),
            Fault::client_build("builder error"),
            Fault::license_required("starrocks", "Pro", true),
        ];
        for fault in faults {
            assert!(
                !fault.remediation.trim().is_empty(),
                "{} has no remediation",
                fault.code
            );
            assert!(
                fault.remediation.len() > 40,
                "{}'s remediation is too thin to act on: {}",
                fault.code,
                fault.remediation
            );
            assert!(
                !fault.message.trim().is_empty(),
                "{} has no message",
                fault.code
            );
        }
    }

    /// Codes are the grep handle, so they are stable, namespaced and never
    /// prose.
    #[test]
    fn codes_are_namespaced_and_unique() {
        let faults = vec![
            Fault::keychain_unavailable("x"),
            Fault::credential_missing("p"),
            Fault::db_credential_missing("db"),
            Fault::credential_not_configured(),
            Fault::env_secret_missing("db", "CH_PASS"),
            Fault::auth_rejected(401),
            Fault::server_disabled(),
            Fault::unreachable("u", "d"),
            Fault::tls_rejected("u", "d"),
            Fault::pin_mismatch("p", "a", "b"),
            Fault::pin_not_applicable("u"),
            Fault::tls_handshake_failed("u", "d"),
            Fault::pin_invalid("a"),
            Fault::pin_changed_while_confirming("p", "a", "b"),
            Fault::server_error(500),
            Fault::malformed_response("bad json"),
            Fault::api_too_old(1, 3),
            Fault::server_not_configured(),
            Fault::client_build("builder error"),
            Fault::license_required("starrocks", "Pro", true),
        ];
        let mut seen = std::collections::HashSet::new();
        for fault in faults {
            assert!(fault.code.contains('.'), "not namespaced: {}", fault.code);
            assert!(seen.insert(fault.code), "duplicate code: {}", fault.code);
        }
    }

    /// The rendering is a contract with the frontend: the marker separates the
    /// message from the fix and appears exactly once.
    #[test]
    fn display_puts_the_fix_after_a_stable_marker() {
        let fault = Fault::auth_rejected(401);
        let text = fault.to_string();
        assert_eq!(text.matches(REMEDIATION_MARKER).count(), 1, "{text}");
        let (message, fix) = text.split_once(REMEDIATION_MARKER).unwrap();
        assert_eq!(message, fault.message);
        assert_eq!(fix, fault.remediation);
        assert!(fix.starts_with("Check the username"), "{fix}");
    }

    /// Detail is for the log; it must not leak into what the user reads, or the
    /// message becomes an engineering dump.
    #[test]
    fn detail_never_reaches_the_rendered_message() {
        let fault = Fault::unreachable("http://h:8081", "os error 10061");
        assert_eq!(fault.detail, "os error 10061");
        assert!(!fault.to_string().contains("10061"), "{}", fault);
    }

    /// The pin mismatch is the one fault that must show both fingerprints:
    /// "it changed" is not actionable without the two values.
    #[test]
    fn pin_mismatch_shows_both_fingerprints() {
        let text = Fault::pin_mismatch("prod", "AA:BB", "CC:DD").to_string();
        assert!(text.contains("AA:BB"), "{text}");
        assert!(text.contains("CC:DD"), "{text}");
        assert!(text.contains("pinned"), "{text}");
        assert!(text.contains("presented"), "{text}");
    }

    /// A fault with no technical detail must not render a dangling label.
    #[test]
    fn missing_detail_is_empty_not_placeholder() {
        let fault = Fault::server_disabled();
        assert_eq!(fault.detail, "");
    }

    /// `log_and_render` returns the same text `Display` produces, so the log
    /// entry and the toast can never disagree about what the user was told.
    #[test]
    fn log_and_render_returns_the_display_text() {
        let fault = Fault::credential_missing("prod");
        let expected = fault.to_string();
        let rendered = fault.log_and_render("set_server_credentials");
        assert_eq!(rendered, expected);
        assert!(rendered.contains("prod"), "{rendered}");
    }
}
