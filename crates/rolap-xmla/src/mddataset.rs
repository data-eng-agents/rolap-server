//! MDDataSet XML encoder (Phase 3 Step 3.4).
//!
//! Cellset → strict XMLA `MDDataSet` XML (axes, slicer, cell data with
//! `FmtValue`/`Value` typing), byte-shape compatible where Excel is picky.
//! Golden-tested against eMondrian snapshots. See `PLAN.md` Step 3.4.
