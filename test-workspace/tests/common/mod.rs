//! Shared across test binaries that each use only a subset of it, so dead
//! code is expected here.
#![allow(dead_code)]

use std::path::PathBuf;
use std::time::Duration;
use anyhow::{Context, Result};
use arrow::record_batch::RecordBatch;
use reqwest::Client;

/// HTTP client for the dev cluster.
///
/// NOTE: `.no_proxy()` is deliberate. This Windows host has a system proxy
/// that intercepts even localhost literals; the whole dev cluster is local,
/// so the harness must go direct.
fn http_client() -> Client {
    Client::builder()
        .no_proxy()
        .build()
        .expect("failed to build HTTP client")
}

/// Serializes DuckDB access: concurrent ADBC driver loads/connections
/// from parallel tests crash the DuckDB driver on some platforms.
static DUCKDB_LOCK: std::sync::LazyLock<std::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(()));

/// Serializes eMondrian access: concurrent XMLA requests race its
/// server-side session map (`Session with id ... does not exist` faults).
/// The oracle is a correctness reference, not a load target.
static EMONDRIAN_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Shared dev-cluster environment.
///
/// NOTE (2026-09-26): deviates from test-suit.md §8.2, which spins a
/// ClickHouse per test via testcontainers. That combo does not compile
/// (modules 0.11 needs testcontainers 0.23, spec pins 0.24), the module
/// image is unpullable here, and it only exposes :8123 while the harness
/// needs native :9000. Tests target the shared `docker-compose.test.yml`
/// stack instead; all test assertions are unchanged.
pub struct TestEnvironment {
    pub clickhouse_native_port: u16,
    pub clickhouse_http_port: u16,
    pub clickhouse_user: String,
    pub clickhouse_password: String,
    pub emondrian_url: String,
    pub duckdb_path: PathBuf,
}

impl TestEnvironment {
    /// Connect to the shared environment.
    /// Preconditions (spec §11):
    ///   - docker compose -f docker-compose.test.yml up -d emondrian foodmart-db clickhouse
    ///   - docker compose -f docker-compose.test.yml run --rm duckdb-loader
    pub async fn start() -> Result<Self> {
        let env = Self {
            clickhouse_native_port: 9000,
            clickhouse_http_port: 8123,
            // `default` is localhost-only on recent images; `rolap` is the
            // network-enabled user (created in the compose ClickHouse).
            clickhouse_user: std::env::var("CLICKHOUSE_USER")
                .unwrap_or_else(|_| "rolap".to_string()),
            clickhouse_password: std::env::var("CLICKHOUSE_PASSWORD")
                .unwrap_or_else(|_| "rolap".to_string()),
            emondrian_url: std::env::var("EMONDRIAN_URL")
                .unwrap_or_else(|_| "http://localhost:8080/emondrian/xmla".to_string()),
            duckdb_path: std::env::var("DUCKDB_PATH")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("./sample-data/duckdb/sample.duckdb")),
        };

        // ── ClickHouse reachability (/ping takes no auth params) ──
        let client = http_client();
        let ping = client
            .get(format!(
                "http://localhost:{}/ping",
                env.clickhouse_http_port
            ))
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .context(
                "ClickHouse not reachable. Run: \
                 docker compose -f docker-compose.test.yml up -d clickhouse",
            )?;
        if !ping.status().is_success() {
            anyhow::bail!("ClickHouse ping failed: {}", ping.status());
        }

        // ── DuckDB sample file ────────────────────────────────
        if !env.duckdb_path.exists() {
            anyhow::bail!(
                "DuckDB {} not found. Run: \
                 docker compose -f docker-compose.test.yml run --rm duckdb-loader",
                env.duckdb_path.display()
            );
        }

        // ── eMondrian reachability ────────────────────────────
        client
            .get(&env.emondrian_url)
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .context(
                "eMondrian not reachable. Run: \
                 docker compose -f docker-compose.test.yml up -d emondrian foodmart-db",
            )?;

