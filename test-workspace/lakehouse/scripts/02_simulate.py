"""Periodically INSERT / UPDATE / DELETE / MERGE sales data on the Iceberg tables.

Usage (inside the container):
    python /scripts/02_simulate.py                    # every 30 s, until Ctrl+C
    python /scripts/02_simulate.py --interval 10 --cycles 20
Every statement that changes data commits one new Iceberg snapshot through Polaris.
"""
import argparse
import os
import random
import time
from datetime import timedelta

import common as c
import salesdata as sd

# Cancelled orders are purged after this many minutes (retention rule = DELETE demo)
RETENTION_MIN = int(os.getenv("CANCELLED_RETENTION_MINUTES", "2"))


def p(chance, first_cycle):
    return first_cycle or random.random() < chance


def cycle(con, n):
    first = n == 1
    now = sd.now_utc()
    out = {}

    # ---- INSERT: new orders every cycle ------------------------------------
    customers = con.execute(
        f"SELECT customer_id, country FROM {c.T_CUSTOMERS} WHERE is_active"
    ).fetchall()
    products = [
        (i, float(pr))
        for i, pr in con.execute(
            f"SELECT product_id, unit_price FROM {c.T_PRODUCTS} WHERE is_active"
        ).fetchall()
    ]
    next_oid = con.execute(
        f"SELECT coalesce(max(order_id), 0) + 1 FROM {c.T_ORDERS}"
    ).fetchall()[0][0]
    lines = []
    for k in range(random.randint(5, 20)):
        lines += sd.make_order(next_oid + k, now, customers, products)
    out["insert_order_lines"] = c.bulk_insert(con, c.T_ORDERS, lines)

    # ---- INSERT: new customers ---------------------------------------------
    if p(0.5, first):
        nid = (
            con.execute(f"SELECT max(customer_id) + 1 FROM {c.T_CUSTOMERS}").fetchall()[0][0]
        )
        out["insert_customers"] = c.bulk_insert(
            con,
            c.T_CUSTOMERS,
            [sd.make_customer(nid + k, now) for k in range(random.randint(1, 3))],
        )

    # ---- UPDATE: order status pipeline Pending -> Shipped -> Delivered -----
    if p(0.8, first):
        for old, new in (("Shipped", "Delivered"), ("Pending", "Shipped")):
            ids = [
                r[0]
                for r in con.execute(
                    f"SELECT DISTINCT order_id FROM {c.T_ORDERS} WHERE status = '{old}' "
                    f"ORDER BY order_id LIMIT 15"
                ).fetchall()
            ]
            if ids:
                out[f"update_{old}_to_{new}"] = c.run(
                    con,
                    f"UPDATE {c.T_ORDERS} SET status = '{new}', updated_at = TIMESTAMP '{now}' "
                    f"WHERE order_id IN ({c.id_list(ids)}) AND status = '{old}'",
                )

    # ---- UPDATE: customers cancel pending orders ---------------------------
    if p(0.4, first):
        ids = [
            r[0]
            for r in con.execute(
                f"SELECT DISTINCT order_id FROM {c.T_ORDERS} WHERE status = 'Pending' "
                f"ORDER BY random() LIMIT {random.randint(1, 3)}"
            ).fetchall()
        ]
        if ids:
            out["update_cancelled"] = c.run(
                con,
                f"UPDATE {c.T_ORDERS} SET status = 'Cancelled', updated_at = TIMESTAMP '{now}' "
                f"WHERE order_id IN ({c.id_list(ids)}) AND status = 'Pending'",
            )

    # ---- UPDATE: price changes ---------------------------------------------
    if p(0.4, first):
        ids = [
            r[0]
            for r in con.execute(
                f"SELECT product_id FROM {c.T_PRODUCTS} WHERE is_active "
                f"ORDER BY random() LIMIT {random.randint(1, 3)}"
            ).fetchall()
        ]
        if ids:
            factor = random.choice([0.95, 0.97, 1.03, 1.05])
            out["update_prices"] = c.run(
                con,
                f"UPDATE {c.T_PRODUCTS} SET unit_price = round(unit_price * {factor}, 2), "
                f"updated_at = TIMESTAMP '{now}' WHERE product_id IN ({c.id_list(ids)})",
            )

    # ---- MERGE: upsert a customer change feed (update existing + insert new) ---
    if p(0.3, first) and len(customers) >= 2:
        picks = random.sample(customers, 2)
        nid = (
            con.execute(f"SELECT max(customer_id) + 1 FROM {c.T_CUSTOMERS}").fetchall()[0][0]
        )
        feed = []
        for cid, _ in picks:
            country, cities = random.choice(sd.LOCATIONS)
            row = con.execute(
                f"SELECT * FROM {c.T_CUSTOMERS} WHERE customer_id = {cid}"
            ).fetchall()[0]
            feed.append(
                (
                    row[0],
                    row[1],
                    row[2],
                    row[3],
                    country,
                    random.choice(cities),
                    random.choice(sd.SEGMENTS),
                    row[7],
                    True,
                    now,
                )
            )
        feed.append(sd.make_customer(nid, now))
        con.execute(
            f"CREATE OR REPLACE TEMP TABLE _feed AS SELECT * FROM {c.T_CUSTOMERS} LIMIT 0"
        )
        con.executemany(f"INSERT INTO _feed VALUES ({','.join('?' * 10)})", feed)
        con.execute(
            f"""
            MERGE INTO {c.T_CUSTOMERS} AS target
            USING (SELECT * FROM _feed) AS upserts
            ON (upserts.customer_id = target.customer_id)
            WHEN MATCHED THEN UPDATE
            WHEN NOT MATCHED THEN INSERT"""
        )
        con.execute("DROP TABLE _feed")
        out["merge_customers"] = len(feed)

    # ---- UPDATE: discontinue a product -------------------------------------
    if p(0.15, first):
        ids = [
            r[0]
            for r in con.execute(
                f"SELECT product_id FROM {c.T_PRODUCTS} WHERE is_active "
                f"ORDER BY random() LIMIT 1"
            ).fetchall()
        ]
        if ids:
            out["update_discontinued"] = c.run(
                con,
                f"UPDATE {c.T_PRODUCTS} SET is_active = false, updated_at = TIMESTAMP '{now}' "
                f"WHERE product_id IN ({c.id_list(ids)})",
            )

    # ---- DELETE: retention purge of old cancelled orders -------------------
    if p(0.7, first):
        cutoff = now - timedelta(minutes=RETENTION_MIN)
        ids = [
            r[0]
            for r in con.execute(
                f"SELECT DISTINCT order_id FROM {c.T_ORDERS} WHERE status = 'Cancelled' "
                f"AND updated_at < TIMESTAMP '{cutoff}'"
            ).fetchall()
        ]
        if ids:
            out["delete_cancelled_orders"] = c.run(
                con, f"DELETE FROM {c.T_ORDERS} WHERE order_id IN ({c.id_list(ids)})"
            )

    # ---- DELETE: discontinued products that no order line references -------
    if p(0.3, first):
        ids = [
            r[0]
            for r in con.execute(
                f"SELECT product_id FROM {c.T_PRODUCTS} WHERE NOT is_active AND product_id NOT IN "
                f"(SELECT DISTINCT product_id FROM {c.T_ORDERS})"
            ).fetchall()
        ]
        if ids:
            out["delete_unused_products"] = c.run(
                con, f"DELETE FROM {c.T_PRODUCTS} WHERE product_id IN ({c.id_list(ids)})"
            )

    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--interval", type=float, default=30, help="seconds between cycles")
    ap.add_argument("--cycles", type=int, default=0, help="0 = run forever")
    args = ap.parse_args()

    con, n = None, 0
    while args.cycles == 0 or n < args.cycles:
        n += 1
        try:
            if con is None:
                con = c.connect()
            c.log(f"cycle {n}: {cycle(con, n)}")
        except Exception as e:
            c.log(f"cycle {n} failed: {type(e).__name__}: {e}")
            con = None
        if args.cycles == 0 or n < args.cycles:
            time.sleep(args.interval)


if __name__ == "__main__":
    main()
