//! Shared query pipeline (Phase 3 Step 3.5).
//!
//! Single `run_mdx` function used by the server route, the CLI, and tests:
//! parse → resolve(role) → lower → compile → execute → cellset → MDDataSet.
//! See `PLAN.md` Step 3.5.
//!
//! The canonical implementation lives in `rolap_xmla::execute::run_mdx`;
//! this module re-exports it and adds the server-specific state construction
//! (schema loading + connector wiring).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rolap_connector::{
    ClickHouseConnector, DatabaseConnector, DorisConnector, DuckDBConnector, StarRocksConnector,
};
use rolap_semantic::{DatasourceConfig, DatasourceKind, SemanticModel};

pub use rolap_xmla::routes::AppState;

use crate::config::{CatalogFileEntry, DatasourceFileEntry, Settings};

/// Load the semantic model from a schema file path (env `ROLAP_SCHEMA`,
/// default `schemas/examples/sales_cube.yaml`).
pub fn load_model() -> anyhow::Result<SemanticModel> {
    load_model_from(&rolap_xmla::routes::default_schema_path())
}

/// Load a semantic model from an explicit path.
pub fn load_model_from(path: &Path) -> anyhow::Result<SemanticModel> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| anyhow::anyhow!("cannot read schema {}: {e}", path.display()))?;
    let model = SemanticModel::load_str(&text, &path.display().to_string())
        .map_err(|e| anyhow::anyhow!("schema {} failed validation: {e}", path.display()))?;
    Ok(model)
}

/// Build the ClickHouse connector from env (endpoint, credentials, database).
pub fn clickhouse_connector() -> anyhow::Result<ClickHouseConnector> {
    let endpoint =
        std::env::var("ROLAP_CLICKHOUSE_ENDPOINT").unwrap_or_else(|_| "localhost:9000".to_string());
    let user = std::env::var("ROLAP_CLICKHOUSE_USER").unwrap_or_else(|_| "rolap".to_string());
    let password =
        std::env::var("ROLAP_CLICKHOUSE_PASSWORD").unwrap_or_else(|_| "rolap".to_string());
    let database =
        std::env::var("ROLAP_CLICKHOUSE_DATABASE").unwrap_or_else(|_| "foodmart".to_string());
    ClickHouseConnector::connect(&endpoint, &user, &password, &database)
        .map_err(|e| anyhow::anyhow!("clickhouse connector: {e}"))
}

