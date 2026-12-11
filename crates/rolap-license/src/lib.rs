//! Ed25519-based signed entitlement verification for commercial tier gating.
//!
//! Offline-first design per `docs/LICENSING.md` & `ADR-0025`:
//! - Core query engine (`/xmla`, MDX/IR/SQL, connectors, Browser Pivot,
//!   single-node `TursoSink`) is ALWAYS free and NEVER gated.
//! - Commercial tokens unlock team/enterprise controls only and fail safely
//!   back to `Community` if unset, expired past grace, or tampered with.

use std::fmt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

const TOKEN_PREFIX: &str = "OLAP1";
const MAX_LICENSE_FILE_BYTES: u64 = 64 * 1024;
pub(crate) const SECONDS_PER_DAY: i64 = 86_400;

pub mod activation;
pub mod catalog;

pub use activation::{
    activate_license_input, activate_trial_with_lock, clear_stored_license,
    compute_install_fingerprint, default_license_state_dir, evaluate_license_snapshot,
    generate_structured_key, load_stored_license, load_trial_lock, mask_license_key, sha256_hex,
    ActivationError, LicenseSnapshot, SignedLicJson, StoredLicenseRecord, TrialLockRecord,
    TRIAL_DURATION_DAYS,
};
pub use catalog::{
    check_engine_entitlement, pricing_catalog, unlocked_engines_for, unlocked_features_for,
    BillingCycle, EngineEntitlementDenial, PlanPricing, PlanSlug,
};

/// Commercial packaging tier (`docs/LICENSING.md`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum LicenseTier {
    #[default]
    Community,
    ServerEval,
    Professional,
    Business,
    Enterprise,
}

impl LicenseTier {
    pub fn as_str(self) -> &'static str {
        match self {
            LicenseTier::Community => "community",
            LicenseTier::ServerEval => "server_eval",
            LicenseTier::Professional => "professional",
            LicenseTier::Business => "business",
            LicenseTier::Enterprise => "enterprise",
        }
    }

    pub fn has_team_controls(self) -> bool {
        matches!(
            self,
            LicenseTier::ServerEval
                | LicenseTier::Professional
                | LicenseTier::Business
                | LicenseTier::Enterprise
        )
    }

    pub fn has_ha_cluster(self) -> bool {
        matches!(self, LicenseTier::Business | LicenseTier::Enterprise)
    }

    pub fn has_enterprise_sso(self) -> bool {
        matches!(self, LicenseTier::Enterprise)
    }
}

impl fmt::Display for LicenseTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Signed payload carried inside an offline `OLAP1.<payload>.<sig>` token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntitlementClaims {
    pub licensed_to: String,
    pub tier: LicenseTier,
    pub issued_at: i64,
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default = "default_grace_days")]
    pub grace_days: u32,
    #[serde(default)]
    pub max_nodes: Option<u32>,
    #[serde(default)]
    pub features: Vec<String>,
}

fn default_grace_days() -> u32 {
    14
}

/// Verification outcome for a deployment's license state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LicenseStatus {
    CommunityFree,
    Valid,
    GracePeriod { days_remaining: u32 },
    ExpiredFallback,
    InvalidFallback,
}

impl LicenseStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            LicenseStatus::CommunityFree => "community_free",
            LicenseStatus::Valid => "valid",
            LicenseStatus::GracePeriod { .. } => "grace_period",
            LicenseStatus::ExpiredFallback => "expired_fallback",
            LicenseStatus::InvalidFallback => "invalid_fallback",
        }
    }
}

/// Errors returned by strict key/token parsing and cryptographic verification.
#[derive(Debug, thiserror::Error)]
pub enum LicenseError {
    #[error("malformed verifying key: {0}")]
    InvalidKey(String),
    #[error("malformed license token: {0}")]
    MalformedToken(String),
    #[error("invalid Ed25519 signature")]
    InvalidSignature,
    #[error("claims serialization failed: {0}")]
    Serialization(String),
    #[error("license expired at unix={expired_at} (grace window ended)")]
    Expired { expired_at: i64 },
}

pub type Error = LicenseError;

/// Non-secret summary safe to expose on `GET /server/info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenseSummary {
    pub tier: LicenseTier,
    pub status: String,
    pub licensed_to: Option<String>,
    pub expires_at: Option<i64>,
    pub grace_active: bool,
    pub max_nodes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Full offline verification result, always preserving safe `Community` fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenseEvaluation {
    pub tier: LicenseTier,
    pub status: LicenseStatus,
    pub claims: Option<EntitlementClaims>,
    pub reason: Option<String>,
}

impl Default for LicenseEvaluation {
    fn default() -> Self {
        Self::community_free(None)
    }
}

