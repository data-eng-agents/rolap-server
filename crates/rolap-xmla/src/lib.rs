//! XMLA/SOAP compatibility layer: axum HTTP endpoint, Discover/Execute
//! handling, result formatting into MDDataSet XML.
//!
//! See `docs/ARCHITECTURE.md` for how this crate fits into the overall
//! system, and `docs/SPEC.md` for the v1 scope this crate is responsible
//! for implementing.

pub mod audit;
pub mod binxml;
pub mod cellset;
pub mod discover;
pub mod execute;
pub mod mddataset;
pub mod routes;
pub mod runner;
pub mod sqlheader;

pub use cellset::{materialize, Axis, Cellset, CellsetError, Member};
pub use discover::{rowset, DiscoverError, SUPPORTED};
pub use execute::{
    batches_to_tabular, encode_result, encode_tabular_rowset, run_dax_for_principal,
    run_drillthrough_with_limits, run_mdx, ExecuteError, QueryResult, TabularResult,
};
pub use routes::{router, AppState};
pub use runner::{QueryRequest, QueryRunner, RunnerError, RunnerOutcome};