/// Instantiate a concrete [`DatabaseConnector`] for a [`DatasourceKind`].
pub fn build_connector_for(
    kind: DatasourceKind,
    endpoint: &str,
    username: &str,
    password: &str,
    database: &str,
    options: &BTreeMap<String, String>,
) -> anyhow::Result<Arc<dyn DatabaseConnector + Send + Sync>> {
    match kind {
        DatasourceKind::ClickHouse => Ok(Arc::new(
            ClickHouseConnector::connect(endpoint, username, password, database)
                .map_err(|e| anyhow::anyhow!("clickhouse connector: {e}"))?,
        )),
        DatasourceKind::Doris => Ok(Arc::new(
            DorisConnector::connect(endpoint, username, password, database)
                .map_err(|e| anyhow::anyhow!("doris connector: {e}"))?,
        )),
        DatasourceKind::StarRocks => Ok(Arc::new(
            StarRocksConnector::connect(endpoint, username, password, database)
                .map_err(|e| anyhow::anyhow!("starrocks connector: {e}"))?,
        )),
        DatasourceKind::IcebergRest => {
            let cfg = rolap_connector::duckdb::build_iceberg_rest_config(
                endpoint,
                database,
                username,
                password,
                options,
                |k| std::env::var(k).ok(),
            )
            .map_err(|e| anyhow::anyhow!("iceberg_rest connector: {e}"))?;
            let duckdb_path = options
                .get("duckdb_path")
                .map(String::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(":memory:");
            Ok(Arc::new(
                DuckDBConnector::connect_with_config(
                    duckdb_path,
                    username,
                    password,
                    database,
                    cfg,
                )
                .map_err(|e| anyhow::anyhow!("iceberg_rest duckdb connector: {e}"))?,
            ))
        }
        DatasourceKind::DuckDB
        | DatasourceKind::Delta
        | DatasourceKind::ParquetS3
        | DatasourceKind::DuckLake => Ok(Arc::new(
            DuckDBConnector::connect(endpoint, username, password, database)
                .map_err(|e| anyhow::anyhow!("duckdb connector: {e}"))?,
        )),
    }
}

fn resolve_secret_ref(password_ref: Option<&str>) -> String {
    let Some(raw) = password_ref.map(str::trim).filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let var_name = raw.strip_prefix("env:").unwrap_or(raw).trim();
    std::env::var(var_name).unwrap_or_default()
}

fn primary_connector_for(
    backend: &str,
    primary_ds_name: String,
) -> anyhow::Result<(DatasourceConfig, Arc<dyn DatabaseConnector + Send + Sync>)> {
    let normalized = backend.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "" | "clickhouse" => {
            let endpoint = std::env::var("ROLAP_CLICKHOUSE_ENDPOINT")
                .unwrap_or_else(|_| "localhost:9000".to_string());
            let username =
                std::env::var("ROLAP_CLICKHOUSE_USER").unwrap_or_else(|_| "rolap".to_string());
            let password =
                std::env::var("ROLAP_CLICKHOUSE_PASSWORD").unwrap_or_else(|_| "rolap".to_string());
            let database = std::env::var("ROLAP_CLICKHOUSE_DATABASE")
                .unwrap_or_else(|_| "foodmart".to_string());
            let conn = ClickHouseConnector::connect(&endpoint, &username, &password, &database)
                .map_err(|e| anyhow::anyhow!("clickhouse connector: {e}"))?;
            let cfg = DatasourceConfig {
                name: primary_ds_name,
                kind: DatasourceKind::ClickHouse,
                endpoint,
                database,
                username,
                password_ref: Some("env:ROLAP_CLICKHOUSE_PASSWORD".to_string()),
                options: BTreeMap::new(),
            };
            Ok((cfg, Arc::new(conn)))
        }
        "doris" => {
            let endpoint = std::env::var("ROLAP_DORIS_ENDPOINT")
                .unwrap_or_else(|_| "http://127.0.0.1:8030".to_string());
            let username =
                std::env::var("ROLAP_DORIS_USER").unwrap_or_else(|_| "root".to_string());
            let password = std::env::var("ROLAP_DORIS_PASSWORD").unwrap_or_default();
            let database =
                std::env::var("ROLAP_DORIS_DATABASE").unwrap_or_else(|_| "foodmart".to_string());
            let conn = DorisConnector::connect(&endpoint, &username, &password, &database)
                .map_err(|e| anyhow::anyhow!("doris connector: {e}"))?;
            let cfg = DatasourceConfig {
                name: primary_ds_name,
                kind: DatasourceKind::Doris,
                endpoint,
                database,
                username,
                password_ref: std::env::var("ROLAP_DORIS_PASSWORD")
                    .ok()
                    .filter(|p| !p.is_empty())
                    .map(|_| "env:ROLAP_DORIS_PASSWORD".to_string()),
                options: BTreeMap::new(),
            };
            Ok((cfg, Arc::new(conn)))
        }
        "starrocks" => {
            let endpoint = std::env::var("ROLAP_STARROCKS_ENDPOINT")
                .unwrap_or_else(|_| "http://127.0.0.1:8030".to_string());
            let username =
                std::env::var("ROLAP_STARROCKS_USER").unwrap_or_else(|_| "root".to_string());
            let password = std::env::var("ROLAP_STARROCKS_PASSWORD").unwrap_or_default();
            let database = std::env::var("ROLAP_STARROCKS_DATABASE")
                .unwrap_or_else(|_| "foodmart".to_string());
            let conn = StarRocksConnector::connect(&endpoint, &username, &password, &database)
                .map_err(|e| anyhow::anyhow!("starrocks connector: {e}"))?;
            let cfg = DatasourceConfig {
                name: primary_ds_name,
                kind: DatasourceKind::StarRocks,
                endpoint,
                database,
                username,
                password_ref: std::env::var("ROLAP_STARROCKS_PASSWORD")
                    .ok()
                    .filter(|p| !p.is_empty())
                    .map(|_| "env:ROLAP_STARROCKS_PASSWORD".to_string()),
                options: BTreeMap::new(),
            };
            Ok((cfg, Arc::new(conn)))
        }
        "duckdb" => {
            let endpoint = std::env::var("ROLAP_DUCKDB_PATH")
                .or_else(|_| std::env::var("ROLAP_DUCKDB_SAMPLE"))
                .unwrap_or_else(|_| ":memory:".to_string());
            let conn = DuckDBConnector::connect(&endpoint, "", "", "")
                .map_err(|e| anyhow::anyhow!("duckdb connector: {e}"))?;
            let cfg = DatasourceConfig {
                name: primary_ds_name,
                kind: DatasourceKind::DuckDB,
                endpoint,
                database: String::new(),
                username: String::new(),
                password_ref: None,
                options: BTreeMap::new(),
            };
            Ok((cfg, Arc::new(conn)))
        }
        "iceberg_rest" | "iceberg-rest" => {
            let endpoint = std::env::var("ROLAP_ICEBERG_REST_ENDPOINT")
                .unwrap_or_else(|_| "http://127.0.0.1:8181/api/catalog".to_string());
            let username =
                std::env::var("ROLAP_ICEBERG_REST_USER").unwrap_or_else(|_| "root".to_string());
            let password = std::env::var("ROLAP_ICEBERG_REST_TOKEN").unwrap_or_default();
            let database = std::env::var("ROLAP_ICEBERG_REST_WAREHOUSE")
                .unwrap_or_else(|_| "rustfs_catalog".to_string());
            let options = BTreeMap::new();
            let conn = build_connector_for(
                DatasourceKind::IcebergRest,
                &endpoint,
                &username,
                &password,
                &database,
                &options,
            )?;
            let cfg = DatasourceConfig {
                name: primary_ds_name,
                kind: DatasourceKind::IcebergRest,
                endpoint,
                database,
                username,
                password_ref: std::env::var("ROLAP_ICEBERG_REST_TOKEN")
                    .ok()
                    .filter(|p| !p.is_empty())
                    .map(|_| "env:ROLAP_ICEBERG_REST_TOKEN".to_string()),
                options,
            };
            Ok((cfg, conn))
        }
        other => anyhow::bail!(
            "unsupported backend `{other}` (expected clickhouse, doris, starrocks, duckdb, or iceberg_rest)"
        ),
    }
}