impl LicenseEvaluation {
    pub fn community_free(reason: Option<String>) -> Self {
        Self {
            tier: LicenseTier::Community,
            status: LicenseStatus::CommunityFree,
            claims: None,
            reason,
        }
    }

    /// Effective commercial tier (`Community` whenever unconfigured, invalid, or past grace).
    pub fn effective_tier(&self) -> LicenseTier {
        match self.status {
            LicenseStatus::Valid | LicenseStatus::GracePeriod { .. } => self.tier,
            LicenseStatus::CommunityFree
            | LicenseStatus::ExpiredFallback
            | LicenseStatus::InvalidFallback => LicenseTier::Community,
        }
    }

    pub fn is_grace_active(&self) -> bool {
        matches!(self.status, LicenseStatus::GracePeriod { .. })
    }

    pub fn summary(&self) -> LicenseSummary {
        LicenseSummary {
            tier: self.effective_tier(),
            status: self.status.as_str().to_string(),
            licensed_to: self.claims.as_ref().map(|c| c.licensed_to.clone()),
            expires_at: self.claims.as_ref().and_then(|c| c.expires_at),
            grace_active: self.is_grace_active(),
            max_nodes: self.claims.as_ref().and_then(|c| c.max_nodes),
            reason: self.reason.clone(),
        }
    }
}

/// Sign `claims` into an `OLAP1.<base64url(claims)>.<base64url(sig64)>` offline token.
pub fn sign_claims(
    claims: &EntitlementClaims,
    signing_key: &SigningKey,
) -> Result<String, LicenseError> {
    let payload = serde_json::to_vec(claims)
        .map_err(|e| LicenseError::Serialization(e.to_string()))?;
    let payload_b64 = base64url_encode(&payload);
    let signing_input = format!("{TOKEN_PREFIX}.{payload_b64}");
    let sig: Signature = signing_key.sign(signing_input.as_bytes());
    let sig_b64 = base64url_encode(&sig.to_bytes());
    Ok(format!("{signing_input}.{sig_b64}"))
}

/// Parse an Ed25519 verifying key encoded as 64 hex characters or 32-byte base64url.
pub fn parse_verifying_key(raw: &str) -> Result<VerifyingKey, LicenseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(LicenseError::InvalidKey("empty key".to_string()));
    }
    let bytes: Vec<u8> = if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        hex_decode(trimmed).ok_or_else(|| LicenseError::InvalidKey("invalid hex key".into()))?
    } else {
        base64_decode_url_or_std(trimmed)
            .ok_or_else(|| LicenseError::InvalidKey("invalid base64url key".into()))?
    };
    let arr: [u8; 32] = bytes.try_into().map_err(|v: Vec<u8>| {
        LicenseError::InvalidKey(format!("expected 32 key bytes, got {}", v.len()))
    })?;
    VerifyingKey::from_bytes(&arr)
        .map_err(|e| LicenseError::InvalidKey(format!("invalid Ed25519 point: {e}")))
}

/// Verify an offline entitlement token strictly; returns an error if malformed,
/// signature-invalid, or expired beyond grace.
pub fn verify_offline_strict(
    token: &str,
    verifying_key: &VerifyingKey,
    now_unix: i64,
) -> Result<(EntitlementClaims, LicenseStatus), LicenseError> {
    let trimmed = token.trim();
    let mut parts = trimmed.split('.');
    let prefix = parts
        .next()
        .ok_or_else(|| LicenseError::MalformedToken("missing prefix".into()))?;
    let payload_b64 = parts
        .next()
        .ok_or_else(|| LicenseError::MalformedToken("missing payload segment".into()))?;
    let sig_b64 = parts
        .next()
        .ok_or_else(|| LicenseError::MalformedToken("missing signature segment".into()))?;
    if parts.next().is_some() || prefix != TOKEN_PREFIX {
        return Err(LicenseError::MalformedToken(format!(
            "expected '{TOKEN_PREFIX}.<payload>.<sig>'"
        )));
    }

    let sig_vec = base64_decode_url_or_std(sig_b64)
        .ok_or_else(|| LicenseError::MalformedToken("invalid signature encoding".into()))?;
    let sig_bytes: [u8; 64] = sig_vec.try_into().map_err(|v: Vec<u8>| {
        LicenseError::MalformedToken(format!("expected 64 signature bytes, got {}", v.len()))
    })?;
    let sig = Signature::from_bytes(&sig_bytes);

    let signing_input = format!("{prefix}.{payload_b64}");
    verifying_key
        .verify_strict(signing_input.as_bytes(), &sig)
        .map_err(|_| LicenseError::InvalidSignature)?;

    let payload_bytes = base64_decode_url_or_std(payload_b64)
        .ok_or_else(|| LicenseError::MalformedToken("invalid payload encoding".into()))?;
    let claims: EntitlementClaims = serde_json::from_slice(&payload_bytes)
        .map_err(|e| LicenseError::MalformedToken(format!("invalid claims JSON: {e}")))?;
    if claims.licensed_to.trim().is_empty() {
        return Err(LicenseError::MalformedToken(
            "licensed_to must not be empty".into(),
        ));
    }

    if let Some(exp) = claims.expires_at {
        if now_unix > exp {
            let grace_secs = i64::from(claims.grace_days).saturating_mul(SECONDS_PER_DAY);
            let grace_end = exp.saturating_add(grace_secs);
            if now_unix <= grace_end {
                let remaining = grace_end.saturating_sub(now_unix);
                let days_remaining = ((remaining + SECONDS_PER_DAY - 1) / SECONDS_PER_DAY).max(1);
                return Ok((
                    claims,
                    LicenseStatus::GracePeriod {
                        days_remaining: days_remaining as u32,
                    },
                ));
            }
            return Err(LicenseError::Expired { expired_at: exp });
        }
    }

    Ok((claims, LicenseStatus::Valid))
}

