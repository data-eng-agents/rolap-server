//! HTTP Basic Auth for the server's XMLA and control planes (DESKTOP_SPEC.md §3.1).
//!
//! Both the XMLA data plane and the schema control plane must never be
//! accidentally open. Credentials come from `ROLAP_USERNAME` /
//! `ROLAP_PASSWORD`; when they are absent both planes **fail closed**
//! with 503 rather than serving unauthenticated.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{HeaderValue, AUTHORIZATION};
use axum::http::{HeaderMap, Response, StatusCode};
use axum::middleware::Next;
use rolap_semantic::rbac::UserPrincipal;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::Settings;

/// Outcome of checking one request's credentials.
#[derive(Debug, Clone, PartialEq)]
pub enum AuthOutcome {
    /// Credentials matched.
    Ok,
    /// Credentials were absent or wrong.
    Unauthorized,
    /// The server has no credentials configured, so the plane stays closed.
    NotConfigured,
}

/// Stored credential secret for HTTP Basic / PG-Wire authentication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredSecret {
    Plain(String),
    Sha256Hex(String),
}

impl StoredSecret {
    pub fn matches(&self, candidate: &str) -> bool {
        match self {
            StoredSecret::Plain(expected) => {
                constant_time_eq(candidate.as_bytes(), expected.as_bytes())
            }
            StoredSecret::Sha256Hex(expected_hex) => {
                let normalized = expected_hex.trim().to_ascii_lowercase();
                if normalized.len() != 64 {
                    return false;
                }
                let computed = sha256_hex(candidate.as_bytes());
                constant_time_eq(computed.as_bytes(), normalized.as_bytes())
            }
        }
    }

    pub fn plain_str(&self) -> Option<&str> {
        match self {
            StoredSecret::Plain(s) => Some(s.as_str()),
            StoredSecret::Sha256Hex(_) => None,
        }
    }
}

/// Authenticated user record with credential + server-bound [`UserPrincipal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthUser {
    pub principal: UserPrincipal,
    pub secret: StoredSecret,
}

/// Resolved server authentication store supporting multi-user Basic Auth,
/// optional HS256 / OIDC RS256 Bearer JWT claims, and legacy `ROLAP_USERNAME`/`ROLAP_PASSWORD`.
#[derive(Debug, Clone, Default)]
pub struct AuthConfig {
    pub users: Vec<AuthUser>,
    pub jwt_hs256_secret: Option<String>,
    pub oidc: Option<crate::oidc::OidcValidator>,
    pub trusted_service_principals: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct EnvUserEntry {
    username: String,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    password_ref: Option<String>,
    #[serde(default)]
    password_sha256: Option<String>,
    #[serde(default)]
    allowed_roles: Vec<String>,
    #[serde(default)]
    default_role: Option<String>,
    #[serde(default)]
    is_admin: bool,
    #[serde(default)]
    attributes: BTreeMap<String, String>,
}

impl AuthConfig {
    pub fn has_credentials(&self) -> bool {
        !self.users.is_empty() || self.jwt_hs256_secret.is_some() || self.oidc.is_some()
    }

