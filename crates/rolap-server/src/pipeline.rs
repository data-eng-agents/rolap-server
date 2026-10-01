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

use rolap_connector::ClickHouseConnector;
use rolap_semantic::SemanticModel;

pub use rolap_xmla::routes::AppState;

/// Load the semantic model from a schema file path (env `ROLAP_SCHEMA`,
/// default `schemas/examples/sales_cube.yaml`).
pub fn load_model() -> anyhow::Result<SemanticModel> {
    load_model_from(&rolap_xmla::routes::default_schema_path())
}

/// Load a semantic model from an explicit path.
pub fn load_model_from(path: &std::path::Path) -> anyhow::Result<SemanticModel> {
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

/// Build the full AppState for the server.
pub fn app_state() -> anyhow::Result<AppState> {
    let model = load_model()?;
    let connector = clickhouse_connector()?;
    Ok(AppState::new(
        Arc::new(model),
        Arc::new(connector),
    ))
}
