# Final Test Suite: eMondrian + ClickHouse + DuckDB + MDX Compatibility

This is the complete, implementation-ready specification. It extends the earlier test suite with **DuckDB as a second OLAP execution target**, giving you two independent backends to validate SQL generation, dialect handling, and Arrow transport against the same MDX corpus.

---

## 1. Directory Structure

```
rolap-test-suite/
├── Cargo.toml
├── docker-compose.test.yml
├── .env
├── docker/
│   ├── emondrian/
│   │   └── Dockerfile
│   ├── clickhouse/
│   │   └── config.d/
│   │       └── listen.xml
│   └── duckdb/
│       └── Dockerfile.duckdb-loader
├── emondrian-config/
│   ├── datasources.xml
│   ├── mondrian.properties
│   └── FoodMart.xml
├── sample-data/
│   ├── foodmart/
│   │   ├── mysql/
│   │   │   ├── 01-schema.sql
│   │   │   └── 02-data.sql
│   │   └── clickhouse/
│   │       ├── 01-schema.sql
│   │       ├── 02-data.sql
│   │       └── 03-olap-definition.sql
│   └── duckdb/
│       └── duckdb_sample.sql
├── tests/
│   ├── common/
│   │   └── mod.rs
│   ├── xmla_compat.rs
│   ├── sql_generation_clickhouse.rs
│   ├── sql_generation_duckdb.rs
│   ├── e2e_pivottable.rs
│   └── mdx/
│       ├── 01-basic/
│       ├── 02-dimensions/
│       ├── 03-filters/
│       ├── 04-functions/
│       ├── 05-calculated-members/
│       ├── 06-subtotals/
│       └── 07-drilldown/
└── .github/
    └── workflows/
        └── test.yml
```

---

## 2. `docker-compose.test.yml`

```yaml
version: "3.8"

services:
  # ── eMondrian reference server (XMLA oracle) ──────────────
  emondrian:
    build:
      context: ./docker/emondrian
      dockerfile: Dockerfile
    ports:
      - "8080:8080"
    environment:
      JDBC_URL: "jdbc:mysql://foodmart-db:3306/foodmart?user=mondrian&password=mondrian"
      JDBC_DRIVER: "com.mysql.cj.jdbc.Driver"
    depends_on:
      foodmart-db:
        condition: service_healthy
    volumes:
      - ./emondrian-config/datasources.xml:/usr/local/tomcat/webapps/emondrian/WEB-INF/datasources.xml:ro
      - ./emondrian-config/mondrian.properties:/usr/local/tomcat/webapps/emondrian/WEB-INF/classes/mondrian.properties:ro
      - ./emondrian-config/FoodMart.xml:/usr/local/tomcat/webapps/emondrian/WEB-INF/queries/FoodMart.xml:ro
    healthcheck:
      test: ["CMD", "curl", "-f", "http://localhost:8080/emondrian/xmla"]
      interval: 10s
      retries: 10
      start_period: 60s

  # ── FoodMart MySQL (source for eMondrian) ─────────────────
  foodmart-db:
    image: docker.arvancloud.ir/mysql:8.0
    environment:
      MYSQL_ROOT_PASSWORD: root
      MYSQL_DATABASE: foodmart
      MYSQL_USER: mondrian
      MYSQL_PASSWORD: mondrian
    ports:
      - "3306:3306"
    volumes:
      - ./sample-data/foodmart/mysql:/docker-entrypoint-initdb.d
    healthcheck:
      test: ["CMD", "mysqladmin", "ping", "-h", "localhost"]
      interval: 5s
      retries: 15

  # ── ClickHouse single server (primary OLAP target) ────────
  clickhouse:
    image: docker.arvancloud.ir/clickhouse:latest
    ports:
      - "8123:8123"   # HTTP
      - "9000:9000"   # Native TCP
    environment:
      CLICKHOUSE_DB: foodmart
      CLICKHOUSE_USER: default
      CLICKHOUSE_PASSWORD: ""
    volumes:
      - ./sample-data/foodmart/clickhouse:/docker-entrypoint-initdb.d
      - ./docker/clickhouse/config.d/listen.xml:/etc/clickhouse-server/config.d/listen.xml:ro
      - clickhouse-data:/var/lib/clickhouse
    healthcheck:
      test: ["CMD", "clickhouse-client", "--query", "SELECT 1"]
      interval: 5s
      retries: 15

  # ── DuckDB loader (build-time sample.duckdb generation) ───
  duckdb-loader:
    build:
      context: ./docker/duckdb
      dockerfile: Dockerfile.duckdb-loader
    volumes:
      - ./sample-data/duckdb:/data
    command: >
      sh -c "
        rm -f /data/sample.duckdb &&
        duckdb /data/sample.duckdb -f /data/duckdb_sample.sql &&
        echo 'DuckDB sample database created.' &&
        ls -la /data/sample.duckdb
      "

volumes:
  clickhouse-data:
```

