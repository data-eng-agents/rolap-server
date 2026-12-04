-- ============================================================================
-- DuckDB v2 — Apache Iceberg REST Catalog Connection & Maintenance Template
-- Target: DuckDB v2 (`httpfs` + `iceberg` extensions)
-- Track: plans/ICEBERG-MAINTENANCE-STARROCKS-PLAN.md (Phase 3 & Phase 4)
--
-- NOTE: Placeholder tokens (`${...}`) are bound server-side from OS keychain or
-- `env:` references by `rolap-connector` (`DuckDbConfig`). Never hardcode raw
-- credentials or tokens inside saved `.sql` files.
-- ============================================================================

-- 1. Session guardrails & Lakehouse extensions (executed once per DuckDbPool worker)
SET memory_limit = '4GB';
SET threads = 4;
-- SET temp_directory = '/var/tmp/rolap-duckdb';
-- SET extension_directory = '/var/lib/rolap/duckdb-extensions';

INSTALL httpfs;
INSTALL iceberg;
LOAD httpfs;
LOAD iceberg;

-- 2. Scoped secrets for Object Store (S3 / MinIO / GCS / R2) + Iceberg REST Auth
CREATE OR REPLACE SECRET iceberg_s3_secret (
    TYPE s3,
    KEY_ID '${ROLAP_S3_ACCESS_KEY_ID}',
    SECRET '${ROLAP_S3_SECRET_ACCESS_KEY}',
    REGION '${ROLAP_S3_REGION}',
    ENDPOINT '${ROLAP_S3_ENDPOINT}',
    URL_STYLE 'path',
    USE_SSL false
);

-- Option A: OAuth2 client credentials (Apache Polaris / Tabular / Lakekeeper)
CREATE OR REPLACE SECRET iceberg_rest_oauth (
    TYPE iceberg,
    CLIENT_ID '${ROLAP_ICEBERG_CLIENT_ID}',
    CLIENT_SECRET '${ROLAP_ICEBERG_CLIENT_SECRET}',
    OAUTH2_SERVER_URI '${ROLAP_ICEBERG_OAUTH2_URI}',
    OAUTH2_SCOPE 'PRINCIPAL_ROLE:ALL'
);

-- Option B: Static Bearer / PAT token (uncomment if not using OAuth2)
-- CREATE OR REPLACE SECRET iceberg_rest_token (
--     TYPE iceberg,
--     TOKEN '${ROLAP_ICEBERG_REST_TOKEN}'
-- );

-- 3. Attach Iceberg REST Catalog namespace(s)
ATTACH '${ROLAP_ICEBERG_WAREHOUSE}' AS iceberg_lake (
    TYPE iceberg,
    ENDPOINT '${ROLAP_ICEBERG_REST_URI}',
    SECRET iceberg_rest_oauth
);

-- Verify catalog visibility (used by `probe_database` and schema discovery):
SHOW ALL TABLES;

-- ============================================================================
-- 4. Read-Only Iceberg Health Diagnostics (Control Plane: GET /lakehouse/iceberg/*)
-- ============================================================================

-- 4a. Snapshot timeline & parent lineage:
SELECT
    snapshot_id,
    sequence_number,
    timestamp_ms,
    manifest_list
FROM iceberg_snapshots(iceberg_lake.analytics.fact_orders)
ORDER BY sequence_number DESC
LIMIT 50;

-- 4b. Data-file vs delete-file health & small-file bloat check:
--     Drives Studio recommendations for compaction (`rewrite_data_files`).
SELECT
    content,
    file_format,
    COUNT(*) AS file_count,
    ROUND(SUM(file_size_in_bytes) / (1024.0 * 1024.0), 2) AS total_mb,
    ROUND(AVG(file_size_in_bytes) / (1024.0 * 1024.0), 2) AS avg_file_mb,
    SUM(record_count) AS total_records
FROM iceberg_metadata(iceberg_lake.analytics.fact_orders)
GROUP BY content, file_format
ORDER BY content;

-- ============================================================================
-- 5. Guarded Maintenance Actions (Control Plane: POST /lakehouse/iceberg/maintenance)
--    Always executed with `dry_run = true` preview first + CentralAuditManager audit.
--    Note: Depending on the REST catalog vendor (Polaris / Lakekeeper / Spark /
--    StarRocks external catalog), `MaintenanceExecutor` dispatches compaction &
--    expiration via DuckDB v2 Iceberg write/maintenance primitives where supported
--    or via the REST catalog's / engine's maintenance API.
-- ============================================================================

-- Preview candidate snapshots older than retention floor (min 24 hours, retain_last >= 5):
SELECT
    snapshot_id,
    timestamp_ms,
    EPOCH_MS(timestamp_ms) AS committed_at
FROM iceberg_snapshots(iceberg_lake.analytics.fact_orders)
WHERE EPOCH_MS(timestamp_ms) < (CURRENT_TIMESTAMP - INTERVAL '24 HOURS')
QUALIFY ROW_NUMBER() OVER (ORDER BY timestamp_ms DESC) > 5;