    /// Build [`AuthConfig`] from resolved [`Settings`] (`[[users]]`) plus
    /// environment variables (`ROLAP_USERS_JSON`, `ROLAP_JWT_SECRET`, and
    /// fallback `ROLAP_USERNAME`/`ROLAP_PASSWORD`).
    pub fn from_settings(settings: &Settings) -> anyhow::Result<Self> {
        let mut users: Vec<AuthUser> = Vec::new();
        let mut push_or_replace = |entry: AuthUser| {
            if let Some(slot) = users
                .iter_mut()
                .find(|u| u.principal.username == entry.principal.username)
            {
                *slot = entry;
            } else {
                users.push(entry);
            }
        };

        // Legacy single-credential fallback loaded first so explicit `[[users]]`
        // or `ROLAP_USERS_JSON` entries override it per username.
        if let Some((user, pass)) = configured() {
            push_or_replace(AuthUser {
                principal: single_user_principal(&user),
                secret: StoredSecret::Plain(pass),
            });
        }

        for u in &settings.users {
            let username = u.username.trim();
            if username.is_empty() {
                anyhow::bail!("[[users]] entry must declare a non-empty username");
            }
            let raw_secret = resolve_env_secret_opt(u.password_ref.as_deref())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "user '{username}' in [[users]] has missing or empty password_ref"
                    )
                })?;
            let secret = parse_stored_secret(&raw_secret);
            push_or_replace(AuthUser {
                principal: UserPrincipal {
                    username: username.to_string(),
                    allowed_roles: u.allowed_roles.clone(),
                    default_role: u.default_role.clone(),
                    is_admin: u.is_admin,
                    session_attrs: u.attributes.clone(),
                },
                secret,
            });
        }

        if let Ok(raw_json) = std::env::var("ROLAP_USERS_JSON") {
            let trimmed = raw_json.trim();
            if !trimmed.is_empty() {
                let parsed: Vec<EnvUserEntry> = serde_json::from_str(trimmed)
                    .map_err(|e| anyhow::anyhow!("invalid ROLAP_USERS_JSON: {e}"))?;
                for u in parsed {
                    let username = u.username.trim();
                    if username.is_empty() {
                        anyhow::bail!("ROLAP_USERS_JSON entry must declare a non-empty username");
                    }
                    let secret = if let Some(hex) = u
                        .password_sha256
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        StoredSecret::Sha256Hex(
                            hex.strip_prefix("sha256:").unwrap_or(hex).to_string(),
                        )
                    } else if let Some(p) = u.password.filter(|s| !s.is_empty()) {
                        parse_stored_secret(&p)
                    } else if let Some(p) = resolve_env_secret_opt(u.password_ref.as_deref())
                        .filter(|s| !s.is_empty())
                    {
                        parse_stored_secret(&p)
                    } else {
                        anyhow::bail!(
                            "ROLAP_USERS_JSON user '{username}' must provide password, password_ref, or password_sha256"
                        );
                    };
                    push_or_replace(AuthUser {
                        principal: UserPrincipal {
                            username: username.to_string(),
                            allowed_roles: u.allowed_roles,
                            default_role: u.default_role,
                            is_admin: u.is_admin,
                            session_attrs: u.attributes,
                        },
                        secret,
                    });
                }
            }
        }

        let jwt_hs256_secret = std::env::var("ROLAP_JWT_SECRET")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let oidc = crate::oidc::OidcValidator::from_config(&settings.oidc)?;

        Ok(Self {
            users,
            jwt_hs256_secret,
            oidc,
            trusted_service_principals: settings.trusted_service_principals.clone(),
        })
    }

    /// Build [`AuthConfig`] from a legacy `(username, password)` pair.
    pub fn from_legacy(creds: Option<(String, String)>) -> Self {
        let users = match creds {
            Some((u, p)) => vec![AuthUser {
                principal: single_user_principal(&u),
                secret: StoredSecret::Plain(p),
            }],
            None => Vec::new(),
        };
        Self {
            users,
            jwt_hs256_secret: None,
            oidc: None,
            trusted_service_principals: Vec::new(),
        }
    }

    /// Constant-time credential lookup scanning all configured users without
    /// short-circuiting on username matches.
    pub fn authenticate_basic(&self, username: &str, password: &str) -> Option<UserPrincipal> {
        let mut matched: Option<UserPrincipal> = None;
        for entry in &self.users {
            let u_ok = constant_time_eq(username.as_bytes(), entry.principal.username.as_bytes());
            let p_ok = entry.secret.matches(password);
            if u_ok & p_ok {
                matched = Some(entry.principal.clone());
            }
        }
        matched
    }

    pub fn find_user(&self, username: &str) -> Option<&AuthUser> {
        self.users
            .iter()
            .find(|u| constant_time_eq(username.as_bytes(), u.principal.username.as_bytes()))
    }

    pub fn authenticate_bearer(&self, token: &str) -> Option<UserPrincipal> {
        if let Some(secret) = self.jwt_hs256_secret.as_deref() {
            if let Some(p) = verify_hs256_jwt(token, secret) {
                return Some(p);
            }
        }
        if let Some(oidc) = &self.oidc {
            if let Ok(p) = oidc.verify_token_sync(token) {
                return Some(p);
            }
        }
        None
    }

    pub async fn authenticate_bearer_async(&self, token: &str) -> Option<UserPrincipal> {
        if let Some(secret) = self.jwt_hs256_secret.as_deref() {
            if let Some(p) = verify_hs256_jwt(token, secret) {
                return Some(p);
            }
        }
        if let Some(oidc) = &self.oidc {
            match oidc.verify_token(token).await {
                Ok(p) => return Some(p),
                Err(err) => {
                    tracing::warn!(target: "auth", %err, "OIDC bearer JWT verification failed");
                }
            }
        }
        None
    }

    pub fn check_request(&self, headers: &HeaderMap) -> Result<UserPrincipal, AuthOutcome> {
        if !self.has_credentials() {
            return Err(AuthOutcome::NotConfigured);
        }
        let Some(value) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
            return Err(AuthOutcome::Unauthorized);
        };
        let trimmed = value.trim();
        if let Some(token) = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
        {
            return self
                .authenticate_bearer(token.trim())
                .ok_or(AuthOutcome::Unauthorized);
        }
        self.check_basic_header(trimmed)
    }

    pub async fn check_request_async(
        &self,
        headers: &HeaderMap,
    ) -> Result<UserPrincipal, AuthOutcome> {
        if !self.has_credentials() {
            return Err(AuthOutcome::NotConfigured);
        }
        let Some(value) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
            return Err(AuthOutcome::Unauthorized);
        };
        let trimmed = value.trim();
        if let Some(token) = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
        {
            return self
                .authenticate_bearer_async(token.trim())
                .await
                .ok_or(AuthOutcome::Unauthorized);
        }
        self.check_basic_header(trimmed)
    }

    fn check_basic_header(&self, trimmed: &str) -> Result<UserPrincipal, AuthOutcome> {
        let Some(encoded) = trimmed
            .strip_prefix("Basic ")
            .or_else(|| trimmed.strip_prefix("basic "))
        else {
            return Err(AuthOutcome::Unauthorized);
        };
        let decoded = base64_decode(encoded.trim()).ok_or(AuthOutcome::Unauthorized)?;
        let decoded = String::from_utf8(decoded).map_err(|_| AuthOutcome::Unauthorized)?;
        let (user, pass) = decoded.split_once(':').ok_or(AuthOutcome::Unauthorized)?;
        self.authenticate_basic(user, pass)
            .ok_or(AuthOutcome::Unauthorized)
    }
}

