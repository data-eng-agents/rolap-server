//! Shared test environment for the compatibility/SQL-compiler suites.
//!
//! Shared across test binaries that each use only a subset of it
//! (smoke tests use one backend each), so dead code is expected here.
//!
//! Fixes relative to the original draft (see `docs/TESTING.md §1`):

#![allow(dead_code)]
//! - ClickHouse is provisioned exactly once, by
//!   `docker/docker-compose.test.yml`. This module connects to it; it does
//!   **not** also spin up a second instance via `testcontainers` — running
//!   both risked host-port collisions and depended on the test binary's
//!   working directory for a relative volume-mount path.
//! - `execute_duckdb_sql` is `async fn` (the original had it as a plain
//!   `fn` while call sites awaited it, which wouldn't compile).
//! - Adds `execute_mdx_rolap`, the piece the original harness never wired
//!   up: calling *our* server's `/xmla` endpoint so its response can be
//!   diffed against the eMondrian golden. Without this, the suite only
//!   validates eMondrian and raw backend connectivity, never rolap itself.
//! - `start()` no longer re-checks eMondrian reachability on every single
//!   `#[tokio::test]`. eMondrian is a cold-starting Tomcat/JVM app — every
//!   test in the original draft called `TestEnvironment::start()`, and
//!   every `start()` did a fresh HTTP round trip against it, so suite
//!   wall-clock time scaled with test *count*, not test *work*. The
//!   reachability check now runs once per test **binary** via `OnceCell`
//!   and is reused by every test in that binary.

use anyhow::{Context, Result};
use arrow::record_batch::RecordBatch;
use reqwest::Client;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::OnceCell;

/// HTTP client for the dev cluster. `.no_proxy()` is deliberate: some
/// hosts run a system proxy that intercepts even localhost literals, and
/// the whole dev cluster is local, so the harness must go direct.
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

/// Base URL of the eMondrian reference server, brought up by
/// `docker/docker-compose.test.yml`.
const EMONDRIAN_URL: &str = "http://localhost:8080/emondrian/xmla";

/// Base URL of our own server, once `rolap-server` implements `/xmla`.
/// Point this at whatever `cargo run -p rolap-server` binds to locally, or
/// override via the `ROLAP_SERVER_URL` env var in CI.
fn rolap_server_url() -> String {
    std::env::var("ROLAP_SERVER_URL").unwrap_or_else(|_| "http://localhost:8081/xmla".to_string())
}

static REACHABILITY_CHECK: OnceCell<()> = OnceCell::const_new();

/// Serializes XMLA access: concurrent requests race Mondrian's
/// server-side session map (`Session with id ... does not exist` faults).
/// The oracle is a correctness reference, not a load target.
static XMLA_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Credentials for rolap-server's authenticated `/xmla` endpoint.
///
/// These intentionally use the same variable names as the server. Empty values
/// are treated as absent so a half-configured environment fails closed rather
/// than sending a malformed credential.
fn rolap_credentials() -> (Option<String>, Option<String>) {
    let username = std::env::var("ROLAP_USERNAME")
        .ok()
        .filter(|value| !value.is_empty());
    let password = std::env::var("ROLAP_PASSWORD")
        .ok()
        .filter(|value| !value.is_empty());
    (username, password)
}

pub struct TestEnvironment {
    http: Client,
    pub emondrian_url: String,
    pub rolap_url: String,
    rolap_username: Option<String>,
    rolap_password: Option<String>,
    pub clickhouse_http_port: u16,
    pub clickhouse_native_port: u16,
    pub duckdb_path: PathBuf,
}

impl TestEnvironment {
    /// Test-only environment pointing at a caller-supplied rolap-server URL.
    ///
    /// Integration tests use this to verify authentication behavior against a
    /// local assertion server without requiring ClickHouse, eMondrian, or
    /// environment variables.
    #[cfg(test)]
    pub fn for_auth_test(
        rolap_url: String,
        username: Option<String>,
        password: Option<String>,
    ) -> Self {
        Self {
            http: http_client(),
            emondrian_url: EMONDRIAN_URL.to_string(),
            rolap_url,
            rolap_username: username,
            rolap_password: password,
            clickhouse_http_port: 8123,
            clickhouse_native_port: 9000,
            duckdb_path: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        }
    }

