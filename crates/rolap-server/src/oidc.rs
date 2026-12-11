//! OIDC / JWKS RS256/RS384/RS512 Bearer JWT validation and dynamic RLS claim mapping (P3.2).
//!
//! Validates RSA PKCS#1 v1.5 JWT signatures (RFC 8017) against JWK public keys
//! sourced either from OIDC discovery (`{issuer}/.well-known/openid-configuration`),
//! a direct `jwks_url`, or offline `jwks_json`. Validated user/role/attribute claims
//! map directly into [`UserPrincipal`] so `rolap-ir` enforces `ADR-0001` RLS.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rolap_semantic::rbac::UserPrincipal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256, Sha384, Sha512};
use tokio::sync::RwLock;

use crate::config::OidcFileConfig;

const DEFAULT_JWKS_TTL_SECS: u64 = 300;
const MIN_REFRESH_COOLDOWN: Duration = Duration::from_secs(30);

/// Errors emitted while verifying OIDC Bearer tokens (logged safely without secrets).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OidcError {
    #[error("malformed JWT structure")]
    MalformedToken,
    #[error("unsupported or disallowed JWT algorithm `{0}`")]
    UnsupportedAlg(String),
    #[error("JWT signature verification failed")]
    InvalidSignature,
    #[error("no matching RSA verification key found")]
    NoMatchingKey,
    #[error("JWT is expired or not yet valid")]
    InvalidTimeClaim,
    #[error("JWT issuer mismatch")]
    IssuerMismatch,
    #[error("JWT audience mismatch")]
    AudienceMismatch,
    #[error("JWT missing usable username claim")]
    MissingUsername,
    #[error("JWKS fetch failed: {0}")]
    JwksFetch(String),
}

