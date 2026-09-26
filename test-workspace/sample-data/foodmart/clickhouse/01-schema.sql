-- FoodMart ClickHouse schema (MergeTree, MDX-validation-ready)

CREATE DATABASE IF NOT EXISTS foodmart;
USE foodmart;

CREATE TABLE IF NOT EXISTS time_by_day (
    time_id Int32,
    the_date Date,
    the_year Int16,
    quarter String,
    month_of_year Int16,
    week_of_year Int32,
    day_of_month Int32,
    the_day String,
    month_name String
) ENGINE = MergeTree ORDER BY time_id;

CREATE TABLE IF NOT EXISTS product_class (
    product_class_id Int32,
    product_subcategory String,
    product_category String,
    product_department String,
    product_family String
) ENGINE = MergeTree ORDER BY product_class_id;

CREATE TABLE IF NOT EXISTS product (
    product_id Int32,
    brand_name String,
    product_name String,
    SKU Int32,
    SRP Decimal(10, 2),
    gross_weight Decimal(10, 2),
    net_weight Decimal(10, 2),
    recyclable_package UInt8 DEFAULT 0,
    low_fat UInt8 DEFAULT 0,
    units_per_case Int16 DEFAULT 1,
    cases_per_pallet Int16 DEFAULT 1,
    shelf_width Decimal(10, 2),
    shelf_height Decimal(10, 2),
    shelf_depth Decimal(10, 2),
    product_class_id Int32,
    product_subcategory String,
    product_category String,
    product_department String,
    product_family String
) ENGINE = MergeTree ORDER BY product_id;

CREATE TABLE IF NOT EXISTS store (
    store_id Int32,
    store_country String,
    store_state String,
    store_city String,
    store_name String,
    store_type String,
    region_id Int32,
    store_manager String,
    store_sqft Int32,
    grocery_sqft Int32,
    frozen_sqft Int32,
    meat_sqft Int32,
    coffee_bar UInt8 DEFAULT 0,
    video_store UInt8 DEFAULT 0,
    salad_bar UInt8 DEFAULT 0,
    prepared_food UInt8 DEFAULT 0,
    florist UInt8 DEFAULT 0
) ENGINE = MergeTree ORDER BY store_id;

CREATE TABLE IF NOT EXISTS customer (
    customer_id Int32,
    country String,
    state_province String,
    city String,
    lname String,
    fname String,
    mi String,
    address1 String,
    address2 String,
    address3 String,
    address4 String,
    phone1 String,
    phone2 String,
    birthdate Date,
    marital_status String,
    yearly_income String,
    gender String,
    total_children Int16 DEFAULT 0,
    num_children_at_home Int16 DEFAULT 0,
    education String,
    date_accnt_opened Date,
    member_card String,
    occupation String,
    houseowner String,
    num_cars_owned Int32 DEFAULT 0,
    fullname String
) ENGINE = MergeTree ORDER BY customer_id;

CREATE TABLE IF NOT EXISTS promotion (
    promotion_id Int32,
    promotion_district String,
    promotion_name String,
    media_type String,
    cost Decimal(12, 2) DEFAULT 0,
    start_date Date,
    end_date Date
) ENGINE = MergeTree ORDER BY promotion_id;

CREATE TABLE IF NOT EXISTS sales_fact_1997 (
    time_id Int32,
    product_id Int32,
    customer_id Int32,
    promotion_id Int32,
    store_id Int32,
    store_sales Decimal(12, 2),
    store_cost Decimal(12, 2),
    unit_sales Decimal(12, 2)
) ENGINE = MergeTree ORDER BY (time_id, store_id, product_id);

CREATE TABLE IF NOT EXISTS sales_fact_1998 (
    time_id Int32,
    product_id Int32,
    customer_id Int32,
    promotion_id Int32,
    store_id Int32,
    store_sales Decimal(12, 2),
    store_cost Decimal(12, 2),
    unit_sales Decimal(12, 2)
) ENGINE = MergeTree ORDER BY (time_id, store_id, product_id);

CREATE TABLE IF NOT EXISTS inventory_fact_1997 (
    time_id Int32,
    product_id Int32,
    store_id Int32,
    units_ordered Int32 DEFAULT 0,
    units_shipped Int32 DEFAULT 0,
    warehouse_sales Decimal(12, 2) DEFAULT 0,
    warehouse_cost Decimal(12, 2) DEFAULT 0,
    supply_time Int16 DEFAULT 0,
    store_invoice String
) ENGINE = MergeTree ORDER BY (time_id, store_id, product_id);
