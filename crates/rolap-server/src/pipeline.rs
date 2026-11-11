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
pub fn app_state_at(schema: &std::path::Path) -> anyhow::Result<AppState> {
    let model = load_model_from(schema)?;
    let connector = clickhouse_connector()?;
    Ok(AppState::new(Arc::new(model), Arc::new(connector))
        .with_schema_path(schema)
        .with_limits(governor_limits()))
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
    }
}
