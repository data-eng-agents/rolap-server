"""Idempotent StarRocks single-node bootstrap: native `rolap_sales` OLAP tables + optional Polaris Iceberg catalog."""
import os
import random
import time
from datetime import timedelta

import pymysql
import requests

import common as c
import salesdata as sd

SR_HOST = os.getenv("STARROCKS_HOST", "starrocks")
SR_HTTP_PORT = int(os.getenv("STARROCKS_HTTP_PORT", "8030"))
SR_MYSQL_PORT = int(os.getenv("STARROCKS_MYSQL_PORT", "9030"))
SR_USER = os.getenv("STARROCKS_USER", "root")
SR_PASSWORD = os.getenv("STARROCKS_PASSWORD", "")
SR_DB = os.getenv("STARROCKS_DB", "rolap_sales")


def wait_starrocks(timeout_s: int = 180) -> None:
    health_url = f"http://{SR_HOST}:{SR_HTTP_PORT}/api/health"
    deadline = time.monotonic() + timeout_s
    last_err = ""
    while time.monotonic() < deadline:
        try:
            r = requests.get(health_url, timeout=3)
            if r.status_code == 200:
                # Verify BE is registered and alive via MySQL port before DDL
                conn = pymysql.connect(
                    host=SR_HOST,
                    port=SR_MYSQL_PORT,
                    user=SR_USER,
                    password=SR_PASSWORD,
                    connect_timeout=3,
                )
                try:
                    with conn.cursor() as cur:
                        cur.execute("SHOW BACKENDS")
                        backends = cur.fetchall()
                        # StarRocks allin1-ubuntu registers FE+BE; wait for at least 1 alive BE
                        if any(len(row) > 9 and str(row[9]).lower() == "true" for row in backends):
                            c.log(f"StarRocks FE + BE ready at {SR_HOST}:{SR_MYSQL_PORT}")
                            return
                finally:
                    conn.close()
        except Exception as exc:
            last_err = str(exc)
        time.sleep(3)
    raise RuntimeError(f"Timed out waiting for StarRocks at {SR_HOST}: {last_err}")


def setup_native_schema() -> None:
    conn = pymysql.connect(
        host=SR_HOST,
        port=SR_MYSQL_PORT,
        user=SR_USER,
        password=SR_PASSWORD,
        autocommit=True,
    )
    try:
        with conn.cursor() as cur:
            cur.execute(f"CREATE DATABASE IF NOT EXISTS {SR_DB}")
            cur.execute(f"USE {SR_DB}")

            cur.execute(
                """
                CREATE TABLE IF NOT EXISTS customers (
                    customer_id BIGINT,
                    first_name VARCHAR(64),
                    last_name VARCHAR(64),
                    email VARCHAR(128),
                    country VARCHAR(64),
                    city VARCHAR(64),
                    segment VARCHAR(32),
                    created_at DATETIME,
                    is_active BOOLEAN,
                    updated_at DATETIME
                )
                PRIMARY KEY (customer_id)
                DISTRIBUTED BY HASH(customer_id) BUCKETS 2
                PROPERTIES ("replication_num" = "1")
                """
            )
            cur.execute(
                """
                CREATE TABLE IF NOT EXISTS products (
                    product_id BIGINT,
                    sku VARCHAR(32),
                    product_name VARCHAR(128),
                    category VARCHAR(64),
                    sub_category VARCHAR(64),
                    unit_price DECIMAL(12, 2),
                    is_active BOOLEAN,
                    updated_at DATETIME
                )
                PRIMARY KEY (product_id)
                DISTRIBUTED BY HASH(product_id) BUCKETS 2
                PROPERTIES ("replication_num" = "1")
                """
            )
            cur.execute(
                """
                CREATE TABLE IF NOT EXISTS orders (
                    order_id BIGINT,
                    line_no INT,
                    order_ts DATETIME,
                    customer_id BIGINT,
                    product_id BIGINT,
                    quantity INT,
                    unit_price DECIMAL(12, 2),
                    discount DECIMAL(4, 2),
                    line_total DECIMAL(14, 2),
                    status VARCHAR(32),
                    channel VARCHAR(32),
                    payment_method VARCHAR(32),
                    ship_country VARCHAR(64),
                    updated_at DATETIME
                )
                DUPLICATE KEY (order_id, line_no)
                DISTRIBUTED BY HASH(order_id) BUCKETS 4
                PROPERTIES ("replication_num" = "1")
                """
            )

            cur.execute("SELECT COUNT(*) FROM orders")
            existing = cur.fetchone()[0]
            if existing == 0:
                now = sd.now_utc()
                prods = [sd.make_product(i, spec, now) for i, spec in enumerate(sd.PRODUCTS, 1)]
                cur.executemany(
                    "INSERT INTO products VALUES (%s,%s,%s,%s,%s,%s,%s,%s)",
                    prods,
                )
                cust = [
                    sd.make_customer(i, now - timedelta(days=random.randint(30, 400)))
                    for i in range(1, 201)
                ]
                cur.executemany(
                    "INSERT INTO customers VALUES (%s,%s,%s,%s,%s,%s,%s,%s,%s,%s)",
                    cust,
                )
                customers = [(r[0], r[4]) for r in cust]
                products = [(i, float(spec[4])) for i, spec in enumerate(sd.PRODUCTS, 1)]
                lines = []
                for oid in range(1, 501):
                    ts = now - timedelta(seconds=random.randint(3600, 90 * 86400))
                    lines += sd.make_order(oid, ts, customers, products)
                cur.executemany(
                    "INSERT INTO orders VALUES (%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s)",
                    lines,
                )
                c.log(f"StarRocks '{SR_DB}' seeded ({len(lines)} order lines)")
            else:
                c.log(f"StarRocks '{SR_DB}' already contains {existing} order lines")

            # Also register Polaris Iceberg REST external catalog for cross-checks
            cur.execute("SHOW CATALOGS")
            cats = {row[0] for row in cur.fetchall()}
            if "polaris_iceberg" not in cats:
                cur.execute(
                    f"""
                    CREATE EXTERNAL CATALOG polaris_iceberg
                    PROPERTIES (
                        "type" = "iceberg",
                        "iceberg.catalog.type" = "rest",
                        "iceberg.catalog.uri" = "{c.POLARIS_URL}/api/catalog",
                        "iceberg.catalog.warehouse" = "{c.CATALOG}",
                        "iceberg.catalog.oauth2-server-uri" = "{c.POLARIS_URL}/api/catalog/v1/oauth/tokens",
                        "iceberg.catalog.credential" = "{c.POLARIS_CLIENT_ID}:{c.POLARIS_CLIENT_SECRET}",
                        "iceberg.catalog.scope" = "{c.POLARIS_SCOPE}",
                        "aws.s3.endpoint" = "{c.S3_ENDPOINT}",
                        "aws.s3.region" = "{c.S3_REGION}",
                        "aws.s3.access_key" = "{c.S3_KEY}",
                        "aws.s3.secret_key" = "{c.S3_SECRET}",
                        "aws.s3.enable_path_style_access" = "true"
                    )
                    """
                )
                c.log("StarRocks external catalog 'polaris_iceberg' created")
    finally:
        conn.close()


if __name__ == "__main__":
    wait_starrocks()
    setup_native_schema()
