//! OLAP IR normalization for snapshots (Phase 2 Step 2.2).
//!
//! Redacts non-deterministic fields (generated IDs, timestamps) before
//! `insta` comparison. See `SPEC.md` §1.6.
