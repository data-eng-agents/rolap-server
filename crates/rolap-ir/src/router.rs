//! Hybrid Path A / Path B Execution Router (ADR-0016, P1).
//!
//! Enforces the core V2 execution split from [`docs/ARCHITECTURE.md`]:
//! - **Path A (`NativePushdown`)**: Single-engine cubes hosted on ClickHouse,
//!   Apache Doris, or StarRocks compile directly to native SQL pushdown without
//!   touching DuckDB.
//! - **Path B (`DuckDbFederation`)**: Cubes backed by DuckDB or open Lakehouse
//!   formats (`iceberg_rest`, `delta`, `parquet_s3`, `ducklake`), OR cubes whose
//!   dimensions span multiple datasources, route to DuckDB v2 federation while
//!   preserving **ADR-0001** security filters already injected in `OlapIr`.

use std::collections::{BTreeMap, BTreeSet};

use rolap_semantic::{Cube, DatasourceKind};
use serde::{Deserialize, Serialize};

/// Execution path chosen for a cube / query plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutionPath {
    /// Homogeneous OLAP warehouse pushdown (ClickHouse / Doris / StarRocks).
    NativePushdown {
        datasource: String,
        dialect: String,
    },
    /// Lakehouse read or cross-source federation executed inside DuckDB v2.
    DuckDbFederation {
        primary_datasource: String,
        federation_target: String,
        remote_sources: Vec<String>,
        lakehouse_sources: Vec<String>,
        reason: String,
    },
}

impl ExecutionPath {
    pub fn is_federated(&self) -> bool {
        matches!(self, Self::DuckDbFederation { .. })
    }

    pub fn dialect(&self) -> &str {
        match self {
            Self::NativePushdown { dialect, .. } => dialect.as_str(),
            Self::DuckDbFederation { .. } => "duckdb",
        }
    }
}

/// Broadcast & pushdown guardrails controlling Path B federation (ADR-0016).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingPolicy {
    pub duckdb_target: String,
    /// Upper row bound on remote dimension broadcasts before failing closed
    /// into `rolap-governor`.
    pub max_federated_dim_rows: u64,
    /// Require all slicer/security filters to push down into source scans
    /// prior to DuckDB federation joins.
    pub require_pushed_filters: bool,
}

impl Default for RoutingPolicy {
    fn default() -> Self {
        Self {
            duckdb_target: "duckdb_federated".to_string(),
            max_federated_dim_rows: 5_000_000,
            require_pushed_filters: true,
        }
    }
}

/// Decide Path A vs. Path B for `cube` given the configured [`DatasourceKind`] map.
pub fn route_cube(
    cube: &Cube,
    datasources: &BTreeMap<String, DatasourceKind>,
    policy: &RoutingPolicy,
) -> ExecutionPath {
    let fact_ds = cube.datasource.trim();
    let fact_kind = datasources.get(fact_ds).copied();

    let mut remote_sources = BTreeSet::new();
    let mut lakehouse_sources = BTreeSet::new();

    if let Some(kind) = fact_kind {
        if kind.is_lakehouse_or_duckdb() {
            lakehouse_sources.insert(fact_ds.to_string());
        } else {
            remote_sources.insert(fact_ds.to_string());
        }
    } else if !fact_ds.is_empty() {
        remote_sources.insert(fact_ds.to_string());
    }

    let mut cross_source = false;
    for dim in &cube.dimensions {
        if let Some(dim_ds) = dim.datasource.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if dim_ds != fact_ds {
                cross_source = true;
            }
            if datasources
                .get(dim_ds)
                .is_some_and(|k| k.is_lakehouse_or_duckdb())
            {
                lakehouse_sources.insert(dim_ds.to_string());
            } else {
                remote_sources.insert(dim_ds.to_string());
            }
        }
    }

    if cross_source {
        return ExecutionPath::DuckDbFederation {
            primary_datasource: fact_ds.to_string(),
            federation_target: policy.duckdb_target.clone(),
            remote_sources: remote_sources.into_iter().collect(),
            lakehouse_sources: lakehouse_sources.into_iter().collect(),
            reason: "cross-source dimensions span multiple physical datasources".to_string(),
        };
    }

    if let Some(kind) = fact_kind {
        if kind.is_lakehouse_or_duckdb() {
            return ExecutionPath::DuckDbFederation {
                primary_datasource: fact_ds.to_string(),
                federation_target: policy.duckdb_target.clone(),
                remote_sources: Vec::new(),
                lakehouse_sources: lakehouse_sources.into_iter().collect(),
                reason: format!("lakehouse/duckdb datasource kind '{}'", kind.as_str()),
            };
        }
        return ExecutionPath::NativePushdown {
            datasource: fact_ds.to_string(),
            dialect: kind.dialect_key().to_string(),
        };
    }

    // Backwards-compatible default when no DatasourceRegistry entry is present:
    // keep homogeneous native pushdown behavior.
    ExecutionPath::NativePushdown {
        datasource: fact_ds.to_string(),
        dialect: infer_dialect_fallback(fact_ds).to_string(),
    }
}