> **DuckDB has no server process.** The `duckdb-loader` container generates a `sample.duckdb` file that the Rust test process opens directly via ADBC. This is complementary to ClickHouse's network model and exercises your server's ability to abstract over connection topology.

---

## 3. `docker/duckdb/Dockerfile.duckdb-loader`

```dockerfile
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
        curl ca-certificates unzip && \
    rm -rf /var/lib/apt/lists/*

ARG DUCKDB_VERSION=1.5.2
RUN curl -L "https://github.com/duckdb/duckdb/releases/download/v${DUCKDB_VERSION}/duckdb_cli-linux-amd64.zip" \
        -o /tmp/duckdb.zip && \
    unzip /tmp/duckdb.zip -d /usr/local/bin/ && \
    chmod +x /usr/local/bin/duckdb && \
    rm /tmp/duckdb.zip

WORKDIR /data
ENTRYPOINT ["/usr/local/bin/duckdb"]
CMD ["/data/sample.duckdb", "-f", "/data/duckdb_sample.sql"]
```

---

## 4. DuckDB Sample Data (`sample-data/duckdb/duckdb_sample.sql`)

Based on the XLTable DuckDB sample, creating schema `db` with `times`, `regions`, `managers`, `stores`, `models`, `sales`, `stock`, and `olap_definition`.

```sql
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
```

---

## 5. eMondrian Configuration (unchanged)

### 5.1 `docker/emondrian/Dockerfile`

```dockerfile
FROM tomcat:10.1-jdk17

RUN rm -rf /usr/local/tomcat/webapps/*

ADD https://github.com/SergeiSemenkov/eMondrian/releases/latest/download/emondrian.war \
    /usr/local/tomcat/webapps/emondrian.war

EXPOSE 8080
CMD ["catalina.sh", "run"]
```

### 5.2 `emondrian-config/datasources.xml`

```xml
<?xml version="1.0" encoding="UTF-8"?>
<DataSources>
  <DataSource>
    <DataSourceName>FoodMart</DataSourceName>
    <DataSourceDescription>FoodMart sample data warehouse</DataSourceDescription>
    <URL>jdbc:mysql://foodmart-db:3306/foodmart</URL>
    <Info>
      <DataSourceInfo>
        Provider=mondrian;
        Jdbc=jdbc:mysql://foodmart-db:3306/foodmart?user=mondrian&amp;password=mondrian;
        JdbcDrivers=com.mysql.cj.jdbc.Driver;
        Catalog=/WEB-INF/queries/FoodMart.xml
      </DataSourceInfo>
      <ProviderName>Mondrian</ProviderName>
      <ProviderType>MDP</ProviderType>
      <AuthenticationMode>Unauthenticated</AuthenticationMode>
    </Info>
  </DataSource>
</DataSources>
```

### 5.3 `emondrian-config/mondrian.properties`

```properties
mondrian.olap.version=10.0
mondrian.jdbc.driver=com.mysql.cj.jdbc.Driver
mondrian.query.limit=100000
mondrian.result.limit=10000000
mondrian.xmla.enable=true
mondrian.xmla.sessionTimeout=3600
```

### 5.4 `emondrian-config/FoodMart.xml`

The canonical Mondrian FoodMart schema (Sales cube with Time, Product, Store, Customer, Promotion dimensions and Unit Sales, Store Sales, Store Cost, Customer Count measures). Use the schema shown in the earlier version of this specification — it is unchanged.

---

## 6. MySQL Schema and Data

