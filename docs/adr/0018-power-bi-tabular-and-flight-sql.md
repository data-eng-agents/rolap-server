# ADR-0018: Dual-track Power BI compatibility via Flight SQL DirectQuery and XMLA Tabular/DAX

**Status:** Proposed
**Date:** 2026-12-01

## Context

`docs/ARCHITECTURE.md` distinguishes Level 2 XMLA (SSAS Multidimensional / MDX for Excel PivotTables) from Level 3 XMLA (SSAS Tabular / `TMSCHEMA_*` + `DISCOVER_CSDL_METADATA` + DAX for Power BI). Today `rolap-xmla` covers Level 2 only, leaving Power BI users unable to connect live to ClickHouse, Doris, StarRocks, or Lakehouse cubes.

Implementing full SSAS Tabular (`ms-binxml` + complete DAX grammar) from scratch before shipping any Power BI workflow would repeat the schedule trap ADR-0001/ROADMAP warned against. Conversely, relying solely on custom connectors misses Power BI Service's native XMLA endpoint experience.

## Decision

Support Power BI through **two sequential, non-competing tracks that both compile through `rolap-ir`**:

1. **Track 1 (Fast DirectQuery Path):** Expose a Semantic SQL / **Apache Arrow Flight SQL** endpoint backed by `rolap-semantic` + `rolap-ir` (preserving RLS injection, MV rewrites, and `rolap-governor`), paired with a Power BI Custom Connector (`.mez`/`.pq`) and one-click `.pbids` generation in `OlapAssist Studio`.
2. **Track 2 (Native XMLA Tabular Endpoint):** Add `TMSCHEMA_*` / `DISCOVER_CSDL_METADATA` discovery, optional `ms-binxml` transport encoding, and a targeted `rolap-dax` frontend (`EVALUATE SUMMARIZECOLUMNS`, `CALCULATETABLE`, `TOPN`, `FILTER`, `TREATAS`, `KEEPFILTERS`) lowering into `rolap-ir`.
3. **Enterprise Identity & Cache Isolation Invariant:** Verified caller identity (`user_id`, `role_ids`, `tenant_id`) from Flight SQL bearer/OIDC tokens or XMLA `EffectiveUserName` (honored only from trusted service principals) MUST flow through `rolap-ir` RLS injection and partition L1–L3 cache keys so DirectQuery, XMLA Live, and Studio sessions never leak tenant/role data.

## Consequences

- Both MDX (`rolap-mdx`), DAX (`rolap-dax`), and Flight SQL queries share one semantic model, one RLS boundary (`rolap-ir`), one SQL compiler (`rolap-sql`), one role-isolated cache (`rolap-cache`), and one audit/governor stack.
- Analysts get working Power BI DirectQuery via Track 1 months earlier while Track 2 incrementally delivers native SSAS Live Connection parity using captured Power BI traffic goldens.
- Note: Track 1 expands the data plane beyond XMLA-only HTTP (`ADR-0013`) by adding an optional authenticated Flight SQL listener when enabled.
