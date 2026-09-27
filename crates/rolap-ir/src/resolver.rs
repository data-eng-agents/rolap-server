//! Semantic resolver: MDX AST → OLAP IR (Phase 2 Step 2.2).
//!
//! Resolves against `rolap-semantic`'s `SemanticModel` and injects role
//! security predicates at the OLAP IR root (ADR-0001). See `PLAN.md`
//! Step 2.2 and `SPEC.md` §1.5.
