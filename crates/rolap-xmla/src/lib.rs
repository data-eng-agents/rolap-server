//! XMLA/SOAP compatibility layer: axum HTTP endpoint, Discover/Execute handling, session management, result formatting into MDDataSet XML.
//!
//! See `docs/ARCHITECTURE.md` for how this crate fits into the overall
//! system, and `docs/SPEC.md` for the v1 scope this crate is responsible
//! for implementing.

pub mod cellset;
pub mod discover;
pub mod execute;
pub mod mddataset;
pub mod routes;

/// Placeholder error type for this crate. Replace with a proper
/// `thiserror`-derived enum once the real API surface is defined.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Catch-all until crate-specific error variants are designed.
    #[error("not yet implemented: {0}")]
    NotImplemented(&'static str),
}
