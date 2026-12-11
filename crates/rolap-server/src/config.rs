//! One resolved server configuration, out of four sources.
//!
//! Resolution order, highest first:
//!
//! 1. CLI flag (`--bind`, `--tls-cert`, ...)
//! 2. `ROLAP_*` environment variable — what every existing script, the test
//!    harness and `scripts/rolap-start.ps1` already use
//! 3. `rolap.toml` (`/etc/rolap/rolap.toml`, `%ProgramData%\rolap\rolap.toml`)
//! 4. built-in default
//!
//! Credentials are deliberately **not** part of the file. A service config sits
//! in a directory the unit's user can read, and a password there is a password
//! in every backup of that directory; they stay in the environment
//! (`EnvironmentFile=` for systemd, `ROLAP_USERNAME`/`ROLAP_PASSWORD`
//! elsewhere), which the same administrator can `chmod 0600`.
//!
//! The value of doing this in one place is that `run` and `check-config` cannot
//! disagree: both ask [`Settings`] where to listen and both call
//! [`bind_policy`], so "check-config passed" really does mean "run will not
//! refuse to start".

use rolap_semantic::DatasourceKind;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How the server should listen: plaintext HTTP or TLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsMode {
    Plain,
    Tls,
}

/// Default listen address: loopback only.
///
/// The old default was `0.0.0.0:8081`, which exposed an unauthenticated-by-
/// default XMLA port to every network the host was on. Loopback is the safe
/// default; exposing the server is now an explicit `ROLAP_BIND` (with TLS).
pub const DEFAULT_BIND: &str = "127.0.0.1:8081";

/// Default Arrow Flight SQL DirectQuery listen address (loopback only).
pub const DEFAULT_FLIGHT_BIND: &str = "127.0.0.1:8815";

/// One physical datasource declared in `rolap.toml` (`[[datasources]]`).
///
/// Never carries raw passwords: `password_ref` names an env var (`env:MY_PASS`)
/// or keychain identifier resolved at startup.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DatasourceFileEntry {
    pub name: String,
    pub kind: DatasourceKind,
    pub endpoint: String,
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password_ref: Option<String>,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

/// One additional XMLA catalog declared in `rolap.toml` (`[[catalogs]]`).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CatalogFileEntry {
    pub name: String,
    pub schema: String,
}

/// One authenticated user identity declared in `rolap.toml` (`[[users]]`).
///
/// Passwords never live in `rolap.toml`: `password_ref` names an env var
/// (`env:ALICE_PASS`) resolved at startup.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UserFileEntry {
    pub username: String,
    #[serde(default)]
    pub password_ref: Option<String>,
    #[serde(default)]
    pub allowed_roles: Vec<String>,
    #[serde(default)]
    pub default_role: Option<String>,
    #[serde(default)]
    pub is_admin: bool,
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
}

/// OIDC / JWKS RS256 Bearer JWT authentication & dynamic RLS claim mapping (`rolap.toml` `[oidc]`).
#[derive(Debug, Default, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OidcFileConfig {
    pub issuer: Option<String>,
    pub jwks_url: Option<String>,
    pub audience: Option<String>,
    pub username_claim: Option<String>,
    pub roles_claim: Option<String>,
    pub default_role: Option<String>,
    pub admin_role: Option<String>,
    pub jwks_json: Option<String>,
    pub jwks_cache_ttl_secs: Option<u64>,
}

/// The `rolap.toml` body, every field optional.
///
/// A file that names only `bind` must not reset everything else to a default,
/// which is why nothing here is required. `deny_unknown_fields` is the opposite
/// decision, and deliberate: a misspelled key in a service config is otherwise
/// silently ignored, and the operator spends the next hour believing they set
/// it. A config that does not parse is a startup failure, not a warning.
#[derive(Debug, Default, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FileConfig {
    pub bind: Option<String>,
    pub port: Option<String>,
    pub tls_cert: Option<String>,
    pub tls_key: Option<String>,
    pub trust_proxy: Option<bool>,
    pub db_path: Option<String>,
    pub log_dir: Option<String>,
    /// Absolute path to the semantic model. A service does not inherit the
    /// repository working directory, so the relative default
    /// (`schemas/examples/foodmart_cube.yaml`) cannot resolve under `sc.exe` or
    /// systemd — the server would start and immediately exit with "cannot read
    /// schema". Naming it here is what makes an install reproducible.
    pub schema: Option<String>,
    /// Primary analytical backend (`clickhouse`, `doris`, `starrocks`, `duckdb`).
    pub backend: Option<String>,
    /// Optional startup retention window for `query_log` & `system_events` in days.
    pub audit_retention_days: Option<u32>,
    /// Optional listen address for the PostgreSQL v3 Wire BI endpoint (`ROLAP_PGWIRE_BIND`).
    pub pgwire_bind: Option<String>,
    /// Optional listen address for Arrow Flight SQL DirectQuery (`ROLAP_FLIGHT_BIND`).
    pub flight_bind: Option<String>,
    /// Explicit toggle for Arrow Flight SQL server (`ROLAP_FLIGHT_ENABLED`).
    pub flight_enabled: Option<bool>,
    /// Enable Level 3 XMLA Tabular (`TMSCHEMA_*`, `DISCOVER_CSDL_METADATA`, DAX Execute).
    pub tabular_enabled: Option<bool>,
    /// OIDC / JWKS settings (`[oidc]`).
    pub oidc: Option<OidcFileConfig>,
    /// Trusted service accounts allowed to impersonate XMLA `EffectiveUserName`.
    #[serde(default)]
    pub trusted_service_principals: Vec<String>,
    /// Additional physical datasources for multi-engine and Lakehouse routing.
    #[serde(default)]
    pub datasources: Vec<DatasourceFileEntry>,
    /// Additional XMLA catalogs beyond the primary schema file.
    #[serde(default)]
    pub catalogs: Vec<CatalogFileEntry>,
    /// Multi-user principals with server-bound RBAC grants (`[[users]]`).
    #[serde(default)]
    pub users: Vec<UserFileEntry>,
}

