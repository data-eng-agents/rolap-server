-- FoodMart MySQL schema (minimal, MDX-validation-ready)
CREATE DATABASE IF NOT EXISTS foodmart;
USE foodmart;

CREATE TABLE IF NOT EXISTS time_by_day (
    time_id INT PRIMARY KEY,
    the_date DATE NOT NULL,
    the_year SMALLINT NOT NULL,
    quarter VARCHAR(10) NOT NULL,
    month_of_year SMALLINT NOT NULL,
    week_of_year INT NOT NULL,
    day_of_month INT NOT NULL,
    the_day VARCHAR(30) NOT NULL,
    month_name VARCHAR(30) NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS product_class (
    product_class_id INT PRIMARY KEY,
    product_subcategory VARCHAR(60) NOT NULL,
    product_category VARCHAR(60) NOT NULL,
    product_department VARCHAR(60) NOT NULL,
    product_family VARCHAR(60) NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS product (
    product_id INT PRIMARY KEY,
    brand_name VARCHAR(60) NOT NULL,
    product_name VARCHAR(120) NOT NULL,
    SKU INT NOT NULL,
    SRP DECIMAL(10,2) NOT NULL,
    gross_weight DECIMAL(10,2),
    net_weight DECIMAL(10,2),
    recyclable_package TINYINT DEFAULT 0,
    low_fat TINYINT DEFAULT 0,
    units_per_case SMALLINT DEFAULT 1,
    cases_per_pallet SMALLINT DEFAULT 1,
    shelf_width DECIMAL(10,2),
    shelf_height DECIMAL(10,2),
    shelf_depth DECIMAL(10,2),
    product_class_id INT NOT NULL,
    product_subcategory VARCHAR(60),
    product_category VARCHAR(60),
    product_department VARCHAR(60),
    product_family VARCHAR(60),
    CONSTRAINT fk_product_class FOREIGN KEY (product_class_id) REFERENCES product_class (product_class_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS store (
    store_id INT PRIMARY KEY,
    store_country VARCHAR(60) NOT NULL,
    store_state VARCHAR(60) NOT NULL,
    store_city VARCHAR(60) NOT NULL,
    store_name VARCHAR(120) NOT NULL,
    store_type VARCHAR(60),
    region_id INT,
    store_manager VARCHAR(120),
    store_sqft INT,
    grocery_sqft INT,
    frozen_sqft INT,
    meat_sqft INT,
    coffee_bar TINYINT DEFAULT 0,
    video_store TINYINT DEFAULT 0,
    salad_bar TINYINT DEFAULT 0,
    prepared_food TINYINT DEFAULT 0,
    florist TINYINT DEFAULT 0
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS customer (
    customer_id INT PRIMARY KEY,
    country VARCHAR(60) NOT NULL,
    state_province VARCHAR(60) NOT NULL,
    city VARCHAR(60) NOT NULL,
    lname VARCHAR(60) NOT NULL,
    fname VARCHAR(60) NOT NULL,
    mi VARCHAR(10),
    address1 VARCHAR(120),
    address2 VARCHAR(120),
    address3 VARCHAR(120),
    address4 VARCHAR(120),
    phone1 VARCHAR(60),
    phone2 VARCHAR(60),
    birthdate DATE,
    marital_status VARCHAR(20),
    yearly_income VARCHAR(30),
    gender VARCHAR(10),
    total_children SMALLINT DEFAULT 0,
    num_children_at_home SMALLINT DEFAULT 0,
    education VARCHAR(60),
    date_accnt_opened DATE,
    member_card VARCHAR(30),
    occupation VARCHAR(60),
    houseowner VARCHAR(10),
    num_cars_owned INT DEFAULT 0,
    fullname VARCHAR(130) NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS promotion (
    promotion_id INT PRIMARY KEY,
    promotion_district VARCHAR(120),
    promotion_name VARCHAR(120) NOT NULL,
    media_type VARCHAR(60),
    cost DECIMAL(12,2) DEFAULT 0,
    start_date DATE,
    end_date DATE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS sales_fact_1997 (
    time_id INT NOT NULL,
    product_id INT NOT NULL,
    customer_id INT NOT NULL,
    promotion_id INT NOT NULL,
    store_id INT NOT NULL,
    store_sales DECIMAL(12,2) NOT NULL,
    store_cost DECIMAL(12,2) NOT NULL,
    unit_sales DECIMAL(12,2) NOT NULL,
    KEY idx_sales97_time (time_id),
    KEY idx_sales97_product (product_id),
    KEY idx_sales97_store (store_id),
    KEY idx_sales97_customer (customer_id),
    CONSTRAINT fk_s97_time FOREIGN KEY (time_id) REFERENCES time_by_day (time_id),
    CONSTRAINT fk_s97_product FOREIGN KEY (product_id) REFERENCES product (product_id),
    CONSTRAINT fk_s97_store FOREIGN KEY (store_id) REFERENCES store (store_id),
    CONSTRAINT fk_s97_customer FOREIGN KEY (customer_id) REFERENCES customer (customer_id),
    CONSTRAINT fk_s97_promo FOREIGN KEY (promotion_id) REFERENCES promotion (promotion_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS sales_fact_1998 LIKE sales_fact_1997;

CREATE TABLE IF NOT EXISTS inventory_fact_1997 (
    time_id INT NOT NULL,
    product_id INT NOT NULL,
    store_id INT NOT NULL,
    units_ordered INT NOT NULL DEFAULT 0,
    units_shipped INT NOT NULL DEFAULT 0,
    warehouse_sales DECIMAL(12,2) DEFAULT 0,
    warehouse_cost DECIMAL(12,2) DEFAULT 0,
    supply_time SMALLINT DEFAULT 0,
    store_invoice VARCHAR(30),
    KEY idx_inv97_time (time_id),
    KEY idx_inv97_product (product_id),
    KEY idx_inv97_store (store_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
