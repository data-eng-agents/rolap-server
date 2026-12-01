# Multi-Catalog Registry, Cache (L0–L3), & Pooled Connectors — Plan

**Status:** in progress (P0 active)
**ADRs:** [`ADR-0017`](../docs/adr/0017-multi-catalog-datasource-registry.md), [`ADR-0016`](../docs/adr/0016-duckdb-hybrid-lakehouse-federation.md)
**Scope:** `crates/rolap-cache`, `crates/rolap-semantic`, `crates/rolap-connector`, `crates/rolap-xmla`, `crates/rolap-server`.
**Companions:** [`MULTI-CATALOG-CACHE-POOLING-SPEC.md`](MULTI-CATALOG-CACHE-POOLING-SPEC.md).

---

## 1. Problem

1. `crates/rolap-cache/src/lib.rs` is a 20-line stub (`struct Cache`, `get() -> None`), forcing every Excel metadata discover and repeated pivot slice to re-parse XML/MDX, re-compile SQL, and re-hit ClickHouse/DuckDB.
2. `crates/rolap-xmla/src/routes.rs` hardcodes `CATALOG_NAME = "FoodMart"` and `AppState` holds a single `SemanticModel` and single `Arc<dyn DatabaseConnector>`. Users cannot host multiple cubes/catalogs or assign cubes to different ClickHouse/Doris/DuckDB datasources.
3. `ClickHouseConnector` creates a fresh client connection per query rather than pooling/reusing clients, and `DuckDBConnector` serializes all queries behind a global `static DUCKDB_LOCK: Mutex<()>`, capping concurrency to 1.

## 2. Principle

> Cache aggressively by semantic key with explicit invalidation on mutation; pool every backend connection; resolve catalogs and datasources dynamically at runtime.

## 3. Phases

### P0 — Active L0–L3 Cache, ClickHouse Client Reuse, & Dynamic Catalog Helpers (`[~]`)
- **Phase A (`rolap-cache`):**
  - Implement `CacheConfig`, `CacheStats` / `CacheStatsSnapshot`, `CachedQueryResult`, and `CacheManager` backed by `moka::sync::Cache` (using existing `moka = "0.12"` dependency):
    - **L0**: schema/catalog metadata cache
    - **L1**: dimension member lists keyed by `(catalog, cube, hierarchy, level, role)`
    - **L2**: compiled `(RelPlan / SQL)` cache keyed by `(catalog, cube, mdx_hash, role, backend)`
    - **L3**: byte-weighted result batch cache with per-entry TTL and byte weigher
  - Implement surgical `invalidate_catalog(&str)`, `invalidate_cube(&str, &str)`, and `clear_all()`.
  - Expose `GET /cache/stats` and `POST /cache/invalidate` on `rolap-server` control plane (`cache.manage` capability) and auto-invalidate on `/schema/reload`.
- **Phase B (`rolap-connector`):**
  - Add thread-safe client reuse/pool wrapper on `ClickHouseConnector` (reconnect-on-broken-pipe) so steady-state PivotTable bursts reuse connections rather than re-handshaking TCP/TLS per cellset request.
  - Design DuckDB connection pool / per-query interrupt slot preparation (`duckdb::Connection::interrupt_handle()`).
- **Phase C (`rolap-xmla` foundation):**
  - Replace hardcoded `"FoodMart"` reads in `discover.rs` / `routes.rs` with dynamic catalog resolution over `AppState` model name(s) defaulting cleanly to `"FoodMart"` for existing single-model configs so golden Excel tests remain green.

### P1 — Full `CatalogRegistry` & `DatasourceRegistry` + Removing `DUCKDB_LOCK` (`[~]`)
- Introduce `CatalogRegistry` + `DatasourceRegistry` in `rolap-semantic` / `rolap-server` reading multi-catalog `rolap.toml` + `schemas/*.yaml` (`[x]` code written).
- Route XMLA `Catalog` property (`<Catalog>...</Catalog>`) and `DBSCHEMA_CATALOGS` / `MDSCHEMA_CATALOGS` dynamically across N catalogs and per-cube datasource targets (`[x]` code written).
- Replace global `DUCKDB_LOCK` in `crates/rolap-connector/src/duckdb.rs` with concurrent `DuckDbPool` worker threads per `(path, driver, DuckDbConfig)` (`[x]` code written).
- Add control-plane `GET /datasources` and `GET /catalogs` endpoints with secret-free summaries (`[x]` code written; live connection test & UI mutations in P2).

## 4. Risks and mitigations

| Risk | Mitigation |
|---|---|
| Cache leaks RLS-restricted rows across roles | Role/security signature is mandatory in L1, L2, and L3 cache keys |
| Pooled ClickHouse client goes stale after idle timeout | Detect transport error and evict/reconnect cleanly on first retry |
| Breaking single-model golden tests when removing `"FoodMart"` literal | Default catalog name remains `"FoodMart"` when `schema.catalog` is omitted |

## 5. Rollback

Disable L1–L3 via `CacheConfig { l3_max_bytes: 0, ... }` or bypass cache lookup in `AppState`; revert client slot on `ClickHouseConnector` to per-call `build_client`.