fn parse_stored_secret(raw: &str) -> StoredSecret {
    if let Some(hex) = raw.strip_prefix("sha256:") {
        StoredSecret::Sha256Hex(hex.trim().to_string())
    } else {
        StoredSecret::Plain(raw.to_string())
    }
}

fn resolve_env_secret_opt(password_ref: Option<&str>) -> Option<String> {
    let raw = password_ref.map(str::trim).filter(|s| !s.is_empty())?;
    let var_name = raw.strip_prefix("env:").unwrap_or(raw).trim();
    std::env::var(var_name).ok()
}

/// Construct the [`UserPrincipal`] for legacy single-user `ROLAP_USERNAME`.
///
/// - When `ROLAP_XMLA_ROLE` is set, the principal is strictly locked to that
///   single role (client requests cannot escalate).
/// - When `ROLAP_XMLA_ROLE` is unset, the principal is only unrestricted admin
///   if `ROLAP_ALLOW_UNRESTRICTED_ADMIN=1` is explicitly opted in; otherwise it
///   holds no role grant and **fails closed** on any cube declaring RLS roles.
pub fn single_user_principal(username: &str) -> UserPrincipal {
    if let Ok(role) = std::env::var("ROLAP_XMLA_ROLE") {
        let trimmed = role.trim();
        if !trimmed.is_empty() {
            return UserPrincipal::with_role(username, trimmed);
        }
    }
    if std::env::var("ROLAP_ALLOW_UNRESTRICTED_ADMIN").is_ok_and(|v| v.trim() == "1") {
        UserPrincipal::admin(username)
    } else {
        UserPrincipal::restricted(username, Vec::new(), None)
    }
}

