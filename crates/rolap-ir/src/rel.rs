//! Relational IR types (Phase 3 Step 3.1).
//!
//! The optimized physical plan derived from the OLAP IR — joins,
//! filters, aggregation, sorting — ready for dialect-specific SQL
//! generation by `rolap-sql`. Backend-agnostic: no ClickHouse/DuckDB/
//! Doris names here. See `PLAN.md` Step 3.1 and `SPEC.md` §1.1.
