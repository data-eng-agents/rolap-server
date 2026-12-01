# ADR-0017: Dynamic multi-catalog and multi-datasource registry

**Status:** Proposed
**Date:** 2026-12-01

## Context

Today `rolap-xmla/src/discover.rs` hardcodes `const CATALOG_NAME: &str = "FoodMart"`, and `rolap-server/src/pipeline.rs` loads a single `SemanticModel` and a single `ClickHouseConnector` from `ROLAP_CLICKHOUSE_*` environment variables at startup. Even though cube YAML schemas declare a `datasource:` field, the server ignores it, and `OlapAssist Studio` database edits in `OlapAssist.yaml` never reconfigure the running server.

Keeping static env-var singletons makes it impossible to serve multiple catalogs, route different cubes to ClickHouse vs. Doris vs. Iceberg/DuckDB, or manage connections from the UI without restarting the daemon.

## Decision

Replace the single-catalog/single-connector `AppState` fields with a thread-safe **`CatalogRegistry` and `DatasourceRegistry`** owned by `rolap-server` (`Arc<RwLock<...>>` or atomic snapshot map), persisted in the control-plane store (Turso/Postgres) alongside GitOps YAML directories, and exposed over authenticated `/catalogs/*` and `/datasources/*` control-plane routes.

## Consequences

- `MDSCHEMA_CATALOGS`, `DISCOVER_PROPERTIES`, and all `MDSCHEMA_*` rowsets dynamically enumerate registered catalogs rather than returning a fixed `"FoodMart"` constant; single-catalog deployments keep `"FoodMart"` as the default catalog name for backward compatibility.
- Each cube's `datasource` name resolves to a pooled connector instance (`ClickHouseConnector`, `DorisConnector`, `StarRocksConnector`, `DuckDBConnector`, or Lakehouse catalog), enabling live hot-reload without server restart.
- `rolap-desktop` and `rolap-server` converge on one server-owned datasource truth instead of keeping separate connection definitions in `OlapAssist.yaml` vs. server env vars.
- Requires encrypted/keychain-backed secret handling on the server control plane and explicit capability negotiation (`datasources.manage`, `catalogs.multi`).
