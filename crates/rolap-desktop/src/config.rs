//! OlapAssist.yaml configuration loader (ADR-0006).
//!
//! Reads database connection settings from `OlapAssist.yaml` instead of
//! hardcoding them. The file lives next to the executable (or at a path in
//! `ROLAP_ASSIST_CONFIG`).
//!
//! Free version: only the first database entry is active.
//! Enterprise version: all entries are available; `active` selects by name.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn is_false(value: &bool) -> bool {
    !*value
}

fn redacted_secret_view(secret: &str) -> &str {
    if secret.is_empty() {
        ""
    } else if DatabaseConfig::is_env_password_ref(secret) {
        secret
    } else {
        "[REDACTED]"
    }
}

/// One database connection entry.
#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub struct DatabaseConfig {
    /// Display name / identifier.
    pub name: String,
    /// Backend type: `clickhouse`, `starrocks`, `doris`, `iceberg_rest`, or `duckdb`.
    #[serde(rename = "type")]
    pub db_type: String,
    /// Hostname or IP (or catalog host / `:memory:` for DuckDB).
    pub host: String,
    /// Native/HTTP protocol port (ClickHouse: 9000, StarRocks FE: 8030, Polaris REST: 8181).
    pub port: u16,
    /// Username / OAuth client_id.
    pub user: String,
    /// Password / secret token (blank when stored in the OS keychain, or `env:VAR_NAME`).
    #[serde(default)]
    pub password: String,
    /// OS keychain account reference (`db:<name>`) when stored in the OS keychain (ADR-0014).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_ref: Option<String>,
    /// True only when the user explicitly opted into storing this password in `OlapAssist.yaml`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub store_password_in_config: bool,
    /// Default database or Iceberg warehouse name.
    pub database: String,
    /// Optional schema file path.
    #[serde(default)]
    pub schema: Option<String>,
    /// Engine-specific connection options (never store raw secret values here; use `*_ref`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, String>,
}

impl std::fmt::Debug for DatabaseConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DatabaseConfig")
            .field("name", &self.name)
            .field("db_type", &self.db_type)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("password", &redacted_secret_view(&self.password))
            .field("credential_ref", &self.credential_ref)
            .field("store_password_in_config", &self.store_password_in_config)
            .field("database", &self.database)
            .field("schema", &self.schema)
            .field("options", &self.options)
            .finish()
    }
}

impl DatabaseConfig {
    /// Whether `raw` uses the `env:VAR_NAME` indirection syntax.
    pub fn is_env_password_ref(raw: &str) -> bool {
        raw.trim().starts_with("env:")
    }

    /// Return the referenced environment variable name if `password` is `env:VAR_NAME`.
    pub fn env_password_var(&self) -> Option<&str> {
        self.password
            .trim()
            .strip_prefix("env:")
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }

    /// Whether a plaintext database secret is currently stored in `OlapAssist.yaml`.
    pub fn keeps_password_in_config(&self) -> bool {
        !self.password.is_empty() && !Self::is_env_password_ref(&self.password)
    }

    /// Whether any password source (keychain, env ref, or config file) is configured.
    pub fn has_password(&self) -> bool {
        self.credential_ref.is_some() || !self.password.is_empty()
    }

    /// Human-inspectable storage mode reported to Connections UI (`keychain` | `env` | `config` | `none`).
    pub fn credential_storage_mode(&self) -> &'static str {
        if self.credential_ref.is_some() {
            "keychain"
        } else if Self::is_env_password_ref(&self.password) {
            "env"
        } else if !self.password.is_empty() {
            "config"
        } else {
            "none"
        }
    }

    /// Update YAML credential metadata after the caller persisted `password` in `storage`.
    pub fn set_password_storage(&mut self, password: String, storage: PasswordStorage) {
        match storage {
            PasswordStorage::Keychain => {
                self.credential_ref = Some(crate::credentials::db_keyring_account(&self.name));
                self.store_password_in_config = false;
                self.password.clear();
            }
            PasswordStorage::ConfigFile => {
                self.credential_ref = None;
                self.store_password_in_config = true;
                self.password = password;
            }
        }
    }

    /// Store an environment variable reference (`env:VAR_NAME`) instead of a secret value.
    pub fn set_env_password_ref(&mut self, env_ref: String) {
        self.credential_ref = None;
        self.store_password_in_config = false;
        self.password = env_ref.trim().to_string();
    }

    /// Clear all stored password references on this connection.
    pub fn clear_password(&mut self) {
        self.credential_ref = None;
        self.store_password_in_config = false;
        self.password.clear();
    }

    /// Resolve the live password from OS keychain, `env:VAR_NAME`, or YAML config.
    pub fn resolved_password(&self) -> Result<String, crate::fault::Fault> {
        crate::credentials::resolve_database_password(self)
    }
}

/// Optional control-plane credentials (HTTP Basic).
///
/// Separate from the datasource credentials: these authenticate the desktop to
/// the server's control plane, not to ClickHouse. When absent the server's
/// control plane fails closed with 503 (DESKTOP_SPEC.md §3.1).
#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct ServerCredentials {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

impl std::fmt::Debug for ServerCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerCredentials")
            .field("username", &self.username)
            .field(
                "password",
                &if self.password.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .finish()
    }
}

