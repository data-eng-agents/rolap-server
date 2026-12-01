# ADR-0020: Visual Cube Designer with bidirectional GitOps YAML synchronization

**Status:** Proposed
**Date:** 2026-12-01

## Context

`OlapAssist Studio` currently treats schema modeling as raw YAML editing in Monaco (`Schema.vue`), while `CubeGraphPanel.vue` (`Xmla.vue`) renders a read-only star graph. Meanwhile `Explorer.vue`, `Filter.vue`, `Index.vue`, `Query.vue`, and `Connections.vue` operate as disconnected silos (e.g., `Explorer` does not launch MDX queries, `FilterBuilder` uses static dummy columns, `Connections` hardcodes `clickhouse` only, and `Query.vue` lacks an `EXPLAIN MDX` visualizer or Pivot Matrix view).

Requiring YAML fluency for every cube, hierarchy, grain, and RLS predicate is a primary adoption blocker for BI engineers and data analysts migrating from SSAS/Power BI/eMondrian.

## Decision

Adopt a **bidirectional Visual Cube & Lakehouse Designer** inside `OlapAssist Studio` where the visual `VueFlow` canvas, catalog table/column introspector, and semantic inspector compile cleanly to/from canonical `rolap-semantic` YAML (`GitOps`-preserving round-trip), and unify `Explorer`, `FilterBuilder`, `Query`, `Logs`, and **Dual-Exposure BI Onboarding** (exporting both Excel `.odc` XMLA Pivot connections and Power BI `.pbids` Flight SQL/Tabular connections from one governed cube) around the active catalog/cube state.

## Consequences

- Analysts can drag tables from ClickHouse, Doris, StarRocks, DuckDB, or Iceberg/Delta catalogs to build star/snowflake models, hierarchies, calculated measures, and RLS rules visually without giving up Git-reviewable YAML.
- `rolap-semantic` schemas must support deterministic serialization and formatting so visual edits produce minimal, clean YAML diffs and preserve comments/ordering where feasible.
- Requires wiring server-side physical catalog introspection (`GET /datasources/{name}/tables`, `/columns`) for every supported connector dialect instead of ClickHouse-only `system.tables`.