#[derive(Debug, Clone, Deserialize)]
pub struct JwkSet {
    pub keys: Vec<JwkKey>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JwkKey {
    pub kty: String,
    #[serde(default)]
    pub kid: Option<String>,
    #[serde(default)]
    pub alg: Option<String>,
    #[serde(default, rename = "use")]
    pub key_use: Option<String>,
    #[serde(default)]
    pub n: Option<String>,
    #[serde(default)]
    pub e: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct DiscoveryDoc {
    jwks_uri: String,
}

#[derive(Debug, Clone)]
struct CachedJwks {
    keys: Vec<JwkKey>,
    fetched_at: Instant,
}

/// Resolved OIDC validator with cached JWKS lookup and dynamic RLS claim extraction.
#[derive(Debug, Clone)]
pub struct OidcValidator {
    pub issuer: Option<String>,
    pub jwks_url: Option<String>,
    pub audience: Option<String>,
    pub username_claim: Option<String>,
    pub roles_claim: Option<String>,
    pub default_role: Option<String>,
    pub admin_role: Option<String>,
    pub cache_ttl: Duration,
    cache: Arc<RwLock<Option<CachedJwks>>>,
    client: reqwest::Client,
}

impl OidcValidator {
    /// Construct an [`OidcValidator`] from resolved config; returns `None` when OIDC is unconfigured.
    pub fn from_config(cfg: &OidcFileConfig) -> anyhow::Result<Option<Self>> {
        let issuer = clean_opt(cfg.issuer.as_deref());
        let jwks_url = clean_opt(cfg.jwks_url.as_deref());
        let jwks_json = clean_opt(cfg.jwks_json.as_deref());
        if issuer.is_none() && jwks_url.is_none() && jwks_json.is_none() {
            return Ok(None);
        }

        let initial_cache = if let Some(raw_jwks) = jwks_json {
            let parsed: JwkSet = serde_json::from_str(&raw_jwks)
                .map_err(|e| anyhow::anyhow!("invalid OIDC jwks_json: {e}"))?;
            Some(CachedJwks {
                keys: parsed.keys,
                fetched_at: Instant::now(),
            })
        } else {
            None
        };

        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| anyhow::anyhow!("build OIDC HTTP client: {e}"))?;

        let ttl_secs = cfg
            .jwks_cache_ttl_secs
            .unwrap_or(DEFAULT_JWKS_TTL_SECS)
            .max(10);

        Ok(Some(Self {
            issuer,
            jwks_url,
            audience: clean_opt(cfg.audience.as_deref()),
            username_claim: clean_opt(cfg.username_claim.as_deref()),
            roles_claim: clean_opt(cfg.roles_claim.as_deref()),
            default_role: clean_opt(cfg.default_role.as_deref()),
            admin_role: clean_opt(cfg.admin_role.as_deref()),
            cache_ttl: Duration::from_secs(ttl_secs),
            cache: Arc::new(RwLock::new(initial_cache)),
            client,
        }))
    }

    /// Synchronously validate a Bearer JWT against already-cached or inline JWKS.
    pub fn verify_token_sync(&self, token: &str) -> Result<UserPrincipal, OidcError> {
        let keys = {
            let guard = self.cache.try_read().map_err(|_| OidcError::NoMatchingKey)?;
            guard
                .as_ref()
                .map(|c| c.keys.clone())
                .unwrap_or_default()
        };
        if keys.is_empty() {
            return Err(OidcError::NoMatchingKey);
        }
        self.verify_with_keys(token, &keys)
    }

    /// Validate a Bearer JWT asynchronously, refreshing JWKS via `jwks_url` or
    /// `{issuer}/.well-known/openid-configuration` when needed.
    pub async fn verify_token(&self, token: &str) -> Result<UserPrincipal, OidcError> {
        let header = decode_header(token)?;
        let keys = self.get_keys(header.kid.as_deref()).await?;
        self.verify_with_keys(token, &keys)
    }

    async fn get_keys(&self, kid: Option<&str>) -> Result<Vec<JwkKey>, OidcError> {
        let mut needs_refresh = false;
        {
            let guard = self.cache.read().await;
            match guard.as_ref() {
                None => needs_refresh = true,
                Some(cached) => {
                    let expired = cached.fetched_at.elapsed() >= self.cache_ttl;
                    let missing_kid = kid.is_some_and(|want| {
                        !cached
                            .keys
                            .iter()
                            .any(|k| k.kid.as_deref() == Some(want))
                    });
                    if (expired || missing_kid)
                        && (self.jwks_url.is_some() || self.issuer.is_some())
                        && cached.fetched_at.elapsed() >= MIN_REFRESH_COOLDOWN
                    {
                        needs_refresh = true;
                    } else if !expired && !missing_kid {
                        return Ok(cached.keys.clone());
                    } else if self.jwks_url.is_none() && self.issuer.is_none() {
                        return Ok(cached.keys.clone());
                    }
                }
            }
        }

        if needs_refresh && (self.jwks_url.is_some() || self.issuer.is_some()) {
            let fetched = self.fetch_jwks().await?;
            let mut guard = self.cache.write().await;
            *guard = Some(CachedJwks {
                keys: fetched.clone(),
                fetched_at: Instant::now(),
            });
            return Ok(fetched);
        }

        let guard = self.cache.read().await;
        guard
            .as_ref()
            .map(|c| c.keys.clone())
            .filter(|k| !k.is_empty())
            .ok_or(OidcError::NoMatchingKey)
    }

    async fn fetch_jwks(&self) -> Result<Vec<JwkKey>, OidcError> {
        let jwks_uri = match (&self.jwks_url, &self.issuer) {
            (Some(u), _) => u.clone(),
            (None, Some(iss)) => {
                let discovery_url = format!(
                    "{}/.well-known/openid-configuration",
                    iss.trim_end_matches('/')
                );
                let resp = self
                    .client
                    .get(&discovery_url)
                    .send()
                    .await
                    .map_err(|e| OidcError::JwksFetch(e.to_string()))?;
                if !resp.status().is_success() {
                    return Err(OidcError::JwksFetch(format!(
                        "discovery returned HTTP {}",
                        resp.status()
                    )));
                }
                let doc: DiscoveryDoc = resp
                    .json()
                    .await
                    .map_err(|e| OidcError::JwksFetch(e.to_string()))?;
                doc.jwks_uri
            }
            (None, None) => return Err(OidcError::NoMatchingKey),
        };

        let resp = self
            .client
            .get(&jwks_uri)
            .send()
            .await
            .map_err(|e| OidcError::JwksFetch(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(OidcError::JwksFetch(format!(
                "jwks_uri returned HTTP {}",
                resp.status()
            )));
        }
        let set: JwkSet = resp
            .json()
            .await
            .map_err(|e| OidcError::JwksFetch(e.to_string()))?;
        Ok(set.keys)
    }

    fn verify_with_keys(&self, token: &str, keys: &[JwkKey]) -> Result<UserPrincipal, OidcError> {
        let (header_b64, payload_b64, sig_b64) = split_jwt(token)?;
        let header = decode_header_part(header_b64)?;
        let alg = header.alg.as_str();
        if !matches!(alg, "RS256" | "RS384" | "RS512") {
            return Err(OidcError::UnsupportedAlg(header.alg));
        }

        let rsa_keys: Vec<&JwkKey> = keys
            .iter()
            .filter(|k| {
                k.kty.eq_ignore_ascii_case("RSA")
                    && k.key_use
                        .as_deref()
                        .is_none_or(|u| u.eq_ignore_ascii_case("sig"))
                    && k.alg
                        .as_deref()
                        .is_none_or(|a| a.eq_ignore_ascii_case(alg))
            })
            .collect();

        let candidates: Vec<&JwkKey> = match header.kid.as_deref() {
            Some(want_kid) => rsa_keys
                .into_iter()
                .filter(|k| k.kid.as_deref() == Some(want_kid))
                .collect(),
            None => rsa_keys,
        };
        if candidates.is_empty() {
            return Err(OidcError::NoMatchingKey);
        }

        let signing_input = format!("{header_b64}.{payload_b64}");
        let sig_bytes = base64url_decode(sig_b64).ok_or(OidcError::MalformedToken)?;

        let mut verified = false;
        for jwk in candidates {
            if let (Some(n_b64), Some(e_b64)) = (jwk.n.as_deref(), jwk.e.as_deref()) {
                if let (Some(n_bytes), Some(e_bytes)) =
                    (base64url_decode(n_b64), base64url_decode(e_b64))
                {
                    if verify_rsa_pkcs1_v15(alg, &n_bytes, &e_bytes, signing_input.as_bytes(), &sig_bytes) {
                        verified = true;
                        break;
                    }
                }
            }
        }
        if !verified {
            return Err(OidcError::InvalidSignature);
        }

        let payload_bytes = base64url_decode(payload_b64).ok_or(OidcError::MalformedToken)?;
        let claims: Value =
            serde_json::from_slice(&payload_bytes).map_err(|_| OidcError::MalformedToken)?;

        self.validate_claims(&claims)
    }

    fn validate_claims(&self, claims: &Value) -> Result<UserPrincipal, OidcError> {
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let exp = claims
            .get("exp")
            .and_then(|v| v.as_i64())
            .ok_or(OidcError::InvalidTimeClaim)?;
        if now_unix >= exp {
            return Err(OidcError::InvalidTimeClaim);
        }
        if let Some(nbf) = claims.get("nbf").and_then(|v| v.as_i64()) {
            if now_unix < nbf {
                return Err(OidcError::InvalidTimeClaim);
            }
        }

        if let Some(expected_iss) = &self.issuer {
            let actual = claims
                .get("iss")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().trim_end_matches('/'))
                .ok_or(OidcError::IssuerMismatch)?;
            if actual != expected_iss.trim().trim_end_matches('/') {
                return Err(OidcError::IssuerMismatch);
            }
        }

        if let Some(expected_aud) = &self.audience {
            let aud_val = claims.get("aud").ok_or(OidcError::AudienceMismatch)?;
            let matches_aud = match aud_val {
                Value::String(s) => s.trim() == expected_aud,
                Value::Array(arr) => arr
                    .iter()
                    .filter_map(|v| v.as_str())
                    .any(|s| s.trim() == expected_aud),
                _ => false,
            };
            if !matches_aud {
                return Err(OidcError::AudienceMismatch);
            }
        }

        let username = self
            .username_claim
            .as_deref()
            .and_then(|claim| claims.get(claim))
            .or_else(|| claims.get("preferred_username"))
            .or_else(|| claims.get("upn"))
            .or_else(|| claims.get("email"))
            .or_else(|| claims.get("sub"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(OidcError::MissingUsername)?
            .to_string();

        let mut allowed_roles: Vec<String> = Vec::new();
        let role_sources: Vec<&str> = match self.roles_claim.as_deref() {
            Some(c) => vec![c],
            None => vec!["roles", "groups", "role"],
        };
        for key in role_sources {
            if let Some(val) = claims.get(key) {
                extract_role_values(val, &mut allowed_roles);
                if !allowed_roles.is_empty() {
                    break;
                }
            }
        }

        let claim_default_role = claims
            .get("default_role")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let default_role = claim_default_role.or_else(|| self.default_role.clone());

        let is_admin = claims
            .get("is_admin")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || self
                .admin_role
                .as_deref()
                .is_some_and(|admin| allowed_roles.iter().any(|r| r == admin));

        let mut session_attrs = BTreeMap::new();
        if let Some(obj) = claims.get("attributes").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                if let Some(s) = scalar_to_string(v) {
                    session_attrs.insert(k.clone(), s);
                }
            }
        }
        if let Some(top) = claims.as_object() {
            for (k, v) in top {
                if matches!(
                    k.as_str(),
                    "iss"
                        | "aud"
                        | "exp"
                        | "nbf"
                        | "iat"
                        | "jti"
                        | "nonce"
                        | "at_hash"
                        | "c_hash"
                        | "azp"
                        | "typ"
                        | "roles"
                        | "groups"
                        | "attributes"
                ) {
                    continue;
                }
                if let Some(s) = scalar_to_string(v) {
                    session_attrs.entry(k.clone()).or_insert(s);
                }
            }
        }

        Ok(UserPrincipal {
            username,
            allowed_roles,
            default_role,
            is_admin,
            session_attrs,
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct JwtHeader {
    alg: String,
    #[serde(default)]
    kid: Option<String>,
}

fn split_jwt(token: &str) -> Result<(&str, &str, &str), OidcError> {
    let mut parts = token.split('.');
    let h = parts.next().ok_or(OidcError::MalformedToken)?;
    let p = parts.next().ok_or(OidcError::MalformedToken)?;
    let s = parts.next().ok_or(OidcError::MalformedToken)?;
    if parts.next().is_some() || h.is_empty() || p.is_empty() || s.is_empty() {
        return Err(OidcError::MalformedToken);
    }
    Ok((h, p, s))
}

fn decode_header(token: &str) -> Result<JwtHeader, OidcError> {
    let (h, _, _) = split_jwt(token)?;
    decode_header_part(h)
}

fn decode_header_part(header_b64: &str) -> Result<JwtHeader, OidcError> {
    let bytes = base64url_decode(header_b64).ok_or(OidcError::MalformedToken)?;
    serde_json::from_slice(&bytes).map_err(|_| OidcError::MalformedToken)
}

fn clean_opt(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn scalar_to_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn extract_role_values(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::Array(arr) => {
            for item in arr {
                if let Some(r) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    if !out.iter().any(|existing| existing == r) {
                        out.push(r.to_string());
                    }
                }
            }
        }
        Value::String(s) => {
            for part in s.split([',', ' ']) {
                let r = part.trim();
                if !r.is_empty() && !out.iter().any(|existing| existing == r) {
                    out.push(r.to_string());
                }
            }
        }
        _ => {}
    }
}

fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    let mut normalized = input.trim().replace('-', "+").replace('_', "/");
    let rem = normalized.len() % 4;
    if rem != 0 {
        normalized.extend(std::iter::repeat_n('=', 4 - rem));
    }
    crate::auth::base64_decode(&normalized)
}

// ---------------------------------------------------------------------------
// Pure-Rust RFC 8017 RSASSA-PKCS1-v1_5 verification (RS256 / RS384 / RS512)
// ---------------------------------------------------------------------------

const DIGEST_INFO_SHA256: &[u8] = &[
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01,
    0x05, 0x00, 0x04, 0x20,
];
const DIGEST_INFO_SHA384: &[u8] = &[
    0x30, 0x41, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02,
    0x05, 0x00, 0x04, 0x30,
];
const DIGEST_INFO_SHA512: &[u8] = &[
    0x30, 0x51, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03,
    0x05, 0x00, 0x04, 0x40,
];

/// Verify RSASSA-PKCS1-v1_5 signature (`s^e mod n` compared against EMSA-PKCS1-v1_5 padding).
pub fn verify_rsa_pkcs1_v15(
    alg: &str,
    n_be: &[u8],
    e_be: &[u8],
    message: &[u8],
    signature_be: &[u8],
) -> bool {
    let n = BigUint::from_be_bytes(n_be);
    let e = BigUint::from_be_bytes(e_be);
    let s = BigUint::from_be_bytes(signature_be);
    if n.is_zero() || e.is_zero() || s.cmp(&n) != Ordering::Less {
        return false;
    }

    let mod_bytes = n.byte_len();
    if mod_bytes < 64 || signature_be.len() > mod_bytes {
        return false;
    }

    let (prefix, hash): (&[u8], Vec<u8>) = match alg {
        "RS256" => (DIGEST_INFO_SHA256, Sha256::digest(message).to_vec()),
        "RS384" => (DIGEST_INFO_SHA384, Sha384::digest(message).to_vec()),
        "RS512" => (DIGEST_INFO_SHA512, Sha512::digest(message).to_vec()),
        _ => return false,
    };

    let t_len = prefix.len() + hash.len();
    if mod_bytes < t_len + 11 {
        return false;
    }

    let m = BigUint::mod_pow(&s, &e, &n);
    let Some(em) = m.to_be_bytes_padded(mod_bytes) else {
        return false;
    };

    // Build expected EM = 0x00 || 0x01 || PS (0xFF...) || 0x00 || DigestInfoPrefix || Hash
    let ps_len = mod_bytes - 3 - t_len;
    let mut expected = Vec::with_capacity(mod_bytes);
    expected.push(0x00);
    expected.push(0x01);
    expected.extend(std::iter::repeat_n(0xFFu8, ps_len));
    expected.push(0x00);
    expected.extend_from_slice(prefix);
    expected.extend_from_slice(&hash);

    crate::auth::constant_time_eq_pub(&em, &expected)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BigUint {
    /// Little-endian 32-bit limbs (least significant limb first), trimmed of trailing zeros.
    limbs: Vec<u32>,
}

impl BigUint {
    fn zero() -> Self {
        Self { limbs: Vec::new() }
    }

    fn one() -> Self {
        Self { limbs: vec![1] }
    }

    fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    fn trim(&mut self) {
        while self.limbs.last() == Some(&0) {
            self.limbs.pop();
        }
    }

    fn from_be_bytes(bytes: &[u8]) -> Self {
        let mut limbs = Vec::new();
        let mut idx = bytes.len();
        while idx > 0 {
            let start = idx.saturating_sub(4);
            let mut val = 0u32;
            for &b in &bytes[start..idx] {
                val = (val << 8) | (b as u32);
            }
            limbs.push(val);
            idx = start;
        }
        let mut out = Self { limbs };
        out.trim();
        out
    }

    fn byte_len(&self) -> usize {
        self.bit_len().div_ceil(8)
    }

    fn to_be_bytes_padded(&self, len: usize) -> Option<Vec<u8>> {
        let mut raw = Vec::new();
        for &limb in self.limbs.iter().rev() {
            raw.extend_from_slice(&limb.to_be_bytes());
        }
        let first_nz = raw.iter().position(|&b| b != 0).unwrap_or(raw.len());
        let trimmed = &raw[first_nz..];
        if trimmed.len() > len {
            return None;
        }
        let mut out = vec![0u8; len];
        let offset = len - trimmed.len();
        out[offset..].copy_from_slice(trimmed);
        Some(out)
    }

    fn bit_len(&self) -> usize {
        match self.limbs.last() {
            None => 0,
            Some(&top) => (self.limbs.len() - 1) * 32 + (32 - top.leading_zeros() as usize),
        }
    }

    fn bit(&self, idx: usize) -> bool {
        let limb_idx = idx / 32;
        let bit_idx = idx % 32;
        self.limbs
            .get(limb_idx)
            .is_some_and(|&w| ((w >> bit_idx) & 1) != 0)
    }

    fn cmp(&self, other: &Self) -> Ordering {
        match self.limbs.len().cmp(&other.limbs.len()) {
            Ordering::Equal => {
                for i in (0..self.limbs.len()).rev() {
                    match self.limbs[i].cmp(&other.limbs[i]) {
                        Ordering::Equal => continue,
                        ord => return ord,
                    }
                }
                Ordering::Equal
            }
            ord => ord,
        }
    }

    fn shl1_with_bit(&mut self, low_bit: bool) {
        let mut carry = u32::from(low_bit);
        for limb in &mut self.limbs {
            let next_carry = *limb >> 31;
            *limb = (*limb << 1) | carry;
            carry = next_carry;
        }
        if carry != 0 {
            self.limbs.push(carry);
        }
        self.trim();
    }

    fn sub_assign(&mut self, rhs: &Self) {
        let mut borrow = 0u64;
        for i in 0..self.limbs.len() {
            let a = self.limbs[i] as u64;
            let b = rhs.limbs.get(i).copied().unwrap_or(0) as u64 + borrow;
            if a < b {
                self.limbs[i] = ((1u64 << 32) + a - b) as u32;
                borrow = 1;
            } else {
                self.limbs[i] = (a - b) as u32;
                borrow = 0;
            }
        }
        self.trim();
    }

    fn mul(&self, rhs: &Self) -> Self {
        if self.is_zero() || rhs.is_zero() {
            return Self::zero();
        }
        let mut out = vec![0u32; self.limbs.len() + rhs.limbs.len()];
        for (i, &a) in self.limbs.iter().enumerate() {
            let mut carry = 0u64;
            for (j, &b) in rhs.limbs.iter().enumerate() {
                let prod = (a as u64) * (b as u64) + (out[i + j] as u64) + carry;
                out[i + j] = (prod & 0xffff_ffff) as u32;
                carry = prod >> 32;
            }
            out[i + rhs.limbs.len()] = ((out[i + rhs.limbs.len()] as u64) + carry) as u32;
        }
        let mut res = Self { limbs: out };
        res.trim();
        res
    }

    fn rem_modulus(&self, m: &Self) -> Self {
        if m.is_zero() {
            return Self::zero();
        }
        if self.cmp(m) == Ordering::Less {
            return self.clone();
        }
        let mut r = Self::zero();
        for i in (0..self.bit_len()).rev() {
            r.shl1_with_bit(self.bit(i));
            if r.cmp(m) != Ordering::Less {
                r.sub_assign(m);
            }
        }
        r
    }

    fn mod_pow(base: &Self, exp: &Self, m: &Self) -> Self {
        if m.is_zero() {
            return Self::zero();
        }
        let bits = exp.bit_len();
        if bits == 0 {
            return Self::one().rem_modulus(m);
        }
        let base_mod = base.rem_modulus(m);
        let mut res = Self::one().rem_modulus(m);
        for i in (0..bits).rev() {
            res = res.mul(&res).rem_modulus(m);
            if exp.bit(i) {
                res = res.mul(&base_mod).rem_modulus(m);
            }
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_JWKS: &str = r#"{"keys":[{"kty":"RSA","n":"sQkK0Wv0qEbpT3PavkdRSIrDv-LRZtKjkpT7JJzMqH1yzaKCa4STWA_ArOUQPFc3qTtuBQZcwS-I0n7WZ2AOVTTXTGrIJr-shoshg7ztuVH6wSO_8PO4ebrStAfzPgHz5aqV8Sjaz0ytpRjs82lodVGunSFMu4J0WDAJlPlr6ak5ICettwBtRXSQ_9Hf7-kSgEhm5PGeR3qlqRFNKpDxqI_Hho12n59_ZoRdtu3v5eoOoDyb1QpHEHmboOxkquyrOBF_KeEM0Y2XWf4wydK5LRH6vvoG-1OFdI1XKH_eA3MvQPzmY8Sin4_jKd_Mv9WVezqHP_8TkczpAOhBFxPANw","e":"AQAB","kid":"test-rs256-key-1","use":"sig","alg":"RS256"}]}"#;
    const SAMPLE_JWT: &str = "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCIsImtpZCI6InRlc3QtcnMyNTYta2V5LTEifQ.eyJpc3MiOiJodHRwczovL2lkcC5leGFtcGxlLmNvbS9yZWFsbXMvcm9sYXAiLCJhdWQiOiJvbGFwLWFzc2lzdCIsInN1YiI6ImFsaWNlQGV4YW1wbGUuY29tIiwicHJlZmVycmVkX3VzZXJuYW1lIjoiYWxpY2UiLCJyb2xlcyI6WyJVU09ubHkiLCJGaW5hbmNlIl0sImRlZmF1bHRfcm9sZSI6IlVTT25seSIsInRlbmFudF9pZCI6ImFjbWUtY29ycCIsInJlZ2lvbiI6IlVTIiwiZXhwIjo0MTAyNDQ0ODAwLCJuYmYiOjE3MDAwMDAwMDB9.HmWw9Dcq04PfOv1nPprJuy24aD54Wys4QyNFRDRfmKcHcrsR3XstJS2uEmNUko4OMJY-SPNiNCpbYM-2lFF5HDBB3sRk0_LOJRKKBxufEz2X1GRHg4_QI8tfoYIg6CJo6RICj5_2Ho981rcYBvOApYbXlofimS-6giTEx-tnUUjbDXUN9hICkXmA-qcnIh1Lsr-x3DvXB8iGjh74IFQ3KWU2eVsbOub1WExdnI4H3o_7sP7WxMEa6a10Fxuk4URagXaqyPht7X12x7oSdxzkEKKDB8CwYwcRTu0PpsSteDEIOnTuVMBjREV51uv0ajYP3UOWK4X1SX0LxoXfGz_fKA";

    fn validator() -> OidcValidator {
        let cfg = OidcFileConfig {
            issuer: Some("https://idp.example.com/realms/rolap".to_string()),
            audience: Some("olap-assist".to_string()),
            username_claim: Some("preferred_username".to_string()),
            roles_claim: Some("roles".to_string()),
            jwks_json: Some(SAMPLE_JWKS.to_string()),
            ..Default::default()
        };
        OidcValidator::from_config(&cfg)
            .expect("valid OIDC config")
            .expect("validator present")
    }

    #[test]
    fn rsa_2048_rs256_jwt_verifies_and_extracts_dynamic_rls_claims() {
        let val = validator();
        let principal = val
            .verify_token_sync(SAMPLE_JWT)
            .expect("OpenSSL-signed 2048-bit RS256 JWT must verify");
        assert_eq!(principal.username, "alice");
        assert!(!principal.is_admin);
        assert_eq!(
            principal.allowed_roles,
            vec!["USOnly".to_string(), "Finance".to_string()]
        );
        assert_eq!(principal.default_role.as_deref(), Some("USOnly"));
        assert_eq!(
            principal.session_map().get("$user.tenant_id").map(String::as_str),
            Some("acme-corp")
        );
        assert_eq!(
            principal.session_map().get("$user.region").map(String::as_str),
            Some("US")
        );
    }

    #[test]
    fn tampered_signature_or_payload_is_rejected() {
        let val = validator();
        let mut parts: Vec<&str> = SAMPLE_JWT.split('.').collect();
        let mut tampered_sig = parts[2].to_string();
        let last = if tampered_sig.ends_with('A') { 'B' } else { 'A' };
        tampered_sig.pop();
        tampered_sig.push(last);
        parts[2] = &tampered_sig;
        let bad = parts.join(".");
        assert_eq!(val.verify_token_sync(&bad), Err(OidcError::InvalidSignature));
    }

    #[test]
    fn wrong_issuer_or_audience_fails_closed() {
        let cfg = OidcFileConfig {
            issuer: Some("https://wrong-idp.example.com".to_string()),
            audience: Some("olap-assist".to_string()),
            jwks_json: Some(SAMPLE_JWKS.to_string()),
            ..Default::default()
        };
        let wrong_iss = OidcValidator::from_config(&cfg).unwrap().unwrap();
        assert_eq!(
            wrong_iss.verify_token_sync(SAMPLE_JWT),
            Err(OidcError::IssuerMismatch)
        );

        let cfg2 = OidcFileConfig {
            issuer: Some("https://idp.example.com/realms/rolap".to_string()),
            audience: Some("other-audience".to_string()),
            jwks_json: Some(SAMPLE_JWKS.to_string()),
            ..Default::default()
        };
        let wrong_aud = OidcValidator::from_config(&cfg2).unwrap().unwrap();
        assert_eq!(
            wrong_aud.verify_token_sync(SAMPLE_JWT),
            Err(OidcError::AudienceMismatch)
        );
    }
}