    /// Connects to the environment started by
    /// `docker compose -f docker/docker-compose.test.yml up -d` and
    /// `... run --rm duckdb-loader`. Does not start anything itself —
    /// failing fast with a clear message is preferable to each test
    /// silently racing to provision its own containers.
    pub async fn start() -> Result<Self> {
        let http = http_client();

        // Only the *first* call in this test binary actually hits the
        // network; every subsequent `start()` (i.e. every other test
        // function) reuses that result. eMondrian is a JVM/Tomcat app with
        // real cold-start latency — paying that once per binary instead of
        // once per test is the single biggest speedup available here.
        REACHABILITY_CHECK
            .get_or_try_init(|| async {
                http.get(EMONDRIAN_URL)
                    .timeout(Duration::from_secs(30)) // generous: first hit may be a JVM cold start
                    .send()
                    .await
                    .context(
                        "eMondrian not reachable. Run: docker compose -f \
                         docker/docker-compose.test.yml up -d emondrian foodmart-db",
                    )?;
                Ok::<_, anyhow::Error>(())
            })
            .await?;

        // CWD when `cargo test -p` runs is THIS package's dir
        // (crates/rolap-test-harness), never the repo root — so bare
        // relative defaults like "sample-data/..." cannot work. Resolve
        // from the compile-time manifest dir, trying the scaffold layout
        // first, then the live test-workspace layout (ADR-0005).
        let duckdb_path = match std::env::var("ROLAP_DUCKDB_SAMPLE") {
            Ok(p) => PathBuf::from(p),
            Err(_) => {
                let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
                let candidates = [
                    manifest.join("../../sample-data/duckdb/sample.duckdb"),
                    manifest.join("../../test-workspace/sample-data/duckdb/sample.duckdb"),
                ];
                match candidates.iter().find(|p| p.exists()) {
                    Some(p) => p.clone(),
                    None => candidates[0].clone(),
                }
            }
        };
        if !duckdb_path.exists() {
            anyhow::bail!(
                "DuckDB sample not found at {}. Run: \
                 docker compose -f docker/docker-compose.test.yml run --rm duckdb-loader",
                duckdb_path.display()
            );
        }

        // rolap-server reachability is checked lazily, per-test, in
        // execute_mdx_rolap — most of the harness (SQL-compiler tests,
        // backend smoke tests) doesn't need the server running at all, and
        // failing eagerly here would block those on work not yet done.

        // Ports are env-overridable so this suite runs against the live
        // test-workspace stack (8123/9000) as well as the scaffold layout
        // (8124/9001, matching docker/docker-compose.test.yml) — ADR-0005.
        // e.g.: CLICKHOUSE_HTTP_PORT=8123 CLICKHOUSE_NATIVE_PORT=9000
        //       ROLAP_DUCKDB_SAMPLE=test-workspace/sample-data/duckdb/sample.duckdb
        let clickhouse_http_port: u16 = std::env::var("CLICKHOUSE_HTTP_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8124);
        let clickhouse_native_port: u16 = std::env::var("CLICKHOUSE_NATIVE_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(9001);

        Ok(Self {
            http,
            emondrian_url: EMONDRIAN_URL.to_string(),
            rolap_url: rolap_server_url(),
            rolap_username: rolap_credentials().0,
            rolap_password: rolap_credentials().1,
            clickhouse_http_port,
            clickhouse_native_port,
            duckdb_path,
        })
    }

    // ── eMondrian XMLA (the reference oracle) ──────────────────────────

    pub async fn execute_mdx_emondrian(&self, mdx: &str, catalog: &str) -> Result<String> {
        self.execute_mdx_against(&self.emondrian_url, mdx, catalog, None)
            .await
    }

    pub async fn discover_emondrian(
        &self,
        request_type: &str,
        restrictions: &[(&str, &str)],
    ) -> Result<String> {
        let _guard = XMLA_LOCK.lock().await;
        let soap = build_xmla_discover(request_type, restrictions);
        let resp = self
            .http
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

    // ── rolap-server XMLA (the system under test) ──────────────────────

    /// Runs the same MDX against **our** server. This is the method the
    /// original harness draft was missing: every compatibility test should
    /// eventually call both `execute_mdx_emondrian` and `execute_mdx_rolap`
    /// for the same query and diff the normalized results (see
    /// `tests/xmla_compat.rs`). Until `rolap-xmla` implements `Execute`,
    /// this returns a clear "not implemented" error rather than a
    /// connection failure, so tests can `#[ignore]` themselves with a
    /// meaningful message.
    pub async fn execute_mdx_rolap(&self, mdx: &str, catalog: &str) -> Result<String> {
        let auth = match (&self.rolap_username, &self.rolap_password) {
            (Some(username), Some(password)) => Some((username.as_str(), password.as_str())),
            _ => None,
        };
        self.execute_mdx_against(&self.rolap_url, mdx, catalog, auth)
            .await
    }

    async fn execute_mdx_against(
        &self,
        url: &str,
        mdx: &str,
        catalog: &str,
        auth: Option<(&str, &str)>,
    ) -> Result<String> {
        let _guard = XMLA_LOCK.lock().await;
        let soap = build_xmla_execute(mdx, catalog);
        let mut request = self
            .http
            .post(url)
            .header("Content-Type", "text/xml")
            .header(
                "SOAPAction",
                "\"urn:schemas-microsoft-com:xml-analysis:Execute\"",
            )
            .body(soap);
        // Authentication belongs only on rolap-server requests. The eMondrian
        // oracle is unauthenticated, so this method accepts credentials only
        // when the caller explicitly supplies them.
        if let Some((username, password)) = auth {
            request = request.basic_auth(username, Some(password));
        }
        let resp = request
            .send()
            .await
            .with_context(|| format!("XMLA Execute request to {url} failed"))?;

        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            anyhow::bail!(
                "XMLA Execute failed ({status}) from {url}: {}",
                &body[..body.len().min(500)]
            );
        }
        Ok(body)
    }

    // ── ClickHouse direct SQL (environment/smoke checks only — see
    //    docs/TESTING.md §3.1; compiler correctness belongs in
    //    tests/sql_compiler.rs against rolap-sql's output, not here) ─────

    pub async fn execute_clickhouse_sql(&self, sql: &str) -> Result<Vec<RecordBatch>> {
        use clickhouse_arrow::prelude::*;
        use futures_util::StreamExt;

        // Credentials come from the environment so the same harness works
        // against the scaffold compose file (default/empty) and clusters
        // with a network-enabled user (recent images restrict passwordless
        // `default` to localhost).
        let client = Client::<ArrowFormat>::builder()
            .with_endpoint(format!("127.0.0.1:{}", self.clickhouse_native_port))
            .with_username(
                std::env::var("CLICKHOUSE_USER").unwrap_or_else(|_| "default".to_string()),
            )
            .with_password(std::env::var("CLICKHOUSE_PASSWORD").unwrap_or_default())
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

    // ── DuckDB via ADBC (CI-only second backend — see docs/TESTING.md) ──

    pub async fn execute_duckdb_sql(&self, sql: &str) -> Result<Vec<RecordBatch>> {
        use adbc_core::options::{AdbcVersion, OptionDatabase, OptionValue};
        use adbc_core::{Connection, Database, Driver, Statement, LOAD_FLAG_DEFAULT};
        use adbc_driver_manager::ManagedDriver;

        let path = self.duckdb_path.clone();
        let sql = sql.to_string();

        // ADBC's driver manager API is synchronous; run it on a blocking
        // thread so callers can uniformly `.await` every backend method
        // (the original draft mixed a sync `fn` here with `.await` call
        // sites, which doesn't compile).
        tokio::task::spawn_blocking(move || -> Result<Vec<RecordBatch>> {
            let _guard = DUCKDB_LOCK.lock().unwrap();
            // ROLAP_DUCKDB_DRIVER may point at the driver library (absolute
            // or CWD-relative path); otherwise fall back to driver-manager
            // lookup, which works when installed via `dbc install duckdb`.
            let driver_spec =
                std::env::var("ROLAP_DUCKDB_DRIVER").unwrap_or_else(|_| "duckdb".to_string());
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
            let entrypoints: Vec<Option<Vec<u8>>> =
                match std::env::var("ROLAP_DUCKDB_ENTRYPOINT") {
                    Ok(e) => vec![Some(e.into_bytes())],
                    Err(_) => vec![Some(b"duckdb_adbc_init".to_vec()), None],
                };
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
                    "Failed to load DuckDB ADBC driver (tried entrypoints {:?}). See docs/TESTING.md for the \
                     pinned install step (don't curl|sh an installer in CI). Last error: {:?}",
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
                    OptionValue::String(path.to_string_lossy().to_string()),
                )])
                .context("Failed to open DuckDB database")?;

            let mut conn = db.new_connection().context("Failed to create DuckDB connection")?;
            let mut stmt = conn.new_statement().context("Failed to create statement")?;
            stmt.set_sql_query(&sql).context("Failed to set SQL query")?;

            let reader = stmt.execute().context("Failed to execute DuckDB query")?;
            reader
                .collect::<Result<Vec<_>, _>>()
                .context("Failed to collect Arrow batches")
        })
        .await
        .context("DuckDB task panicked")?
    }
}

