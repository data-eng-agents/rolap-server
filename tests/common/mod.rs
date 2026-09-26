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
