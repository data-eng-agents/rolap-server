//! License activation, key parsing, signed `.lic` JSON support, and permanent
//! anti-reuse 14-day trial fingerprint locking.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    catalog::{unlocked_engines_for, unlocked_features_for, PlanSlug},
    current_unix_seconds, parse_verifying_key, verify_offline_strict, EntitlementClaims,
    LicenseError, LicenseEvaluation, LicenseStatus, LicenseTier, SECONDS_PER_DAY,
};

pub const TRIAL_DURATION_DAYS: i64 = 14;
const DEFAULT_APP_DIR_NAME: &str = ".olap-assist";
const INSTALL_SALT_FILE: &str = ".install_salt";
const TRIAL_LOCK_FILE: &str = "trial.lock";
const ACTIVE_LICENSE_FILE: &str = "license.state.json";

/// Persisted irreversible lock recording that a 14-day free trial was claimed
/// on this machine/installation and/or email.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialLockRecord {
    pub version: u32,
    pub fingerprint_hash: String,
    pub email_hash: String,
    pub trial_key_hash: String,
    pub started_at: i64,
    pub expires_at: i64,
    #[serde(default)]
    pub revoked: bool,
    pub integrity_tag: String,
}

impl TrialLockRecord {
    pub fn compute_integrity_tag(
        fingerprint_hash: &str,
        email_hash: &str,
        trial_key_hash: &str,
        started_at: i64,
        expires_at: i64,
    ) -> String {
        let secret = std::env::var("ROLAP_LICENSE_KEY_SECRET")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "olap-assist-trial-seal-v1".to_string());
        sha256_hex(format!(
            "{secret}|{fingerprint_hash}|{email_hash}|{trial_key_hash}|{started_at}|{expires_at}"
        ))
    }

    pub fn verify_integrity(&self) -> bool {
        let expected = Self::compute_integrity_tag(
            &self.fingerprint_hash,
            &self.email_hash,
            &self.trial_key_hash,
            self.started_at,
            self.expires_at,
        );
        constant_time_eq(self.integrity_tag.as_bytes(), expected.as_bytes())
    }
}

/// Active commercial or trial license stored internally across restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredLicenseRecord {
    pub tier: LicenseTier,
    pub licensed_to: String,
    #[serde(default = "default_one")]
    pub seats: u32,
    pub issued_at: i64,
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub is_trial: bool,
    pub source_kind: String,
    #[serde(default)]
    pub masked_key: Option<String>,
    #[serde(default)]
    pub raw_token: Option<String>,
}

fn default_one() -> u32 {
    1
}

/// Signed `.lic` JSON file shape accepted by `POST /license/activate` and Studio modal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedLicJson {
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub license_key: Option<String>,
    #[serde(default)]
    pub licensed_to: Option<String>,
    #[serde(default)]
    pub seats: Option<u32>,
}

/// Rich client/UI view returned by `GET /license` and Tauri `get_license_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenseSnapshot {
    pub edition: PlanSlug,
    pub edition_label: String,
    pub tier: LicenseTier,
    pub status: String,
    pub licensed_to: Option<String>,
    pub seats: u32,
    pub is_trial: bool,
    pub trial_days_remaining: Option<u32>,
    pub trial_eligible: bool,
    pub trial_claimed_at: Option<i64>,
    pub trial_blocked_reason: Option<String>,
    pub expires_at: Option<i64>,
    pub grace_active: bool,
    pub masked_key: Option<String>,
    pub unlocked_engines: Vec<String>,
    pub unlocked_features: Vec<String>,
    pub clickhouse_free_forever: bool,
    pub fingerprint_prefix: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Errors emitted during trial activation or license key activation.
#[derive(Debug, thiserror::Error)]
pub enum ActivationError {
    #[error("14-day free trial has already been claimed on this installation ({reason})")]
    TrialAlreadyClaimed { reason: String },
    #[error("a valid work or personal email address is required to start the 14-day trial")]
    InvalidEmail,
    #[error("invalid license key or signed .lic certificate: {0}")]
    InvalidKey(String),
    #[error("license state persistence failed: {0}")]
    Storage(String),
}

pub fn sha256_hex(input: impl AsRef<[u8]>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_ref());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn mask_license_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= 12 {
        return "****".to_string();
    }
    let head: String = trimmed.chars().take(9).collect();
    let tail: String = trimmed
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}****-****-{tail}")
}