Identical to the earlier specification: `sample-data/foodmart/mysql/01-schema.sql` (tables: `time_by_day`, `product`, `product_class`, `store`, `customer`, `promotion`, `sales_fact_1997`, `sales_fact_1998`, `inventory_fact_1997`) and `02-data.sql` (sample rows sufficient for MDX validation).

---

## 7. ClickHouse Schema and Data

Identical to the earlier specification: `sample-data/foodmart/clickhouse/01-schema.sql` (same tables, ClickHouse types and `MergeTree` engines), `02-data.sql` (sample rows), and `03-olap-definition.sql` (the `olap_definition` table with Sales and Inventory cubes).

---

## 8. Rust Test Harness

### 8.1 `Cargo.toml`

```toml
[package]
name = "rolap-test-suite"
version = "0.1.0"
edition = "2021"

[dependencies]
# Core
tokio = { version = "1", features = ["full"] }
anyhow = "1"
thiserror = "2"

# HTTP / XML
reqwest = { version = "0.12", features = ["json", "rustls-tls"] }
quick-xml = { version = "0.37", features = ["serialize"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"

# Arrow
arrow = { version = "54", features = ["prettyprint"] }
arrow-array = "54"
arrow-schema = "54"

# ClickHouse
clickhouse-arrow = "0.2"

# ADBC (for DuckDB and generic drivers)
adbc_core = "0.21"
adbc_driver_manager = "0.21"

# Testcontainers
testcontainers = "0.24"
testcontainers-modules = { version = "0.11", features = ["clickhouse"] }

# Snapshot testing
insta = { version = "1", features = ["yaml", "redactions"] }

# Logging
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }

[dev-dependencies]
rstest = "0.23"
pretty_assertions = "1"
```

### 8.2 `tests/common/mod.rs`