// ── SOAP builders ───────────────────────────────────────────────────────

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

/// Strips fields that legitimately differ run-to-run (session IDs,
/// timestamps) before golden-file comparison. Prefer `insta`'s built-in
/// `redactions` for new normalization rules where possible — this function
/// covers the handful of XMLA-specific tags that show up across almost
/// every response.
pub fn normalize_xmla_response(xml: &str) -> String {
    let mut out = xml.to_string();
    for tag in &[
        "SessionId",
        "LastUpdated",
        "LastSchemaUpdate",
        "CreatedTimestamp",
        // eMondrian rowset variants (change on every server start)
        "LAST_SCHEMA_UPDATE",
        "LAST_DATA_UPDATE",
        "CREATED_ON",
        "LAST_UPDATED",
        "CUBE_GUID",
        // Execute-response variants (namespaced in raw XML)
        "LastDataUpdate",
        "LastSchemaUpdate",
    ] {
        redact_tag(&mut out, tag);
    }
    // Engine-internal expand/collapse hint; see redact_display_info_values.
    redact_display_info_values(&mut out);
    // Canonicalize numeric cell payloads so two engines that agree to well
    // within double precision compare equal (e.g. ClickHouse `16.00` vs
    // eMondrian `16` for the same `Decimal(12,2)` cell).
    out = normalize_cell_values(&out);
    out
}