/// Values that came from the command line.
#[derive(Debug, Default, Clone)]
pub struct CliOverrides {
    pub bind: Option<String>,
    pub pgwire_bind: Option<String>,
    pub flight_bind: Option<String>,
    pub port: Option<String>,
    pub tls_cert: Option<String>,
    pub tls_key: Option<String>,
    /// A flag, so it can only be turned on here (never used to turn the file off).
    pub trust_proxy: bool,
    pub db_path: Option<String>,
    pub log_dir: Option<String>,
    pub schema: Option<String>,
}

/// The configuration the process will actually use.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub bind: Option<String>,
    pub pgwire_bind: Option<String>,
    pub flight_bind: Option<String>,
    pub flight_enabled: bool,
    pub tabular_enabled: bool,
    pub port: Option<String>,
    pub tls_cert: Option<String>,
    pub tls_key: Option<String>,
    pub trust_proxy: bool,
    /// Always has a value: an open embedded database in the working directory is
    /// the documented default (`docs/OBSERVABILITY.md §2`).
    pub db_path: String,
    pub log_dir: Option<String>,
    pub schema: Option<String>,
    pub backend: String,
    pub audit_retention_days: Option<u32>,
    pub oidc: OidcFileConfig,
    pub trusted_service_principals: Vec<String>,
    pub datasources: Vec<DatasourceFileEntry>,
    pub catalogs: Vec<CatalogFileEntry>,
    pub users: Vec<UserFileEntry>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bind: None,
            pgwire_bind: None,
            flight_bind: None,
            flight_enabled: false,
            tabular_enabled: true,
            port: None,
            tls_cert: None,
            tls_key: None,
            trust_proxy: false,
            db_path: "rolap.db".to_string(),
            log_dir: None,
            schema: None,
            backend: "clickhouse".to_string(),
            audit_retention_days: None,
            oidc: OidcFileConfig::default(),
            trusted_service_principals: Vec::new(),
            datasources: Vec::new(),
            catalogs: Vec::new(),
            users: Vec::new(),
        }
    }
}

impl Settings {
    /// The address `run` will bind, resolved exactly like it always was.
    pub fn bind_addr(&self) -> anyhow::Result<SocketAddr> {
        resolve_bind(self.bind.as_deref(), self.port.as_deref())
    }

    /// Effective bind address for Arrow Flight SQL DirectQuery when enabled.
    pub fn effective_flight_bind(&self) -> Option<String> {
        if !self.flight_enabled {
            return None;
        }
        let raw = self
            .flight_bind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_FLIGHT_BIND);
        Some(raw.to_string())
    }

    /// The schema file the process will load.
    ///
    /// Falls back to [`rolap_xmla::routes::default_schema_path`], which is what
    /// honours `ROLAP_SCHEMA` — so a deployment that already exports it keeps
    /// working without a config file.
    pub fn schema_path(&self) -> PathBuf {
        match self.schema.as_deref() {
            Some(path) if !path.trim().is_empty() => PathBuf::from(path),
            _ => rolap_xmla::routes::default_schema_path(),
        }
    }
}

/// Pick the first non-blank value, highest source first.
///
/// A set-but-empty value is treated as unset at every level: a service unit that
/// substitutes an empty `ROLAP_BIND`, or a `bind = ""` left in a template, must
/// fall through rather than fail the process.
fn pick(
    cli: Option<&String>,
    env: impl FnOnce() -> Option<String>,
    file: Option<&String>,
) -> Option<String> {
    [cli.cloned(), env(), file.cloned()]
        .into_iter()
        .flatten()
        .map(|v| v.trim().to_string())
        .find(|v| !v.is_empty())
}