```rust
use std::path::PathBuf;
use std::time::Duration;
use anyhow::{Context, Result};
use arrow::record_batch::RecordBatch;
use reqwest::Client;
use testcontainers::clients::Cli;
use testcontainers::{Container, RunnableImage};
use testcontainers_modules::clickhouse::ClickHouse;

pub struct TestEnvironment {
    #[allow(dead_code)]
    pub clickhouse: Container<'static, ClickHouse>,
    pub clickhouse_native_port: u16,
    pub clickhouse_http_port: u16,
    pub emondrian_url: String,
    pub duckdb_path: PathBuf,
}

impl TestEnvironment {
    /// Start the full environment.
    /// Preconditions:
    ///   - docker-compose up -d emondrian foodmart-db clickhouse
    ///   - docker-compose run --rm duckdb-loader
    pub async fn start() -> Result<Self> {
        // ── ClickHouse via testcontainers ─────────────────────
        let docker = Cli::default();
        let clickhouse = docker.run(
            RunnableImage::from(ClickHouse::default())
                .with_volume(
                    "./sample-data/foodmart/clickhouse",
                    "/docker-entrypoint-initdb.d",
                ),
        );
        let ch_native = clickhouse.get_host_port_ipv4(9000);
        let ch_http = clickhouse.get_host_port_ipv4(8123);

        // ── DuckDB sample file ────────────────────────────────
        let duckdb_path = PathBuf::from("./sample-data/duckdb/sample.duckdb");
        if !duckdb_path.exists() {
            anyhow::bail!(
                "DuckDB sample.duckdb not found at {}. Run: \
                 docker compose -f docker-compose.test.yml run --rm duckdb-loader",
                duckdb_path.display()
            );
        }

        // ── eMondrian reachability ────────────────────────────
        let emondrian_url = "http://localhost:8080/emondrian/xmla".to_string();
        let client = Client::new();
        client
            .get(&emondrian_url)
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .context(
                "eMondrian not reachable. Run: \
                 docker compose -f docker-compose.test.yml up -d emondrian foodmart-db",
            )?;

        Ok(Self {
            clickhouse,
            clickhouse_native_port: ch_native,
            clickhouse_http_port: ch_http,
            emondrian_url,
            duckdb_path,
        })
    }

    // ── eMondrian XMLA ────────────────────────────────────────

    pub async fn execute_mdx_emondrian(&self, mdx: &str, catalog: &str) -> Result<String> {
        let soap = build_xmla_execute(mdx, catalog);
        let client = Client::new();
        let resp = client
            .post(&self.emondrian_url)
            .header("Content-Type", "text/xml")
            .header(
                "SOAPAction",
                "\"urn:schemas-microsoft-com:xml-analysis:Execute\"",
            )
            .body(soap)
            .send()
            .await?;

        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            anyhow::bail!("XMLA Execute failed ({}): {}", status, &body[..body.len().min(500)]);
        }
        Ok(body)
    }

    pub async fn discover_emondrian(
        &self,
        request_type: &str,
        restrictions: &[(&str, &str)],
    ) -> Result<String> {
        let soap = build_xmla_discover(request_type, restrictions);
        let client = Client::new();
        let resp = client
            .post(&self.emondrian_url)
            .header("Content-Type", "text/xml")
            .header(
                "SOAPAction",
                "\"urn:schemas-microsoft-com:xml-analysis:Discover\"",
            )
            .body(soap)
            .send()
            .await?;
        Ok(resp.text().await?)
    }

    // ── ClickHouse direct SQL ─────────────────────────────────

    pub async fn execute_clickhouse_sql(&self, sql: &str) -> Result<Vec<RecordBatch>> {
        use clickhouse_arrow::{ArrowFormat, Client as ChClient};

        let client = ChClient::default()
            .with_url(format!("tcp://localhost:{}", self.clickhouse_native_port))
            .with_database("foodmart")
            .with_arrow_format(ArrowFormat::default());

        let batches = client.query(sql).fetch_arrow().await?;
        Ok(batches)
    }

    // ── DuckDB via ADBC ───────────────────────────────────────

    pub fn execute_duckdb_sql(&self, sql: &str) -> Result<Vec<RecordBatch>> {
        use adbc_core::driver_manager::ManagedDriver;
        use adbc_core::{Connection, Database, OptionDatabase, OptionValue, Statement};

        let mut driver = ManagedDriver::load_from_name(
            "duckdb",
            None,
            adbc_core::AdbcVersion::default(),
            adbc_core::LOAD_FLAG_DEFAULT,
            None,
        )
        .context(
            "Failed to load DuckDB ADBC driver. Install with: \
             `dbc install duckdb` or place duckdb_adbc.so on the driver path.",
        )?;

        let db = driver
            .new_database_with_opts([(
                OptionDatabase::Uri,
                OptionValue::String(self.duckdb_path.to_string_lossy().to_string()),
            )])
            .context("Failed to open DuckDB database")?;

        let mut conn = db.new_connection().context("Failed to create DuckDB connection")?;
        let mut stmt = conn.new_statement().context("Failed to create statement")?;
        stmt.set_sql_query(sql).context("Failed to set SQL query")?;

        let reader = stmt.execute().context("Failed to execute DuckDB query")?;
        let batches: Vec<RecordBatch> = reader
            .collect::<Result<Vec<_>, _>>()
            .context("Failed to collect Arrow batches")?;

        Ok(batches)
    }
}

// ── SOAP builders ─────────────────────────────────────────────

pub fn build_xmla_execute(mdx: &str, catalog: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">
  <soap:Body>
    <Execute xmlns="urn:schemas-microsoft-com:xml-analysis">
      <Command><Statement>{}</Statement></Command>
      <Properties>
        <PropertyList>
          <Catalog>{}</Catalog>
          <Format>Multidimensional</Format>
          <AxisFormat>TupleFormat</AxisFormat>
        </PropertyList>
      </Properties>
    </Execute>
  </soap:Body>
</soap:Envelope>"#,
        xml_escape(mdx),
        catalog
    )
}

pub fn build_xmla_discover(request_type: &str, restrictions: &[(&str, &str)]) -> String {
    let restrictions_xml: String = restrictions
        .iter()
        .map(|(name, value)| {
            format!(
                "<RestrictionList><{}>{}</{}></RestrictionList>",
                name,
                xml_escape(value),
                name
            )
        })
        .collect();

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">
  <soap:Body>
    <Discover xmlns="urn:schemas-microsoft-com:xml-analysis">
      <RequestType>{}</RequestType>
      <Restrictions>{}</Restrictions>
      <Properties>
        <PropertyList><Format>Tabular</Format></PropertyList>
      </Properties>
    </Discover>
  </soap:Body>
</soap:Envelope>"#,
        request_type, restrictions_xml
    )
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
```

### 8.3 `tests/xmla_compat.rs`