/// Evaluate an offline license token with fail-safe fallback to [`LicenseTier::Community`].
pub fn verify_offline(
    token: &str,
    verifying_key: &VerifyingKey,
    now_unix: i64,
) -> LicenseEvaluation {
    match verify_offline_strict(token, verifying_key, now_unix) {
        Ok((claims, status)) => LicenseEvaluation {
            tier: claims.tier,
            status,
            claims: Some(claims),
            reason: None,
        },
        Err(LicenseError::Expired { expired_at }) => LicenseEvaluation {
            tier: LicenseTier::Community,
            status: LicenseStatus::ExpiredFallback,
            claims: None,
            reason: Some(format!(
                "license expired at unix={expired_at} and grace period elapsed; running as community"
            )),
        },
        Err(err) => LicenseEvaluation {
            tier: LicenseTier::Community,
            status: LicenseStatus::InvalidFallback,
            claims: None,
            reason: Some(format!(
                "invalid offline license ({err}); running as community"
            )),
        },
    }
}

/// Evaluate deployment licensing from `ROLAP_LICENSE_PUBLIC_KEY` plus
/// `ROLAP_LICENSE_TOKEN` or `ROLAP_LICENSE_FILE`.
///
/// Never blocks server startup or core engine functionality (`ADR-0025`).
pub fn evaluate_from_env() -> LicenseEvaluation {
    let raw_token = read_license_token_from_env();
    let Some(token) = raw_token else {
        return LicenseEvaluation::community_free(None);
    };
    let Ok(raw_key) = std::env::var("ROLAP_LICENSE_PUBLIC_KEY") else {
        return LicenseEvaluation {
            tier: LicenseTier::Community,
            status: LicenseStatus::InvalidFallback,
            claims: None,
            reason: Some(
                "ROLAP_LICENSE_PUBLIC_KEY is unset; cannot verify license token; running as community"
                    .to_string(),
            ),
        };
    };
    let verifying_key = match parse_verifying_key(&raw_key) {
        Ok(k) => k,
        Err(e) => {
            return LicenseEvaluation {
                tier: LicenseTier::Community,
                status: LicenseStatus::InvalidFallback,
                claims: None,
                reason: Some(format!("{e}; running as community")),
            };
        }
    };
    verify_offline(&token, &verifying_key, current_unix_seconds())
}

fn read_license_token_from_env() -> Option<String> {
    if let Ok(tok) = std::env::var("ROLAP_LICENSE_TOKEN") {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Ok(path) = std::env::var("ROLAP_LICENSE_FILE") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            match read_bounded_license_file(Path::new(trimmed)) {
                Ok(tok) => return Some(tok),
                Err(msg) => {
                    tracing::warn!(target: "license", error = %msg, "failed to read ROLAP_LICENSE_FILE");
                }
            }
        }
    }
    None
}

fn read_bounded_license_file(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("cannot stat license file {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.len() > MAX_LICENSE_FILE_BYTES {
        return Err(format!(
            "license file {} exceeds {} byte limit",
            path.display(),
            MAX_LICENSE_FILE_BYTES
        ));
    }
    let contents = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read license file {}: {e}", path.display()))?;
    let trimmed = contents.trim().to_string();
    if trimmed.is_empty() {
        return Err(format!("license file {} is empty", path.display()));
    }
    Ok(trimmed)
}

