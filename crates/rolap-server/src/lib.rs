//! `rolap-server` library surface.
//!
//! The binary in `main.rs` is a thin composition root; everything worth
//! testing lives here so integration tests can import it. `main.rs` refers to
//! these modules through this crate, not by declaring them again.
//!
//! `config` resolves the four configuration sources, `runtime` is the serving
//! path shared by a console run and a service run, and `service` is the
//! Windows-SCM glue.

pub mod auth;
pub mod config;
pub mod control;
pub mod logs;
pub mod oidc;
pub mod pipeline;
pub mod runtime;
pub mod service;
pub mod validate;
