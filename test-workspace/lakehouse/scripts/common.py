"""Shared configuration, HTTP/OAuth helpers, and DuckDB v2 Iceberg REST connector."""
import os
import time
from datetime import datetime, timezone

import duckdb
import requests

S3_ENDPOINT = os.getenv("S3_ENDPOINT", "http://rustfs:9000").rstrip("/")
S3_REGION = os.getenv("S3_REGION", os.getenv("AWS_REGION", "us-east-1"))
S3_KEY = os.getenv("RUSTFS_ACCESS_KEY", "rolap_dev_ak")
S3_SECRET = os.getenv("RUSTFS_SECRET_KEY", "rolap_dev_sk")
BUCKET = os.getenv("WAREHOUSE_BUCKET", "warehouse")

POLARIS_URL = os.getenv("POLARIS_URL", "http://polaris:8181").rstrip("/")
POLARIS_HEALTH = os.getenv("POLARIS_HEALTH", "http://polaris:8182/q/health")
POLARIS_CLIENT_ID = os.getenv("POLARIS_CLIENT_ID", "root")
POLARIS_CLIENT_SECRET = os.getenv("POLARIS_ROOT_SECRET", "polaris_dev_secret")
POLARIS_SCOPE = os.getenv("POLARIS_SCOPE", "PRINCIPAL_ROLE:ALL")

CATALOG = os.getenv("CATALOG_NAME", "rustfs_catalog")
SCHEMA = os.getenv("ICEBERG_SCHEMA", "sales")
FORMAT_VERSION = int(os.getenv("ICEBERG_FORMAT_VERSION", "3"))
VENDED = os.getenv("USE_VENDED_CREDS", "true").lower() in ("1", "true", "yes")

T_CUSTOMERS = f"lake.{SCHEMA}.customers"
T_PRODUCTS = f"lake.{SCHEMA}.products"
T_ORDERS = f"lake.{SCHEMA}.orders"


def log(msg: str) -> None:
    ts = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    print(f"[{ts}] {msg}", flush=True)


def wait_http(url: str, name: str, timeout_s: int = 120) -> None:
    deadline = time.monotonic() + timeout_s
    last_err = ""
    while time.monotonic() < deadline:
        try:
            r = requests.get(url, timeout=3)
            # S3 root returns 400/403 without SigV4; Polaris health returns 200.
            if r.status_code < 500:
                log(f"{name} reachable at {url} (HTTP {r.status_code})")
                return
            last_err = f"HTTP {r.status_code}"
        except requests.RequestException as exc:
            last_err = str(exc)
        time.sleep(2)
    raise RuntimeError(f"Timed out waiting for {name} at {url}: {last_err}")


def polaris_token() -> str:
    r = requests.post(
        f"{POLARIS_URL}/api/catalog/v1/oauth/tokens",
        data={
            "grant_type": "client_credentials",
            "client_id": POLARIS_CLIENT_ID,
            "client_secret": POLARIS_CLIENT_SECRET,
            "scope": POLARIS_SCOPE,
        },
        headers={"Content-Type": "application/x-www-form-urlencoded"},
        timeout=10,
    )
    r.raise_for_status()
    return r.json()["access_token"]


def _sql_quote(val: str) -> str:
    return "'" + val.replace("'", "''") + "'"


def connect() -> duckdb.DuckDBPyConnection:
    con = duckdb.connect(":memory:")
    con.execute("INSTALL httpfs; LOAD httpfs;")
    con.execute("INSTALL iceberg; LOAD iceberg;")

    endpoint_host = S3_ENDPOINT.replace("https://", "").replace("http://", "")
    use_ssl = "true" if S3_ENDPOINT.startswith("https://") else "false"
    if not VENDED:
        con.execute(
            f"""
            CREATE OR REPLACE SECRET s3_lake_secret (
                TYPE s3,
                PROVIDER config,
                KEY_ID {_sql_quote(S3_KEY)},
                SECRET {_sql_quote(S3_SECRET)},
                REGION {_sql_quote(S3_REGION)},
                ENDPOINT {_sql_quote(endpoint_host)},
                URL_STYLE 'path',
                USE_SSL {use_ssl}
            )
            """
        )

    token = polaris_token()
    con.execute(
        f"""
        CREATE OR REPLACE SECRET polaris_iceberg_secret (
            TYPE iceberg,
            TOKEN {_sql_quote(token)}
        )
        """
    )

    con.execute(
        f"""
        ATTACH {_sql_quote(CATALOG)} AS lake (
            TYPE iceberg,
            URI {_sql_quote(f"{POLARIS_URL}/api/catalog")},
            SECRET polaris_iceberg_secret
        )
        """
    )
    return con


def table_exists(con: duckdb.DuckDBPyConnection, table: str) -> bool:
    parts = table.split(".")
    if len(parts) != 3:
        raise ValueError(f"Expected 3-part table name, got {table!r}")
    cat, sch, tbl = parts
    row = con.execute(
        """
        SELECT count(*)
        FROM information_schema.tables
        WHERE table_catalog = ? AND table_schema = ? AND table_name = ?
        """,
        [cat, sch, tbl],
    ).fetchone()
    return bool(row and row[0] > 0)


def format_version(con: duckdb.DuckDBPyConnection, table: str) -> int:
    meta_loc = con.execute(
        f"SELECT metadata_location FROM iceberg_load_table_response({_sql_quote(table)})"
    ).fetchone()[0]
    row = con.execute(
        f'SELECT "format-version" FROM read_json({_sql_quote(meta_loc)})'
    ).fetchone()
    return int(row[0])


def bulk_insert(con: duckdb.DuckDBPyConnection, table: str, rows: list[tuple]) -> int:
    if not rows:
        return 0
    placeholders = ",".join("?" for _ in rows[0])
    con.executemany(f"INSERT INTO {table} VALUES ({placeholders})", rows)
    return len(rows)


def id_list(ids: list[int]) -> str:
    return ", ".join(str(int(i)) for i in ids)


def run(con: duckdb.DuckDBPyConnection, sql: str) -> int:
    cur = con.execute(sql)
    try:
        rows = cur.fetchall()
        if rows and len(rows[0]) == 1 and isinstance(rows[0][0], int):
            return rows[0][0]
        return len(rows)
    except duckdb.Error:
        return 1