```rust
mod common;
use common::*;
use insta::assert_snapshot;

fn normalize_xmla_response(xml: &str) -> String {
    let mut out = xml.to_string();

    while let Some(start) = out.find("<SessionId>") {
        if let Some(end) = out.find("</SessionId>") {
            out.replace_range(start..end + 12, "<SessionId>REDACTED</SessionId>");
        } else { break; }
    }

    for tag in &["LastUpdated", "LastSchemaUpdate", "CreatedTimestamp"] {
        let open = format!("<{}>", tag);
        let close = format!("</{}>", tag);
        while let Some(start) = out.find(&open) {
            if let Some(end) = out.find(&close) {
                out.replace_range(
                    start..end + close.len(),
                    &format!("<{}>REDACTED</{}>", tag, tag),
                );
            } else { break; }
        }
    }

    out
}

#[tokio::test]
async fn test_discover_cubes() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let response = env.discover_emondrian("MDSCHEMA_CUBES", &[]).await.unwrap();
    assert_snapshot!("emondrian_discover_cubes", normalize_xmla_response(&response));
}

#[tokio::test]
async fn test_discover_measures() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let response = env
        .discover_emondrian("MDSCHEMA_MEASURES", &[("CUBE_NAME", "Sales")])
        .await
        .unwrap();
    assert_snapshot!("emondrian_discover_measures", normalize_xmla_response(&response));
}

#[tokio::test]
async fn test_discover_dimensions() {
    let env = TestEnvironment::start().await.expect("env start failed");
    let response = env
        .discover_emondrian("MDSCHEMA_DIMENSIONS", &[("CUBE_NAME", "Sales")])
        .await
        .unwrap();
    assert_snapshot!("emondrian_discover_dimensions", normalize_xmla_response(&response));
}

macro_rules! mdx_test {
    ($name:ident, $mdx:expr) => {
        #[tokio::test]
        async fn $name() {
            let env = TestEnvironment::start().await.expect("env start failed");
            let response = env
                .execute_mdx_emondrian($mdx, "FoodMart")
                .await
                .expect("MDX execute failed");
            assert_snapshot!(
                concat!("emondrian_", stringify!($name)),
                normalize_xmla_response(&response)
            );
        }
    };
}

mdx_test!(
    basic_measure_on_columns,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     {[Time].[1997].Children} ON ROWS FROM [Sales]"
);

mdx_test!(
    two_measures,
    "SELECT {[Measures].[Unit Sales], [Measures].[Store Sales]} ON COLUMNS, \
     {[Time].[1997].[Q1]} ON ROWS FROM [Sales]"
);

mdx_test!(
    crossjoin_year_product,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     NON EMPTY CrossJoin({[Product].[Product Family].Members}, \
       {[Time].[1997].[Q1], [Time].[1997].[Q2]}) ON ROWS FROM [Sales]"
);

mdx_test!(
    where_filter_usa,
    "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
     {[Time].[1997].Children} ON ROWS FROM [Sales] \
     WHERE [Store].[Store Country].[USA]"
);

mdx_test!(
    topcount_products,
    "SELECT {[Measures].[Store Sales]} ON COLUMNS, \
     TopCount([Product].[Product Name].Members, 10, [Measures].[Store Sales]) \
     ON ROWS FROM [Sales]"
);

mdx_test!(
    calculated_member_profit,
    "WITH MEMBER [Measures].[Profit] AS \
       [Measures].[Store Sales] - [Measures].[Store Cost] \
     SELECT {[Measures].[Store Sales], [Measures].[Store Cost], [Measures].[Profit]} \
     ON COLUMNS, {[Time].[1997].[Q1]} ON ROWS FROM [Sales]"
);
```

### 8.4 `tests/sql_generation_clickhouse.rs`

