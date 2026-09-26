"""Fetch dev-cluster ClickHouse data and build the base Excel workbook.

Writes README / Sales / Cubes sheets with real Excel Tables and native
types (openpyxl). Pivot + Power Queries are added afterwards by
scripts/refresh-excel.ps1 via Excel COM (COM cell writes are unreliable
in this environment, so all data is written here).
"""
import json
import urllib.parse
import urllib.request
from pathlib import Path

from openpyxl import Workbook
from openpyxl.styles import Font
from openpyxl.worksheet.table import Table, TableStyleInfo

CLICKHOUSE_URL = "http://localhost:8123"
USER = "rolap"
PASSWORD = "rolap"

SALES_SQL = """
SELECT t.the_year AS Year, t.quarter AS Quarter, t.month_of_year AS Month,
       s.store_country AS Country, s.store_name AS Store,
       p.product_family AS Family, p.product_name AS Product,
       f.unit_sales AS Units, f.store_sales AS Sales, f.store_cost AS Cost
FROM foodmart.sales_fact_1997 f
JOIN foodmart.time_by_day t ON f.time_id = t.time_id
JOIN foodmart.store s ON f.store_id = s.store_id
JOIN foodmart.product p ON f.product_id = p.product_id
ORDER BY Year, Quarter, Country, Product
"""

CUBES_SQL = "SELECT cube_name AS Cube, cube_label AS Label FROM foodmart.olap_definition ORDER BY cube_name"

AGG_SQL = """
SELECT sum(f.store_sales) AS Rev, sum(f.unit_sales) AS Units
FROM foodmart.sales_fact_1997 f
"""

OUT_FILE = Path(__file__).resolve().parent.parent / "excel" / "ROLAP_ClickHouse_Test.xlsx"


def ch_query(sql: str) -> list[dict]:
    params = urllib.parse.urlencode(
        {"user": USER, "password": PASSWORD, "query": sql, "default_format": "JSON"}
    )
    with urllib.request.urlopen(f"{CLICKHOUSE_URL}/?{params}") as resp:
        payload = json.load(resp)
    return payload["data"]


def add_table(ws, ref: str, name: str) -> None:
    tab = Table(displayName=name, ref=ref)
    tab.tableStyleInfo = TableStyleInfo(
        name="TableStyleMedium9", showRowStripes=True
    )
    ws.add_table(tab)


def main() -> None:
    sales = ch_query(SALES_SQL)
    cubes = ch_query(CUBES_SQL)
    agg = ch_query(AGG_SQL)[0]
    print(f"sales rows: {len(sales)}, cubes: {len(cubes)}, grand revenue: {agg['Rev']}")

    wb = Workbook()

    readme = wb.active
    readme.title = "README"
    readme["A1"] = "ROLAP ClickHouse test workbook"
    readme["A1"].font = Font(bold=True, size=14)
    lines = [
        "Live test data from the ROLAP dev-cluster ClickHouse (foodmart database).",
        "",
        "Sheets:",
        "  Sales         - flat sales facts (Excel Table SalesRaw; Power Query 'SalesQuery')",
        "  Cubes         - olap_definition cube metadata (Excel Table CubesRaw; Power Query 'CubesQuery')",
        "  Pivot_Revenue - native PivotTable over Sales: Year/Quarter rows x Country columns,",
        "                  Sum of Sales and Sum of Units.",
        "",
        "Refresh: open the workbook, Data > Refresh All.",
        "Requires: docker compose stack up (clickhouse on localhost:8123, user rolap/rolap).",
        "Regenerate: powershell -ExecutionPolicy Bypass -File scripts/refresh-excel.ps1",
        f"Grand revenue: {agg['Rev']}, grand units: {agg['Units']}",
    ]
    for i, line in enumerate(lines, start=3):
        readme.cell(row=i, column=1, value=line)
    readme.column_dimensions["A"].width = 110

    sales_cols = ["Year", "Quarter", "Month", "Country", "Store",
                  "Family", "Product", "Units", "Sales", "Cost"]
    ws = wb.create_sheet("Sales")
    ws.append(sales_cols)
    for row in sales:
        ws.append([row[c] for c in sales_cols])
    # Numeric formats for the measure columns
    for r in range(2, 2 + len(sales)):
        ws.cell(row=r, column=8).number_format = "#,##0"
        ws.cell(row=r, column=9).number_format = "#,##0.00"
        ws.cell(row=r, column=10).number_format = "#,##0.00"
    add_table(ws, f"A1:{chr(64 + len(sales_cols))}{len(sales) + 1}", "SalesRaw")

    cubes_ws = wb.create_sheet("Cubes")
    cubes_ws.append(["Cube", "Label"])
    for row in cubes:
        cubes_ws.append([row["Cube"], row["Label"]])
    add_table(cubes_ws, f"A1:B{len(cubes) + 1}", "CubesRaw")

    OUT_FILE.parent.mkdir(parents=True, exist_ok=True)
    wb.save(OUT_FILE)
    print(f"Saved: {OUT_FILE}")


if __name__ == "__main__":
    main()