/// Configured credentials, if the environment provides them.
pub fn configured() -> Option<(String, String)> {
    let user = std::env::var("ROLAP_USERNAME").ok()?;
    let pass = std::env::var("ROLAP_PASSWORD").ok()?;
    if user.is_empty() || pass.is_empty() {
        return None;
    }
    Some((user, pass))
}

/// Length-independent, value-constant-time byte comparison.
///
/// Early-returning comparisons leak the matching prefix length through timing.
/// This accumulates differences over the full length instead. The `max` is
/// folded in so different lengths cost the same too.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u8;
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn constant_time_eq_pub(a: &[u8], b: &[u8]) -> bool {
    constant_time_eq(a, b)
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let digest = Sha256::digest(key);
        k[..32].copy_from_slice(&digest);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn verify_hs256_jwt(token: &str, secret: &str) -> Option<UserPrincipal> {
    let mut parts = token.split('.');
    let header_b64 = parts.next()?;
    let payload_b64 = parts.next()?;
    let sig_b64 = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let header_bytes = base64_decode_url_or_std(header_b64)?;
    let header_val: serde_json::Value = serde_json::from_slice(&header_bytes).ok()?;
    if header_val.get("alg").and_then(|v| v.as_str()) != Some("HS256") {
        return None;
    }

    let signing_input = format!("{header_b64}.{payload_b64}");
    let expected_sig = hmac_sha256(secret.as_bytes(), signing_input.as_bytes());
    let supplied_sig = base64_decode_url_or_std(sig_b64)?;
    if !constant_time_eq(&supplied_sig, &expected_sig) {
        return None;
    }

    let payload_bytes = base64_decode_url_or_std(payload_b64)?;
    let claims: serde_json::Value = serde_json::from_slice(&payload_bytes).ok()?;

    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if let Some(exp) = claims.get("exp").and_then(|v| v.as_i64()) {
        if now_unix >= exp {
            return None;
        }
    }
    if let Some(nbf) = claims.get("nbf").and_then(|v| v.as_i64()) {
        if now_unix < nbf {
            return None;
        }
    }

    let username = claims
        .get("sub")
        .or_else(|| claims.get("username"))
        .or_else(|| claims.get("preferred_username"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();

    let mut allowed_roles: Vec<String> = Vec::new();
    if let Some(arr) = claims.get("roles").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(r) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                allowed_roles.push(r.to_string());
            }
        }
    } else if let Some(single) = claims
        .get("role")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        allowed_roles.push(single.to_string());
    }

    let default_role = claims
        .get("default_role")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let is_admin = claims
        .get("is_admin")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let mut session_attrs = BTreeMap::new();
    if let Some(obj) = claims.get("attributes").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            let s = match v {
                serde_json::Value::String(st) => st.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                serde_json::Value::Bool(b) => b.to_string(),
                _ => continue,
            };
            session_attrs.insert(k.clone(), s);
        }
    }

    Some(UserPrincipal {
        username,
        allowed_roles,
        default_role,
        is_admin,
        session_attrs,
    })
}

