//! `rolap-server` library surface.
//!
//! The binary in `main.rs` is a thin composition root; everything worth
//! testing lives here so integration tests can import it. `main.rs` refers to
//! these modules through this crate, not by declaring them again.

pub mod auth;
pub mod control;
pub mod logs;
pub mod pipeline;
pub mod validate;
