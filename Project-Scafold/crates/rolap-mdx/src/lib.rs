//! MDX lexer and parser: tokenizes and parses MDX queries into an AST (logos + chumsky), scoped to the v1 grammar subset defined in docs/SPEC.md.
//!
//! See `docs/ARCHITECTURE.md` for how this crate fits into the overall
//! system, and `docs/SPEC.md` for the v1 scope this crate is responsible
//! for implementing.
//!
//! This crate is currently a scaffold: the public API below is a
//! placeholder establishing the crate boundary, not a working
//! implementation. Fill in per the roadmap phase that owns this crate
//! (see `docs/ROADMAP.md`).

/// Placeholder error type for this crate. Replace with a proper
/// `thiserror`-derived enum once the real API surface is defined.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Catch-all until crate-specific error variants are designed.
    #[error("not yet implemented: {0}")]
    NotImplemented(&\x27static str),
}
