//! Multi-catalog and multi-datasource registry (ADR-0016, ADR-0017, P1).
//!
//! Replaces single-model / single-datasource assumptions with thread-safe
//! registries that map catalog names (`"FoodMart"`, `"Finance"`, ...) to their
//! validated [`SemanticModel`]s and datasource names (`"clickhouse_prod"`,
//! `"doris_olap"`, `"iceberg_lake"`, ...) to typed [`DatasourceConfig`]s.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use super::SemanticModel;

/// Canonical default catalog name preserved for single-model backwards compatibility.
pub const DEFAULT_CATALOG_NAME: &str = "FoodMart";

/// Supported physical storage/compute datasource kinds (ADR-0016).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatasourceKind {
    ClickHouse,
    Doris,
    StarRocks,
    #[serde(rename = "duckdb")]
    DuckDB,
    IcebergRest,
    Delta,
    ParquetS3,
    DuckLake,
}

impl DatasourceKind {
    /// Whether this datasource routes through DuckDB v2 Path B instead of a
    /// standalone native SQL warehouse pushdown (Path A).
    pub fn is_lakehouse_or_duckdb(self) -> bool {
        matches!(
            self,
            Self::DuckDB | Self::IcebergRest | Self::Delta | Self::ParquetS3 | Self::DuckLake
        )
    }

    /// Canonical SQL compiler dialect key (`rolap-sql`).
    pub fn dialect_key(self) -> &'static str {
        match self {
            Self::ClickHouse => "clickhouse",
            Self::Doris => "doris",
            Self::StarRocks => "starrocks",
            Self::DuckDB | Self::IcebergRest | Self::Delta | Self::ParquetS3 | Self::DuckLake => {
                "duckdb"
            }
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClickHouse => "clickhouse",
            Self::Doris => "doris",
            Self::StarRocks => "starrocks",
            Self::DuckDB => "duckdb",
            Self::IcebergRest => "iceberg_rest",
            Self::Delta => "delta",
            Self::ParquetS3 => "parquet_s3",
            Self::DuckLake => "ducklake",
        }
    }
}

/// Configured physical datasource metadata. Credentials stay in OS keychain /
/// env secret references (`password_ref`), never serialized as plaintext secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatasourceConfig {
    pub name: String,
    pub kind: DatasourceKind,
    pub endpoint: String,
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_ref: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, String>,
}

/// Secret-free API view exposed by `GET /datasources`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DatasourceSummary {
    pub name: String,
    pub kind: DatasourceKind,
    pub dialect: &'static str,
    pub endpoint: String,
    pub database: String,
    pub username: String,
    pub has_password_ref: bool,
    pub is_lakehouse: bool,
}

impl From<&DatasourceConfig> for DatasourceSummary {
    fn from(cfg: &DatasourceConfig) -> Self {
        Self {
            name: cfg.name.clone(),
            kind: cfg.kind,
            dialect: cfg.kind.dialect_key(),
            endpoint: cfg.endpoint.clone(),
            database: cfg.database.clone(),
            username: cfg.username.clone(),
            has_password_ref: cfg
                .password_ref
                .as_deref()
                .is_some_and(|r| !r.trim().is_empty()),
            is_lakehouse: cfg.kind.is_lakehouse_or_duckdb(),
        }
    }
}

/// Thread-safe registry of physical datasources keyed by logical name.
#[derive(Debug, Clone, Default)]
pub struct DatasourceRegistry {
    inner: Arc<RwLock<BTreeMap<String, DatasourceConfig>>>,
}

impl DatasourceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, cfg: DatasourceConfig) {
        self.inner
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(cfg.name.clone(), cfg);
    }

    pub fn get(&self, name: &str) -> Option<DatasourceConfig> {
        self.inner
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(name)
            .cloned()
    }

    pub fn remove(&self, name: &str) -> Option<DatasourceConfig> {
        self.inner
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(name)
    }

    pub fn summaries(&self) -> Vec<DatasourceSummary> {
        self.inner
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .map(DatasourceSummary::from)
            .collect()
    }

    pub fn kinds_map(&self) -> BTreeMap<String, DatasourceKind> {
        self.inner
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(k, v)| (k.clone(), v.kind))
            .collect()
    }
}

/// One registered XMLA catalog and its loaded [`SemanticModel`].
#[derive(Debug, Clone)]
pub struct CatalogEntry {
    pub name: String,
    pub model: SemanticModel,
    pub schema_path: Option<PathBuf>,
}

/// Thread-safe multi-catalog registry (ADR-0017).
#[derive(Debug, Clone, Default)]
pub struct CatalogRegistry {
    inner: Arc<RwLock<BTreeMap<String, CatalogEntry>>>,
    primary: Arc<RwLock<String>>,
}