pub fn current_unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn hex_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if bytes.len() % 2 != 0 {
        return None;
    }
    let nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        out.push((nibble(pair[0])? << 4) | nibble(pair[1])?);
    }
    Some(out)
}

pub fn encode_verifying_key_hex(key: &VerifyingKey) -> String {
    let mut out = String::with_capacity(64);
    for b in key.to_bytes() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn base64url_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let n = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        }
    }
    out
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

    fn test_signing_key() -> SigningKey {
        SigningKey::from_bytes(&[0x42u8; 32])
    }

    fn alt_signing_key() -> SigningKey {
        SigningKey::from_bytes(&[0x99u8; 32])
    }

    fn sample_claims(expires_at: Option<i64>) -> EntitlementClaims {
        EntitlementClaims {
            licensed_to: "Acme Analytics".to_string(),
            tier: LicenseTier::Enterprise,
            issued_at: 1_700_000_000,
            expires_at,
            grace_days: 7,
            max_nodes: Some(5),
            features: vec!["ha_cluster".into(), "sso".into()],
        }
    }

    #[test]
    fn valid_offline_token_verifies_and_parses_hex_and_b64_keys() {
        let sk = test_signing_key();
        let vk = sk.verifying_key();
        let token = sign_claims(&sample_claims(Some(1_800_000_000)), &sk).unwrap();

        let vk_hex = parse_verifying_key(&encode_verifying_key_hex(&vk)).unwrap();
        let vk_b64 = parse_verifying_key(&base64url_encode(&vk.to_bytes())).unwrap();
        assert_eq!(vk_hex.to_bytes(), vk.to_bytes());
        assert_eq!(vk_b64.to_bytes(), vk.to_bytes());

        let eval = verify_offline(&token, &vk_hex, 1_750_000_000);
        assert_eq!(eval.effective_tier(), LicenseTier::Enterprise);
        assert_eq!(eval.status, LicenseStatus::Valid);
        assert!(!eval.is_grace_active());
    }

    #[test]
    fn tampered_payload_or_wrong_key_falls_back_to_community() {
        let sk = test_signing_key();
        let wrong_vk = alt_signing_key().verifying_key();
        let token = sign_claims(&sample_claims(Some(1_800_000_000)), &sk).unwrap();

        let wrong_eval = verify_offline(&token, &wrong_vk, 1_750_000_000);
        assert_eq!(wrong_eval.effective_tier(), LicenseTier::Community);
        assert_eq!(wrong_eval.status, LicenseStatus::InvalidFallback);

        // Tamper payload character
        let mut parts: Vec<String> = token.split('.').map(ToString::to_string).collect();
        let mut chars: Vec<char> = parts[1].chars().collect();
        chars[0] = if chars[0] == 'A' { 'B' } else { 'A' };
        parts[1] = chars.into_iter().collect();
        let tampered = parts.join(".");

        let tampered_eval = verify_offline(&tampered, &sk.verifying_key(), 1_750_000_000);
        assert_eq!(tampered_eval.effective_tier(), LicenseTier::Community);
        assert_eq!(tampered_eval.status, LicenseStatus::InvalidFallback);
    }

    #[test]
    fn grace_window_allows_tier_then_expires_cleanly_to_community() {
        let sk = test_signing_key();
        let vk = sk.verifying_key();
        let exp = 1_700_100_000;
        let token = sign_claims(&sample_claims(Some(exp)), &sk).unwrap();

        // 2 days past expiry inside 7-day grace
        let in_grace = verify_offline(&token, &vk, exp + 2 * SECONDS_PER_DAY);
        assert_eq!(in_grace.effective_tier(), LicenseTier::Enterprise);
        assert_eq!(
            in_grace.status,
            LicenseStatus::GracePeriod { days_remaining: 5 }
        );
        assert!(in_grace.is_grace_active());

        // 8 days past expiry -> falls back cleanly to Community
        let past_grace = verify_offline(&token, &vk, exp + 8 * SECONDS_PER_DAY);
        assert_eq!(past_grace.effective_tier(), LicenseTier::Community);
        assert_eq!(past_grace.status, LicenseStatus::ExpiredFallback);
        assert!(!past_grace.is_grace_active());
    }

    #[test]
    fn malformed_tokens_fail_safely_to_community() {
        let vk = test_signing_key().verifying_key();
        for bad in ["", "not-a-token", "WRONG.abc.def", "OLAP1.!!bad!!.abc"] {
            let eval = verify_offline(bad, &vk, 1_700_000_000);
            assert_eq!(eval.effective_tier(), LicenseTier::Community);
            assert_eq!(eval.status, LicenseStatus::InvalidFallback);
        }
    }
}