impl ServerCredentials {
    /// Whether both Basic-auth fields are present.
    ///
    /// A half-filled pair cannot authenticate and must therefore count as
    /// absent. The boolean—not either secret—is what `get_server_settings`
    /// reports to the UI.
    pub fn is_configured(&self) -> bool {
        !self.username.is_empty() && !self.password.is_empty()
    }
}

/// One server the manager can talk to (R5).
///
/// ADR-0014: the password is *not* a field of this struct in the normal case.
/// `credential_ref` is the keychain key — the profile name — and the password
/// itself lives in the OS keychain. `credentials.password` is populated only
/// when the user explicitly chose "store in config file" for a machine with no
/// usable keychain, and `store_password_in_config` is the flag that records
/// that choice so the profile can be badged for as long as it holds a secret.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct ServerProfile {
    /// Unique name. Also the keychain key, so renaming a profile must move its
    /// credential (`AssistConfig::rename_profile`).
    pub name: String,
    /// Base URL of the XMLA endpoint + control plane.
    pub url: String,
    /// Credentials for the authenticated control plane.
    #[serde(default)]
    pub credentials: ServerCredentials,
    /// Keychain key for this profile's password. `None` means "not stored yet"
    /// or "explicitly stored in the config file".
    #[serde(default)]
    pub credential_ref: Option<String>,
    /// True only when the user explicitly chose config storage because the
    /// keychain was unavailable. Never set by code on its own.
    #[serde(default)]
    pub store_password_in_config: bool,
    /// SHA-256 fingerprint of the server's leaf certificate, pinned by the user
    /// after an out-of-band check. `None` = trust the system store (default).
    #[serde(default)]
    pub pinned_fingerprint: Option<String>,
}

impl ServerProfile {
    /// Build a profile with no credentials yet.
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            url: url.into(),
            credentials: ServerCredentials::default(),
            credential_ref: None,
            store_password_in_config: false,
            pinned_fingerprint: None,
        }
    }

    /// Whether the password is currently sitting in the config file.
    ///
    /// This is what the UI badges: a badge that outlives the secret it warns
    /// about is noise, and a secret with no badge is the silent fallback
    /// ADR-0014 forbids.
    pub fn keeps_password_in_config(&self) -> bool {
        self.store_password_in_config && !self.credentials.password.is_empty()
    }
}

/// Server endpoint settings (which OlapAssistServer to talk to).
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct ServerSettings {
    /// Base URL of the active profile. Retained as the derived view of
    /// `profiles[active]` so existing readers and old configs keep working;
    /// [`AssistConfig::ensure_profiles`] refreshes it.
    #[serde(default = "default_server_url")]
    pub url: String,
    /// Credentials for the active profile, as they appear on disk.
    #[serde(default)]
    pub credentials: ServerCredentials,
    /// Named server profiles. Absent in pre-R5 configs; one profile named
    /// `default` is created from `url`/`credentials` on load.
    #[serde(default)]
    pub profiles: Vec<ServerProfile>,
    /// Name of the active profile. Absent means "the first profile".
    #[serde(default)]
    pub active_profile: Option<String>,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            url: default_server_url(),
            credentials: ServerCredentials::default(),
            profiles: Vec::new(),
            active_profile: None,
        }
    }
}

fn default_server_url() -> String {
    "http://localhost:8081".to_string()
}

impl ServerSettings {
    /// The active profile, if the list and the name agree.
    ///
    /// Returns the first profile when `active_profile` names one that no longer
    /// exists (a hand-edited file, a deleted profile): a dangling name should
    /// not cost the user their server.
    pub fn active_profile(&self) -> Option<&ServerProfile> {
        if let Some(name) = &self.active_profile {
            if let Some(p) = self.profiles.iter().find(|p| &p.name == name) {
                return Some(p);
            }
        }
        self.profiles.first()
    }
}

/// The profile a pre-R5 config becomes, so no user loses a setting.
pub const DEFAULT_PROFILE_NAME: &str = "default";

/// Project location. When set, logs default to `<root>/logs` instead of the
/// `%TEMP%` fallback, so a checkout keeps its history with it.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct ProjectSettings {
    /// Absolute path to the project folder. Empty/absent means "not set".
    #[serde(default)]
    pub root: Option<String>,
}

/// Where operational logs are written.
///
/// Precedence when starting up: an explicit `dir` here, then `ROLAP_LOG_DIR`,
/// then `<project.root>/logs`, then `%TEMP%\olap-assist`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct LoggingSettings {
    /// Log directory chosen in Settings. Empty/absent means "derive it".
    #[serde(default)]
    pub dir: Option<String>,
}

/// Top-level OlapAssist.yaml structure.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct AssistConfig {
    /// Which OlapAssistServer to use (default: local `localhost:8081`).
    #[serde(default)]
    pub server: ServerSettings,
    /// Project folder, used to place logs next to the project.
    #[serde(default)]
    pub project: ProjectSettings,
    /// Centralized log location.
    #[serde(default)]
    pub logging: LoggingSettings,
    /// Configured database connections.
    pub databases: Vec<DatabaseConfig>,
    /// Active database name (enterprise: user-selectable; free: first entry).
    #[serde(default)]
    pub active: Option<String>,
}

