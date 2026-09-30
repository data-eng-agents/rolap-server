# ADR-0009: MDDataSet-to-grid parsing lives in the Rust backend

**Status:** Accepted
**Date:** 2026-09-29

## Context

The Query Console needs query results as a flat `{columns, rows}` grid
for the TanStack Table, but the server returns strict MDDataSet XML
(axes, tuples, cell ordinals — the shape Excel is picky about). The parse
could live in either the Vue frontend (DOMParser/regex over the SOAP
response) or the Tauri Rust backend (`quick-xml`, already a workspace
dependency). Frontend parsing keeps all result logic in one language;
backend parsing keeps XML handling in the language that already owns the
MDDataSet encoder.

## Decision

Parse MDDataSet **in the Rust backend** (`crates/rolap-desktop/src/xmla.rs`,
unit-tested): Axis0 tuples become column headers, Axis1 tuples become row
headers, cell ordinals map row-major with Axis0 fastest. The frontend
receives plain JSON and never sees XML.

## Consequences

- **Single XML authority**: the crate that mirrors `rolap-xmla`'s encoder
  shapes (`FmtValue`-only null cells, `xsi:type` numerics) sits next to
  Rust tests that pin those shapes — a frontend regex would silently rot
  when the encoder changes.
- **Frontend stays XML-free**: the grid, CSV export, and history all
  operate on JSON; no DOMParser quirks across WebKit/WebView2.
- **Cost**: result-shaping logic (e.g. future pivot, member-property
  columns) must be added in Rust and re-exposed through a Tauri command
  instead of iterated in the browser devtools. Accepted — the grid shape
  is stable and small.
- **Revisit if**: the desktop ever needs streaming/partial results, where
  a Rust→frontend event stream would replace the current
  request/response command shape anyway.
