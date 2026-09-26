USE foodmart;

-- ── time_by_day ──
INSERT INTO time_by_day VALUES
(1, '1997-01-01', 1997, 'Q1', 1, 1, 1, 'Wednesday', 'January'),
(2, '1997-01-15', 1997, 'Q1', 1, 3, 15, 'Wednesday', 'January'),
(3, '1997-02-10', 1997, 'Q1', 2, 6, 10, 'Monday', 'February'),
(4, '1997-03-20', 1997, 'Q1', 3, 12, 20, 'Thursday', 'March'),
(5, '1997-04-05', 1997, 'Q2', 4, 14, 5, 'Saturday', 'April'),
(6, '1997-05-12', 1997, 'Q2', 5, 20, 12, 'Monday', 'May'),
(7, '1997-06-18', 1997, 'Q2', 6, 25, 18, 'Wednesday', 'June'),
(8, '1997-07-04', 1997, 'Q3', 7, 27, 4, 'Friday', 'July');

-- ── product_class ──
INSERT INTO product_class VALUES
(1, 'Berries', 'Fruit', 'Produce', 'Food'),
(2, 'Bagels', 'Bread', 'Bakery', 'Food'),
(3, 'Shampoo', 'Hair Care', 'Health', 'Non-Consumable'),
(4, 'Televisions', 'Electronics', 'Electrical', 'Non-Consumable'),
(5, 'Coffee', 'Beverages', 'Grocery', 'Drink');

-- ── product ──
INSERT INTO product VALUES
(1, 'Brand A', 'Berries Organic 500g', 1001, 4.99, 0.55, 0.50, 0, 0, 1, 1, 0, 0, 0, 1, 'Berries', 'Fruit', 'Produce', 'Food'),
(2, 'Brand B', 'Bagels Plain 6ct', 1002, 3.49, 0.60, 0.55, 0, 0, 1, 1, 0, 0, 0, 2, 'Bagels', 'Bread', 'Bakery', 'Food'),
(3, 'Brand C', 'Shampoo Herbal 400ml', 1003, 6.99, 0.45, 0.40, 0, 0, 1, 1, 0, 0, 0, 3, 'Shampoo', 'Hair Care', 'Health', 'Non-Consumable'),
(4, 'Brand D', 'TV LED 42inch', 1004, 499.99, 12.0, 10.5, 0, 0, 1, 1, 0, 0, 0, 4, 'Televisions', 'Electronics', 'Electrical', 'Non-Consumable'),
(5, 'Brand E', 'Coffee Ground 1kg', 1005, 12.99, 1.05, 1.00, 0, 0, 1, 1, 0, 0, 0, 5, 'Coffee', 'Beverages', 'Grocery', 'Drink');

-- ── store ──
INSERT INTO store VALUES
(1, 'USA', 'CA', 'Los Angeles', 'Store 1 Los Angeles', 'Supermarket', 1, 'Alice', 0, 0, 0, 0, 0, 0, 0, 0, 0),
(2, 'USA', 'CA', 'San Francisco', 'Store 2 San Francisco', 'Supermarket', 1, 'Bob', 0, 0, 0, 0, 0, 0, 0, 0, 0),
(3, 'USA', 'OR', 'Portland', 'Store 3 Portland', 'Grocery', 2, 'Carol', 0, 0, 0, 0, 0, 0, 0, 0, 0),
(4, 'Mexico', 'MX', 'Mexico City', 'Store 4 Mexico City', 'Supermarket', 3, 'David', 0, 0, 0, 0, 0, 0, 0, 0, 0),
(5, 'Canada', 'ON', 'Toronto', 'Store 5 Toronto', 'Grocery', 4, 'Eve', 0, 0, 0, 0, 0, 0, 0, 0, 0);

-- ── customer ──
INSERT INTO customer VALUES
(1, 'USA', 'CA', 'Los Angeles', 'Doe', 'John', '', '', '', '', '', '', '', '1980-01-01', 'M', '$30K - $50K', 'M', 0, 0, '', '1997-01-01', '', '', '', 0, 'John Doe'),
(2, 'USA', 'CA', 'San Francisco', 'Smith', 'Jane', '', '', '', '', '', '', '', '1985-05-05', 'S', '$50K - $70K', 'F', 0, 0, '', '1997-02-01', '', '', '', 0, 'Jane Smith'),
(3, 'USA', 'OR', 'Portland', 'Brown', 'Bob', '', '', '', '', '', '', '', '1975-03-03', 'M', '$70K - $90K', 'M', 0, 0, '', '1997-03-01', '', '', '', 0, 'Bob Brown'),
(4, 'Mexico', 'MX', 'Mexico City', 'Garcia', 'Maria', '', '', '', '', '', '', '', '1990-07-07', 'S', '$30K - $50K', 'F', 0, 0, '', '1997-04-01', '', '', '', 0, 'Maria Garcia'),
(5, 'Canada', 'ON', 'Toronto', 'Lee', 'Chris', '', '', '', '', '', '', '', '1982-09-09', 'M', '$90K - $110K', 'M', 0, 0, '', '1997-05-01', '', '', '', 0, 'Chris Lee');

-- ── promotion ──
INSERT INTO promotion VALUES
(0, 'No Promotion', 'No Promotion', 'No Media', 0, '1997-01-01', '1997-12-31'),
(1, 'West', 'Spring Sale', 'TV', 1000.00, '1997-03-01', '1997-03-31'),
(2, 'East', 'Summer Sale', 'Radio', 500.00, '1997-06-01', '1997-06-30');

-- ── sales_fact_1997 ──
INSERT INTO sales_fact_1997 VALUES
(1, 1, 1, 0, 1, 14.97, 9.00, 3),
(1, 2, 2, 0, 1, 6.98, 4.00, 2),
(2, 1, 2, 1, 2, 24.95, 15.00, 5),
(3, 3, 3, 0, 3, 13.98, 8.00, 2),
(4, 5, 1, 1, 1, 25.98, 16.00, 2),
(5, 2, 2, 0, 2, 10.47, 6.00, 3),
(5, 4, 3, 2, 3, 499.99, 350.00, 1),
(6, 1, 4, 0, 4, 9.98, 6.00, 2),
(6, 5, 5, 0, 5, 12.99, 8.00, 1),
(7, 3, 1, 0, 1, 20.97, 12.00, 3),
(7, 2, 3, 1, 2, 17.45, 10.00, 5),
(2, 4, 2, 0, 2, 999.98, 700.00, 2);

-- ── sales_fact_1998 ──
INSERT INTO sales_fact_1998 VALUES
(1, 1, 1, 0, 1, 19.96, 12.00, 4),
(5, 2, 2, 0, 2, 13.96, 8.00, 4);

-- ── inventory_fact_1997 ──
INSERT INTO inventory_fact_1997 VALUES
(1, 1, 1, 100, 80, 400.00, 250.00, 3, 'INV-001'),
(2, 2, 2, 200, 150, 600.00, 400.00, 5, 'INV-002'),
(5, 3, 3, 50, 45, 300.00, 180.00, 2, 'INV-003');
