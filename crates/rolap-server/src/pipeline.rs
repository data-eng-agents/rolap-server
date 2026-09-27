//! Shared query pipeline (Phase 3 Step 3.5).
//!
//! Single `run_mdx` function used by the server route, the CLI, and tests:
//! parse → resolve(role) → lower → compile → execute → cellset → MDDataSet.
//! See `PLAN.md` Step 3.5.
//!
//! The canonical implementation lives in `rolap_xmla::execute::run_mdx`;
//! this module re-exports it and adds the server-specific state construction
//! (schema loading + connector wiring).

use std::sync::Arc;

use rolap_connector::{Capabilities, ClickHouseConnector, DatabaseConnector};
use rolap_semantic::SemanticModel;

pub use rolap_xmla::execute::{run_mdx, ExecuteError, QueryResult};
pub use rolap_xmla::routes::AppState;

/// Load the semantic model from a schema file path (env `ROLAP_SCHEMA`,
/// default `schemas/examples/sales_cube.yaml`).
pub fn load_model() -> anyhow::Result<SemanticModel> {
    let path = std::env::var("ROLAP_SCHEMA")
        .unwrap_or_else(|_| "schemas/examples/sales_cube.yaml".to_string());
    let text = std::fs::read_to_string(&path)
        .map_err(|e| anyhow::anyhow!("cannot read schema {path}: {e}"))?;
    let model = SemanticModel::load_str(&text, &path)
        .map_err(|e| anyhow::anyhow!("schema {path} failed validation: {e}"))?;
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

/// Build the full AppState for the server.
pub fn app_state() -> anyhow::Result<AppState> {
    let model = load_model()?;
    let connector = clickhouse_connector()?;
    Ok(AppState {
        model,
        connector: Arc::new(connector),
    })
}

/// Default ClickHouse capabilities (used by `rolap explain` when no
/// connector is constructed).
pub fn default_capabilities() -> Capabilities {
    Capabilities {
        exact_distinct_count: true,
        materialized_view_rewrite: true,
        approx_aggregations: true,
    }
}