/// Decode `Authorization: Basic base64(user:pass)` and compare.
pub fn check(headers: &HeaderMap, creds: Option<&(String, String)>) -> AuthOutcome {
    let Some((expected_user, expected_pass)) = creds else {
        return AuthOutcome::NotConfigured;
    };
    let Some(value) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return AuthOutcome::Unauthorized;
    };
    let Some(encoded) = value
        .strip_prefix("Basic ")
        .or_else(|| value.strip_prefix("basic "))
    else {
        return AuthOutcome::Unauthorized;
    };
    let decoded = match base64_decode(encoded.trim()) {
        Some(d) => d,
        None => return AuthOutcome::Unauthorized,
    };
    let decoded = match String::from_utf8(decoded) {
        Ok(s) => s,
        Err(_) => return AuthOutcome::Unauthorized,
    };
    let Some((user, pass)) = decoded.split_once(':') else {
        return AuthOutcome::Unauthorized;
    };
    // Compare both parts; do not short-circuit on the username.
    let user_ok = constant_time_eq(user.as_bytes(), expected_user.as_bytes());
    let pass_ok = constant_time_eq(pass.as_bytes(), expected_pass.as_bytes());
    if user_ok & pass_ok {
        AuthOutcome::Ok
    } else {
        AuthOutcome::Unauthorized
    }
}

/// Response for a rejected request: 401 with a challenge, or 503 explaining
/// that the server has no credentials configured.
///
/// Kept for the control plane, which is JSON. XMLA callers should use
/// [`rejection_for`] so the same outcome is rendered as SOAP on that route.
pub fn rejection(outcome: &AuthOutcome) -> (StatusCode, String, Option<HeaderValue>) {
    rejection_for(outcome.clone(), false)
}

/// Render a rejection in the wire format the route's clients actually speak.
///
/// `xmla` selects SOAP. This matters because a SOAP client cannot parse a JSON
/// body: MSOLAP received `401 application/json`, failed to read the challenge,
/// and reported a generic "Bad Request" while never sending credentials. The
/// control plane stays JSON because that is what the desktop client unmarshals.
pub fn rejection_for(
    outcome: AuthOutcome,
    xmla: bool,
) -> (StatusCode, String, Option<HeaderValue>) {
    let (status, message, challenge) = rejection_message(&outcome);
    if xmla {
        (status, soap_fault(&message), challenge)
    } else {
        (
            status,
            format!("{{\"error\":{}}}", json_string(&message)),
            challenge,
        )
    }
}

fn rejection_message(outcome: &AuthOutcome) -> (StatusCode, String, Option<HeaderValue>) {
    match outcome {
        AuthOutcome::Ok => unreachable!("rejection() called for an accepted request"),
        AuthOutcome::NotConfigured => (
            StatusCode::SERVICE_UNAVAILABLE,
            "server is disabled: set ROLAP_USERNAME and ROLAP_PASSWORD on the server".to_string(),
            None,
        ),
        AuthOutcome::Unauthorized => (
            StatusCode::UNAUTHORIZED,
            "authentication required".to_string(),
            Some(HeaderValue::from_static("Basic realm=\"rolap\"")),
        ),
    }
}

/// Axum middleware enforcing legacy single-user [`check`], attaching
/// [`UserPrincipal`] as a request extension on success.
pub async fn verify(
    State(creds): State<Option<(String, String)>>,
    mut request: Request,
    next: Next,
) -> Response<Body> {
    let auth_scheme = request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split_whitespace().next().unwrap_or("<empty>"))
        .unwrap_or("none");
    tracing::info!(
        target: "auth",
        auth_scheme = %auth_scheme,
        method = %request.method(),
        path = %request.uri().path(),
        "authentication attempt"
    );

    let outcome = check(request.headers(), creds.as_ref());
    if outcome == AuthOutcome::Ok {
        if let Some((user, _)) = &creds {
            request
                .extensions_mut()
                .insert(single_user_principal(user));
        }
        return next.run(request).await;
    }
    build_rejection_response(&request, outcome)
}