```rust
mod common;
use common::*;
use arrow::array::{Float64Array, Int16Array, StringArray, UInt64Array};

#[tokio::test]
async fn test_foodmart_loaded() {
    let env = TestEnvironment::start().await.unwrap();
    let batches = env
        .execute_clickhouse_sql("SELECT count(*) FROM foodmart.sales_fact_1997")
        .await
        .unwrap();
    let cnt = batches[0].column(0).as_any().downcast_ref::<UInt64Array>().unwrap();
    assert!(cnt.value(0) > 0, "sales_fact_1997 should have data");
}

#[tokio::test]
async fn test_olap_definition() {
    let env = TestEnvironment::start().await.unwrap();
    let batches = env
        .execute_clickhouse_sql(
            "SELECT cube_name FROM foodmart.olap_definition ORDER BY cube_name",
        )
        .await
        .unwrap();
    let names = batches[0].column(0).as_any().downcast_ref::<StringArray>().unwrap();
    let cubes: Vec<&str> = (0..names.len()).map(|i| names.value(i)).collect();
    assert!(cubes.contains(&"Sales"));
    assert!(cubes.contains(&"Inventory"));
}

#[tokio::test]
async fn test_sales_aggregation_by_year() {
    let env = TestEnvironment::start().await.unwrap();
    let sql = "SELECT t.the_year, sum(f.store_sales) AS revenue \
               FROM foodmart.sales_fact_1997 f \
               JOIN foodmart.time_by_day t ON f.time_id = t.time_id \
               GROUP BY t.the_year ORDER BY t.the_year";
    let batches = env.execute_clickhouse_sql(sql).await.unwrap();
    let batch = &batches[0];
    assert_eq!(batch.num_columns(), 2);
    let years = batch.column(0).as_any().downcast_ref::<Int16Array>().unwrap();
    let revenue = batch.column(1).as_any().downcast_ref::<Float64Array>().unwrap();
    assert!(years.len() > 0);
    assert!(revenue.value(0) > 0.0);
}

#[tokio::test]
async fn test_clickhouse_dialect_capabilities() {
    let env = TestEnvironment::start().await.unwrap();

    // Verify ClickHouse-specific functions available for MDX compilation
    let sql = "SELECT uniqExact(customer_id) AS distinct_customers, \
                      sum(store_sales) AS revenue \
               FROM foodmart.sales_fact_1997";
    let batches = env.execute_clickhouse_sql(sql).await.unwrap();
    assert_eq!(batches[0].num_columns(), 2);
}
```

### 8.5 `tests/sql_generation_duckdb.rs`

```rust
mod common;
use common::*;
use arrow::array::{Float64Array, Int64Array, StringArray};

#[tokio::test]
async fn test_duckdb_sample_loaded() {
    let env = TestEnvironment::start().await.unwrap();
    let batches = env
        .execute_duckdb_sql("SELECT count(*) FROM db.sales")
        .await
        .unwrap();
    let cnt = batches[0].column(0).as_any().downcast_ref::<Int64Array>().unwrap();
    assert_eq!(cnt.value(0), 3000, "db.sales should have 3000 rows");
}

#[tokio::test]
async fn test_duckdb_dimensions_loaded() {
    let env = TestEnvironment::start().await.unwrap();

    let regions = env
        .execute_duckdb_sql("SELECT count(*) FROM db.regions")
        .await
        .unwrap();
    assert_eq!(
        regions[0].column(0).as_any().downcast_ref::<Int64Array>().unwrap().value(0),
        4
    );

    let stores = env
        .execute_duckdb_sql("SELECT count(*) FROM db.stores")
        .await
        .unwrap();
    assert_eq!(
        stores[0].column(0).as_any().downcast_ref::<Int64Array>().unwrap().value(0),
        8
    );
}

#[tokio::test]
async fn test_duckdb_olap_definition() {
    let env = TestEnvironment::start().await.unwrap();
    let batches = env
        .execute_duckdb_sql("SELECT cube_name FROM db.olap_definition")
        .await
        .unwrap();
    let names = batches[0].column(0).as_any().downcast_ref::<StringArray>().unwrap();
    assert_eq!(names.value(0), "myOLAPcube");
}

#[tokio::test]
async fn test_duckdb_aggregation_by_year() {
    let env = TestEnvironment::start().await.unwrap();
    let sql = "SELECT t.year, sum(s.amount) AS revenue \
               FROM db.sales s \
               JOIN db.times t ON s.day_str = t.day_str \
               GROUP BY t.year ORDER BY t.year";
    let batches = env.execute_duckdb_sql(sql).await.unwrap();
    let batch = &batches[0];
    assert_eq!(batch.num_columns(), 2);
    let revenue = batch.column(1).as_any().downcast_ref::<Float64Array>();
    if let Some(r) = revenue {
        assert!(r.value(0) > 0.0);
    }
}

#[tokio::test]
async fn test_duckdb_dialect_capabilities() {
    let env = TestEnvironment::start().await.unwrap();

    // DuckDB equivalents of common MDX operations
    let sql = "SELECT count(DISTINCT store_id) AS distinct_stores, \
                      sum(amount) AS revenue \
               FROM db.sales";
    let batches = env.execute_duckdb_sql(sql).await.unwrap();
    assert_eq!(batches[0].num_columns(), 2);
}

/// Cross-backend equivalence test:
/// The same logical aggregation must return equivalent values
/// when the underlying data is identical.
/// (Uses synthetic data so we only check shape/capability, not values.)
#[tokio::test]
async fn test_cross_backend_group_by_shape() {
    let env = TestEnvironment::start().await.unwrap();

    let ch = env
        .execute_clickhouse_sql(
            "SELECT t.the_year AS k, sum(f.store_sales) AS v \
             FROM foodmart.sales_fact_1997 f \
             JOIN foodmart.time_by_day t ON f.time_id = t.time_id \
             GROUP BY t.the_year ORDER BY t.the_year",
        )
        .await
        .unwrap();

    let dd = env
        .execute_duckdb_sql(
            "SELECT t.year AS k, sum(s.amount) AS v \
             FROM db.sales s \
             JOIN db.times t ON s.day_str = t.day_str \
             GROUP BY t.year ORDER BY t.year",
        )
        .await
        .unwrap();

    assert_eq!(ch[0].num_columns(), 2);
    assert_eq!(dd[0].num_columns(), 2);
}
```