/// Governor limits from the environment (SPEC §1.5 item 18).
///
/// Invalid values fall back to the default and warn rather than failing
/// startup: a typo in a limit must not turn into an unbounded server, and it
/// must not take the endpoint down either. `0` means "no query is admissible",
/// so it is rejected as invalid for both knobs.
pub fn governor_limits() -> rolap_governor::Limits {
    let mut limits = rolap_governor::Limits::default();
    if let Ok(raw) = std::env::var("ROLAP_MAX_EXECUTION_SECS") {
        match raw.parse::<u64>() {
            Ok(secs) if secs > 0 => {
                limits.max_execution_time = std::time::Duration::from_secs(secs)
            }
            _ => tracing::warn!(
                value = %raw,
                "ROLAP_MAX_EXECUTION_SECS must be a positive integer; using the default"
            ),
        }
    }
    if let Ok(raw) = std::env::var("ROLAP_MAX_CROSSJOIN_CARDINALITY") {
        match raw.parse::<u64>() {
            Ok(n) if n > 0 => limits.max_crossjoin_cardinality = n,
            _ => tracing::warn!(
                value = %raw,
                "ROLAP_MAX_CROSSJOIN_CARDINALITY must be a positive integer; using the default"
            ),
        }
    }
    limits
}

/// Build the full AppState for the server.
pub fn app_state() -> anyhow::Result<AppState> {
    app_state_at(&rolap_xmla::routes::default_schema_path())
}

/// Build the full AppState from an explicit schema file.
///
/// A service must use this: its working directory is not the repository, so the
/// relative default path resolves to nothing and the process exits at startup.
pub fn app_state_at(schema: &Path) -> anyhow::Result<AppState> {
    let settings = Settings {
        schema: Some(schema.to_string_lossy().to_string()),
        backend: std::env::var("ROLAP_BACKEND").unwrap_or_else(|_| "clickhouse".to_string()),
        ..Settings::default()
    };
    app_state_from_settings(&settings)
}