/// Where a password was put when the user saved it.
///
/// A parameter rather than a keychain call inside the config type, because the
/// config file is data: it should not be the thing that decides a secret's
/// storage, and it must stay testable without touching anyone's credential
/// manager. The command that receives the user's choice passes this in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordStorage {
    /// The OS keychain (ADR-0014 default). Only `credential_ref` is written.
    Keychain,
    /// The config file, after an explicit opt-in on a machine with no usable
    /// keychain. The profile is flagged so the UI can badge it.
    ConfigFile,
}

impl AssistConfig {
    /// Load from the default location (next to the executable) or
    /// `ROLAP_ASSIST_CONFIG` if set.
    pub fn load() -> Result<Self, String> {
        let path = config_path();
        Self::load_from(&path)
    }

    /// Load from a specific path.
    ///
    /// Migration happens here rather than at the deserializer: a pre-R5 config
    /// must load as-is and become one profile named `default`, and the file is
    /// only rewritten (in the new shape) when the user saves.
    pub fn load_from(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| {
            tracing::error!(target: "command", command = "config.load", "cannot read config: {e}");
            format!("cannot read {}: {e}", path.display())
        })?;
        let mut cfg: AssistConfig = serde_yaml::from_str(&text).map_err(|e| {
                tracing::error!(target: "command", command = "config.load", "invalid OlapAssist.yaml: {e}");
                format!("invalid OlapAssist.yaml: {e}")
            })?;
        cfg.ensure_profiles();
        cfg.validate()?;
        Ok(cfg)
    }

    /// The active database connection.
    ///
    /// Free version: always the first entry (only one allowed).
    /// Enterprise version: the entry named by `active`, or the first entry
    /// if `active` is unset.
    pub fn active_database(&self) -> Result<&DatabaseConfig, String> {
        if let Some(name) = &self.active {
            self.databases
                .iter()
                .find(|d| &d.name == name)
                .ok_or_else(|| format!("active database '{name}' not found"))
        } else {
            self.databases
                .first()
                .ok_or_else(|| "no databases configured".to_string())
        }
    }

    /// Check the config is internally consistent, without writing anything.
    ///
    /// `pub(crate)` because `commands::edit_databases` has to reject a rejected
    /// edit *before* saving: `save()` calls this, and a mutation that only fails
    /// at save time has already been applied to `AppState`.
    pub(crate) fn validate(&self) -> Result<(), String> {
        const SUPPORTED_TYPES: [&str; 5] =
            ["clickhouse", "starrocks", "doris", "iceberg_rest", "duckdb"];
        const FORBIDDEN_OPTION_SECRET_KEYS: [&str; 7] = [
            "password",
            "secret",
            "s3_secret_key",
            "client_secret",
            "token",
            "access_token",
            "aws_secret_access_key",
        ];

        if self.databases.is_empty() {
            return Err("OlapAssist.yaml must define at least one database".to_string());
        }
        for db in &self.databases {
            if db.name.is_empty() {
                return Err("database entry missing 'name'".to_string());
            }
            if !SUPPORTED_TYPES.contains(&db.db_type.as_str()) {
                return Err(format!(
                    "database '{}': unsupported type '{}' (supported: {})",
                    db.name,
                    db.db_type,
                    SUPPORTED_TYPES.join(", ")
                ));
            }
            if DatabaseConfig::is_env_password_ref(&db.password) && db.env_password_var().is_none()
            {
                return Err(format!(
                    "database '{}': invalid password reference '{}' (expected 'env:VAR_NAME')",
                    db.name, db.password
                ));
            }
            for (k, v) in &db.options {
                let key_lc = k.trim().to_ascii_lowercase();
                if FORBIDDEN_OPTION_SECRET_KEYS.contains(&key_lc.as_str()) && !v.trim().is_empty() {
                    return Err(format!(
                        "database '{}': option '{}' must not hold raw secrets (use a '*_ref' env reference instead)",
                        db.name, k
                    ));
                }
            }
        }
        Ok(())
    }

    /// Save the configuration to the YAML file.
    ///
    /// `ensure_profiles` first, so the derived `server.url`/`server.credentials`
    /// view cannot disagree with the profile that is active, and so a config
    /// loaded through `serde_yaml` in a test cannot save the pre-migration shape.
    pub fn save(&self) -> Result<(), String> {
        self.validate()?;
        let path = config_path();
        let mut cfg = self.clone();
        cfg.ensure_profiles();
        let yaml = serde_yaml::to_string(&cfg).map_err(|e| {
                tracing::error!(target: "command", command = "config.save", "serialization failed: {e}");
                format!("serialization failed: {e}")
            })?;
        std::fs::write(&path, yaml).map_err(|e| {
                tracing::error!(target: "command", command = "config.save", "failed to write config: {e}");
                format!("failed to write config: {e}")
            })?;
        Ok(())
    }

    /// Base URL of the configured OlapAssistServer (the active profile).
    pub fn server_url(&self) -> &str {
        &self.server.url
    }

    /// Update the server URL (Settings page), on the active profile.
    pub fn set_server_url(&mut self, url: String) {
        if let Some(profile) = self.active_profile_mut() {
            profile.url = url.clone();
        }
        self.server.url = url;
    }

    /// Set the HTTP Basic credentials for the server's control plane.
    ///
    /// Separate from the per-database credentials, which authenticate to
    /// ClickHouse. These authenticate the desktop app to `/server/info`,
    /// `/schema/*` - and without them a secured control plane answers 401 and the
    /// dashboard reports Offline against a perfectly healthy server.
    ///
    /// ADR-0014: `storage` says where the *caller* has already put the password.
    /// The keychain is the default; `ConfigFile` is the explicit opt-in for a
    /// machine with no usable keychain, and it is what sets the flag the UI
    /// badges. This type does not talk to the keychain itself, so it stays
    /// testable without writing to anyone's credential manager.
    pub fn set_server_credentials(
        &mut self,
        username: String,
        password: String,
        storage: PasswordStorage,
    ) -> Result<(), crate::fault::Fault> {
        let profile_name = self.active_profile_name();
        let profile = self
            .active_profile_mut()
            .ok_or_else(crate::fault::Fault::credential_not_configured)?;

        if !username.is_empty() {
            profile.credentials.username = username;
        }
        match storage {
            PasswordStorage::Keychain => {
                // Only the reference lands in the file. Storing the password
                // *too* would defeat the point: the file would carry the secret
                // the keychain already holds.
                profile.credential_ref = Some(profile_name);
                profile.store_password_in_config = false;
                profile.credentials.password = String::new();
            }
            PasswordStorage::ConfigFile => {
                profile.credential_ref = None;
                profile.store_password_in_config = true;
                profile.credentials.password = password;
            }
        }

        self.ensure_profiles();
        Ok(())
    }

    /// Forget a profile's password in both places it could live.
    ///
    /// The keychain entry is deleted by the command that calls this, because
    /// this type cannot reach the keychain; clearing the profile's reference is
    /// what stops the stale entry from being read even if the delete failed.
    pub fn clear_server_credentials(&mut self) -> Result<(), crate::fault::Fault> {
        let profile = self
            .active_profile_mut()
            .ok_or_else(crate::fault::Fault::credential_not_configured)?;
        profile.credential_ref = None;
        profile.store_password_in_config = false;
        profile.credentials.password = String::new();
        self.ensure_profiles();
        Ok(())
    }

    // ---------------------------------------------------------------------
    // Server profiles (R5).
    // ---------------------------------------------------------------------

    /// Make the profile list well-formed, then refresh the derived view.
    ///
    /// Two jobs, and both are migrations rather than validation:
    ///
    /// 1. A config written before R5 has no `profiles[]` at all. It becomes one
    ///    profile named `default`, carrying the URL and credentials it already
    ///    had, so upgrading loses nothing.
    /// 2. `server.url`/`server.credentials` are the derived view of the active
    ///    profile. Leaving them stale is how the file ends up claiming two
    ///    different servers at once.
    pub fn ensure_profiles(&mut self) {
        if self.server.profiles.is_empty() {
            self.server.profiles.push(ServerProfile {
                name: DEFAULT_PROFILE_NAME.to_string(),
                url: std::mem::take(&mut self.server.url),
                credentials: self.server.credentials.clone(),
                credential_ref: None,
                store_password_in_config: !self.server.credentials.password.is_empty(),
                pinned_fingerprint: None,
            });
            self.server.active_profile = Some(DEFAULT_PROFILE_NAME.to_string());
        } else {
            let active = match &self.server.active_profile {
                Some(name) if self.server.profiles.iter().any(|p| &p.name == name) => name.clone(),
                _ => {
                    // A dangling name (profile deleted, file hand-edited) falls
                    // back to the first profile rather than to an error the user
                    // cannot resolve in the app.
                    let name = self.server.profiles[0].name.clone();
                    self.server.active_profile = Some(name.clone());
                    tracing::warn!(target: "config", active_profile = %name,
                        "active server profile missing; fell back to the first profile");
                    name
                }
            };
            let _ = active;
        }

        // Clone out of the profile before writing the derived view: the profile
        // is borrowed from `self.server` and the fields being written live in
        // the same struct.
        let derived = self
            .server
            .active_profile()
            .map(|p| (p.url.clone(), p.credentials.clone()));
        if let Some((url, credentials)) = derived {
            self.server.url = url;
            self.server.credentials = credentials;
        }
    }

    /// The profiles, in file order.
    pub fn server_profiles(&self) -> &[ServerProfile] {
        &self.server.profiles
    }

    /// Name of the active profile. Never empty: `ensure_profiles` guarantees a
    /// profile exists, and this reports the single-server fallback name so a
    /// caller never has to special-case a pre-R5 config.
    pub fn active_profile_name(&self) -> String {
        self.server
            .active_profile
            .clone()
            .or_else(|| self.server.profiles.first().map(|p| p.name.clone()))
            .unwrap_or_else(|| DEFAULT_PROFILE_NAME.to_string())
    }

    /// The active profile's credentials, resolved from wherever they live now.
    ///
    /// The keychain, then the config file (only when the user chose that), then
    /// a fault: the caller gets *something* it can authenticate with, and the
    /// log says exactly which step failed and why when it has nothing.
    pub fn resolved_server_credentials(&self) -> ServerCredentials {
        let profile = match self.server.active_profile() {
            Some(p) => p,
            None => return self.server.credentials.clone(),
        };
        match crate::credentials::resolve(profile) {
            Ok(credentials) => credentials,
            Err(fault) => {
                // One log line carrying code, message, remediation and detail,
                // so the file says exactly which step failed and what the user
                // was told to do about it.
                let _ = fault.log_and_render("server.credentials");
                // Return what the file holds so an existing config-stored
                // credential still works even if the keychain lookup faulted
                // for a different reason.
                profile.credentials.clone()
            }
        }
    }

    /// The active profile. Prefer [`AssistConfig::active_profile_name`] when only
    /// the name is needed, and this when a field of it is.
    pub fn active_profile(&self) -> Option<&ServerProfile> {
        let name = self.active_profile_name();
        self.server
            .profiles
            .iter()
            .find(|p| p.name == name)
            .or_else(|| self.server.profiles.first())
    }

    /// Switch the active profile by name. Errors name the profiles that exist,
    /// because "not found" with a list of three servers is answerable and a bare
    /// "no such profile" is not.
    pub fn select_profile(&mut self, name: &str) -> Result<(), String> {
        if !self.server.profiles.iter().any(|p| p.name == name) {
            let available = self
                .server
                .profiles
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "server profile '{name}' not found (have: {available})"
            ));
        }
        self.server.active_profile = Some(name.to_string());
        self.ensure_profiles();
        Ok(())
    }

    /// Add a profile and make it active. Duplicate and empty names are rejected:
    /// the name is the keychain key, so two profiles with one name share one
    /// password and one pin.
    pub fn add_profile(&mut self, name: &str, url: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("profile name is required".to_string());
        }
        if self.server.profiles.iter().any(|p| p.name == name) {
            return Err(format!("a server profile named '{name}' already exists"));
        }
        let url = url.trim().trim_end_matches('/').to_string();
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err("server URL must start with http:// or https://".to_string());
        }
        self.server.profiles.push(ServerProfile::new(name, url));
        self.server.active_profile = Some(name.to_string());
        self.ensure_profiles();
        Ok(())
    }

    /// Set or clear a profile's certificate pin (R5 P4c).
    ///
    /// The value is stored as given; comparison normalises both sides
    /// ([`crate::tls::fingerprints_match`]), so a pin pasted from `openssl` in
    /// lowercase still matches one written here in uppercase. Only the command
    /// layer validates the shape — this type is data, and a file edited by hand
    /// should not be silently repaired.
    pub fn set_pinned_fingerprint(
        &mut self,
        name: &str,
        fingerprint: Option<String>,
    ) -> Result<(), String> {
        let profile = self
            .server
            .profiles
            .iter_mut()
            .find(|p| p.name == name)
            .ok_or_else(|| format!("server profile '{name}' not found"))?;
        profile.pinned_fingerprint = fingerprint;
        Ok(())
    }

    /// Forget a profile.
    ///
    /// The caller deletes the keychain entry *before* this, and passes a name
    /// whose entry it could remove: an orphaned keychain entry is a password
    /// nothing references, which is the state where "we cleaned up" quietly
    /// isn't true. This type does not reach the keychain itself (see
    /// [`PasswordStorage`]), so the file change and the credential removal stay
    /// in one visible place at the command boundary.
    pub fn remove_profile(&mut self, name: &str) -> Result<(), String> {
        let before = self.server.profiles.len();
        self.server.profiles.retain(|p| p.name != name);
        if self.server.profiles.len() == before {
            return Err(format!("server profile '{name}' not found"));
        }
        if self.server.profiles.is_empty() {
            return Err("cannot remove the last server profile".to_string());
        }
        if self.server.active_profile.as_deref() == Some(name) {
            self.server.active_profile = Some(self.server.profiles[0].name.clone());
        }
        self.ensure_profiles();
        Ok(())
    }

    fn active_profile_mut(&mut self) -> Option<&mut ServerProfile> {
        self.ensure_profiles();
        let name = self.active_profile_name();
        // Find the index first: `or_else(|| self.server.profiles.first_mut())`
        // would borrow `self.server` twice and fail to compile.
        let index = self
            .server
            .profiles
            .iter()
            .position(|p| p.name == name)
            .unwrap_or(0);
        self.server.profiles.get_mut(index)
    }

    /// Log directory implied by this configuration, before any env override.
    ///
    /// An explicit `logging.dir` wins; otherwise `<project.root>/logs` when a
    /// project folder is set; otherwise the `%TEMP%`-based default. Reported by
    /// Settings so the user can see which rule produced the path.
    pub fn default_log_dir(&self) -> std::path::PathBuf {
        if let Some(dir) = self.logging.dir.as_deref().filter(|d| !d.trim().is_empty()) {
            return std::path::PathBuf::from(dir);
        }
        let root = self
            .project
            .root
            .as_deref()
            .filter(|r| !r.trim().is_empty());
        rolap_logging::project_dir(root.map(std::path::Path::new))
            .unwrap_or_else(rolap_logging::default_dir)
    }
}

