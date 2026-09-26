-- DuckDB Sample Data for XLTable-compatible OLAP Cube
-- Reference: https://xltable-olap.readthedocs.io/en/latest/duckdb_sample.html

CREATE SCHEMA IF NOT EXISTS db;

-- ── db.times: Calendar dimension (2023-01-01 to 2025-12-31) ──
CREATE TABLE db.times AS
SELECT
    d::DATE                            AS day_date,
    strftime(d, '%Y-%m-%d')            AS day_str,
    EXTRACT(YEAR FROM d)::INTEGER      AS year,
    EXTRACT(QUARTER FROM d)::INTEGER   AS quarter,
    EXTRACT(MONTH FROM d)::INTEGER     AS month,
    strftime(d, '%B')                  AS month_name,
    EXTRACT(DAY FROM d)::INTEGER       AS day_of_month,
    dayname(d)                         AS day_name
FROM generate_series(DATE '2023-01-01', DATE '2025-12-31', INTERVAL '1 day') t(d);

-- ── db.regions ───────────────────────────────────────────────
CREATE TABLE db.regions (id INTEGER PRIMARY KEY, name VARCHAR);
INSERT INTO db.regions VALUES (1,'North'),(2,'South'),(3,'East'),(4,'West');

-- ── db.managers ──────────────────────────────────────────────
CREATE TABLE db.managers (id INTEGER PRIMARY KEY, name VARCHAR);
INSERT INTO db.managers VALUES (1,'Alice'),(2,'Bob'),(3,'Carol'),(4,'David'),(5,'Eve');

-- ── db.stores ────────────────────────────────────────────────
CREATE TABLE db.stores (
    store_id  INTEGER PRIMARY KEY,
    store_name VARCHAR,
    region_id INTEGER REFERENCES db.regions(id)
);
INSERT INTO db.stores VALUES
(1,'Store Alpha',1),(2,'Store Beta',1),
(3,'Store Gamma',2),(4,'Store Delta',2),
(5,'Store Epsilon',3),(6,'Store Zeta',3),
(7,'Store Eta',4),(8,'Store Theta',4);

-- ── db.models: Product dimension ─────────────────────────────
CREATE TABLE db.models (id INTEGER PRIMARY KEY, name VARCHAR);
INSERT INTO db.models VALUES
(1,'Alpha'),(2,'Beta'),(3,'Gamma'),(4,'Delta'),
(5,'Epsilon'),(6,'Zeta'),(7,'Eta'),(8,'Theta');

-- ── db.sales: Fact table (3,000 rows) ────────────────────────
CREATE TABLE db.sales (
    sale_id   INTEGER,
    store_id  INTEGER,
    model_id  INTEGER,
    day_str   VARCHAR,
    quantity  INTEGER,
    amount    DECIMAL(12,2)
);

INSERT INTO db.sales
SELECT
    row_number() OVER ()::INTEGER                                   AS sale_id,
    (floor(random() * 8) + 1)::INTEGER                              AS store_id,
    (floor(random() * 8) + 1)::INTEGER                              AS model_id,
    (SELECT day_str FROM db.times ORDER BY random() LIMIT 1)        AS day_str,
    (floor(random() * 20) + 1)::INTEGER                             AS quantity,
    round((random() * 500 + 50)::DECIMAL(12,2), 2)                  AS amount
FROM generate_series(1, 3000);

-- ── db.stock: Inventory snapshot (500 rows) ──────────────────
CREATE TABLE db.stock (
    store_id  INTEGER,
    model_id  INTEGER,
    quantity  INTEGER
);

INSERT INTO db.stock
SELECT
    (floor(random() * 8) + 1)::INTEGER    AS store_id,
    (floor(random() * 8) + 1)::INTEGER    AS model_id,
    (floor(random() * 100) + 10)::INTEGER AS quantity
FROM generate_series(1, 500);

-- ── db.olap_definition: OLAP cube metadata ───────────────────
CREATE TABLE db.olap_definition (
    cube_name  VARCHAR,
    cube_label VARCHAR,
    definition VARCHAR
);

INSERT INTO db.olap_definition (cube_name, cube_label, definition) VALUES
('myOLAPcube', 'myOLAPcube', '
-- @measure: Sales Quantity = sum(s.quantity)
-- @measure: Sales Amount = sum(s.amount)
-- @measure: Stock Quantity = sum(st.quantity)
-- @measure: Average Price = sum(s.amount) / sum(s.quantity)

-- @dimension: Store
--   @level: Store = st.store_name
-- @dimension: Region
--   @level: Region = r.name
-- @dimension: Manager
--   @level: Manager = m.name
-- @dimension: Model
--   @level: Model = mo.name
-- @dimension: Date
--   @level: Year = t.year
--   @level: Quarter = t.quarter
--   @level: Month = t.month
--   @level: Day = t.day_str

SELECT
    s.sale_id,
    s.store_id,
    s.model_id,
    s.day_str,
    s.quantity,
    s.amount,
    st.store_name,
    r.name AS region_name,
    mo.name AS model_name,
    t.year,
    t.quarter,
    t.month
FROM db.sales s
JOIN db.stores st ON s.store_id = st.store_id
JOIN db.regions r ON st.region_id = r.id
JOIN db.models mo ON s.model_id = mo.id
JOIN db.times t ON s.day_str = t.day_str
');

-- ── Verify load ──────────────────────────────────────────────
SELECT 'times'  AS table_name, count(*) FROM db.times
UNION ALL SELECT 'regions', count(*) FROM db.regions
UNION ALL SELECT 'managers', count(*) FROM db.managers
UNION ALL SELECT 'stores', count(*) FROM db.stores
UNION ALL SELECT 'models', count(*) FROM db.models
UNION ALL SELECT 'sales', count(*) FROM db.sales
UNION ALL SELECT 'stock', count(*) FROM db.stock
UNION ALL SELECT 'olap_definition', count(*) FROM db.olap_definition;
