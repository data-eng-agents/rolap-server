//! DuckDB SQL dialect rules (Phase 3 Step 3.2).
//!
//! Same `RelNode` in as ClickHouse, standard-SQL equivalents out.
//! Divergence lives here, never in IR forks. See `PLAN.md` Step 3.2 and
//! `SPEC.md` §1.2. CI/test-only backend (ADR-0002).
