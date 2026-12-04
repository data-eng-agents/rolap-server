"""Create schema `sales` with three Iceberg tables and load initial history."""
import random
from datetime import timedelta

import duckdb

import common as c
import salesdata as sd

DDL = {
    c.T_CUSTOMERS: """
        CREATE TABLE {t} (
            customer_id BIGINT, first_name VARCHAR, last_name VARCHAR, email VARCHAR,
            country VARCHAR, city VARCHAR, segment VARCHAR,
            created_at TIMESTAMP, is_active BOOLEAN, updated_at TIMESTAMP){w}""",
    c.T_PRODUCTS: """
        CREATE TABLE {t} (
            product_id BIGINT, sku VARCHAR, product_name VARCHAR, category VARCHAR,
            sub_category VARCHAR, unit_price DECIMAL(12,2), is_active BOOLEAN,
            updated_at TIMESTAMP){w}""",
    c.T_ORDERS: """
        CREATE TABLE {t} (
            order_id BIGINT, line_no INTEGER, order_ts TIMESTAMP, customer_id BIGINT,
            product_id BIGINT, quantity INTEGER, unit_price DECIMAL(12,2),
            discount DECIMAL(4,2), line_total DECIMAL(14,2), status VARCHAR,
            channel VARCHAR, payment_method VARCHAR, ship_country VARCHAR,
            updated_at TIMESTAMP){w}""",
}

N_CUSTOMERS, N_ORDERS, HISTORY_DAYS = 200, 1500, 90

# V3 tables write deletion vectors (Puffin files) for UPDATE / DELETE / MERGE;
# V2 tables write positional-delete Parquet files.
WITH_CLAUSE = f" WITH ('format-version' = {c.FORMAT_VERSION})"


def main():
    con = c.connect()
    try:
        con.execute(f"CREATE SCHEMA lake.{c.SCHEMA}")
        c.log(f"schema {c.SCHEMA} created")
    except duckdb.Error as e:
        if "exist" not in str(e).lower():
            raise

    for table, ddl in DDL.items():
        if c.table_exists(con, table):
            c.log(f"{table} exists")
        else:
            con.execute(ddl.format(t=table, w=WITH_CLAUSE))
            c.log(f"{table} created as format-version {c.FORMAT_VERSION}")

    # Tables created by an earlier run are V2: upgrade them in place (metadata-only,
    # no data file is rewritten, old positional deletes stay valid; one-way).
    if c.FORMAT_VERSION >= 3:
        for table in DDL:
            current = c.format_version(con, table)
            if current < 3:
                con.execute(f"ALTER TABLE {table} SET ('format-version' = 3)")
                c.log(f"{table} upgraded from format-version {current} to 3")

    if con.execute(f"SELECT count(*) FROM {c.T_ORDERS}").fetchall()[0][0] > 0:
        c.log("tables already contain data, skipping seed")
        return

    now = sd.now_utc()
    c.bulk_insert(
        con,
        c.T_PRODUCTS,
        [sd.make_product(i, spec, now) for i, spec in enumerate(sd.PRODUCTS, 1)],
    )
    cust = [
        sd.make_customer(i, now - timedelta(days=random.randint(30, 400)))
        for i in range(1, N_CUSTOMERS + 1)
    ]
    c.bulk_insert(con, c.T_CUSTOMERS, cust)
    c.log(f"seeded {len(sd.PRODUCTS)} products, {len(cust)} customers")

    customers = [(r[0], r[4]) for r in cust]
    products = [(i, float(spec[4])) for i, spec in enumerate(sd.PRODUCTS, 1)]
    lines = []
    for oid in range(1, N_ORDERS + 1):
        ts = now - timedelta(seconds=random.randint(3600, HISTORY_DAYS * 86400))
        age_days = (now - ts).days
        roll = random.random()
        status = (
            "Cancelled"
            if roll < 0.04
            else "Returned"
            if roll < 0.07
            else "Delivered"
            if age_days > 7
            else random.choice(["Pending", "Shipped", "Delivered"])
        )
        lines += sd.make_order(oid, ts, customers, products, status=status)
    c.bulk_insert(con, c.T_ORDERS, lines)
    c.log(f"seeded {N_ORDERS} orders ({len(lines)} order lines)")


if __name__ == "__main__":
    main()