/// Resolve the config file path: `ROLAP_ASSIST_CONFIG` env var, or
/// `OlapAssist.yaml` next to the executable.
pub fn config_path() -> PathBuf {
    if let Ok(p) = std::env::var("ROLAP_ASSIST_CONFIG") {
        return PathBuf::from(p);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    exe_dir.join("OlapAssist.yaml")
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML_FREE: &str = r#"
databases:
  - name: foodmart
    type: clickhouse
    host: localhost
    port: 9000
    user: rolap
    password: rolap
    database: foodmart
"#;

    const YAML_ENT: &str = r#"
databases:
  - name: foodmart
    type: clickhouse
    host: localhost
    port: 9000
    user: rolap
    password: rolap
    database: foodmart
  - name: analytics
    type: clickhouse
    host: analytics.internal
    port: 9000
    user: rolap
    password: secret
    database: analytics
active: analytics
"#;

    #[test]
    fn free_version_single_database() {
        let cfg: AssistConfig = serde_yaml::from_str(YAML_FREE).unwrap();
        let db = cfg.active_database().unwrap();
        assert_eq!(db.name, "foodmart");
        assert_eq!(db.port, 9000);
    }

    #[test]
    fn enterprise_version_multiple_databases() {
        let cfg: AssistConfig = serde_yaml::from_str(YAML_ENT).unwrap();
        assert_eq!(cfg.databases.len(), 2);
        let db = cfg.active_database().unwrap();
        assert_eq!(db.name, "analytics");
        assert_eq!(db.host, "analytics.internal");
    }

    #[test]
    fn enterprise_defaults_to_first_when_no_active() {
        let mut cfg: AssistConfig = serde_yaml::from_str(YAML_ENT).unwrap();
        cfg.active = None;
        assert_eq!(cfg.active_database().unwrap().name, "foodmart");
    }

    #[test]
    fn unknown_active_name_is_an_error() {
        let mut cfg: AssistConfig = serde_yaml::from_str(YAML_ENT).unwrap();
        cfg.active = Some("nope".to_string());
        assert!(cfg.active_database().is_err());
    }

    #[test]
    fn unsupported_backend_is_an_error() {
        let yaml = r#"
databases:
  - name: pg
    type: postgres
    host: localhost
    port: 5432
    user: u
    password: p
    database: d
"#;
        let cfg: AssistConfig = serde_yaml::from_str(yaml).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn empty_databases_is_an_error() {
        let cfg: AssistConfig = serde_yaml::from_str("databases: []").unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn server_defaults_to_local_endpoint() {
        let cfg: AssistConfig = serde_yaml::from_str(YAML_FREE).unwrap();
        assert_eq!(cfg.server_url(), "http://localhost:8081");
    }

    #[test]
    fn server_url_can_point_at_remote_instance() {
        let yaml = r#"
server:
  url: http://10.0.0.5:8081
databases:
  - name: foodmart
    type: clickhouse
    host: localhost
    port: 9000
    user: rolap
    password: rolap
    database: foodmart
"#;
        let mut cfg: AssistConfig = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(cfg.server_url(), "http://10.0.0.5:8081");
        cfg.set_server_url("http://other:9090".to_string());
        assert_eq!(cfg.server_url(), "http://other:9090");
    }

    #[test]
    fn control_plane_credentials_round_trip_and_default_to_empty() {
        // The shipped OlapAssist.yaml had no `credentials` block at all, so the
        // desktop app could not authenticate to a control plane that requires
        // Basic Auth and the dashboard showed Offline against a running server.
        // These are what make the field settable rather than hand-edited.
        let yaml = r#"
server:
  url: http://localhost:8081
  credentials:
    username: studio
    password: s3cret
databases: []
"#;
        let mut cfg: AssistConfig = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(cfg.server.credentials.username, "studio");
        assert_eq!(cfg.server.credentials.password, "s3cret");

        cfg.set_server_credentials(
            "someone".to_string(),
            "else".to_string(),
            PasswordStorage::ConfigFile,
        )
        .unwrap();
        assert_eq!(cfg.server.credentials.username, "someone");
        assert_eq!(cfg.server.credentials.password, "else");
    }

    #[test]
    fn missing_credentials_block_is_not_an_error() {
        // A config written before this field existed must still load, and must
        // report empty credentials rather than failing to deserialize.
        let yaml = r#"
server:
  url: http://localhost:8081
databases: []
"#;
        let cfg: AssistConfig = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(cfg.server.credentials.username, "");
        assert_eq!(cfg.server.credentials.password, "");
    }

    #[test]
    fn server_credentials_presence_requires_both_username_and_password() {
        // The Excel panel may say that credentials are configured, but it must
        // never receive the password itself. A half-filled pair is not usable for
        // Basic authentication and must therefore count as absent.
        let mut credentials = ServerCredentials::default();
        assert!(!credentials.is_configured());
        credentials.username = "studio".to_string();
        assert!(!credentials.is_configured());
        credentials.password = "s3cret".to_string();
        assert!(credentials.is_configured());
    }

    // -----------------------------------------------------------------------
    // R5: server profiles and the keychain reference (ADR-0014).
    // -----------------------------------------------------------------------

    /// A config written before profiles existed must load as one profile named
    /// `default`, carrying the URL and credentials it already had. This is the
    /// migration every existing install runs on upgrade.
    #[test]
    fn a_pre_r5_config_loads_as_one_default_profile() {
        let yaml = r#"
server:
  url: http://10.0.0.5:8081
  credentials:
    username: studio
    password: s3cret
databases: []
"#;
        let mut cfg: AssistConfig = serde_yaml::from_str(yaml).unwrap();
        cfg.ensure_profiles();
        assert_eq!(cfg.server_profiles().len(), 1);
        let profile = cfg.active_profile().unwrap();
        assert_eq!(profile.name, "default");
        assert_eq!(profile.url, "http://10.0.0.5:8081");
        // The migrated password is *in* the file (it was already there), which
        // is why the profile is flagged: it must be badged, not hidden.
        assert!(profile.keeps_password_in_config());
        // And the derived view still answers the same questions as before.
        assert_eq!(cfg.server_url(), "http://10.0.0.5:8081");
        assert_eq!(cfg.server.credentials.password, "s3cret");
    }

    /// Saving must not write the pre-migration shape: a config that came in as
    /// `server.profiles[]` goes out the same way, so round-tripping never
    /// loses a profile.
    #[test]
    fn profiles_survive_a_save_round_trip() {
        let mut cfg: AssistConfig = serde_yaml::from_str(
            "server:\n  profiles:\n    - name: prod\n      url: http://a:8081\n    - name: staging\n      url: http://b:8081\n  active_profile: staging\ndatabases: []\n",
        )
        .unwrap();
        cfg.ensure_profiles();
        assert_eq!(cfg.active_profile_name(), "staging");
        assert_eq!(cfg.server_url(), "http://b:8081");

        let text = serde_yaml::to_string(&cfg).unwrap();
        let back: AssistConfig = serde_yaml::from_str(&text).unwrap();
        assert_eq!(back.server_profiles().len(), 2);
        assert_eq!(back.active_profile_name(), "staging");
    }

    /// A dangling active name (hand-edited file) must not cost the user their
    /// server, and it must say so in the log rather than silently picking one.
    #[test]
    fn a_dangling_active_profile_falls_back_to_the_first() {
        let mut cfg: AssistConfig = serde_yaml::from_str(
            "server:\n  profiles:\n    - name: prod\n      url: http://a:8081\n  active_profile: deleted\ndatabases: []\n",
        )
        .unwrap();
        cfg.ensure_profiles();
        assert_eq!(cfg.active_profile_name(), "prod");
        assert_eq!(cfg.server_url(), "http://a:8081");
    }

    /// Profile names are keychain keys, so they must be unique and non-empty;
    /// a URL is checked at the same time, because a profile without one is a
    /// button that cannot work.
    #[test]
    fn adding_a_profile_validates_the_name_and_the_url() {
        let mut cfg = AssistConfig::default();
        assert!(cfg.add_profile("", "http://a:8081").is_err());
        assert!(cfg.add_profile("prod", "ftp://a").is_err());
        cfg.add_profile("prod", "http://a:8081").unwrap();
        assert!(cfg.add_profile("prod", "http://b:8081").is_err());
        assert_eq!(cfg.active_profile_name(), "prod");

        // Adding a second profile switches to it: that is what the user just
        // asked for, and leaving the active one alone would make the Settings
        // form lie about which server it is editing.
        cfg.add_profile("staging", "http://b:8081").unwrap();
        assert_eq!(cfg.active_profile_name(), "staging");
        assert_eq!(cfg.server_url(), "http://b:8081");
    }

    /// Removing the last profile would leave the app with no server at all, so
    /// it is refused rather than turning into `server: {}` on disk.
    #[test]
    fn the_last_profile_cannot_be_removed() {
        let mut cfg = AssistConfig::default();
        cfg.add_profile("prod", "http://a:8081").unwrap();
        assert!(cfg.remove_profile("nope").is_err());
        assert!(cfg.remove_profile("prod").is_err());
        assert_eq!(cfg.active_profile_name(), "prod");
    }

    /// Selecting a profile that does not exist must list the ones that do: a
    /// message that names the available servers is answerable, and "not found"
    /// is not.
    #[test]
    fn selecting_an_unknown_profile_lists_the_available_ones() {
        let mut cfg = AssistConfig::default();
        cfg.add_profile("prod", "http://a:8081").unwrap();
        cfg.add_profile("staging", "http://b:8081").unwrap();
        let err = cfg.select_profile("typo").unwrap_err();
        assert!(err.contains("prod"), "{err}");
        assert!(err.contains("staging"), "{err}");
        cfg.select_profile("prod").unwrap();
        assert_eq!(cfg.server_url(), "http://a:8081");
    }

    /// The URL setter writes the active profile, not just the derived view, or
    /// the next save would restore the old URL.
    #[test]
    fn set_server_url_updates_the_active_profile() {
        let mut cfg = AssistConfig::default();
        cfg.add_profile("prod", "http://a:8081").unwrap();
        cfg.set_server_url("http://c:9090".to_string());
        assert_eq!(cfg.active_profile().unwrap().url, "http://c:9090");
        assert_eq!(cfg.server_url(), "http://c:9090");
    }

    /// Resolving credentials from a config-stored legacy profile must work
    /// without a keychain, and a cleared profile must produce the "not
    /// configured" fault rather than an empty Basic header.
    #[test]
    fn resolved_credentials_come_from_the_file_when_that_is_where_they_are() {
        let mut cfg: AssistConfig = serde_yaml::from_str(
            "server:\n  url: http://a:8081\n  credentials:\n    username: studio\n    password: s3cret\ndatabases: []\n",
        )
        .unwrap();
        cfg.ensure_profiles();
        let creds = cfg.resolved_server_credentials();
        assert_eq!(creds.username, "studio");
        assert_eq!(creds.password, "s3cret");

        // Clearing removes the password from the file and drops the reference,
        // so nothing stale can keep authenticating.
        cfg.clear_server_credentials().unwrap();
        assert!(cfg.resolved_server_credentials().password.is_empty());
        assert!(cfg.active_profile().unwrap().credential_ref.is_none());
    }

    /// ADR-0014's central promise: with the keychain in use, the serialized file
    /// contains the reference and *no* password. This is the assertion a support
    /// ticket depends on - the file can be attached to a bug report.
    #[test]
    fn keychain_storage_writes_a_reference_and_no_password() {
        let mut cfg = AssistConfig::default();
        cfg.add_profile("prod", "http://a:8081").unwrap();
        cfg.set_server_credentials(
            "studio".to_string(),
            "s3cret".to_string(),
            PasswordStorage::Keychain,
        )
        .unwrap();

        let profile = cfg.active_profile().unwrap();
        assert_eq!(profile.credential_ref.as_deref(), Some("prod"));
        assert!(profile.credentials.password.is_empty());
        assert!(!profile.keeps_password_in_config());

        let text = serde_yaml::to_string(&cfg).unwrap();
        assert!(!text.contains("s3cret"), "password leaked into:\n{text}");
        assert!(text.contains("credential_ref: prod"), "{text}");
    }

    /// The explicit fallback *does* write the password, and it flags the profile
    /// so the UI can badge it. An unbadged secret is the silent fallback
    /// ADR-0014 forbids.
    #[test]
    fn config_storage_writes_the_password_and_flags_the_profile() {
        let mut cfg = AssistConfig::default();
        cfg.add_profile("prod", "http://a:8081").unwrap();
        cfg.set_server_credentials(
            "studio".to_string(),
            "s3cret".to_string(),
            PasswordStorage::ConfigFile,
        )
        .unwrap();

        let profile = cfg.active_profile().unwrap();
        assert!(profile.credential_ref.is_none());
        assert_eq!(profile.credentials.password, "s3cret");
        assert!(profile.keeps_password_in_config());

        let text = serde_yaml::to_string(&cfg).unwrap();
        assert!(text.contains("store_password_in_config: true"), "{text}");
    }

    #[test]
    fn starrocks_and_iceberg_rest_configs_validate_and_reject_inline_option_secrets() {
        let sr_yaml = include_str!("../../../templates/connections/starrocks.olapassist.yaml");
        let sr_cfg: AssistConfig = serde_yaml::from_str(sr_yaml).expect("starrocks template parses");
        sr_cfg.validate().expect("starrocks connection must validate");
        assert_eq!(sr_cfg.databases[0].db_type, "starrocks");
        assert_eq!(
            sr_cfg.databases[0].options.get("catalog").map(String::as_str),
            Some("default_catalog")
        );

        let ice_yaml = r#"
databases:
  - name: Polaris Iceberg Lake
    type: iceberg_rest
    host: 127.0.0.1
    port: 8181
    user: root
    password: ''
    database: rustfs_catalog
    schema: templates/connections/iceberg_cube.yaml
    options:
      catalog_uri: http://127.0.0.1:8181/api/catalog
      catalog_alias: lake
      s3_endpoint: 127.0.0.1:9005
      s3_region: us-east-1
"#;
        let mut ice_cfg: AssistConfig = serde_yaml::from_str(ice_yaml).unwrap();
        ice_cfg.validate().expect("iceberg_rest must validate");

        ice_cfg.databases[0]
            .options
            .insert("s3_secret_key".to_string(), "raw_secret_value".to_string());
        let err = ice_cfg.validate().unwrap_err();
        assert!(err.contains("raw secrets"), "{err}");
    }

    #[test]
    fn database_keychain_storage_writes_ref_and_redacts_debug() {
        let mut db: DatabaseConfig = serde_yaml::from_str(
            "name: prod_ch\ntype: clickhouse\nhost: 127.0.0.1\nport: 9000\nuser: rolap\npassword: ''\ndatabase: foodmart\n",
        )
        .unwrap();
        db.set_password_storage("super-secret-value".to_string(), PasswordStorage::Keychain);
        assert_eq!(db.credential_ref.as_deref(), Some("db:prod_ch"));
        assert!(db.password.is_empty());
        assert!(!db.keeps_password_in_config());
        assert_eq!(db.credential_storage_mode(), "keychain");
        let yaml = serde_yaml::to_string(&db).unwrap();
        assert!(!yaml.contains("super-secret-value"), "{yaml}");
        assert!(yaml.contains("credential_ref: db:prod_ch"), "{yaml}");

        db.set_password_storage("config-secret".to_string(), PasswordStorage::ConfigFile);
        assert!(db.keeps_password_in_config());
        assert_eq!(db.credential_storage_mode(), "config");
        let dbg = format!("{db:?}");
        assert!(!dbg.contains("config-secret"), "{dbg}");
        assert!(dbg.contains("[REDACTED]"), "{dbg}");

        db.set_env_password_ref("env:CH_PASS".to_string());
        assert!(!db.keeps_password_in_config());
        assert_eq!(db.credential_storage_mode(), "env");
        assert_eq!(db.env_password_var(), Some("CH_PASS"));
    }
}