/// Canonicalize numeric cell payloads so two engines that agree to well
/// within double precision compare equal.
///
/// eMondrian sums `store_sales` as a Java `double`
/// (`1086.8399999999999 - 752` → `334.8399999999999`); ClickHouse sums the
/// same column as an exact `Decimal` and we read it once (`334.84`). Both
/// render `FORMATTED_VALUE` as `334.84` — which is the value a client shows —
/// and the raw difference is ~1e-13, i.e. a decimal-vs-binary rounding
/// artifact, not a semantic disagreement. Every other byte of the response
/// still compares exactly.
/// Canonicalize numeric cell payloads so two engines that agree to well
/// within double precision compare equal.
///
/// eMondrian sums `store_sales` as a Java `double`
/// (`1086.8399999999999 - 752` → `334.8399999999999`); ClickHouse sums the
/// same column as an exact `Decimal` and we read it once (`334.84`). Both
/// render `FORMATTED_VALUE` as `334.84` — which is the value a client shows —
/// and the raw difference is ~1e-13, i.e. a decimal-vs-binary rounding
/// artifact, not a semantic disagreement. Every other byte of the response
/// still compares exactly.
pub fn normalize_cell_values(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    // Both `<Value>` and `<FmtValue>` carry numeric cell payloads.
    // eMondrian renders integers without decimals (`16`), ClickHouse renders
    // the same `Decimal(12,2)` as `16.00`. Trim trailing zeros so they match.
    while let Some((tag, start)) = find_cell_tag(rest) {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let close_tag = format!("</{tag}>");
        let Some(open_end) = after.find('>') else {
            out.push_str(after);
            return out;
        };
        let open = &after[..=open_end];
        let body = &after[open_end + 1..];
        let Some(close_rel) = body.find(&close_tag) else {
            out.push_str(after);
            return out;
        };
        let text = &body[..close_rel];
        out.push_str(open);
        match text.trim().parse::<f64>() {
            Ok(v) => out.push_str(&trim_zeros(format!("{:.6}", v))),
            Err(_) => out.push_str(text),
        }
        out.push_str(&close_tag);
        rest = &body[close_rel + close_tag.len()..];
    }
    out.push_str(rest);
    out
}

