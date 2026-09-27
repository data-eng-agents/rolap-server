//! Cellset materializer (Phase 3 Step 3.4).
//!
//! Arrow `RecordBatch`es + resolved axes → axis tuples × cell ordinals.
//! `NON EMPTY` omits empty cells exactly as eMondrian emits — ordinal bugs
//! are Excel-compat killers, hence golden-tested. See `PLAN.md` Step 3.4.
