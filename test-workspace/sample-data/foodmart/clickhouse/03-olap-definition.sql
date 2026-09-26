USE foodmart;

CREATE TABLE IF NOT EXISTS olap_definition (
    cube_name String,
    cube_label String,
    definition String
) ENGINE = MergeTree ORDER BY cube_name;

INSERT INTO olap_definition VALUES
('Sales', 'Sales', '
-- @measure: Unit Sales = sum(f.unit_sales)
-- @measure: Store Sales = sum(f.store_sales)
-- @measure: Store Cost = sum(f.store_cost)
-- @measure: Customer Count = uniqExact(f.customer_id)

-- @dimension: Time
--   @level: Year = t.the_year
--   @level: Quarter = t.quarter
--   @level: Month = t.month_of_year
-- @dimension: Product
--   @level: Product Family = p.product_family
--   @level: Product Department = p.product_department
--   @level: Product Category = p.product_category
--   @level: Product Name = p.product_name
-- @dimension: Store
--   @level: Store Country = s.store_country
--   @level: Store State = s.store_state
--   @level: Store Name = s.store_name
-- @dimension: Customer
--   @level: Country = c.country
--   @level: Name = c.fullname

SELECT
    f.time_id, f.product_id, f.customer_id, f.promotion_id, f.store_id,
    f.unit_sales, f.store_sales, f.store_cost,
    t.the_year, t.quarter, t.month_of_year,
    p.product_family, p.product_department, p.product_category, p.product_name,
    s.store_country, s.store_state, s.store_name,
    c.country, c.fullname
FROM foodmart.sales_fact_1997 f
JOIN foodmart.time_by_day t ON f.time_id = t.time_id
JOIN foodmart.product p ON f.product_id = p.product_id
JOIN foodmart.store s ON f.store_id = s.store_id
JOIN foodmart.customer c ON f.customer_id = c.customer_id
'),
('Inventory', 'Inventory', '
-- @measure: Units Ordered = sum(i.units_ordered)
-- @measure: Units Shipped = sum(i.units_shipped)

-- @dimension: Time
--   @level: Year = t.the_year
--   @level: Month = t.month_of_year
-- @dimension: Product
--   @level: Product Family = p.product_family
--   @level: Product Name = p.product_name
-- @dimension: Store
--   @level: Store Country = s.store_country
--   @level: Store Name = s.store_name

SELECT
    i.time_id, i.product_id, i.store_id,
    i.units_ordered, i.units_shipped,
    t.the_year, t.month_of_year,
    p.product_family, p.product_name,
    s.store_country, s.store_name
FROM foodmart.inventory_fact_1997 i
JOIN foodmart.time_by_day t ON i.time_id = t.time_id
JOIN foodmart.product p ON i.product_id = p.product_id
JOIN foodmart.store s ON i.store_id = s.store_id
');