/// Axum middleware enforcing multi-user Basic Auth and/or HS256 Bearer JWT via
/// [`AuthConfig`], attaching the verified [`UserPrincipal`] into request
/// extensions so `/xmla`, `/semantic/*`, and `/mcp` enforce identity-bound RBAC.
pub async fn verify_with_config(
    State(config): State<AuthConfig>,
    mut request: Request,
    next: Next,
) -> Response<Body> {
    let auth_scheme = request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split_whitespace().next().unwrap_or("<empty>"))
        .unwrap_or("none");
    tracing::info!(
        target: "auth",
        auth_scheme = %auth_scheme,
        method = %request.method(),
        path = %request.uri().path(),
        "authentication attempt"
    );

    match config.check_request_async(request.headers()).await {
        Ok(principal) => {
            request.extensions_mut().insert(principal);
            next.run(request).await
        }
        Err(outcome) => build_rejection_response(&request, outcome),
    }
}

fn build_rejection_response(request: &Request, outcome: AuthOutcome) -> Response<Body> {
    let xmla = request.uri().path() == "/xmla";
    let (status, body, challenge) = rejection_for(outcome, xmla);
    tracing::warn!(
        target: "auth",
        status = status.as_u16(),
        path = %request.uri().path(),
        "rejected unauthenticated request"
    );
    let content_type = if xmla {
        "application/soap+xml"
    } else {
        "application/json"
    };
    let mut resp = Response::builder()
        .status(status)
        .header(axum::http::header::CONTENT_TYPE, content_type);
    if let Some(c) = challenge {
        resp = resp.header("www-authenticate", c);
    }
    resp.body(Body::from(body))
        .expect("static response is well formed")
}

