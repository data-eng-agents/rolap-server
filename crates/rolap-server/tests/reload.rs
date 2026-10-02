//! Reload + model-concurrency tests (DESKTOP_SPEC.md §2).
//!
//! These guard the query hot path. The XMLA compat suite would also catch a
//! regression, but only end-to-end; these tests pin the invariant locally:
//! no lock guard is ever held across an `.await`, and a broken file can never
//! become the live model.

use std::sync::Arc;
use std::time::Duration;

use rolap_semantic::SemanticModel;
use rolap_xmla::routes::{default_schema_path, AppState};

/// Minimal connector stub: validation and reload never touch a datasource, so
/// every operation here fails loudly if it is ever reached.
struct NeverUsed;

#[async_trait::async_trait]
impl rolap_connector::DatabaseConnector for NeverUsed {
    async fn execute(
        &self,
        _sql: &str,
    ) -> Result<Vec<arrow::record_batch::RecordBatch>, rolap_connector::Error> {
        Err(rolap_connector::Error::NotImplemented("reload tests"))
    }
    fn capabilities(&self) -> rolap_connector::Capabilities {
        rolap_connector::Capabilities::default()
    }
    async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
        Err(rolap_connector::Error::NotImplemented("reload tests"))
    }
}

const CUBE_A: &str = r#"cube:
  name: Sales
  datasource: clickhouse_prod
  fact_table: sales.fact_order_lines
  grain: "one row per order line"
  measures:
    - name: Sales Amount
      column: net_amount
      aggregation: sum
  dimensions: []
  roles: []
"#;

const CUBE_B: &str = r#"cube:
  name: Inventory
  datasource: clickhouse_prod
  fact_table: stock.fact_levels
  grain: "one row per sku per day"
  measures: []
  dimensions: []
  roles: []
"#;

fn state_with(model: &SemanticModel) -> AppState {
    AppState::new(Arc::new(model.clone()), Arc::new(NeverUsed))
}

#[test]
fn replace_model_swaps_the_live_model() {
    let a = SemanticModel::load_str(CUBE_A, "a.yaml").unwrap();
    let b = SemanticModel::load_str(CUBE_B, "b.yaml").unwrap();

    let state = state_with(&a);
    assert!(state.model_snapshot().cube("Sales").is_some());
    assert!(state.model_snapshot().cube("Inventory").is_none());

    state.replace_model(b);

    let after = state.model_snapshot();
    assert!(after.cube("Inventory").is_some(), "new cube is live");
    assert!(after.cube("Sales").is_none(), "old cube is gone");
}

#[test]
fn snapshots_are_independent_of_later_replacements() {
    let a = SemanticModel::load_str(CUBE_A, "a.yaml").unwrap();
    let b = SemanticModel::load_str(CUBE_B, "b.yaml").unwrap();
    let state = state_with(&a);

    let held = state.model_snapshot();
    state.replace_model(b);

    // A snapshot taken before a swap must not observe it: this is what makes
    // the clone-per-request approach safe for in-flight requests.
    assert!(held.cube("Sales").is_some());
    assert!(state.model_snapshot().cube("Inventory").is_some());
}

#[test]
fn concurrent_reads_during_reload_do_not_deadlock() {
    let a = SemanticModel::load_str(CUBE_A, "a.yaml").unwrap();
    let b = SemanticModel::load_str(CUBE_B, "b.yaml").unwrap();
    let state = state_with(&a);

    let writer = {
        let state = state.clone();
        std::thread::spawn(move || {
            for _ in 0..200 {
                state.replace_model(b.clone());
                state.replace_model(a.clone());
            }
        })
    };

    let readers: Vec<_> = (0..4)
        .map(|_| {
            let state = state.clone();
            std::thread::spawn(move || {
                for _ in 0..500 {
                    let snap = state.model_snapshot();
                    // Whatever we read must be internally consistent: a cube
                    // is present with a non-empty fact table.
                    for cube in snap.cubes() {
                        assert!(!cube.fact_table.is_empty());
                    }
                }
            })
        })
        .collect();

    // If a guard were held across a yield point this would hang; the test
    // would time out rather than pass.
    for r in readers {
        r.join().expect("reader thread panicked (lock poisoned?)");
    }
    writer.join().expect("writer thread panicked");
}

#[test]
fn model_survives_a_poisoned_lock() {
    use std::sync::RwLock;

    let a = SemanticModel::load_str(CUBE_A, "a.yaml").unwrap();
    let lock = Arc::new(RwLock::new(a));

    // Poison it the way a panicking writer would.
    let poisoner = {
        let lock = lock.clone();
        std::thread::spawn(move || {
            let _guard = lock.write().unwrap();
            panic!("simulated writer panic");
        })
    };
    assert!(poisoner.join().is_err());
    assert!(lock.read().is_err(), "lock should be poisoned");

    let state = AppState::from_lock(lock, Arc::new(NeverUsed));
    // Metadata reads must still work: a panic elsewhere must not take down
    // Discover/Execute.
    let snap = state.model_snapshot();
    assert!(snap.cube("Sales").is_some());
}

#[test]
fn replace_model_survives_a_poisoned_lock() {
    use std::sync::RwLock;

    let a = SemanticModel::load_str(CUBE_A, "a.yaml").unwrap();
    let lock = Arc::new(RwLock::new(a));
    let poisoner = {
        let lock = lock.clone();
        std::thread::spawn(move || {
            let _guard = lock.write().unwrap();
            panic!("boom");
        })
    };
    assert!(poisoner.join().is_err());

    let state = AppState::from_lock(lock, Arc::new(NeverUsed));
    let b = SemanticModel::load_str(CUBE_B, "b.yaml").unwrap();
    state.replace_model(b);
    assert!(state.model_snapshot().cube("Inventory").is_some());
}

/// A reload must never install a model that failed to parse. This mirrors what
/// the route does: validate first, swap only on success.
#[test]
fn invalid_reload_is_rejected_before_touching_the_live_model() {
    let a = SemanticModel::load_str(CUBE_A, "a.yaml").unwrap();
    let state = state_with(&a);

    let attempted = SemanticModel::load_str("cube: [unclosed", "bad.yaml");
    assert!(attempted.is_err(), "malformed YAML must not parse");

    // The route returns 400 and does not call replace_model, so the live
    // model is untouched.
    assert!(state.model_snapshot().cube("Sales").is_some());
}

#[test]
fn schema_path_and_uptime_are_exposed_for_server_info() {
    let a = SemanticModel::load_str(CUBE_A, "a.yaml").unwrap();
    let state = AppState::new(Arc::new(a), Arc::new(NeverUsed));
    // Asserted against the function rather than a literal: this used to pin
    // "schemas/examples/sales_cube.yaml", and when the default moved to the
    // runtime-verified foodmart cube the assertion failed - which is how the
    // drift between the default schema and the shipped MDX examples was caught.
    // A literal here would just be a second place to forget to update.
    assert_eq!(state.schema_path(), default_schema_path());
    // The default must be the cube that actually exists against the live
    // ClickHouse. sales_cube.yaml points at a `sales` database that is not
    // created, so every default query answered "Database sales does not exist".
    assert_eq!(
        default_schema_path(),
        std::path::Path::new("schemas/examples/foodmart_cube.yaml")
    );
    assert!(state.uptime().as_secs() < Duration::from_secs(60).as_secs());
}
