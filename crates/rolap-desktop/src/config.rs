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

/// Top-level OlapAssist.yaml structure.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct AssistConfig {
    /// Which OlapAssistServer to use (default: local `localhost:8081`).
    #[serde(default)]
    pub server: ServerSettings,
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
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let cfg: AssistConfig =
            serde_yaml::from_str(&text).map_err(|e| format!("invalid OlapAssist.yaml: {e}"))?;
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

    fn validate(&self) -> Result<(), String> {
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
        let yaml = serde_yaml::to_string(self).map_err(|e| format!("serialization failed: {e}"))?;
        std::fs::write(&path, yaml).map_err(|e| format!("failed to write config: {e}"))?;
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
}
