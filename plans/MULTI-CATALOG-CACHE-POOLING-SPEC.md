# Multi-Catalog Registry, Cache (L0–L3), & Pooled Connectors — Spec

**Version:** 1.0 (2026-12-01)
**Applies to:** `rolap-cache`, `rolap-semantic`, `rolap-connector`, `rolap-xmla`, `rolap-server`
**Normative companion:** [`MULTI-CATALOG-CACHE-POOLING-PLAN.md`](MULTI-CATALOG-CACHE-POOLING-PLAN.md)
**ADRs:** [`ADR-0016`](../docs/adr/0016-duckdb-hybrid-lakehouse-federation.md), [`ADR-0017`](../docs/adr/0017-multi-catalog-datasource-registry.md)

---

## 1. `rolap-cache` Requirements (P0)

1. `CacheManager::new(CacheConfig)` initializes 4 distinct Moka tiers (`l0_schema`, `l1_members`, `l2_plans`, `l3_results`).
2. `l3_results` enforces `max_capacity(config.l3_max_bytes)` via byte-size weigher so oversized result sets cannot OOM the server.
3. Hit, miss, eviction, and invalidation counters per tier are exposed via `CacheManager::stats() -> CacheStatsSnapshot`.
4. `invalidate_catalog(catalog)` invalidates schema/member/plan/result entries belonging to that catalog without wiping unrelated catalogs.
5. `invalidate_cube(catalog, cube)` invalidates member/plan/result entries for that cube; `clear_all()` flushes all four tiers.
6. Zero-capacity / disabled mode (`enabled: false`) compiles and passes through as miss without storing entries.

## 2. Control Plane Cache & Catalog Integration (P0)

1. `GET /cache/stats` returns JSON snapshot of L0–L3 counts, hits, misses, and configured capacities.
2. `POST /cache/invalidate` optionally accepts `{ "catalog": "...", "cube": "..." }` or clears all caches and emits a `CacheInvalidated` `SystemEvent`.
3. `POST /schema/reload` automatically invalidates L0–L3 for the reloaded catalog/model.
4. `AppState` returns dynamic catalog names (`catalog_names()`), defaulting to `["FoodMart"]` when existing FoodMart fixtures are loaded.

## 3. Connector Pooling & Streaming (P0/P1)

1. **P0:** `ClickHouseConnector` holds a reusable client slot (preserving `Send + Sync + Clone`), avoiding fresh client construction per query while recovering from closed connections.
2. **P1:** `DuckDbConnector` eliminates the process-wide `DUCKDB_LOCK` mutex in favor of per-database pooled connections with interrupt handles for `cancel(request_id)`.
3. **P1:** `CatalogRegistry` & `DatasourceRegistry` resolve multiple catalogs (`Sales`, `Finance`, `Lakehouse`) and route each cube to its configured datasource (`ClickHouse`, `Doris`, `StarRocks`, `DuckDB`).

## 4. Verification Gates

```powershell
scripts/cargo.ps1 test -p rolap-cache
scripts/cargo.ps1 test -p rolap-connector --lib
scripts/cargo.ps1 test -p rolap-xmla --lib
scripts/cargo.ps1 test -p rolap-server --lib
scripts/cargo.ps1 check --workspace --all-targets
```

## 5. Explicit Non-Goals (P0)

1. Distributed Redis/Valkey L3 cache sharing across server replicas (deferred to P2+ HA clustering).
2. Automatic CDC-based cache invalidation from ClickHouse/Iceberg commits (manual reload + short L3 TTL covers v2 initially).