/// Build [`AppState`] from resolved [`Settings`] (`rolap.toml` + `ROLAP_*` + CLI),
/// wiring primary + additional datasources, multi-catalog schemas, and DuckDB v2
/// Path B federation when configured.
pub fn app_state_from_settings(settings: &Settings) -> anyhow::Result<AppState> {
    let schema = settings.schema_path();
    let model = load_model_from(&schema)?;
    let primary_ds_name = model
        .cubes()
        .first()
        .map(|c| c.datasource.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| settings.backend.clone());
    let (primary_cfg, primary_conn) = primary_connector_for(&settings.backend, primary_ds_name)?;

    let state = AppState::new(Arc::new(model), primary_conn.clone())
        .with_schema_path(&schema)
        .with_limits(governor_limits())
        .with_tabular_enabled(settings.tabular_enabled)
        .with_trusted_service_principals(settings.trusted_service_principals.clone());
    state.register_datasource(primary_cfg, Some(primary_conn));

    let mut need_federation = state
        .model_snapshot()
        .cubes()
        .iter()
        .any(|c| {
            c.dimensions.iter().any(|d| {
                d.datasource
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|ds| !ds.is_empty() && ds != c.datasource.trim())
            })
        });
    let mut fed_duckdb_cfg = rolap_connector::DuckDbConfig::from_env();
    for ext in ["httpfs", "iceberg"] {
        if !fed_duckdb_cfg
            .extensions
            .iter()
            .any(|e| e.eq_ignore_ascii_case(ext))
        {
            fed_duckdb_cfg.extensions.push(ext.to_string());
        }
    }
    let mut collect_iceberg_preamble = |kind: DatasourceKind,
                                        endpoint: &str,
                                        database: &str,
                                        username: &str,
                                        password: &str,
                                        options: &BTreeMap<String, String>|
     -> anyhow::Result<()> {
        if kind == DatasourceKind::IcebergRest {
            let ice_cfg = rolap_connector::duckdb::build_iceberg_rest_config(
                endpoint,
                database,
                username,
                password,
                options,
                |k| std::env::var(k).ok(),
            )
            .map_err(|e| anyhow::anyhow!("iceberg_rest federation attach: {e}"))?;
            fed_duckdb_cfg.secret_statements.extend(ice_cfg.secret_statements);
            fed_duckdb_cfg.attach_statements.extend(ice_cfg.attach_statements);
        }
        Ok(())
    };

    let mut register_ds_entry = |entry: &DatasourceFileEntry| -> anyhow::Result<()> {
        if entry.kind.is_lakehouse_or_duckdb() {
            need_federation = true;
        }
        let password = resolve_secret_ref(entry.password_ref.as_deref());
        let conn = build_connector_for(
            entry.kind,
            &entry.endpoint,
            &entry.username,
            &password,
            &entry.database,
            &entry.options,
        )?;
        collect_iceberg_preamble(
            entry.kind,
            &entry.endpoint,
            &entry.database,
            &entry.username,
            &password,
            &entry.options,
        )?;
        state.register_datasource(
            DatasourceConfig {
                name: entry.name.clone(),
                kind: entry.kind,
                endpoint: entry.endpoint.clone(),
                database: entry.database.clone(),
                username: entry.username.clone(),
                password_ref: entry.password_ref.clone(),
                options: entry.options.clone(),
            },
            Some(conn),
        );
        Ok(())
    };

    for entry in &settings.datasources {
        register_ds_entry(entry)?;
    }

    if let Ok(raw_ds) = std::env::var("ROLAP_DATASOURCES_JSON") {
        let trimmed = raw_ds.trim();
        if !trimmed.is_empty() {
            let parsed: Vec<DatasourceConfig> = serde_json::from_str(trimmed)
                .map_err(|e| anyhow::anyhow!("invalid ROLAP_DATASOURCES_JSON: {e}"))?;
            for cfg in parsed {
                if cfg.kind.is_lakehouse_or_duckdb() {
                    need_federation = true;
                }
                let password = resolve_secret_ref(cfg.password_ref.as_deref());
                let conn = build_connector_for(
                    cfg.kind,
                    &cfg.endpoint,
                    &cfg.username,
                    &password,
                    &cfg.database,
                    &cfg.options,
                )?;
                collect_iceberg_preamble(
                    cfg.kind,
                    &cfg.endpoint,
                    &cfg.database,
                    &cfg.username,
                    &password,
                    &cfg.options,
                )?;
                state.register_datasource(cfg, Some(conn));
            }
        }
    }

    let mut catalogs_to_load: Vec<CatalogFileEntry> = settings.catalogs.clone();
    if let Ok(raw_cats) = std::env::var("ROLAP_CATALOGS_JSON") {
        let trimmed = raw_cats.trim();
        if !trimmed.is_empty() {
            let parsed: Vec<CatalogFileEntry> = serde_json::from_str(trimmed)
                .map_err(|e| anyhow::anyhow!("invalid ROLAP_CATALOGS_JSON: {e}"))?;
            catalogs_to_load.extend(parsed);
        }
    }

    for cat in catalogs_to_load {
        let cat_path = PathBuf::from(&cat.schema);
        let cat_model = load_model_from(&cat_path)?;
        if cat_model.cubes().iter().any(|c| {
            c.dimensions.iter().any(|d| {
                d.datasource
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|ds| !ds.is_empty() && ds != c.datasource.trim())
            })
        }) {
            need_federation = true;
        }
        state.register_catalog(cat.name, cat_model, Some(cat_path));
    }

    let fed_path = std::env::var("ROLAP_DUCKDB_FEDERATION_PATH")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if need_federation || fed_path.is_some() {
        let endpoint = fed_path.unwrap_or_else(|| ":memory:".to_string());
        let fed_conn = DuckDBConnector::connect_with_config(&endpoint, "", "", "", fed_duckdb_cfg)
            .map_err(|e| anyhow::anyhow!("duckdb federation connector: {e}"))?;
        state.register_connector("duckdb_federated", Arc::new(fed_conn));
    }

    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example_schema() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("schemas")
            .join("examples")
            .join("foodmart_cube.yaml")
    }

    /// The service path, end to end: an absolute schema file loads, and the state
    /// reports *that* file. `AppState::new` assumes the relative default, so
    /// before `with_schema_path` a service answered `/server/info` with a path it
    /// had never read and reloaded through a path that does not exist for it.
    #[test]
    fn app_state_reports_the_schema_file_it_loaded() {
        let path = example_schema();
        assert!(path.is_file(), "missing {}", path.display());
        let state = app_state_at(&path).expect("an absolute schema path loads");
        assert_eq!(state.schema_path(), path.as_path());
        assert_eq!(state.datasource_summaries().len(), 1);
    }

    #[test]
    fn app_state_from_settings_registers_doris_lakehouse_and_extra_catalogs() {
        let path = example_schema();
        let settings = Settings {
            schema: Some(path.to_string_lossy().to_string()),
            backend: "doris".to_string(),
            datasources: vec![
                DatasourceFileEntry {
                    name: "sr_mart".to_string(),
                    kind: DatasourceKind::StarRocks,
                    endpoint: "http://127.0.0.1:8030".to_string(),
                    database: "analytics".to_string(),
                    username: "root".to_string(),
                    password_ref: Some("env:ROLAP_NONEXISTENT_PASS".to_string()),
                    options: BTreeMap::new(),
                },
                DatasourceFileEntry {
                    name: "polaris_lake".to_string(),
                    kind: DatasourceKind::IcebergRest,
                    endpoint: "http://127.0.0.1:8181".to_string(),
                    database: "warehouse".to_string(),
                    username: String::new(),
                    password_ref: None,
                    options: BTreeMap::new(),
                },
            ],
            catalogs: vec![CatalogFileEntry {
                name: "Finance".to_string(),
                schema: path.to_string_lossy().to_string(),
            }],
            ..Settings::default()
        };

        let state = app_state_from_settings(&settings).expect("multi-engine settings load");
        assert_eq!(state.connector().name(), "doris");
        let names = state.catalog_names();
        assert!(names.contains(&"FoodMart".to_string()), "{names:?}");
        assert!(names.contains(&"Finance".to_string()), "{names:?}");

        let summaries = state.datasource_summaries();
        assert!(summaries.iter().any(|d| d.name == "sr_mart" && d.dialect == "starrocks"));
        assert!(summaries
            .iter()
            .any(|d| d.name == "polaris_lake" && d.is_lakehouse && d.dialect == "duckdb"));
    }
}
