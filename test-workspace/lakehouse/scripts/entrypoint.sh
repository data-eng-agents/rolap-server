#!/bin/sh
set -eu

echo "[entrypoint] Bootstrapping RustFS + Apache Polaris catalog..."
python /scripts/01_bootstrap.py

echo "[entrypoint] Setting up Iceberg sales tables via DuckDB v2..."
python /scripts/01_setup_tables.py

if [ "${STARROCKS_BOOTSTRAP:-true}" = "true" ]; then
    echo "[entrypoint] Setting up StarRocks single-node database + Polaris catalog..."
    if ! python /scripts/03_setup_starrocks.py; then
        echo "[entrypoint] WARN: StarRocks bootstrap skipped or failed (non-fatal for DuckDB/Polaris)." >&2
    fi
fi

if [ "${AUTO_SIMULATE:-false}" = "true" ]; then
    echo "[entrypoint] Starting continuous Iceberg snapshot simulation (interval=${SIM_INTERVAL_SECONDS:-30}s)..."
    exec python /scripts/02_simulate.py --interval "${SIM_INTERVAL_SECONDS:-30}"
else
    echo "[entrypoint] Bootstrap complete. Staying alive for interactive DuckDB v2 / simulation."
    echo "[entrypoint] Examples:"
    echo "  docker compose exec duckdb duckdb -no-agent"
    echo "  docker compose exec duckdb python /scripts/02_simulate.py --interval 10 --cycles 5"
    exec sleep infinity
fi