/// Find the next `<Value>` or `<FmtValue>` open tag in `rest`, returning the
/// tag name and its byte offset.
fn find_cell_tag(rest: &str) -> Option<(&str, usize)> {
    let v = rest.find("<Value");
    let f = rest.find("<FmtValue");
    match (v, f) {
        (Some(a), Some(b)) if a <= b => Some(("Value", a)),
        (Some(_), Some(b)) => Some(("FmtValue", b)),
        (Some(a), None) => Some(("Value", a)),
        (None, Some(b)) => Some(("FmtValue", b)),
        (None, None) => None,
    }
}

/// `334.840000` → `334.84`, `16.000000` → `16`.
fn trim_zeros(s: String) -> String {
    if !s.contains('.') {
        return s;
    }
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Replaces every `<TAG>…</TAG>` span with `<TAG>REDACTED</TAG>`,
/// including namespaced opens (`<TAG xmlns="…">`, as eMondrian emits for
/// LastDataUpdate/LastSchemaUpdate in Execute responses).
/// NOTE: the scan resumes AFTER each replacement — the replacement itself
/// contains the open/close tags, so re-scanning from 0 loops forever.
fn redact_tag(out: &mut String, tag: &str) {
    let open_prefix = format!("<{tag}");
    let close = format!("</{tag}>");
    let replacement = format!("<{tag}>REDACTED</{tag}>");
    let mut search_from = 0;
    while search_from <= out.len() {
        let Some(rel_start) = out[search_from..].find(&open_prefix) else {
            break;
        };
        let start = search_from + rel_start;
        // Boundary check: the char after the tag name must end the name
        // (`>` or whitespace before attributes).
        let after = &out[start + open_prefix.len()..];
        match after.chars().next() {
            Some('>') | Some(' ') | Some('\t') | Some('\n') | Some('\r') => {}
            _ => {
                search_from = start + open_prefix.len();
                continue;
            }
        }
        let Some(open_end) = after.find('>') else {
            break;
        };
        let content_start = start + open_prefix.len() + open_end + 1;
        let Some(rel_end) = out[content_start..].find(&close) else {
            break;
        };
        let end = content_start + rel_end + close.len();
        out.replace_range(start..end, &replacement);
        search_from = start + replacement.len();
    }
}

/// Redact `DisplayInfo` **member values** (`<DisplayInfo>3</DisplayInfo>`).
///
/// eMondrian's value is not a property of the data: the same member can be
/// emitted as `3` in one tuple and `131075` in another tuple of the *same*
/// response, because the high bit (0x20000) reflects whether Mondrian's
/// member cache had been populated at the moment the tuple was written. The
/// low bits are the member's child count. Reproducing it would mean
/// reproducing Mondrian's evaluation order and internal cache state, and
/// Excel reads it only to decide whether to draw an expand affordance —
/// never to compute a value.
///
/// The `OlapInfo` declarations are self-closing
/// (`<DisplayInfo name="[Time].[DISPLAY_INFO]" type="xsd:unsignedInt"/>`)
/// and must survive untouched, so this redacts only the attribute-less
/// element form.
fn redact_display_info_values(out: &mut String) {
    const OPEN: &str = "<DisplayInfo>";
    const CLOSE: &str = "</DisplayInfo>";
    let mut search_from = 0;
    while let Some(rel_start) = out[search_from..].find(OPEN) {
        let start = search_from + rel_start;
        let content_start = start + OPEN.len();
        let Some(rel_end) = out[content_start..].find(CLOSE) else {
            break;
        };
        let end = content_start + rel_end;
        out.replace_range(content_start..end, "REDACTED");
        search_from = content_start + "REDACTED".len();
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `OlapInfo` declarations must survive redaction byte-for-byte while
    /// the member values are masked — a blanket `<DisplayInfo>` scan would
    /// swallow the declarations and every element between them.
    #[test]
    fn display_info_member_values_are_redacted_but_declarations_survive() {
        let xml = "<HierarchyInfo name=\"[Time]\">\n  \
                   <DisplayInfo name=\"[Time].[DISPLAY_INFO]\" type=\"xsd:unsignedInt\"/>\n\
                   </HierarchyInfo>\n\
                   <Member Hierarchy=\"[Time]\">\n  <DisplayInfo>3</DisplayInfo>\n</Member>\n\
                   <Member Hierarchy=\"[Time]\">\n  <DisplayInfo>131075</DisplayInfo>\n</Member>";
        let out = normalize_xmla_response(xml);
        assert!(
            out.contains("<DisplayInfo name=\"[Time].[DISPLAY_INFO]\" type=\"xsd:unsignedInt\"/>"),
            "{out}"
        );
        assert_eq!(
            out.matches("<DisplayInfo>REDACTED</DisplayInfo>").count(),
            2,
            "{out}"
        );
        assert!(!out.contains("<DisplayInfo>3</DisplayInfo>"), "{out}");
    }

    #[test]
    fn display_info_redaction_does_not_touch_self_closing_tags_only() {
        // A response with declarations but no members must be unchanged.
        let xml = "<DisplayInfo name=\"[Measures].[DISPLAY_INFO]\" type=\"xsd:unsignedInt\"/>";
        assert_eq!(normalize_xmla_response(xml), xml);
    }

    #[test]
    fn cell_values_compare_within_double_precision() {
        // Decimal (ClickHouse) vs Java double (Mondrian) accumulation: the
        // formatted value agrees, the raw double differs in the 13th decimal.
        assert_eq!(
            normalize_cell_values("<Value xsi:type=\"xsd:double\">334.8399999999999</Value>"),
            normalize_cell_values("<Value xsi:type=\"xsd:double\">334.84</Value>")
        );
        // Integers and exact decimals stay exact.
        assert_eq!(
            normalize_cell_values("<Value xsi:type=\"xsd:double\">16</Value>"),
            "<Value xsi:type=\"xsd:double\">16</Value>"
        );
        assert_eq!(
            normalize_cell_values("<Value xsi:type=\"xsd:double\">752</Value>"),
            "<Value xsi:type=\"xsd:double\">752</Value>"
        );
        // A genuinely different value is still different.
        assert_ne!(
            normalize_cell_values("<Value>334.84</Value>"),
            normalize_cell_values("<Value>334.85</Value>")
        );
        // Non-numeric and self-closing forms pass through untouched.
        let other = "<Cell CellOrdinal=\"0\"><FmtValue/></Cell>";
        assert_eq!(normalize_cell_values(other), other);
    }
}