fn parse_bool_flag(raw: Option<String>) -> Option<bool> {
    let val = raw.map(|v| v.trim().to_ascii_lowercase()).filter(|s| !s.is_empty())?;
    match val.as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Merge the four sources into one [`Settings`].
///
/// The environment is a parameter rather than read here, so the precedence can
/// be tested without mutating the test process's environment (which is shared
/// between tests and would make them order-dependent).
pub fn resolve(
    cli: &CliOverrides,
    env: impl Fn(&str) -> Option<String>,
    file: &FileConfig,
) -> Settings {
    let flight_bind = pick(
        cli.flight_bind.as_ref(),
        || env("ROLAP_FLIGHT_BIND"),
        file.flight_bind.as_ref(),
    );
    let flight_enabled = parse_bool_flag(env("ROLAP_FLIGHT_ENABLED"))
        .or(file.flight_enabled)
        .unwrap_or_else(|| flight_bind.is_some());
    let tabular_enabled = parse_bool_flag(env("ROLAP_XMLA_TABULAR_ENABLED"))
        .or(file.tabular_enabled)
        .unwrap_or(true);

    let file_oidc = file.oidc.clone().unwrap_or_default();
    let oidc = OidcFileConfig {
        issuer: pick(None, || env("ROLAP_OIDC_ISSUER"), file_oidc.issuer.as_ref()),
        jwks_url: pick(None, || env("ROLAP_OIDC_JWKS_URL"), file_oidc.jwks_url.as_ref()),
        audience: pick(None, || env("ROLAP_OIDC_AUDIENCE"), file_oidc.audience.as_ref()),
        username_claim: pick(
            None,
            || env("ROLAP_OIDC_USERNAME_CLAIM"),
            file_oidc.username_claim.as_ref(),
        ),
        roles_claim: pick(
            None,
            || env("ROLAP_OIDC_ROLES_CLAIM"),
            file_oidc.roles_claim.as_ref(),
        ),
        default_role: pick(
            None,
            || env("ROLAP_OIDC_DEFAULT_ROLE"),
            file_oidc.default_role.as_ref(),
        ),
        admin_role: pick(
            None,
            || env("ROLAP_OIDC_ADMIN_ROLE"),
            file_oidc.admin_role.as_ref(),
        ),
        jwks_json: pick(
            None,
            || env("ROLAP_OIDC_JWKS_JSON"),
            file_oidc.jwks_json.as_ref(),
        ),
        jwks_cache_ttl_secs: env("ROLAP_OIDC_JWKS_CACHE_TTL_SECS")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .or(file_oidc.jwks_cache_ttl_secs),
    };

    let mut trusted_service_principals = Vec::new();
    for entry in &file.trusted_service_principals {
        let trimmed = entry.trim();
        if !trimmed.is_empty()
            && !trusted_service_principals
                .iter()
                .any(|x: &String| x == trimmed)
        {
            trusted_service_principals.push(trimmed.to_string());
        }
    }
    if let Some(raw) = env("ROLAP_TRUSTED_SERVICE_PRINCIPALS") {
        for part in raw.split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty() && !trusted_service_principals.iter().any(|x| x == trimmed) {
                trusted_service_principals.push(trimmed.to_string());
            }
        }
    }

    Settings {
        bind: pick(cli.bind.as_ref(), || env("ROLAP_BIND"), file.bind.as_ref()),
        pgwire_bind: pick(
            cli.pgwire_bind.as_ref(),
            || env("ROLAP_PGWIRE_BIND"),
            file.pgwire_bind.as_ref(),
        ),
        flight_bind,
        flight_enabled,
        tabular_enabled,
        port: pick(
            cli.port.as_ref(),
            || env("ROLAP_SERVER_PORT"),
            file.port.as_ref(),
        ),
        tls_cert: pick(
            cli.tls_cert.as_ref(),
            || env("ROLAP_TLS_CERT"),
            file.tls_cert.as_ref(),
        ),
        tls_key: pick(
            cli.tls_key.as_ref(),
            || env("ROLAP_TLS_KEY"),
            file.tls_key.as_ref(),
        ),
        trust_proxy: cli.trust_proxy
            || env("ROLAP_TRUST_PROXY").is_some_and(|v| v.trim() == "1")
            || file.trust_proxy.unwrap_or(false),
        db_path: pick(
            cli.db_path.as_ref(),
            || env("ROLAP_DB_PATH"),
            file.db_path.as_ref(),
        )
        .unwrap_or_else(|| "rolap.db".to_string()),
        log_dir: pick(
            cli.log_dir.as_ref(),
            || env("ROLAP_LOG_DIR"),
            file.log_dir.as_ref(),
        ),
        schema: pick(
            cli.schema.as_ref(),
            || env("ROLAP_SCHEMA"),
            file.schema.as_ref(),
        ),
        backend: pick(None, || env("ROLAP_BACKEND"), file.backend.as_ref())
            .unwrap_or_else(|| "clickhouse".to_string()),
        audit_retention_days: env("ROLAP_AUDIT_RETENTION_DAYS")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .and_then(|v| match v.parse::<u32>() {
                Ok(days) => Some(days),
                Err(_) => {
                    tracing::warn!(
                        value = %v,
                        "ROLAP_AUDIT_RETENTION_DAYS must be a positive integer; ignoring"
                    );
                    None
                }
            })
            .or(file.audit_retention_days),
        oidc,
        trusted_service_principals,
        datasources: file.datasources.clone(),
        catalogs: file.catalogs.clone(),
        users: file.users.clone(),
    }
}

/// Parse a `rolap.toml`.
///
/// Errors name the file and the parser's line/column, because the usual failure
/// is a typo in one key of an otherwise fine file.
pub fn parse_file(text: &str, path: &Path) -> anyhow::Result<FileConfig> {
    toml::from_str(text).map_err(|e| anyhow::anyhow!("cannot parse config {}: {e}", path.display()))
}

/// Read an explicit `--config` file. A missing file is an error: the operator
/// named it, so silently running with defaults would hide the mistake.
pub fn load_file(path: &Path) -> anyhow::Result<FileConfig> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| anyhow::anyhow!("cannot read config {}: {e}", path.display()))?;
    parse_file(&text, path)
}

/// The config file this platform installs at, used when no `--config` is given.
pub fn default_config_path() -> PathBuf {
    #[cfg(windows)]
    {
        program_data().join("rolap").join("rolap.toml")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/etc/rolap/rolap.toml")
    }
}

/// Where a service keeps its metadata database.
pub fn default_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        program_data().join("rolap").join("data")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/var/lib/rolap")
    }
}

/// Where a service writes `rolap-server.log.<date>`.
///
/// This is the same candidate `logs::server_log_dir` falls back to — kept in
/// step deliberately, so a unit file's `ReadWritePaths=` and the directory the
/// server actually opens cannot drift apart.
pub fn default_log_dir() -> PathBuf {
    #[cfg(windows)]
    {
        program_data().join("rolap").join("logs")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/var/log/rolap")
    }
}

#[cfg(windows)]
fn program_data() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
}

/// Load the platform config file if it exists.
///
/// Absent is not an error — that is a machine configured entirely by environment
/// variables, which is how the server ran before this file existed. A file that
/// exists but does not parse *is* an error, because ignoring it would start the
/// server with settings the operator did not ask for.
pub fn load_default() -> anyhow::Result<(Option<PathBuf>, FileConfig)> {
    let path = default_config_path();
    if !path.exists() {
        return Ok((None, FileConfig::default()));
    }
    Ok((Some(path.clone()), load_file(&path)?))
}