---

## 9. MDX Test Corpus (unchanged, applies to both backends)

```
tests/mdx/
├── 01-basic/select-measure-on-columns.mdx
├── 01-basic/select-measure-on-rows.mdx
├── 01-basic/select-two-measures.mdx
├── 02-dimensions/crossjoin-year-product.mdx
├── 02-dimensions/product-category-members.mdx
├── 03-filters/where-country-usa.mdx
├── 03-filters/where-year-1997.mdx
├── 04-functions/nonempty.mdx
├── 04-functions/topcount.mdx
├── 04-functions/order.mdx
├── 05-calculated-members/simple-arithmetic.mdx
├── 05-calculated-members/ratio.mdx
├── 06-subtotals/subtotal-by-year.mdx
├── 06-subtotals/grand-total.mdx
├── 07-drilldown/drilldown-year-quarter.mdx
└── 07-drilldown/drilldown-product-family.mdx
```

Each MDX file is a single query. The harness reads them, sends them to eMondrian, and captures golden responses. As you build the Rust server, the same queries run against it via ClickHouse and DuckDB backends, and responses are diffed against the golden files.

---

## 10. CI/CD Workflow (`.github/workflows/test.yml`)

```yaml
name: ROLAP Test Suite

on:
  push:
    branches: [main]
  pull_request:
    branches: [main]

jobs:
  test:
    runs-on: ubuntu-latest
    timeout-minutes: 45

    steps:
      - uses: actions/checkout@v4

      - name: Set up Rust
        uses: dtolnay/rust-toolchain@stable

      - name: Cache Cargo
        uses: actions/cache@v4
        with:
          path: |
            ~/.cargo/registry
            ~/.cargo/git
            target
          key: ${{ runner.os }}-cargo-${{ hashFiles('**/Cargo.lock') }}

      - name: Install DuckDB ADBC driver
        run: |
          # Install `dbc` (ADBC driver manager CLI)
          curl -LsSf https://dbc.columnar.org/install.sh | sh
          echo "$HOME/.local/bin" >> $GITHUB_PATH
          dbc install duckdb

      - name: Build Docker images
        run: |
          docker compose -f docker-compose.test.yml build

      - name: Generate DuckDB sample database
        run: |
          docker compose -f docker-compose.test.yml run --rm duckdb-loader

      - name: Start eMondrian + MySQL + ClickHouse
        run: docker compose -f docker-compose.test.yml up -d emondrian foodmart-db clickhouse

      - name: Wait for eMondrian
        run: |
          timeout 180 bash -c '
            until curl -sf http://localhost:8080/emondrian/xmla > /dev/null 2>&1; do
              sleep 3
            done
          '

      - name: Wait for ClickHouse
        run: |
          timeout 60 bash -c '
            until curl -sf http://localhost:8123/ping | grep -q "Ok."; do
              sleep 2
            done
          '

      - name: Verify DuckDB sample
        run: |
          docker compose -f docker-compose.test.yml run --rm duckdb-loader \
            /data/sample.duckdb -c "SELECT count(*) FROM db.sales;"

      - name: Run XMLA compatibility tests
        run: cargo test --test xmla_compat -- --nocapture
        env:
          RUST_LOG: debug

      - name: Run ClickHouse SQL tests
        run: cargo test --test sql_generation_clickhouse -- --nocapture

      - name: Run DuckDB SQL tests
        run: cargo test --test sql_generation_duckdb -- --nocapture

      - name: Run full test suite
        run: cargo test -- --nocapture

      - name: Review snapshots
        run: cargo insta review --accept || true
        if: always()

      - name: Upload golden files
        uses: actions/upload-artifact@v4
        with:
          name: golden-files
          path: tests/snapshots/
        if: always()
```

