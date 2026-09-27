//! Shared query pipeline (Phase 3 Step 3.5).
//!
//! Single `run_mdx` function used by the server route, the CLI, and tests:
//! parse → resolve(role) → lower → compile → execute → cellset → MDDataSet.
//! See `PLAN.md` Step 3.5.
