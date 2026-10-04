//! OlapAssist.yaml configuration loader (ADR-0006).
//!
//! Reads database connection settings from `OlapAssist.yaml` instead of
//! hardcoding them. The file lives next to the executable (or at a path in
//! `ROLAP_ASSIST_CONFIG`).
//!
//! Free version: only the first database entry is active.
//! Enterprise version: all entries are available; `active` selects by name.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One database connection entry.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct DatabaseConfig {
    /// Display name / identifier.
    pub name: String,
    /// Backend type: `clickhouse` (v1), `duckdb` (CI only).
    #[serde(rename = "type")]
    pub db_type: String,
    /// Hostname or IP.
    pub host: String,
    /// Native protocol port (ClickHouse: 9000).
    pub port: u16,
    /// Username.
    pub user: String,
    /// Password.
    pub password: String,
    /// Default database.
    pub database: String,
    /// Optional schema file path.
    #[serde(default)]
    pub schema: Option<String>,
}

/// Optional control-plane credentials (HTTP Basic).
///
/// Separate from the datasource credentials: these authenticate the desktop to
/// the server's control plane, not to ClickHouse. When absent the server's
/// control plane fails closed with 503 (DESKTOP_SPEC.md §3.1).
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct ServerCredentials {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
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

/// Server endpoint settings (which OlapAssistServer to talk to).
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct ServerSettings {
    /// Base URL of the OlapAssistServer XMLA endpoint.
    #[serde(default = "default_server_url")]
    pub url: String,
    /// Credentials for the authenticated control plane.
    #[serde(default)]
    pub credentials: ServerCredentials,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            url: default_server_url(),
            credentials: ServerCredentials::default(),
        }
    }
}

fn default_server_url() -> String {
    "http://localhost:8081".to_string()
}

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
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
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

impl AssistConfig {
    /// Load from the default location (next to the executable) or
    /// `ROLAP_ASSIST_CONFIG` if set.
    pub fn load() -> Result<Self, String> {
        let path = config_path();
        Self::load_from(&path)
    }

    /// Load from a specific path.
    pub fn load_from(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| {
            tracing::error!(target: "command", command = "config.load", "cannot read config: {e}");
            format!("cannot read {}: {e}", path.display())
        })?;
        let cfg: AssistConfig = serde_yaml::from_str(&text).map_err(|e| {
                tracing::error!(target: "command", command = "config.load", "invalid OlapAssist.yaml: {e}");
                format!("invalid OlapAssist.yaml: {e}")
            })?;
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
        if self.databases.is_empty() {
            return Err("OlapAssist.yaml must define at least one database".to_string());
        }
        for db in &self.databases {
            if db.name.is_empty() {
                return Err("database entry missing 'name'".to_string());
            }
            if db.db_type != "clickhouse" && db.db_type != "duckdb" {
                return Err(format!(
                    "database '{}': unsupported type '{}' (v1 supports 'clickhouse' and 'duckdb')",
                    db.name, db.db_type
                ));
            }
        }
        Ok(())
    }

    /// Save the configuration to the YAML file.
    pub fn save(&self) -> Result<(), String> {
        self.validate()?;
        let path = config_path();
        let yaml = serde_yaml::to_string(self).map_err(|e| {
                tracing::error!(target: "command", command = "config.save", "serialization failed: {e}");
                format!("serialization failed: {e}")
            })?;
        std::fs::write(&path, yaml).map_err(|e| {
                tracing::error!(target: "command", command = "config.save", "failed to write config: {e}");
                format!("failed to write config: {e}")
            })?;
        Ok(())
    }

    /// Base URL of the configured OlapAssistServer.
    pub fn server_url(&self) -> &str {
        &self.server.url
    }

    /// Update the server URL (Settings page).
    pub fn set_server_url(&mut self, url: String) {
        self.server.url = url;
    }

    /// Set the HTTP Basic credentials for the server's control plane.
    ///
    /// Separate from the per-database credentials, which authenticate to
    /// ClickHouse. These authenticate the desktop app to `/server/info`,
    /// `/schema/*` - and without them a secured control plane answers 401 and the
    /// dashboard reports Offline against a perfectly healthy server.
    pub fn set_server_credentials(&mut self, username: String, password: String) {
        self.server.credentials.username = username;
        self.server.credentials.password = password;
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

        cfg.set_server_credentials("someone".to_string(), "else".to_string());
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
}