impl CatalogRegistry {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RwLock::new(BTreeMap::new())),
            primary: Arc::new(RwLock::new(DEFAULT_CATALOG_NAME.to_string())),
        }
    }

    /// Build a registry initialized with a single schema model.
    pub fn from_single_model(model: SemanticModel, schema_path: Option<PathBuf>) -> Self {
        let catalog_name = model
            .cubes()
            .first()
            .and_then(|c| c.catalog.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_CATALOG_NAME)
            .to_string();
        let reg = Self::new();
        reg.register_or_replace(catalog_name.clone(), model, schema_path);
        *reg.primary.write().unwrap_or_else(|p| p.into_inner()) = catalog_name;
        reg
    }

    pub fn register_or_replace(
        &self,
        catalog_name: impl Into<String>,
        model: SemanticModel,
        schema_path: Option<PathBuf>,
    ) {
        let name = catalog_name.into();
        self.inner.write().unwrap_or_else(|p| p.into_inner()).insert(
            name.clone(),
            CatalogEntry {
                name,
                model,
                schema_path,
            },
        );
    }

    pub fn set_primary(&self, catalog_name: impl Into<String>) {
        let name = catalog_name.into();
        if !name.trim().is_empty() {
            *self.primary.write().unwrap_or_else(|p| p.into_inner()) = name;
        }
    }

    pub fn primary_name(&self) -> String {
        self.primary
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn catalog_names(&self) -> Vec<String> {
        let guard = self.inner.read().unwrap_or_else(|p| p.into_inner());
        let mut names: Vec<String> = guard.keys().cloned().collect();
        if names.is_empty() {
            names.push(self.primary_name());
        }
        names
    }

    pub fn get(&self, catalog_name: &str) -> Option<CatalogEntry> {
        self.inner
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(catalog_name)
            .cloned()
    }

    pub fn list(&self) -> Vec<CatalogEntry> {
        self.inner
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect()
    }

    pub fn primary_model(&self) -> Option<SemanticModel> {
        let primary = self.primary_name();
        let guard = self.inner.read().unwrap_or_else(|p| p.into_inner());
        guard
            .get(&primary)
            .or_else(|| guard.values().next())
            .map(|e| e.model.clone())
    }

    pub fn remove(&self, catalog_name: &str) -> Option<CatalogEntry> {
        self.inner
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(catalog_name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SemanticModel;

    fn sample_model() -> SemanticModel {
        let text = include_str!("../../../schemas/examples/sales_cube.yaml");
        SemanticModel::load_str(text, "sales_cube.yaml").unwrap()
    }

    #[test]
    fn datasource_registry_classifies_lakehouse_and_redacts_summary() {
        let reg = DatasourceRegistry::new();
        reg.register(DatasourceConfig {
            name: "ch_prod".to_string(),
            kind: DatasourceKind::ClickHouse,
            endpoint: "127.0.0.1:9000".to_string(),
            database: "foodmart".to_string(),
            username: "rolap".to_string(),
            password_ref: Some("keychain:ch_prod".to_string()),
            options: BTreeMap::new(),
        });
        reg.register(DatasourceConfig {
            name: "lake_iceberg".to_string(),
            kind: DatasourceKind::IcebergRest,
            endpoint: "http://polaris:8181".to_string(),
            database: "warehouse".to_string(),
            username: String::new(),
            password_ref: None,
            options: BTreeMap::new(),
        });

        let summaries = reg.summaries();
        assert_eq!(summaries.len(), 2);
        let ch = summaries.iter().find(|s| s.name == "ch_prod").unwrap();
        assert!(!ch.is_lakehouse);
        assert_eq!(ch.dialect, "clickhouse");
        assert!(ch.has_password_ref);

        let lake = summaries.iter().find(|s| s.name == "lake_iceberg").unwrap();
        assert!(lake.is_lakehouse);
        assert_eq!(lake.dialect, "duckdb");
        assert!(!lake.has_password_ref);
    }

    #[test]
    fn catalog_registry_supports_multiple_catalogs_and_default_fallback() {
        let model = sample_model();
        let reg = CatalogRegistry::from_single_model(model.clone(), None);
        assert_eq!(reg.catalog_names(), vec!["FoodMart".to_string()]);
        assert_eq!(reg.primary_name(), "FoodMart");

        reg.register_or_replace("Finance", model, None);
        assert_eq!(
            reg.catalog_names(),
            vec!["Finance".to_string(), "FoodMart".to_string()]
        );
        assert!(reg.get("Finance").is_some());
        assert!(reg.primary_model().is_some());
    }
}