        Ok(env)
    }

    // ── eMondrian XMLA ────────────────────────────────────────

    pub async fn execute_mdx_emondrian(&self, mdx: &str, catalog: &str) -> Result<String> {
        let _guard = EMONDRIAN_LOCK.lock().await;
        let soap = build_xmla_execute(mdx, catalog);
        let client = http_client();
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
        let _guard = EMONDRIAN_LOCK.lock().await;
        let soap = build_xmla_discover(request_type, restrictions);
        let client = http_client();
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

    // ── ClickHouse direct SQL (native protocol → Arrow) ───────

    pub async fn execute_clickhouse_sql(&self, sql: &str) -> Result<Vec<RecordBatch>> {
        use clickhouse_arrow::prelude::*;
        use futures_util::StreamExt;

        let client = Client::<ArrowFormat>::builder()
            .with_endpoint(format!("localhost:{}", self.clickhouse_native_port))
            .with_username(self.clickhouse_user.clone())
            .with_password(self.clickhouse_password.clone())
            .with_database("foodmart")
            .build_arrow()
            .await
            .context("Failed to connect to ClickHouse")?;

        let mut response = client
            .query(sql, None)
            .await
            .context("ClickHouse query failed")?;

        let mut batches = Vec::new();
        while let Some(batch) = response.next().await {
            batches.push(batch.context("Failed to decode Arrow batch")?);
        }
        Ok(batches)
    }

    // ── DuckDB via ADBC ───────────────────────────────────────

    pub fn execute_duckdb_sql(&self, sql: &str) -> Result<Vec<RecordBatch>> {
        let _guard = DUCKDB_LOCK.lock().unwrap();
        use adbc_core::{Connection, Database, Driver, Statement, LOAD_FLAG_DEFAULT};
        use adbc_core::options::{AdbcVersion, OptionDatabase, OptionValue};
        use adbc_driver_manager::ManagedDriver;

        // ROLAP_DUCKDB_DRIVER may point at the driver DLL (absolute or
        // repo-relative path). Falls back to driver-manager lookup, which
        // works when installed via `dbc install duckdb`.
        let driver_spec = std::env::var("ROLAP_DUCKDB_DRIVER").unwrap_or_else(|_| "duckdb".to_string());
        let driver_spec = if driver_spec == "duckdb" {
            driver_spec
        } else {
            let p = PathBuf::from(&driver_spec);
            let abs = if p.is_absolute() {
                p
            } else {
                std::env::current_dir()
                    .context("Failed to resolve CWD")?
                    .join(p)
            };
            abs.to_string_lossy().to_string()
        };

        // DuckDB's driver uses a custom entrypoint (`duckdb_adbc_init`,
        // per the `dbc` driver manifest) instead of `AdbcDriverInit`.
        // Honor ROLAP_DUCKDB_ENTRYPOINT, else try custom then default.
        let entrypoints: Vec<Option<Vec<u8>>> = match std::env::var("ROLAP_DUCKDB_ENTRYPOINT") {
            Ok(e) => vec![Some(e.into_bytes())],
            Err(_) => vec![Some(b"duckdb_adbc_init".to_vec()), None],
        };
        let mut driver = None;
        let mut last_err = None;
        for ep in &entrypoints {
            match ManagedDriver::load_from_name(
                driver_spec.as_str(),
                ep.as_deref(),
                AdbcVersion::default(),
                LOAD_FLAG_DEFAULT,
                None,
            ) {
                Ok(d) => {
                    driver = Some(d);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let mut driver: Option<ManagedDriver> = None;
        let mut last_err = None;
        for ep in &entrypoints {
            match ManagedDriver::load_from_name(
                driver_spec.as_str(),
                ep.as_deref(),
                AdbcVersion::default(),
                LOAD_FLAG_DEFAULT,
                None,
            ) {
                Ok(d) => {
                    driver = Some(d);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let mut driver = driver.ok_or_else(|| {
            anyhow::anyhow!(
                "Failed to load DuckDB ADBC driver (tried entrypoints {:?}). Install with `dbc install duckdb` \
                 or set ROLAP_DUCKDB_DRIVER to the driver DLL path. Last error: {:?}",
                entrypoints
                    .iter()
                    .map(|e| e.as_ref().map(|b| String::from_utf8_lossy(b).to_string()))
                    .collect::<Vec<_>>(),
                last_err.map(|e| format!("{:?}", e))
            )
        })?;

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