// ---------------------------------------------------------------------------
// Listen address and bind policy
// ---------------------------------------------------------------------------

/// Resolve the listen address from the two variables that have always named it.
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
pub fn resolve_bind(bind_var: Option<&str>, port_var: Option<&str>) -> anyhow::Result<SocketAddr> {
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
pub fn bind_policy(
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
pub fn load_tls_config(
    cert_path: &str,
    key_path: &str,
) -> anyhow::Result<Arc<rustls::ServerConfig>> {
    load_tls_config_with_alpn(cert_path, key_path, vec![b"http/1.1".to_vec()])
}

/// Load a rustls server config for the PG-Wire TLS (`SSLRequest`) upgrade path.
/// Does not advertise HTTP/1.1 ALPN so Postgres drivers complete native TLS handshakes.
pub fn load_pgwire_tls_config(
    cert_path: &str,
    key_path: &str,
) -> anyhow::Result<Arc<rustls::ServerConfig>> {
    load_tls_config_with_alpn(cert_path, key_path, Vec::new())
}

fn load_tls_config_with_alpn(
    cert_path: &str,
    key_path: &str,
    alpn: Vec<Vec<u8>>,
) -> anyhow::Result<Arc<rustls::ServerConfig>> {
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
    config.alpn_protocols = alpn;
    Ok(Arc::new(config))
}

// ---------------------------------------------------------------------------
// check-config
// ---------------------------------------------------------------------------

/// Every reason this configuration would fail to start, in the order an operator
/// would fix them.
///
/// It does not bind a listener, does not open the database and does not touch
/// the TLS handshake — it reads files and directories only. Credentials are
/// checked separately by the caller, because they live in the environment.
pub fn problems(settings: &Settings) -> Vec<String> {
    let mut out = Vec::new();

    match settings.bind_addr() {
        Ok(bind) => match bind_policy(
            bind,
            settings.tls_cert.as_deref(),
            settings.tls_key.as_deref(),
            settings.trust_proxy,
        ) {
            Ok(TlsMode::Plain) => {}
            Ok(TlsMode::Tls) => {
                // `bind_policy` guarantees both are present when it says TLS.
                let cert = settings.tls_cert.clone().unwrap_or_default();
                let key = settings.tls_key.clone().unwrap_or_default();
                if let Err(err) = load_tls_config(&cert, &key) {
                    out.push(format!("TLS material is unusable: {err}"));
                }
            }
            Err(err) => out.push(format!("bind policy: {err}")),
        },
        Err(err) => out.push(format!("listen address: {err}")),
    }

    if let Some(pg_raw) = settings.pgwire_bind.as_deref() {
        match pg_raw.parse::<SocketAddr>() {
            Ok(pg_addr) => {
                if let Err(err) = bind_policy(
                    pg_addr,
                    settings.tls_cert.as_deref(),
                    settings.tls_key.as_deref(),
                    settings.trust_proxy,
                ) {
                    out.push(format!("pgwire bind policy: {err}"));
                }
            }
            Err(err) => out.push(format!("pgwire listen address `{pg_raw}`: {err}")),
        }
    }

    if let Some(fl_raw) = settings.effective_flight_bind() {
        match fl_raw.parse::<SocketAddr>() {
            Ok(fl_addr) => {
                if let Err(err) = bind_policy(
                    fl_addr,
                    settings.tls_cert.as_deref(),
                    settings.tls_key.as_deref(),
                    settings.trust_proxy,
                ) {
                    out.push(format!("flight bind policy: {err}"));
                }
            }
            Err(err) => out.push(format!("flight listen address `{fl_raw}`: {err}")),
        }
    }

    if let Some(iss) = settings.oidc.issuer.as_deref() {
        if !(iss.starts_with("https://") || iss.starts_with("http://")) {
            out.push(format!("oidc.issuer `{iss}` must start with https:// or http://"));
        }
    }
    if let Some(jwks) = settings.oidc.jwks_url.as_deref() {
        if !(jwks.starts_with("https://") || jwks.starts_with("http://")) {
            out.push(format!("oidc.jwks_url `{jwks}` must start with https:// or http://"));
        }
    }
    if let Some(raw_jwks) = settings.oidc.jwks_json.as_deref() {
        if let Err(err) = serde_json::from_str::<crate::oidc::JwkSet>(raw_jwks) {
            out.push(format!("oidc.jwks_json is invalid JWKS JSON: {err}"));
        }
    }

    if let Err(err) = probe_writable(&db_parent(&settings.db_path)) {
        out.push(format!("query-log database: {err}"));
    }

    let log_dir = settings
        .log_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(crate::logs::server_log_dir);
    if let Err(err) = probe_writable(&log_dir) {
        out.push(format!("log directory: {err}"));
    }

    let schema = settings.schema_path();
    if !schema.is_file() {
        out.push(format!(
            "schema file {} does not exist (set `schema` in the config; a service does not \
             start in the repository directory)",
            schema.display()
        ));
    }

    if settings.audit_retention_days == Some(0) {
        out.push("audit_retention_days must be a positive integer (greater than 0)".to_string());
    }

    for cat in &settings.catalogs {
        if cat.name.trim().is_empty() {
            out.push("catalog entry must declare a non-empty `name`".to_string());
        } else if !Path::new(&cat.schema).is_file() {
            out.push(format!(
                "catalog `{}` schema file {} does not exist",
                cat.name, cat.schema
            ));
        }
    }

    for ds in &settings.datasources {
        if ds.name.trim().is_empty() {
            out.push("datasource entry must declare a non-empty `name`".to_string());
        }
        if ds.endpoint.trim().is_empty() {
            out.push(format!(
                "datasource `{}` must declare a non-empty `endpoint`",
                ds.name
            ));
        }
    }

    out
}

/// The directory that must exist for the database file to be created.
fn db_parent(db_path: &str) -> PathBuf {
    match Path::new(db_path).parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        // A bare file name lives in the working directory, `.`, which is what
        // `TursoSink::open("rolap.db")` will use.
        _ => PathBuf::from("."),
    }
}

/// Prove a directory can hold a file by writing one.
///
/// Checking permission bits is not enough on Windows (a directory has no
/// read-only bit that maps to "cannot create files"), and creating the directory
/// first is part of the answer: `init` creates them, so a service that starts
/// before `init` should be told exactly which one is missing.
pub fn probe_writable(dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)
        .map_err(|e| anyhow::anyhow!("cannot create {}: {e}", dir.display()))?;
    let probe = dir.join(".rolap-write-check");
    std::fs::write(&probe, b"ok")
        .map_err(|e| anyhow::anyhow!("cannot write in {}: {e}", dir.display()))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

// ---------------------------------------------------------------------------
// init
// ---------------------------------------------------------------------------

/// The commented config `init` writes when none exists.
///
/// Written by hand rather than serialized so the comments survive: the file's job
/// is to explain the four settings that are easy to get wrong (bind, TLS, the log
/// directory and the schema path) at the moment someone opens it. It never
/// contains a credential — someone will paste this file into a ticket.
///
/// `schema` is written only when the caller resolved one; otherwise the line is
/// present but commented, with the platform's own example path, because the
/// default (a path relative to the repository) cannot be right on a server.
pub fn render_template(
    bind: &str,
    db_path: &Path,
    log_dir: &Path,
    schema: Option<&Path>,
    schema_example: &Path,
) -> String {
    // TOML wants forward slashes even on Windows; `\` starts an escape, and a
    // path like `C:\ProgramData` is a parse error.
    let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
    format!(
        r#"# rolap-server configuration.
#
# Resolution order, highest first: CLI flag, ROLAP_* environment variable, this
# file, built-in default. That means a variable in the service environment
# overrides the value below, and `rolap-server check-config` reports what the
# process would actually use.
#
# Credentials are NOT in this file. Put them in an EnvironmentFile the service
# user can read (chmod 0600), e.g. /etc/rolap/rolap.env:
#
#   ROLAP_USERNAME=studio
#   ROLAP_PASSWORD=change-me
#
# Without them the server starts "disabled" and answers 503 on every route.

# Full addr:port. Loopback needs no certificate; anything else REQUIRES TLS.
bind = "{bind}"

# TLS: both or neither. Uncomment both to serve HTTPS.
# tls_cert = "/etc/rolap/tls/server.crt"
# tls_key  = "/etc/rolap/tls/server.key"

# Only affects the refusal message for a reverse proxy on the SAME host.
# trust_proxy = false

# Embedded metadata + query log (Turso, one file).
db_path = "{}"

# Where rolap-server.log.<date> is written. This directory is what the
# systemd unit lists in ReadWritePaths=.
log_dir = "{}"

# The semantic model to serve. Must be absolute: under `sc.exe` the working
# directory is C:\Windows\System32, and under systemd it is /var/lib/rolap, so a
# relative path here cannot be found. `check-config` reports a missing file.
{schema_line}
"#,
        slash(db_path),
        slash(log_dir),
        schema_line = match schema {
            Some(path) => format!("schema = \"{}\"", slash(path)),
            None => format!("# schema = \"{}\"", slash(schema_example)),
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(s: &str) -> SocketAddr {
        s.parse().expect("test address parses")
    }

    fn no_env(_: &str) -> Option<String> {
        None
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
    fn scratch(name: &str) -> PathBuf {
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

    // -- source precedence --------------------------------------------------

    #[test]
    fn cli_beats_env_beats_file_beats_default() {
        let file = FileConfig {
            bind: Some("file:1".into()),
            port: Some("1111".into()),
            db_path: Some("file.db".into()),
            ..Default::default()
        };
        let cli = CliOverrides {
            bind: Some("cli:2".into()),
            ..Default::default()
        };
        let env = |key: &str| match key {
            "ROLAP_BIND" => Some("env:3".into()),
            "ROLAP_DB_PATH" => Some("env.db".into()),
            _ => None,
        };
        let settings = resolve(&cli, env, &file);
        assert_eq!(settings.bind.as_deref(), Some("cli:2"), "a flag is highest");
        assert_eq!(
            settings.db_path, "env.db",
            "the environment beats the file, which is what a unit's Environment= is for"
        );
        assert_eq!(
            settings.port.as_deref(),
            Some("1111"),
            "a value only the file names still applies"
        );

        // Nothing anywhere: the documented defaults, not empty strings.
        let bare = resolve(&CliOverrides::default(), no_env, &FileConfig::default());
        assert_eq!(bare.bind, None);
        assert_eq!(bare.db_path, "rolap.db");
        assert_eq!(
            bare.bind_addr().expect("default bind").to_string(),
            DEFAULT_BIND
        );
        assert!(!bare.trust_proxy);
    }

    #[test]
    fn an_empty_file_value_falls_through_to_unset() {
        // A template with `bind = ""` edited in must not produce a bind error at
        // startup; it means "not set", exactly like the empty variable.
        let file = FileConfig {
            bind: Some("  ".into()),
            ..Default::default()
        };
        let settings = resolve(&CliOverrides::default(), no_env, &file);
        assert_eq!(settings.bind, None);
    }

    #[test]
    fn trust_proxy_is_on_if_any_source_says_so_and_off_by_default() {
        let file = FileConfig {
            trust_proxy: Some(true),
            ..Default::default()
        };
        assert!(resolve(&CliOverrides::default(), no_env, &file).trust_proxy);
        assert!(
            resolve(
                &CliOverrides::default(),
                |k| (k == "ROLAP_TRUST_PROXY").then(|| "1".to_string()),
                &FileConfig::default()
            )
            .trust_proxy
        );
        assert!(
            !resolve(
                &CliOverrides::default(),
                |k| (k == "ROLAP_TRUST_PROXY").then(|| "0".to_string()),
                &FileConfig::default()
            )
            .trust_proxy,
            "`0` is off, not merely present"
        );
    }

    // -- config file parsing ------------------------------------------------

    #[test]
    fn the_written_template_parses_and_carries_the_three_settings() {
        let text = render_template(
            "0.0.0.0:8443",
            Path::new("/var/lib/rolap/rolap.db"),
            Path::new("/var/log/rolap"),
            None,
            Path::new("/etc/rolap/schema.yaml"),
        );
        let parsed = parse_file(&text, Path::new("rolap.toml")).expect("template parses");
        assert_eq!(parsed.bind.as_deref(), Some("0.0.0.0:8443"));
        assert_eq!(parsed.db_path.as_deref(), Some("/var/lib/rolap/rolap.db"));
        assert_eq!(parsed.log_dir.as_deref(), Some("/var/log/rolap"));
        // No schema was resolved, so the line is a commented example: an
        // uncommented path that does not exist would make the very first
        // `check-config` fail on a fresh install.
        assert_eq!(parsed.schema, None);
        assert!(text.contains("# schema = \"/etc/rolap/schema.yaml\""));
        // SPEC §3.2: `init` never writes a credential.
        assert!(!text.contains("password ="), "no secret in the template");
        assert!(text.contains("ROLAP_PASSWORD"), "it explains where they go");
    }

    /// A schema named on the command line (or in the environment) is what the
    /// config must say, because a service's working directory is not the
    /// repository: leaving it commented is how a service starts and immediately
    /// exits with "cannot read schema".
    #[test]
    fn an_explicit_schema_is_written_uncommented() {
        let text = render_template(
            "127.0.0.1:8081",
            Path::new("/var/lib/rolap/rolap.db"),
            Path::new("/var/log/rolap"),
            Some(Path::new(r"C:\ProgramData\rolap\schema.yaml")),
            Path::new("/etc/rolap/schema.yaml"),
        );
        let parsed = parse_file(&text, Path::new("rolap.toml")).expect("template parses");
        assert_eq!(
            parsed.schema.as_deref(),
            Some("C:/ProgramData/rolap/schema.yaml"),
            "the resolved schema must survive the round trip"
        );
    }

    #[test]
    fn a_windows_path_is_written_with_forward_slashes() {
        // `C:\ProgramData` in TOML is an escape sequence and fails to parse, which
        // is the kind of bug that only appears on the machine the file is for.
        let text = render_template(
            "127.0.0.1:8081",
            Path::new(r"C:\ProgramData\rolap\data\rolap.db"),
            Path::new(r"C:\ProgramData\rolap\logs"),
            Some(Path::new(r"C:\ProgramData\rolap\schema.yaml")),
            Path::new("/etc/rolap/schema.yaml"),
        );
        let parsed = parse_file(&text, Path::new("rolap.toml")).expect("template parses");
        assert_eq!(
            parsed.db_path.as_deref(),
            Some("C:/ProgramData/rolap/data/rolap.db")
        );
        assert!(!text.contains(r"C:\ProgramData"), "no backslash remains");
    }

    #[test]
    fn a_misspelled_key_is_an_error_naming_the_file() {
        // The failure this prevents: `bnd = "0.0.0.0:8443"` parses as a config
        // with no bind, the server silently listens on loopback, and the operator
        // cannot connect from the network they opened in the firewall.
        let err = parse_file(
            "bnd = \"0.0.0.0:8443\"\n",
            Path::new("/etc/rolap/rolap.toml"),
        )
        .expect_err("unknown key")
        .to_string();
        assert!(
            err.contains("/etc/rolap/rolap.toml"),
            "names the file: {err}"
        );
        assert!(err.contains("bnd"), "names the key: {err}");
    }

    #[test]
    fn a_missing_explicit_config_names_the_path() {
        let missing = std::env::temp_dir().join("rolap-does-not-exist.toml");
        let err = load_file(&missing).expect_err("missing file").to_string();
        assert!(err.contains("rolap-does-not-exist.toml"), "{err}");
    }

    // -- check-config -------------------------------------------------------

    /// A settings value that passes on any machine: loopback, no TLS, scratch
    /// directories for the database and logs, and the repository's own example
    /// schema (an absolute path, exactly as a service needs it).
    fn good_settings(name: &str) -> Settings {
        let dir = scratch(name);
        Settings {
            bind: Some("127.0.0.1:8081".into()),
            db_path: dir.join("rolap.db").to_string_lossy().to_string(),
            log_dir: Some(dir.join("logs").to_string_lossy().to_string()),
            schema: Some(example_schema().to_string_lossy().to_string()),
            ..Default::default()
        }
    }

    /// The schema this repository actually ships, as an absolute path.
    fn example_schema() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("schemas")
            .join("examples")
            .join("foodmart_cube.yaml")
    }

    #[test]
    fn a_valid_loopback_configuration_has_no_problems() {
        let settings = good_settings("check-ok");
        let found = problems(&settings);
        assert!(found.is_empty(), "unexpected problems: {found:?}");
    }

    /// This is the failure a service discovers first: a relative schema path is
    /// resolved against `C:\Windows\System32` under `sc.exe` and `/var/lib/rolap`
    /// under systemd, so the server starts, fails to load the model and exits.
    /// `check-config` must say so before the service is installed.
    #[test]
    fn a_missing_schema_is_a_check_config_problem_naming_the_file() {
        let mut settings = good_settings("check-schema");
        settings.schema = Some("schemas/examples/nope.yaml".into());
        let found = problems(&settings);
        assert!(
            found
                .iter()
                .any(|p| p.contains("schema file") && p.contains("nope.yaml")),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|p| p.contains("absolute") || p.contains("service")),
            "the message must explain why a relative path cannot work: {found:?}"
        );
    }

    /// A deployment that exports `ROLAP_SCHEMA` (every script written before
    /// `rolap.toml` existed) must keep working with no config file at all.
    #[test]
    fn the_schema_falls_back_to_the_environment_variable() {
        let settings = resolve(
            &CliOverrides::default(),
            |key| (key == "ROLAP_SCHEMA").then(|| "/srv/model.yaml".to_string()),
            &FileConfig::default(),
        );
        assert_eq!(settings.schema_path(), PathBuf::from("/srv/model.yaml"));
    }

    #[test]
    fn check_config_reports_every_problem_with_its_own_line() {
        let dir = scratch("check-bad");
        let settings = Settings {
            // Non-loopback without TLS: refused by policy.
            bind: Some("10.0.0.5:8081".into()),
            // A database inside a path that is a *file*, so the directory cannot
            // be created on any platform.
            db_path: {
                let blocker = dir.join("blocker");
                std::fs::write(&blocker, b"x").expect("write blocker");
                blocker.join("rolap.db").to_string_lossy().to_string()
            },
            log_dir: Some(dir.join("logs").to_string_lossy().to_string()),
            ..Default::default()
        };
        let found = problems(&settings);
        assert!(
            found
                .iter()
                .any(|p| p.contains("bind policy") && p.contains("TLS")),
            "the bind refusal is one line: {found:?}"
        );
        assert!(
            found.iter().any(|p| p.contains("query-log database")),
            "an unwritable database directory is another: {found:?}"
        );
        // The log directory is fine and must not be reported: a check that
        // complains about everything is a check nobody reads.
        assert!(
            !found.iter().any(|p| p.contains("log directory")),
            "no complaint about a writable log dir: {found:?}"
        );
    }

    #[test]
    fn half_a_certificate_pair_is_a_check_config_problem() {
        let mut settings = good_settings("check-half");
        settings.tls_cert = Some("c.pem".into());
        let found = problems(&settings);
        assert!(
            found.iter().any(|p| p.contains("ROLAP_TLS_KEY")),
            "names the missing half: {found:?}"
        );
    }

    #[test]
    fn an_unreadable_certificate_is_reported_as_unusable_material() {
        let mut settings = good_settings("check-cert");
        let missing = std::env::temp_dir().join("rolap-no-such-cert.pem");
        settings.tls_cert = Some(missing.to_string_lossy().to_string());
        settings.tls_key = Some(missing.to_string_lossy().to_string());
        let found = problems(&settings);
        assert!(
            found.iter().any(|p| p.contains("TLS material is unusable")),
            "{found:?}"
        );
    }

    // -- the packaged unit file ---------------------------------------------

    /// SPEC §3.4: the unit file's directives are asserted, because a service that
    /// refuses to start is what an operator discovers at 3 a.m.
    #[test]
    fn the_systemd_unit_hardens_the_service_and_names_its_config() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("packaging")
            .join("rolap-server.service");
        let unit = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));

        for directive in [
            "User=rolap",
            "NoNewPrivileges=true",
            "ProtectSystem=strict",
            "PrivateTmp=true",
            "ReadWritePaths=",
            "Restart=on-failure",
            "EnvironmentFile=",
        ] {
            assert!(
                unit.contains(directive),
                "packaging/rolap-server.service is missing {directive}"
            );
        }
        let exec = unit
            .lines()
            .find(|l| l.starts_with("ExecStart="))
            .unwrap_or_else(|| panic!("no ExecStart in {}", path.display()));
        assert!(
            exec.contains("rolap-server run") && exec.contains("--config"),
            "ExecStart must run the `run` subcommand against an explicit config: {exec}"
        );
        // The data and log directories the unit allows writes to are the ones the
        // server actually uses; they are named in one place (this crate), so a
        // moved default cannot leave the unit pointing at the old path.
        assert!(
            unit.contains("/var/lib/rolap") && unit.contains("/var/log/rolap"),
            "the unit must allow writes to the documented data and log directories"
        );
    }

    /// A PowerShell script that does not parse never runs, and the parse error is
    /// reported as an ordinary error, so `install-windows-service.ps1` looked like
    /// it had "installed" while the SCM still had no service. Measured: a
    /// `"$CredentialsPath:"` inside a double-quoted string is a drive-qualified
    /// variable reference (`$env:PATH` syntax), not a label. This test is the only
    /// thing between the next edit and that happening again.
    #[cfg(windows)]
    #[test]
    fn the_windows_installer_parses() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("packaging")
            .join("install-windows-service.ps1");
        assert!(path.is_file(), "missing {}", path.display());
        // Single-quoted for PowerShell, so a Windows path's backslashes survive.
        let literal = path.display().to_string().replace('\'', "''");
        let script = format!(
            "$e=$null; [System.Management.Automation.Language.Parser]::ParseFile('{literal}',[ref]$null,[ref]$e) \
             | Out-Null; if ($e.Count -gt 0) {{ $e | ForEach-Object {{ Write-Output \"$($_.Extent.StartLineNumber): $($_.Message)\" }}; exit 1 }}"
        );
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output();
        let output = match output {
            Ok(output) => output,
            // No PowerShell on this machine: the packaging script is Windows-only
            // and this test is a guard, not the shipping gate.
            Err(err) => {
                eprintln!("skipping: cannot run powershell.exe: {err}");
                return;
            }
        };
        assert!(
            output.status.success(),
            "install-windows-service.ps1 does not parse:\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn the_packaged_example_config_is_valid_and_has_no_password() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("packaging")
            .join("rolap.toml.example");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        parse_file(&text, &path).expect("the example must parse");
        assert!(
            !text.to_lowercase().contains("password ="),
            "an example config is the first file people copy: no credentials in it"
        );
    }

    #[test]
    fn multi_catalog_and_datasource_entries_parse_without_raw_passwords() {
        let toml = r#"
backend = "doris"
audit_retention_days = 90

[[datasources]]
name = "doris_fin"
kind = "doris"
endpoint = "http://doris:8030"
database = "finance"
username = "rolap"
password_ref = "env:DORIS_PASSWORD"

[[datasources]]
name = "iceberg_lake"
kind = "iceberg_rest"
endpoint = "http://polaris:8181"
database = "warehouse"

[[catalogs]]
name = "Finance"
schema = "/etc/rolap/finance.yaml"
"#;
        let parsed = parse_file(toml, Path::new("rolap.toml")).expect("multi-catalog toml");
        assert_eq!(parsed.backend.as_deref(), Some("doris"));
        assert_eq!(parsed.audit_retention_days, Some(90));
        assert_eq!(parsed.datasources.len(), 2);
        assert_eq!(parsed.datasources[0].kind, DatasourceKind::Doris);
        assert_eq!(
            parsed.datasources[0].password_ref.as_deref(),
            Some("env:DORIS_PASSWORD")
        );
        assert_eq!(parsed.datasources[1].kind, DatasourceKind::IcebergRest);
        assert_eq!(parsed.catalogs.len(), 1);
        assert_eq!(parsed.catalogs[0].name, "Finance");

        let resolved = resolve(&CliOverrides::default(), no_env, &parsed);
        assert_eq!(resolved.backend, "doris");
        assert_eq!(resolved.audit_retention_days, Some(90));
        assert_eq!(resolved.datasources.len(), 2);
        assert_eq!(resolved.catalogs.len(), 1);
    }

    #[test]
    fn starrocks_and_iceberg_rest_connection_templates_parse_cleanly() {
        let sr_toml = include_str!("../../../templates/connections/starrocks.rolap.toml");
        let sr = parse_file(sr_toml, Path::new("starrocks.rolap.toml")).expect("starrocks template");
        assert_eq!(sr.backend.as_deref(), Some("starrocks"));
        assert_eq!(sr.datasources.len(), 1);
        assert_eq!(sr.datasources[0].kind, DatasourceKind::StarRocks);

        let ice_toml = include_str!("../../../templates/connections/iceberg-rest.rolap.toml");
        let ice =
            parse_file(ice_toml, Path::new("iceberg-rest.rolap.toml")).expect("iceberg template");
        assert_eq!(ice.backend.as_deref(), Some("duckdb"));
        assert_eq!(ice.datasources.len(), 1);
        assert_eq!(ice.datasources[0].kind, DatasourceKind::IcebergRest);
    }

    #[test]
    fn pgwire_bind_resolves_from_cli_env_and_file() {
        let file = FileConfig {
            pgwire_bind: Some("127.0.0.1:5433".into()),
            ..Default::default()
        };
        let from_file = resolve(&CliOverrides::default(), no_env, &file);
        assert_eq!(from_file.pgwire_bind.as_deref(), Some("127.0.0.1:5433"));

        let from_env = resolve(
            &CliOverrides::default(),
            |k| (k == "ROLAP_PGWIRE_BIND").then(|| "127.0.0.1:5544".into()),
            &file,
        );
        assert_eq!(from_env.pgwire_bind.as_deref(), Some("127.0.0.1:5544"));

        let cli = CliOverrides {
            pgwire_bind: Some("127.0.0.1:5655".into()),
            ..Default::default()
        };
        let from_cli = resolve(
            &cli,
            |k| (k == "ROLAP_PGWIRE_BIND").then(|| "127.0.0.1:5544".into()),
            &file,
        );
        assert_eq!(from_cli.pgwire_bind.as_deref(), Some("127.0.0.1:5655"));
    }

    #[test]
    fn flight_oidc_and_trusted_principals_resolve_with_precedence() {
        let toml = r#"
flight_enabled = true
flight_bind = "127.0.0.1:8815"
tabular_enabled = true
trusted_service_principals = ["pbi_gateway"]

[oidc]
issuer = "https://idp.example.com"
audience = "olap-assist"
"#;
        let parsed = parse_file(toml, Path::new("rolap.toml")).expect("p3 config parses");
        let resolved = resolve(
            &CliOverrides {
                flight_bind: Some("127.0.0.1:9915".into()),
                ..Default::default()
            },
            |k| match k {
                "ROLAP_TRUSTED_SERVICE_PRINCIPALS" => Some("ssrs_svc, pbi_gateway".into()),
                "ROLAP_OIDC_ROLES_CLAIM" => Some("groups".into()),
                _ => None,
            },
            &parsed,
        );
        assert!(resolved.flight_enabled);
        assert!(resolved.tabular_enabled);
        assert_eq!(resolved.effective_flight_bind().as_deref(), Some("127.0.0.1:9915"));
        assert_eq!(resolved.oidc.issuer.as_deref(), Some("https://idp.example.com"));
        assert_eq!(resolved.oidc.roles_claim.as_deref(), Some("groups"));
        assert_eq!(
            resolved.trusted_service_principals,
            vec!["pbi_gateway".to_string(), "ssrs_svc".to_string()]
        );
    }
}