/// A SOAP 1.1 Fault carrying the same message the JSON body would have used.
fn soap_fault(message: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\">\
<soap:Body><soap:Fault>\
<faultcode>soap:Client</faultcode>\
<faultstring>{}</faultstring>\
<detail>{}</detail>\
</soap:Fault></soap:Body></soap:Envelope>",
        xml_escape(message),
        xml_escape(message)
    )
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Minimal JSON string escaping for the one field we emit.
fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Minimal standard-alphabet base64 decoder.
///
/// Avoids pulling in a dependency for ~30 lines: the control plane only ever
/// decodes short `user:pass` blobs.
pub(crate) fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &c in input.as_bytes() {
        if c == b'=' {
            break;
        }
        // Whitespace is legal in base64 bodies.
        if c.is_ascii_whitespace() {
            continue;
        }
        let v = val(c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn base64_decode_url_or_std(input: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &c in input.as_bytes() {
        if c == b'=' {
            break;
        }
        if c.is_ascii_whitespace() {
            continue;
        }
        let v = val(c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;

    fn basic(user: &str, pass: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        // "user:pass" base64-encoded, with padding.
        let raw = format!("{user}:{pass}");
        let encoded = base64_encode(raw.as_bytes());
        h.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Basic {encoded}")).unwrap(),
        );
        h
    }

    /// Encode helper for tests (the server never encodes).
    fn base64_encode(input: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in input.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            out.push(T[((n >> 18) & 63) as usize] as char);
            out.push(T[((n >> 12) & 63) as usize] as char);
            out.push(if chunk.len() > 1 {
                T[((n >> 6) & 63) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                T[(n & 63) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    #[test]
    fn base64_roundtrips_including_padding() {
        for s in ["a:b", "user:pass", "u:p", "rolap:rolap", "x:"] {
            let enc = base64_encode(s.as_bytes());
            assert_eq!(base64_decode(&enc).unwrap(), s.as_bytes(), "{s}");
        }
    }

    #[test]
    fn accepts_correct_credentials() {
        let creds = ("rolap".to_string(), "s3cret".to_string());
        let h = basic("rolap", "s3cret");
        assert_eq!(check(&h, Some(&creds)), AuthOutcome::Ok);
    }

    #[test]
    fn rejects_wrong_password() {
        let creds = ("rolap".to_string(), "s3cret".to_string());
        assert_eq!(
            check(&basic("rolap", "wrong"), Some(&creds)),
            AuthOutcome::Unauthorized
        );
    }

    #[test]
    fn rejects_wrong_user() {
        let creds = ("rolap".to_string(), "s3cret".to_string());
        assert_eq!(
            check(&basic("mallory", "s3cret"), Some(&creds)),
            AuthOutcome::Unauthorized
        );
    }

    #[test]
    fn rejects_missing_header() {
        let creds = ("rolap".to_string(), "s3cret".to_string());
        assert_eq!(
            check(&HeaderMap::new(), Some(&creds)),
            AuthOutcome::Unauthorized
        );
    }

    #[test]
    fn rejects_non_basic_scheme() {
        let creds = ("rolap".to_string(), "s3cret".to_string());
        let mut h = HeaderMap::new();
        h.insert(AUTHORIZATION, HeaderValue::from_static("Bearer abc"));
        assert_eq!(check(&h, Some(&creds)), AuthOutcome::Unauthorized);
    }

    #[test]
    fn rejects_when_no_credentials_configured() {
        // Fail closed: a state-mutating plane must not be open by accident.
        let h = basic("anyone", "anything");
        assert_eq!(check(&h, None), AuthOutcome::NotConfigured);
    }

    #[test]
    fn rejection_for_unconfigured_is_503_not_401() {
        let (status, body, challenge) = rejection(&AuthOutcome::NotConfigured);
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.contains("ROLAP_USERNAME"));
        assert!(challenge.is_none());
    }

    #[test]
    fn rejection_for_bad_credentials_is_401_with_challenge() {
        let (status, _, challenge) = rejection(&AuthOutcome::Unauthorized);
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(challenge.is_some(), "must send WWW-Authenticate");
    }

    #[test]
    fn constant_time_eq_matches_semantics() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(!constant_time_eq(b"", b"a"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn password_containing_a_colon_still_works() {
        let creds = ("u".to_string(), "pa:ss:word".to_string());
        assert_eq!(
            check(&basic("u", "pa:ss:word"), Some(&creds)),
            AuthOutcome::Ok
        );
    }

    // The XMLA data plane is SOAP. Answering a rejected MSOLAP request with
    // `application/json` left MSOLAP unable to parse the 401, so it never acted
    // on the WWW-Authenticate challenge and reported a generic "Bad Request"
    // instead. The response has to be SOAP on the SOAP route and JSON on the
    // control plane; these tests pin both so the two cannot drift again.
    #[test]
    fn xmla_rejection_is_a_soap_fault_not_json() {
        let (status, body, challenge) = rejection_for(AuthOutcome::Unauthorized, true);
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(challenge.is_some(), "must send WWW-Authenticate");
        assert!(
            body.contains("Fault"),
            "an XMLA client cannot parse a JSON body; got: {body}"
        );
        assert!(
            !body.trim_start().starts_with('{'),
            "SOAP route must not answer with JSON: {body}"
        );
    }

    #[test]
    fn control_plane_rejection_stays_json() {
        let (status, body, _) = rejection_for(AuthOutcome::Unauthorized, false);
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(body.contains("authentication required"));
        assert!(
            body.trim_start().starts_with('{'),
            "control plane is JSON: {body}"
        );
    }

    #[test]
    fn xmla_not_configured_is_also_a_soap_fault() {
        let (status, body, _) = rejection_for(AuthOutcome::NotConfigured, true);
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            body.contains("Fault"),
            "a 503 on the XMLA route must still be SOAP: {body}"
        );
        assert!(body.contains("ROLAP_USERNAME"), "must name the variable");
    }

    fn base64url_encode(input: &[u8]) -> String {
        base64_encode(input)
            .replace('+', "-")
            .replace('/', "_")
            .trim_end_matches('=')
            .to_string()
    }

    fn sign_hs256_test_jwt(payload: &serde_json::Value, secret: &str) -> String {
        let h = base64url_encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let p = base64url_encode(payload.to_string().as_bytes());
        let signing = format!("{h}.{p}");
        let sig = hmac_sha256(secret.as_bytes(), signing.as_bytes());
        format!("{signing}.{}", base64url_encode(&sig))
    }

    #[test]
    fn multi_user_auth_config_verifies_sha256_and_binds_roles() {
        let cfg = AuthConfig {
            users: vec![
                AuthUser {
                    principal: UserPrincipal {
                        username: "alice".to_string(),
                        allowed_roles: vec!["WestManager".to_string()],
                        default_role: Some("WestManager".to_string()),
                        is_admin: false,
                        session_attrs: BTreeMap::from([("region".into(), "West".into())]),
                    },
                    secret: StoredSecret::Sha256Hex(sha256_hex(b"alice-pass")),
                },
                AuthUser {
                    principal: UserPrincipal::admin("boss"),
                    secret: StoredSecret::Plain("boss-pass".to_string()),
                },
            ],
            jwt_hs256_secret: None,
            ..Default::default()
        };

        let alice = cfg
            .check_request(&basic("alice", "alice-pass"))
            .expect("alice authenticates via sha256");
        assert_eq!(alice.username, "alice");
        assert!(!alice.is_admin);
        assert_eq!(alice.allowed_roles, vec!["WestManager".to_string()]);
        assert_eq!(alice.session_map().get("$user.region").map(String::as_str), Some("West"));

        assert_eq!(
            cfg.check_request(&basic("alice", "wrong")),
            Err(AuthOutcome::Unauthorized)
        );
        let boss = cfg
            .check_request(&basic("boss", "boss-pass"))
            .expect("boss authenticates");
        assert!(boss.is_admin);
    }

    #[test]
    fn bearer_hs256_jwt_verifies_signature_expiry_and_claims() {
        let secret = "super-secret-signing-key";
        let cfg = AuthConfig {
            users: Vec::new(),
            jwt_hs256_secret: Some(secret.to_string()),
            ..Default::default()
        };
        let future_exp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            + 3600;
        let tok = sign_hs256_test_jwt(
            &serde_json::json!({
                "sub": "carol",
                "roles": ["RegionalManager"],
                "default_role": "RegionalManager",
                "attributes": { "store_country": "Canada" },
                "exp": future_exp
            }),
            secret,
        );
        let mut h = HeaderMap::new();
        h.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {tok}")).unwrap(),
        );
        let carol = cfg.check_request(&h).expect("valid JWT authenticates");
        assert_eq!(carol.username, "carol");
        assert_eq!(carol.allowed_roles, vec!["RegionalManager".to_string()]);
        assert_eq!(
            carol.session_map().get("$user.store_country").map(String::as_str),
            Some("Canada")
        );

        // Wrong secret must fail
        let bad_cfg = AuthConfig {
            users: Vec::new(),
            jwt_hs256_secret: Some("wrong-secret".to_string()),
            ..Default::default()
        };
        assert_eq!(bad_cfg.check_request(&h), Err(AuthOutcome::Unauthorized));

        // Expired token must fail
        let expired = sign_hs256_test_jwt(
            &serde_json::json!({
                "sub": "carol",
                "roles": ["RegionalManager"],
                "exp": 1_000_000
            }),
            secret,
        );
        let mut h_exp = HeaderMap::new();
        h_exp.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {expired}")).unwrap(),
        );
        assert_eq!(cfg.check_request(&h_exp), Err(AuthOutcome::Unauthorized));
    }
}