fn infer_dialect_fallback(datasource: &str) -> &'static str {
    let lower = datasource.to_ascii_lowercase();
    if lower.contains("doris") {
        "doris"
    } else if lower.contains("starrocks") {
        "starrocks"
    } else if lower.contains("duckdb") || lower.contains("iceberg") || lower.contains("delta") {
        "duckdb"
    } else {
        "clickhouse"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rolap_semantic::{Dimension, Join, Relationship};

    fn base_cube(datasource: &str, dims: Vec<Dimension>) -> Cube {
        Cube {
            name: "Sales".to_string(),
            catalog: None,
            description: None,
            datasource: datasource.to_string(),
            fact_table: "fact_sales".to_string(),
            grain: "one row per order line".to_string(),
            measures: vec![],
            default_measure: None,
            dimensions: dims,
            roles: vec![],
            final_required: false,
            aggregate_tables: vec![],
        }
    }

    fn dim(name: &str, ds: Option<&str>) -> Dimension {
        Dimension {
            name: name.to_string(),
            table: Some(format!("dim_{name}")),
            datasource: ds.map(str::to_string),
            join: Some(Join {
                fact_column: "id".to_string(),
                dim_column: "id".to_string(),
                relationship: Relationship::ManyToOne,
            }),
            parent_dimension: None,
            bridge: None,
            hierarchies: vec![],
            is_calendar: false,
            py_day_column: None,
        }
    }

    #[test]
    fn homogeneous_warehouse_routes_to_native_pushdown() {
        let mut ds = BTreeMap::new();
        ds.insert("doris_prod".to_string(), DatasourceKind::Doris);
        ds.insert("sr_prod".to_string(), DatasourceKind::StarRocks);
        ds.insert("ch_prod".to_string(), DatasourceKind::ClickHouse);

        let ch_cube = base_cube("ch_prod", vec![dim("Time", None)]);
        assert_eq!(
            route_cube(&ch_cube, &ds, &RoutingPolicy::default()),
            ExecutionPath::NativePushdown {
                datasource: "ch_prod".to_string(),
                dialect: "clickhouse".to_string(),
            }
        );

        let doris_cube = base_cube("doris_prod", vec![dim("Time", Some("doris_prod"))]);
        assert_eq!(
            route_cube(&doris_cube, &ds, &RoutingPolicy::default()),
            ExecutionPath::NativePushdown {
                datasource: "doris_prod".to_string(),
                dialect: "doris".to_string(),
            }
        );

        let sr_cube = base_cube("sr_prod", vec![]);
        assert_eq!(
            route_cube(&sr_cube, &ds, &RoutingPolicy::default()),
            ExecutionPath::NativePushdown {
                datasource: "sr_prod".to_string(),
                dialect: "starrocks".to_string(),
            }
        );
    }

    #[test]
    fn lakehouse_and_cross_source_cubes_route_to_duckdb_federation() {
        let mut ds = BTreeMap::new();
        ds.insert("ch_prod".to_string(), DatasourceKind::ClickHouse);
        ds.insert("polaris_iceberg".to_string(), DatasourceKind::IcebergRest);
        ds.insert("s3_parquet".to_string(), DatasourceKind::ParquetS3);

        let lake_cube = base_cube("polaris_iceberg", vec![dim("Product", None)]);
        let lake_path = route_cube(&lake_cube, &ds, &RoutingPolicy::default());
        assert!(lake_path.is_federated());
        assert_eq!(lake_path.dialect(), "duckdb");

        let cross_cube = base_cube("ch_prod", vec![dim("Customer", Some("s3_parquet"))]);
        let cross_path = route_cube(&cross_cube, &ds, &RoutingPolicy::default());
        assert!(cross_path.is_federated());
        assert_eq!(cross_path.dialect(), "duckdb");
        match cross_path {
            ExecutionPath::DuckDbFederation {
                remote_sources,
                lakehouse_sources,
                ..
            } => {
                assert_eq!(remote_sources, vec!["ch_prod".to_string()]);
                assert_eq!(lakehouse_sources, vec!["s3_parquet".to_string()]);
            }
            _ => panic!("expected federation path"),
        }
    }
}