---

## 11. Startup Commands

```bash
# ── 1. Build everything ─────────────────────────────────────
docker compose -f docker-compose.test.yml build

# ── 2. Generate DuckDB sample database ──────────────────────
docker compose -f docker-compose.test.yml run --rm duckdb-loader

# ── 3. Start eMondrian + MySQL + ClickHouse ─────────────────
docker compose -f docker-compose.test.yml up -d emondrian foodmart-db clickhouse

# ── 4. Verify services ──────────────────────────────────────
curl -sf http://localhost:8080/emondrian/xmla >/dev/null && echo "eMondrian OK"
curl -sf http://localhost:8123/ping && echo "ClickHouse OK"

# ── 5. Verify data ──────────────────────────────────────────
docker compose -f docker-compose.test.yml run --rm duckdb-loader \
  /data/sample.duckdb -c "SELECT count(*) AS sales FROM db.sales;"

docker exec -it $(docker compose -f docker-compose.test.yml ps -q foodmart-db) \
  mysql -u mondrian -pmondrian foodmart -e "SELECT COUNT(*) FROM sales_fact_1997;"

docker exec -it $(docker compose -f docker-compose.test.yml ps -q clickhouse) \
  clickhouse-client --query "SELECT count(*) FROM foodmart.sales_fact_1997"

# ── 6. Install DuckDB ADBC driver (one-time) ────────────────
curl -LsSf https://dbc.columnar.org/install.sh | sh
dbc install duckdb

# ── 7. Run the test suite ───────────────────────────────────
cargo test --test xmla_compat -- --nocapture           # Capture golden files
cargo insta review                                      # Accept snapshots
cargo test --test sql_generation_clickhouse             # ClickHouse backend
cargo test --test sql_generation_duckdb                 # DuckDB backend
cargo test                                              # Full suite

# ── 8. Teardown ─────────────────────────────────────────────
docker compose -f docker-compose.test.yml down -v
rm -f sample-data/duckdb/sample.duckdb
```

---

## 12. What the Agent Should Build First

Execute in this order:

1. **Create the full directory structure** and write every file listed above.
2. **Build the eMondrian Docker image** and verify the WAR deploys.
3. **Build the DuckDB loader image** and generate `sample.duckdb`.
4. **Start the Compose stack** (`emondrian`, `foodmart-db`, `clickhouse`) and verify all three are healthy.
5. **Install the DuckDB ADBC driver** on the host (`dbc install duckdb`).
6. **Run `cargo test --test xmla_compat`** to capture golden files from eMondrian.
7. **Accept the golden files** with `cargo insta review`.
8. **Run `cargo test --test sql_generation_clickhouse`** to validate ClickHouse execution.
9. **Run `cargo test --test sql_generation_duckdb`** to validate DuckDB execution via ADBC.
10. **Commit the golden files and snapshot directory** as the compatibility baseline.

From that point on, the Rust ROLAP server is developed phase by phase, with each phase's output compared against the eMondrian golden files and validated against both ClickHouse and DuckDB backends. The **first product milestone** remains: *Excel PivotTable connects to the Rust server, browses fields, and renders a basic pivot table* — with the same MDX corpus passing against both ClickHouse and DuckDB.