/// Resolve the internal directory holding `~/.olap-assist/{trial.lock,license.state.json}`.
pub fn default_license_state_dir() -> PathBuf {
    if let Ok(explicit) = std::env::var("ROLAP_LICENSE_STATE_DIR") {
        let t = explicit.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let t = home.trim();
        if !t.is_empty() {
            return PathBuf::from(t).join(DEFAULT_APP_DIR_NAME);
        }
    }
    std::env::temp_dir().join("olap-assist-license")
}

/// Deterministic machine + installation fingerprint hash (SHA-256 hex).
pub fn compute_install_fingerprint(state_dir: &Path) -> String {
    let os_machine_id = read_os_machine_id();
    let host = std::env::var("ROLAP_HOST_ID")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "unknown-host".to_string());
    let install_salt = ensure_install_salt(state_dir);
    sha256_hex(format!(
        "olap-fp-v1|os={}|host={host}|salt={install_salt}",
        os_machine_id.trim()
    ))
}

fn read_os_machine_id() -> String {
    for candidate in ["/etc/machine-id", "/var/lib/dbus/machine-id"] {
        if let Ok(content) = fs::read_to_string(candidate) {
            let t = content.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    let win_hint = [
        std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default(),
        std::env::var("USERNAME").unwrap_or_default(),
        std::env::var("COMPUTERNAME").unwrap_or_default(),
    ]
    .join(":");
    if win_hint != "::" {
        return win_hint;
    }
    "generic-machine".to_string()
}

fn ensure_install_salt(state_dir: &Path) -> String {
    let salt_path = state_dir.join(INSTALL_SALT_FILE);
    if let Ok(existing) = fs::read_to_string(&salt_path) {
        let t = existing.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    let _ = fs::create_dir_all(state_dir);
    let now_nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let generated = sha256_hex(format!("install-salt|{now_nanos}|{pid}"));
    let _ = fs::write(&salt_path, &generated);
    generated
}

pub fn load_trial_lock(state_dir: &Path) -> Option<TrialLockRecord> {
    let path = state_dir.join(TRIAL_LOCK_FILE);
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<TrialLockRecord>(&raw).ok()
}

pub fn write_trial_lock(state_dir: &Path, record: &TrialLockRecord) -> Result<(), ActivationError> {
    fs::create_dir_all(state_dir).map_err(|e| ActivationError::Storage(e.to_string()))?;
    let path = state_dir.join(TRIAL_LOCK_FILE);
    let json = serde_json::to_string_pretty(record)
        .map_err(|e| ActivationError::Storage(e.to_string()))?;
    fs::write(path, json).map_err(|e| ActivationError::Storage(e.to_string()))
}

pub fn load_stored_license(state_dir: &Path) -> Option<StoredLicenseRecord> {
    let path = state_dir.join(ACTIVE_LICENSE_FILE);
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<StoredLicenseRecord>(&raw).ok()
}

pub fn save_stored_license(
    state_dir: &Path,
    record: &StoredLicenseRecord,
) -> Result<(), ActivationError> {
    fs::create_dir_all(state_dir).map_err(|e| ActivationError::Storage(e.to_string()))?;
    let path = state_dir.join(ACTIVE_LICENSE_FILE);
    let json = serde_json::to_string_pretty(record)
        .map_err(|e| ActivationError::Storage(e.to_string()))?;
    fs::write(path, json).map_err(|e| ActivationError::Storage(e.to_string()))
}

pub fn clear_stored_license(state_dir: &Path) -> Result<(), ActivationError> {
    let path = state_dir.join(ACTIVE_LICENSE_FILE);
    if path.exists() {
        fs::remove_file(path).map_err(|e| ActivationError::Storage(e.to_string()))?;
    }
    // Note: intentionally NEVER removes TRIAL_LOCK_FILE so trial usage cannot be re-claimed!
    Ok(())
}

/// Generate a valid structured key with deterministic checksum suffix (`OLAP-PRO-...-CCCC`).
pub fn generate_structured_key(prefix: &str, groups: [&str; 3], secret: Option<&str>) -> String {
    let body = format!("{prefix}-{}-{}-{}", groups[0], groups[1], groups[2]).to_ascii_uppercase();
    let tag = structured_key_checksum(&body, secret);
    format!("{body}-{tag}")
}

fn structured_key_checksum(body: &str, secret: Option<&str>) -> String {
    let resolved_secret = secret
        .map(str::to_string)
        .or_else(|| {
            std::env::var("ROLAP_LICENSE_KEY_SECRET")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| "olap-assist-key-v1".to_string());
    let digest = sha256_hex(format!("{resolved_secret}|{body}"));
    digest[..4].to_ascii_uppercase()
}

fn parse_structured_key(raw: &str) -> Result<(LicenseTier, bool, u32), ActivationError> {
    let normalized = raw.trim().to_ascii_uppercase();
    let parts: Vec<&str> = normalized.split('-').collect();
    if parts.len() != 6 || parts[0] != "OLAP" {
        return Err(ActivationError::InvalidKey(
            "expected OLAP-PRO-XXXX-XXXX-XXXX-XXXX, OLAP-ENT-..., OLAP-TRIAL-..., OLAP1.<payload>.<sig>, or signed .lic JSON"
                .to_string(),
        ));
    }
    let prefix_kind = parts[1];
    let (tier, is_trial) = match prefix_kind {
        "PRO" => (LicenseTier::Professional, false),
        "BIZ" => (LicenseTier::Business, false),
        "ENT" => (LicenseTier::Enterprise, false),
        "TRIAL" => (LicenseTier::ServerEval, true),
        other => {
            return Err(ActivationError::InvalidKey(format!(
                "unknown tier prefix '{other}' (expected PRO, ENT, or TRIAL)"
            )))
        }
    };

    for seg in &parts[2..6] {
        if seg.len() != 4 || !seg.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(ActivationError::InvalidKey(
                "each key segment must be 4 alphanumeric characters".to_string(),
            ));
        }
    }
    // Reject obvious unissued placeholder sequences.
    if parts[2..5].iter().all(|s| *s == "XXXX" || *s == "0000") {
        return Err(ActivationError::InvalidKey(
            "placeholder sample key is not an activated license".to_string(),
        ));
    }

    let body = format!(
        "{}-{}-{}-{}-{}",
        parts[0], parts[1], parts[2], parts[3], parts[4]
    );
    let expected = structured_key_checksum(&body, None);
    if !constant_time_eq(parts[5].as_bytes(), expected.as_bytes()) {
        return Err(ActivationError::InvalidKey(
            "license key checksum mismatch".to_string(),
        ));
    }

    // Optional seat encoding in segment 2 when formatted as S005 / S010, else default seats.
    let seats = parts[2]
        .strip_prefix('S')
        .and_then(|d| d.parse::<u32>().ok())
        .filter(|&n| (1..=10_000).contains(&n))
        .unwrap_or_else(|| match tier {
            LicenseTier::Enterprise => 10,
            LicenseTier::Professional | LicenseTier::Business => 5,
            LicenseTier::ServerEval => 5,
            LicenseTier::Community => 1,
        });

    Ok((tier, is_trial, seats))
}

/// Validates input email and enforces non-reusable 14-day trial lock across
/// local `~/.olap-assist/trial.lock` AND external durable ledger lock flag.
pub fn activate_trial_with_lock(
    state_dir: &Path,
    email: &str,
    optional_trial_key: Option<&str>,
    db_already_locked: bool,
    now_unix: i64,
) -> Result<(StoredLicenseRecord, TrialLockRecord), ActivationError> {
    let trimmed_email = email.trim().to_ascii_lowercase();
    if trimmed_email.len() < 5
        || !trimmed_email.contains('@')
        || !trimmed_email.split('@').nth(1).is_some_and(|d| d.contains('.'))
    {
        return Err(ActivationError::InvalidEmail);
    }

    let existing_lock = load_trial_lock(state_dir);
    if db_already_locked {
        return Err(ActivationError::TrialAlreadyClaimed {
            reason: "trial ledger already contains this machine fingerprint or email".to_string(),
        });
    }
    if let Some(lock) = existing_lock {
        let reason = if !lock.verify_integrity() {
            "local trial lock verification failed"
        } else if now_unix > lock.expires_at {
            "your previous 14-day trial has already expired on this machine"
        } else {
            "a 14-day trial was already activated on this installation"
        };
        return Err(ActivationError::TrialAlreadyClaimed {
            reason: reason.to_string(),
        });
    }

    let key_trimmed = optional_trial_key
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(k) = key_trimmed {
        let (_, is_trial, _) = parse_structured_key(k)?;
        if !is_trial {
            return Err(ActivationError::InvalidKey(
                "only OLAP-TRIAL-* keys can be claimed on the trial endpoint".to_string(),
            ));
        }
    }

    let fingerprint_hash = compute_install_fingerprint(state_dir);
    let email_hash = sha256_hex(&trimmed_email);
    let trial_key_hash = sha256_hex(
        key_trimmed
            .map(|s| s.to_ascii_uppercase())
            .unwrap_or_else(|| format!("auto-trial:{email_hash}")),
    );
    let expires_at = now_unix.saturating_add(TRIAL_DURATION_DAYS * SECONDS_PER_DAY);
    let integrity_tag = TrialLockRecord::compute_integrity_tag(
        &fingerprint_hash,
        &email_hash,
        &trial_key_hash,
        now_unix,
        expires_at,
    );

    let lock = TrialLockRecord {
        version: 1,
        fingerprint_hash,
        email_hash,
        trial_key_hash,
        started_at: now_unix,
        expires_at,
        revoked: false,
        integrity_tag,
    };
    write_trial_lock(state_dir, &lock)?;

    let stored = StoredLicenseRecord {
        tier: LicenseTier::ServerEval,
        licensed_to: format!("14-Day Trial ({trimmed_email})"),
        seats: 5,
        issued_at: now_unix,
        expires_at: Some(expires_at),
        is_trial: true,
        source_kind: "trial_internal".to_string(),
        masked_key: key_trimmed.map(mask_license_key).or_else(|| Some("TRIAL-14D-ACTIVE".to_string())),
        raw_token: None,
    };
    save_stored_license(state_dir, &stored)?;

    Ok((stored, lock))
}

/// Activates a commercial key (`OLAP-PRO-...` / `OLAP-ENT-...`), an `OLAP1.`
/// Ed25519 offline token, or a signed `.lic` JSON certificate.
pub fn activate_license_input(
    state_dir: &Path,
    raw_input: &str,
    licensed_to_hint: Option<&str>,
    seats_hint: Option<u32>,
    db_already_locked: bool,
    now_unix: i64,
) -> Result<(StoredLicenseRecord, Option<TrialLockRecord>), ActivationError> {
    let trimmed = raw_input.trim();
    if trimmed.is_empty() {
        return Err(ActivationError::InvalidKey(
            "license key or signed .lic JSON must not be empty".to_string(),
        ));
    }

    // 1. JSON `.lic` certificate
    if trimmed.starts_with('{') {
        let doc: SignedLicJson = serde_json::from_str(trimmed)
            .map_err(|e| ActivationError::InvalidKey(format!("invalid .lic JSON: {e}")))?;
        if let Some(token) = doc.token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return activate_ed25519_token(
                state_dir,
                token,
                doc.seats.or(seats_hint),
                db_already_locked,
                now_unix,
            );
        }
        if let Some(key) = doc
            .license_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if key.starts_with('{') {
                return Err(ActivationError::InvalidKey(
                    ".lic JSON 'license_key' cannot contain nested JSON".to_string(),
                ));
            }
            return activate_license_input(
                state_dir,
                key,
                doc.licensed_to.as_deref().or(licensed_to_hint),
                doc.seats.or(seats_hint),
                db_already_locked,
                now_unix,
            );
        }
        return Err(ActivationError::InvalidKey(
            ".lic JSON must contain a signed Ed25519 'token' or 'license_key'".to_string(),
        ));
    }

    // 2. Offline Ed25519 token (`OLAP1.<payload>.<sig>`)
    if trimmed.starts_with("OLAP1.") {
        return activate_ed25519_token(state_dir, trimmed, seats_hint, db_already_locked, now_unix);
    }

    // 3. Structured key (`OLAP-PRO-...`, `OLAP-ENT-...`, `OLAP-TRIAL-...`)
    let (tier, is_trial, default_seats) = parse_structured_key(trimmed)?;
    if is_trial {
        let email = licensed_to_hint
            .filter(|e| e.contains('@'))
            .unwrap_or("trial@olapassist.local");
        let (stored, lock) = activate_trial_with_lock(
            state_dir,
            email,
            Some(trimmed),
            db_already_locked,
            now_unix,
        )?;
        return Ok((stored, Some(lock)));
    }

    let seats = seats_hint.unwrap_or(default_seats).clamp(1, 10_000);
    let stored = StoredLicenseRecord {
        tier,
        licensed_to: licensed_to_hint
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Licensed Workspace")
            .to_string(),
        seats,
        issued_at: now_unix,
        expires_at: None,
        is_trial: false,
        source_kind: "license_key".to_string(),
        masked_key: Some(mask_license_key(trimmed)),
        raw_token: None,
    };
    save_stored_license(state_dir, &stored)?;
    Ok((stored, None))
}

fn activate_ed25519_token(
    state_dir: &Path,
    token: &str,
    seats_hint: Option<u32>,
    db_already_locked: bool,
    now_unix: i64,
) -> Result<(StoredLicenseRecord, Option<TrialLockRecord>), ActivationError> {
    let raw_key = std::env::var("ROLAP_LICENSE_PUBLIC_KEY").map_err(|_| {
        ActivationError::InvalidKey(
            "ROLAP_LICENSE_PUBLIC_KEY is unset on server; cannot verify signed Ed25519 .lic token"
                .to_string(),
        )
    })?;
    let vk = parse_verifying_key(&raw_key)
        .map_err(|e| ActivationError::InvalidKey(e.to_string()))?;
    let (claims, _status) = verify_offline_strict(token, &vk, now_unix)
        .map_err(|e| ActivationError::InvalidKey(e.to_string()))?;

    let is_trial = claims.tier == LicenseTier::ServerEval;
    let mut trial_lock_created = None;
    if is_trial {
        if db_already_locked || load_trial_lock(state_dir).is_some() {
            return Err(ActivationError::TrialAlreadyClaimed {
                reason: "signed trial token cannot reuse a claimed 14-day evaluation".to_string(),
            });
        }
        let fingerprint_hash = compute_install_fingerprint(state_dir);
        let email_hash = sha256_hex(claims.licensed_to.trim().to_ascii_lowercase());
        let trial_key_hash = sha256_hex(token.trim());
        let expires_at = claims
            .expires_at
            .unwrap_or_else(|| now_unix.saturating_add(TRIAL_DURATION_DAYS * SECONDS_PER_DAY));
        let integrity_tag = TrialLockRecord::compute_integrity_tag(
            &fingerprint_hash,
            &email_hash,
            &trial_key_hash,
            now_unix,
            expires_at,
        );
        let lock = TrialLockRecord {
            version: 1,
            fingerprint_hash,
            email_hash,
            trial_key_hash,
            started_at: now_unix,
            expires_at,
            revoked: false,
            integrity_tag,
        };
        write_trial_lock(state_dir, &lock)?;
        trial_lock_created = Some(lock);
    }

    let stored = StoredLicenseRecord {
        tier: claims.tier,
        licensed_to: claims.licensed_to.clone(),
        seats: seats_hint.or(claims.max_nodes).unwrap_or(5).clamp(1, 10_000),
        issued_at: claims.issued_at,
        expires_at: claims.expires_at,
        is_trial,
        source_kind: "signed_ed25519_lic".to_string(),
        masked_key: Some("OLAP1.****".to_string()),
        raw_token: Some(token.to_string()),
    };
    save_stored_license(state_dir, &stored)?;
    Ok((stored, trial_lock_created))
}

/// Evaluates current state from env tokens, active stored license, and internal trial lock.
pub fn evaluate_license_snapshot(
    state_dir: &Path,
    env_eval: &LicenseEvaluation,
    db_trial_locked: bool,
    now_unix: i64,
) -> (LicenseEvaluation, LicenseSnapshot) {
    let fp = compute_install_fingerprint(state_dir);
    let fp_prefix = fp.chars().take(12).collect::<String>();
    let trial_lock = load_trial_lock(state_dir);

    let (trial_eligible, trial_claimed_at, trial_blocked_reason) = if db_trial_locked {
        (
            false,
            trial_lock.as_ref().map(|l| l.started_at),
            Some("14-day free trial already claimed for this installation/account.".to_string()),
        )
    } else if let Some(ref lock) = trial_lock {
        let reason = if !lock.verify_integrity() {
            "Local trial lock tampered or invalid; repeat trial disabled."
        } else if now_unix > lock.expires_at {
            "14-day trial expired on this machine. ClickHouse stays free forever."
        } else {
            "Active 14-day trial already running on this machine."
        };
        (false, Some(lock.started_at), Some(reason.to_string()))
    } else {
        (true, None, None)
    };

    // Priority: valid explicit env Ed25519 license -> stored local activation -> Community free.
    if env_eval.status != LicenseStatus::CommunityFree
        && env_eval.effective_tier() != LicenseTier::Community
    {
        let tier = env_eval.effective_tier();
        let is_trial = tier == LicenseTier::ServerEval;
        let seats = env_eval
            .claims
            .as_ref()
            .and_then(|c| c.max_nodes)
            .unwrap_or(5);
        let snap = build_snapshot(
            tier,
            env_eval.status.as_str(),
            env_eval.claims.as_ref().map(|c| c.licensed_to.clone()),
            seats,
            is_trial,
            env_eval.claims.as_ref().and_then(|c| c.expires_at),
            env_eval.is_grace_active(),
            None,
            trial_eligible,
            trial_claimed_at,
            trial_blocked_reason,
            fp_prefix,
            env_eval.reason.clone(),
            now_unix,
        );
        return (env_eval.clone(), snap);
    }

    if let Some(stored) = load_stored_license(state_dir) {
        if stored.raw_token.is_some() || stored.source_kind == "signed_ed25519_lic" {
            let Some(token) = stored.raw_token.as_deref() else {
                let reason = Some(
                    "Stored signed license is missing token payload; downgraded safely to Community."
                        .to_string(),
                );
                let ev = LicenseEvaluation {
                    tier: LicenseTier::Community,
                    status: LicenseStatus::InvalidFallback,
                    claims: None,
                    reason: reason.clone(),
                };
                let snap = build_snapshot(
                    LicenseTier::Community,
                    LicenseStatus::InvalidFallback.as_str(),
                    None,
                    1,
                    false,
                    stored.expires_at,
                    false,
                    stored.masked_key,
                    trial_eligible,
                    trial_claimed_at,
                    trial_blocked_reason,
                    fp_prefix,
                    reason,
                    now_unix,
                );
                return (ev, snap);
            };
            let ev = match std::env::var("ROLAP_LICENSE_PUBLIC_KEY")
                .map_err(|_| "ROLAP_LICENSE_PUBLIC_KEY is unset".to_string())
                .and_then(|raw_key| parse_verifying_key(&raw_key).map_err(|e| e.to_string()))
            {
                Ok(vk) => crate::verify_offline(token, &vk, now_unix),
                Err(msg) => LicenseEvaluation {
                    tier: LicenseTier::Community,
                    status: LicenseStatus::InvalidFallback,
                    claims: None,
                    reason: Some(format!(
                        "{msg}; cannot verify stored signed license; running as community"
                    )),
                },
            };
            let eff = ev.effective_tier();
            let active = eff != LicenseTier::Community;
            let snap = build_snapshot(
                eff,
                ev.status.as_str(),
                if active { Some(stored.licensed_to.clone()) } else { None },
                if active { stored.seats } else { 1 },
                active && stored.is_trial,
                stored.expires_at,
                ev.is_grace_active(),
                stored.masked_key.clone(),
                trial_eligible,
                trial_claimed_at,
                trial_blocked_reason,
                fp_prefix,
                ev.reason.clone(),
                now_unix,
            );
            return (ev, snap);
        }

        // Verify local trial lock integrity whenever an active stored record claims trial status.
        if stored.is_trial {
            let lock_valid = trial_lock
                .as_ref()
                .is_some_and(|lock| !lock.revoked && lock.verify_integrity());
            if !lock_valid {
                let reason = Some(
                    "Local trial lock invalid or missing; downgraded safely to Community."
                        .to_string(),
                );
                let ev = LicenseEvaluation {
                    tier: LicenseTier::Community,
                    status: LicenseStatus::InvalidFallback,
                    claims: None,
                    reason: reason.clone(),
                };
                let snap = build_snapshot(
                    LicenseTier::Community,
                    LicenseStatus::InvalidFallback.as_str(),
                    None,
                    1,
                    false,
                    stored.expires_at,
                    false,
                    stored.masked_key,
                    false,
                    trial_claimed_at,
                    Some("Trial lock verification failed on this installation.".to_string()),
                    fp_prefix,
                    reason,
                    now_unix,
                );
                return (ev, snap);
            }
        }

        // Enforce expiration across all stored records (trials have 0 grace days).
        if let Some(exp) = stored.expires_at {
            if now_unix > exp {
                let reason = Some(if stored.is_trial {
                    "14-day Pro trial expired; downgraded safely to Community (ClickHouse free forever)."
                        .to_string()
                } else {
                    "Stored license expired; downgraded safely to Community (ClickHouse free forever)."
                        .to_string()
                });
                let ev = LicenseEvaluation {
                    tier: LicenseTier::Community,
                    status: LicenseStatus::ExpiredFallback,
                    claims: None,
                    reason: reason.clone(),
                };
                let snap = build_snapshot(
                    LicenseTier::Community,
                    LicenseStatus::ExpiredFallback.as_str(),
                    None,
                    1,
                    false,
                    Some(exp),
                    false,
                    stored.masked_key,
                    false,
                    trial_claimed_at,
                    if stored.is_trial {
                        Some("14-day free trial expired on this machine.".to_string())
                    } else {
                        trial_blocked_reason
                    },
                    fp_prefix,
                    reason,
                    now_unix,
                );
                return (ev, snap);
            }
        }

        let eval = LicenseEvaluation {
            tier: stored.tier,
            status: LicenseStatus::Valid,
            claims: Some(EntitlementClaims {
                licensed_to: stored.licensed_to.clone(),
                tier: stored.tier,
                issued_at: stored.issued_at,
                expires_at: stored.expires_at,
                grace_days: if stored.is_trial { 0 } else { 14 },
                max_nodes: Some(stored.seats),
                features: unlocked_features_for(stored.tier, stored.is_trial)
                    .into_iter()
                    .map(ToString::to_string)
                    .collect(),
            }),
            reason: None,
        };
        let snap = build_snapshot(
            stored.tier,
            LicenseStatus::Valid.as_str(),
            Some(stored.licensed_to),
            stored.seats,
            stored.is_trial,
            stored.expires_at,
            false,
            stored.masked_key,
            trial_eligible,
            trial_claimed_at,
            trial_blocked_reason,
            fp_prefix,
            None,
            now_unix,
        );
        return (eval, snap);
    }

    let snap = build_snapshot(
        LicenseTier::Community,
        LicenseStatus::CommunityFree.as_str(),
        None,
        1,
        false,
        None,
        false,
        None,
        trial_eligible,
        trial_claimed_at,
        trial_blocked_reason,
        fp_prefix,
        env_eval.reason.clone(),
        now_unix,
    );
    (env_eval.clone(), snap)
}

#[allow(clippy::too_many_arguments)]
fn build_snapshot(
    tier: LicenseTier,
    status: &str,
    licensed_to: Option<String>,
    seats: u32,
    is_trial: bool,
    expires_at: Option<i64>,
    grace_active: bool,
    masked_key: Option<String>,
    trial_eligible: bool,
    trial_claimed_at: Option<i64>,
    trial_blocked_reason: Option<String>,
    fingerprint_prefix: String,
    reason: Option<String>,
    now_unix: i64,
) -> LicenseSnapshot {
    let edition = PlanSlug::from_tier(tier);
    let edition_label = if is_trial && tier != LicenseTier::Community {
        "14-Day Trial (Pro + Lakehouse)".to_string()
    } else {
        edition.display_name().to_string()
    };
    let trial_days_remaining = if is_trial {
        expires_at.map(|exp| {
            let rem = exp.saturating_sub(now_unix).max(0);
            ((rem + SECONDS_PER_DAY - 1) / SECONDS_PER_DAY) as u32
        })
    } else {
        None
    };

    LicenseSnapshot {
        edition,
        edition_label,
        tier,
        status: status.to_string(),
        licensed_to,
        seats: seats.max(1),
        is_trial,
        trial_days_remaining,
        trial_eligible,
        trial_claimed_at,
        trial_blocked_reason,
        expires_at,
        grace_active,
        masked_key,
        unlocked_engines: unlocked_engines_for(tier, is_trial)
            .into_iter()
            .map(ToString::to_string)
            .collect(),
        unlocked_features: unlocked_features_for(tier, is_trial)
            .into_iter()
            .map(ToString::to_string)
            .collect(),
        clickhouse_free_forever: true,
        fingerprint_prefix,
        reason,
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_license_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rolap-license-test-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn trial_activation_sets_permanent_lock_and_blocks_second_email_or_key() {
        let dir = temp_license_dir("anti-reuse");
        let now = 1_750_000_000;

        let (stored, lock) =
            activate_trial_with_lock(&dir, "alice@company.com", None, false, now)
                .expect("first trial activation succeeds");
        assert!(stored.is_trial);
        assert_eq!(stored.tier, LicenseTier::ServerEval);
        assert!(lock.verify_integrity());

        // Second attempt with DIFFERENT email must fail!
        let err = activate_trial_with_lock(&dir, "bob@other.org", None, false, now + 100)
            .expect_err("second trial email on same install must be rejected");
        assert!(matches!(err, ActivationError::TrialAlreadyClaimed { .. }));

        // Even after deactivating active license, trial stays permanently blocked.
        clear_stored_license(&dir).expect("deactivate clears active state only");
        let promo_key = generate_structured_key("OLAP-TRIAL", ["A1B2", "C3D4", "E5F6"], None);
        let err_promo = activate_license_input(
            &dir,
            &promo_key,
            Some("charlie@another.io"),
            None,
            false,
            now + 200,
        )
        .expect_err("trial promo key must still fail after lock");
        assert!(matches!(err_promo, ActivationError::TrialAlreadyClaimed { .. }));

        let (_, snap) =
            evaluate_license_snapshot(&dir, &LicenseEvaluation::default(), false, now + 200);
        assert!(!snap.trial_eligible);
        assert_eq!(snap.edition, PlanSlug::Community);
        assert!(snap.clickhouse_free_forever);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn structured_pro_and_enterprise_keys_activate_and_evaluate() {
        let dir = temp_license_dir("structured-keys");
        let now = 1_750_000_000;
        let pro_key = generate_structured_key("OLAP-PRO", ["S008", "TEAM", "2026"], None);
        let (stored, _) = activate_license_input(
            &dir,
            &pro_key,
            Some("analytics@acme.io"),
            None,
            false,
            now,
        )
        .expect("pro key activates");
        assert_eq!(stored.tier, LicenseTier::Professional);
        assert_eq!(stored.seats, 8);
        assert!(!stored.is_trial);

        let (eval, snap) =
            evaluate_license_snapshot(&dir, &LicenseEvaluation::default(), false, now + 10);
        assert_eq!(eval.effective_tier(), LicenseTier::Professional);
        assert_eq!(snap.edition, PlanSlug::Pro);
        assert!(snap.unlocked_engines.iter().any(|e| e == "starrocks"));
        assert!(snap.unlocked_engines.iter().any(|e| e == "doris"));
        assert!(snap.unlocked_engines.iter().any(|e| e == "duckdb"));
        assert!(!snap.unlocked_engines.iter().any(|e| e == "iceberg_rest"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn signed_token_fails_closed_when_public_key_missing_and_blocks_nested_json() {
        let dir = temp_license_dir("fail-closed-sig");
        let now = 1_750_000_000;

        let nested_json = r#"{"license_key": "{\"license_key\": \"OLAP-PRO-A1B2-C3D4-E5F6-0000\"}"}"#;
        let nested_err = activate_license_input(&dir, nested_json, None, None, false, now)
            .expect_err("nested .lic JSON must be rejected");
        assert!(matches!(nested_err, ActivationError::InvalidKey(_)));

        // Forged stored signed_ed25519_lic record without matching verifying key must fail closed to Community.
        let forged = StoredLicenseRecord {
            tier: LicenseTier::Enterprise,
            licensed_to: "forged@acme.io".to_string(),
            seats: 50,
            issued_at: now,
            expires_at: None,
            is_trial: false,
            source_kind: "signed_ed25519_lic".to_string(),
            masked_key: Some("OLAP1.****".to_string()),
            raw_token: Some("OLAP1.eyJmb3JnZWQiOnRydWV9.AAAA".to_string()),
        };
        save_stored_license(&dir, &forged).unwrap();
        std::env::remove_var("ROLAP_LICENSE_PUBLIC_KEY");
        let (eval, snap) =
            evaluate_license_snapshot(&dir, &LicenseEvaluation::default(), false, now + 10);
        assert_eq!(eval.effective_tier(), LicenseTier::Community);
        assert_eq!(eval.status, LicenseStatus::InvalidFallback);
        assert_eq!(snap.edition, PlanSlug::Community);

        let _ = fs::remove_dir_all(&dir);
    }
}
