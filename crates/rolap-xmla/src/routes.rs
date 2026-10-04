//! Axum routes (Phase 3 Step 3.4).
//!
//! `POST /xmla` SOAP dispatch (Discover vs Execute) + fault mapping
//! (`Unauthorized` → Excel credential-prompt shape). Stateless: no
//! server-side sessions (the eMondrian session race in `test-workspace`
//! is the cautionary tale). See `PLAN.md` Step 3.4 and `SPEC.md` §1.4.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use axum::{
    body::Body,
    extract::State,
    http::{header, StatusCode},
    response::Response,
    routing::post,
    Router,
};
use rolap_audit::{NoopSink, QueryLogSink};
use rolap_connector::DatabaseConnector;
use rolap_semantic::SemanticModel;
use uuid::Uuid;

use crate::{discover, execute};

/// Response header carrying the SQL the MDX compiled to, escaped by
/// [`crate::sqlheader`]. Read by the desktop app; ignored by Excel and Power BI.
pub const SQL_HEADER: &str = "x-rolap-generated-sql";

/// Shared state: the semantic model + the connector (one per deployment).
///
/// The model sits behind an [`RwLock`] so the control plane can reload it
/// without a restart. **Callers must use [`AppState::model_snapshot`]**, which
/// clones the model and drops the guard: a `RwLockReadGuard` is `!Send`, so
/// holding one across the `.await` inside `execute_handler` -> `run_mdx` ->
/// `connector.execute()` would not compile (and would be a deadlock if it
/// could). Models are small metadata, so a clone per request is cheap.
/// See `DESKTOP_SPEC.md` §2.
#[derive(Clone)]
pub struct AppState {
    model: Arc<RwLock<SemanticModel>>,
    connector: Arc<dyn DatabaseConnector + Send + Sync>,
    schema_path: PathBuf,
    started_at: Instant,
    /// Durable audit of every `Execute` — `docs/OBSERVABILITY.md §2.1`.
    /// Defaults to [`NoopSink`] so a library user that never wires a control
    /// plane is not forced to have a database.
    query_log: Arc<dyn QueryLogSink>,
    /// Identity recorded for requests that carry none. See
    /// [`crate::audit::SINGLE_TENANT_USER`].
    audit_user: Uuid,
    audit_tenant: Option<Uuid>,
}

impl AppState {
    /// Build state for a freshly loaded model.
    pub fn new(
        model: Arc<SemanticModel>,
        connector: Arc<dyn DatabaseConnector + Send + Sync>,
    ) -> Self {
        Self::from_parts(model, connector, default_schema_path(), Instant::now())
    }

    /// Build state with an explicit schema path and start time (tests).
    pub fn from_parts(
        model: Arc<SemanticModel>,
        connector: Arc<dyn DatabaseConnector + Send + Sync>,
        schema_path: PathBuf,
        started_at: Instant,
    ) -> Self {
        Self {
            model: Arc::new(RwLock::new((*model).clone())),
            connector,
            schema_path,
            started_at,
            query_log: Arc::new(NoopSink),
            audit_user: crate::audit::SINGLE_TENANT_USER,
            audit_tenant: None,
        }
    }

    /// Attach the durable query log. `rolap-server` builds a `TursoSink` and
    /// hands it here; without this the sink is constructed and dropped.
    pub fn with_query_log(mut self, sink: Arc<dyn QueryLogSink>) -> Self {
        self.query_log = sink;
        self
    }

    /// Record requests against a specific identity.
    ///
    /// Single-node deployments leave this alone and get
    /// [`crate::audit::SINGLE_TENANT_USER`]. It exists so a multi-tenant
    /// deployment can attribute queries without waiting for `/xmla` to grow
    /// sessions.
    pub fn with_audit_identity(mut self, user_id: Uuid, tenant_id: Option<Uuid>) -> Self {
        self.audit_user = user_id;
        self.audit_tenant = tenant_id;
        self
    }

    /// Build state around an existing lock. Production goes through
    /// [`AppState::new`]; this exists so tests can exercise lock-poison
    /// recovery without manufacturing a poisoned lock by other means.
    pub fn from_lock(
        model: Arc<RwLock<SemanticModel>>,
        connector: Arc<dyn DatabaseConnector + Send + Sync>,
    ) -> Self {
        Self {
            model,
            connector,
            schema_path: default_schema_path(),
            started_at: Instant::now(),
            query_log: Arc::new(NoopSink),
            audit_user: crate::audit::SINGLE_TENANT_USER,
            audit_tenant: None,
        }
    }

    /// Clone the model out of the lock. **Never hold the guard past this call.**
    ///
    /// Poisoning is tolerated: a panic in an unrelated task must not take down
    /// Discover/Execute, both of which are read-only with respect to the model.
    pub fn model_snapshot(&self) -> SemanticModel {
        self.model
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Swap in a new model. The caller is responsible for having validated it —
    /// reload must never install a model that failed to parse.
    pub fn replace_model(&self, model: SemanticModel) {
        *self
            .model
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = model;
    }

    pub fn connector(&self) -> &Arc<dyn DatabaseConnector + Send + Sync> {
        &self.connector
    }

    /// Schema file this server loaded, and the source for reload.
    pub fn schema_path(&self) -> &Path {
        &self.schema_path
    }

    /// Server uptime, for `/server/info`.
    pub fn uptime(&self) -> std::time::Duration {
        self.started_at.elapsed()
    }
}

/// Default schema path: `ROLAP_SCHEMA`, else the runtime-verified example.
///
/// The default is foodmart_cube.yaml, not its sibling sales_cube.yaml, because
/// only the former matches a real database: its tables and columns exist in the
/// foodmart test cluster. The sales example is illustrative and points at a
/// `sales` database that does not exist, so loading it made every query fail at
/// execution with "Database sales does not exist" - even MDX that named real
/// measures - which reads as a query bug rather than a configuration one.
pub fn default_schema_path() -> PathBuf {
    PathBuf::from(
        std::env::var("ROLAP_SCHEMA")
            .unwrap_or_else(|_| "schemas/examples/foodmart_cube.yaml".to_string()),
    )
}

/// Build the XMLA router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/xmla", post(handle_xmla))
        .with_state(state)
}

/// POST /xmla — dispatch Discover vs Execute.
pub async fn handle_xmla(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: String,
) -> Response<Body> {
    let action = headers
        .get("SOAPAction")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim_matches('"');

    if action.contains("Discover") {
        return discover_handler(state, body).await;
    }
    if action.contains("Execute") {
        return execute_handler(state, body).await;
    }

    Response::builder()
        .status(StatusCode::BAD_REQUEST)
        .header(header::CONTENT_TYPE, "text/xml")
        .body(Body::from(soap::fault(
            "XMLA",
            &format!("Unsupported SOAPAction: {action}"),
        )))
        .unwrap()
}

async fn discover_handler(state: AppState, body: String) -> Response<Body> {
    let request_type = extract_tag(&body, "RequestType").unwrap_or_default();
    let restrictions = extract_restrictions(&body);
    let model = state.model_snapshot();
    match discover::rowset(&model, &request_type, &restrictions) {
        Ok(rowset) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/xml")
            .body(Body::from(soap::discover_response(&rowset)))
            .unwrap(),
        Err(e) => Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .header(header::CONTENT_TYPE, "text/xml")
            .body(Body::from(soap::fault("XMLA", &e.to_string())))
            .unwrap(),
    }
}

async fn execute_handler(state: AppState, body: String) -> Response<Body> {
    let statement = extract_tag(&body, "Statement").unwrap_or_default();
    let session = std::collections::BTreeMap::new();
    // Minted before the query runs so it can be returned in a header on the
    // error path too, and so the response and the log row agree.
    let request_id = uuid::Uuid::new_v4();
    let started_at = chrono::Utc::now();
    let started = Instant::now();
    // Snapshot the model and drop the lock BEFORE the await below: run_mdx
    // awaits the connector, and a guard held across it is !Send.
    let model = state.model_snapshot();
    let backend = Some(state.connector.name().to_string());
    let outcome =
        execute::run_mdx(&model, state.connector.as_ref(), &statement, None, &session).await;
    // Recorded for successes and failures alike. A query that never compiled is
    // precisely the one you want in the log, and it has no `compiled_sql`.
    crate::audit::record(crate::audit::ExecuteAudit {
        sink: &state.query_log,
        user_id: state.audit_user,
        tenant_id: state.audit_tenant,
        backend: backend.clone(),
        request_id,
        mdx: &statement,
        started_at,
        started,
        outcome: outcome.as_ref(),
    })
    .await;
    match outcome {
        Ok(result) => {
            let xml = soap::execute_response(&execute::encode_result(&result));
            let mut builder = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/xml")
                .header(crate::audit::REQUEST_ID_HEADER, request_id.to_string());
            // The generated SQL rides in a header, never the body: Excel and
            // Power BI parse `<ExecuteResponse><return><root>` against the XMLA
            // schema, and they ignore unknown response headers. Putting it in the
            // body would risk the compatibility promise for no gain.
            if let Some(sql) = result.sql.as_deref().filter(|s| !s.is_empty()) {
                builder = builder.header(SQL_HEADER, crate::sqlheader::encode(sql));
            }
            builder.body(Body::from(xml)).unwrap()
        }
        Err(e) => {
            let (status, fault) = fault_for(&e);
            Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, "text/xml")
                // Carried on the failure path too: "it failed" is exactly when
                // you go looking for the row, and without the id you have only
                // a timestamp to search on.
                .header(crate::audit::REQUEST_ID_HEADER, request_id.to_string())
                .body(Body::from(fault))
                .unwrap()
        }
    }
}

/// Extract `<TAG>value</TAG>` from an XML string (first occurrence).
///
/// A CDATA section is unwrapped, because that is what XMLA clients actually
/// send: Excel (and the XMLA spec) wrap `<Statement>` in `<![CDATA[...]]>` so
/// MDX can contain `<`, `>` and `&` unescaped. Returning the literal
/// `![CDATA[` prefix made the MDX parser fail at offset 0 with a useless
/// `found "Lt"` diagnostic instead of a real error — see
/// `extract_tag_unwraps_cdata_statement`.
fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let tag_start = xml.find(&open)?;
    // Find the end of the opening tag (the `>` after the tag name).
    let after_open = &xml[tag_start + open.len()..];
    let gt_offset = after_open.find('>')?;
    let value_start = tag_start + open.len() + gt_offset + 1;
    let end = xml[value_start..].find(&close)? + value_start;
    let value = &xml[value_start..end];
    Some(strip_cdata(value).to_string())
}

/// Remove one wrapping `<![CDATA[` … `]]>` pair, if present.
///
/// Only an *exact* wrapper is removed. If the closing `]]>` is missing the
/// value is returned untouched — stripping the opening marker alone would
/// silently delete real characters and turn a malformed request into a
/// plausible-looking MDX that then fails somewhere else.
fn strip_cdata(value: &str) -> &str {
    const OPEN: &str = "<![CDATA[";
    const CLOSE: &str = "]]>";
    match value
        .strip_prefix(OPEN)
        .and_then(|rest| rest.strip_suffix(CLOSE))
    {
        Some(inner) => inner,
        None => value,
    }
}

/// Extract `<RestrictionList><KEY>value</KEY></RestrictionList>` pairs.
fn extract_restrictions(xml: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<RestrictionList>") {
        rest = &rest[start + "<RestrictionList>".len()..];
        let end = match rest.find("</RestrictionList>") {
            Some(e) => e,
            None => break,
        };
        let inner = &rest[..end];
        if let Some(kstart) = inner.find('<') {
            let kend = match inner[kstart..].find('>') {
                Some(k) => k + kstart,
                None => break,
            };
            let key = &inner[kstart + 1..kend];
            let vstart = kend + 1;
            let vend = match inner[vstart..].find('<') {
                Some(v) => v + vstart,
                None => break,
            };
            let value = &inner[vstart..vend];
            out.push((key, value));
        }
        rest = &rest[end + "</RestrictionList>".len()..];
    }
    out
}

/// Map an ExecuteError to a SOAP fault + HTTP status.
fn fault_for(err: &execute::ExecuteError) -> (StatusCode, String) {
    match err {
        execute::ExecuteError::Parse(m) => (
            StatusCode::BAD_REQUEST,
            soap::fault("XMLA", &format!("Failed to parse MDX: {m}")),
        ),
        execute::ExecuteError::Resolve(m) => (
            StatusCode::BAD_REQUEST,
            soap::fault("XMLA", &format!("Failed to resolve: {m}")),
        ),
        execute::ExecuteError::Lower(m) => (
            StatusCode::BAD_REQUEST,
            soap::fault("XMLA", &format!("Failed to lower: {m}")),
        ),
        execute::ExecuteError::Compile(m) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            soap::fault("XMLA", &format!("Failed to compile: {m}")),
        ),
        execute::ExecuteError::Execute(m) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            soap::fault("XMLA", &format!("Backend error: {m}")),
        ),
        execute::ExecuteError::Materialize(m) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            soap::fault("XMLA", &format!("Failed to materialize: {m}")),
        ),
    }
}

/// SOAP envelope builders.
pub mod soap {
    /// Wrap inner `<root>` content in a DiscoverResponse envelope.
    pub fn discover_response(root: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/" SOAP-ENV:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
<SOAP-ENV:Body>
<DiscoverResponse xmlns="urn:schemas-microsoft-com:xml-analysis">
  <return>
    {root}
  </return>
</DiscoverResponse>
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#
        )
    }

    /// Wrap inner `<root>` content in an ExecuteResponse envelope.
    pub fn execute_response(root: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/" SOAP-ENV:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
<SOAP-ENV:Body>
<ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis">
  <return>
    {root}
  </return>
</ExecuteResponse>
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#
        )
    }

    /// Build a SOAP fault.
    pub fn fault(code: &str, message: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/">
<SOAP-ENV:Body>
<SOAP-ENV:Fault>
  <faultcode>{code}</faultcode>
  <faultstring>{message}</faultstring>
</SOAP-ENV:Fault>
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fault_shape() {
        let f = soap::fault("XMLA", "bad");
        assert!(f.contains("<faultcode>XMLA</faultcode>"), "{f}");
        assert!(f.contains("<faultstring>bad</faultstring>"), "{f}");
    }

    #[test]
    fn discover_response_wraps_root() {
        let r = soap::discover_response("<root/>");
        assert!(r.contains("<DiscoverResponse"), "{r}");
        assert!(r.contains("<root/>"), "{r}");
    }

    #[test]
    fn execute_response_wraps_root() {
        let r = soap::execute_response("<root/>");
        assert!(r.contains("<ExecuteResponse"), "{r}");
        assert!(r.contains("<root/>"), "{r}");
    }

    #[test]
    fn extract_tag_finds_request_type() {
        let xml = r#"<Discover><RequestType>MDSCHEMA_CUBES</RequestType></Discover>"#;
        assert_eq!(
            extract_tag(xml, "RequestType"),
            Some("MDSCHEMA_CUBES".to_string())
        );
    }

    #[test]
    fn extract_tag_finds_statement() {
        let xml = r#"<Execute><Command><Statement>SELECT 1</Statement></Command></Execute>"#;
        assert_eq!(extract_tag(xml, "Statement"), Some("SELECT 1".to_string()));
    }

    /// Excel and every other conformant XMLA client wraps the MDX in a
    /// CDATA section, so the text between `<Statement>` and `</Statement>`
    /// routinely *starts* with `![CDATA[`. Without unwrapping, the parser is
    /// handed the literal `![CDATA[` prefix and reports a nonsense error
    /// (`found "Lt"` at position 0) instead of a real MDX diagnostic.
    /// Captured 2026-10-04 from a live `POST /xmla` shaped exactly like
    /// Excel's, which returned `400 Failed to parse MDX: found "Lt"`.
    ///
    /// The MDX ends with a cube name whose own `]` sits immediately before
    /// the `]]>` terminator, so the raw text ends in three `]`. Stripping the
    /// last three characters must leave the cube's bracket intact — a naive
    /// "strip up to the first `]`" reading would eat it and corrupt the MDX.
    #[test]
    fn extract_tag_unwraps_cdata_statement() {
        // `[FoodMartSales]` + `]]>`
        let xml = "<Execute><Command><Statement><![CDATA[SELECT {[Measures].[Unit Sales]} \
                   ON COLUMNS FROM [FoodMartSales]]]></Statement></Command></Execute>";
        assert_eq!(
            extract_tag(xml, "Statement").as_deref(),
            Some("SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [FoodMartSales]")
        );
    }

    /// A CDATA section may legitimately contain `]]>`-free MDX including
    /// `<`, `>` and `&`, which is the whole reason clients use it. The
    /// extracted text must come back verbatim, not entity-decoded twice or
    /// truncated at the first `>`.
    #[test]
    fn extract_tag_cdata_preserves_angle_brackets() {
        let xml = "<Statement><![CDATA[WITH MEMBER [Measures].[X] AS \
                   [Measures].[A] / NULLIF([Measures].[B], 0) SELECT 1]]></Statement>";
        let extracted = extract_tag(xml, "Statement").expect("statement must be found");
        assert_eq!(
            extracted,
            "WITH MEMBER [Measures].[X] AS [Measures].[A] / NULLIF([Measures].[B], 0) SELECT 1"
        );
    }

    /// Plain (non-CDATA) statements must keep working unchanged - the
    /// desktop app and the harness both send escaped text.
    #[test]
    fn extract_tag_plain_statement_still_works() {
        let xml = "<Statement>SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]</Statement>";
        assert_eq!(
            extract_tag(xml, "Statement").as_deref(),
            Some("SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]")
        );
    }

    /// An empty `<Statement>` and a missing one are both handled, and neither
    /// panics. The empty case is a real client behaviour: a query cleared in the
    /// UI can be submitted with nothing in it, and the error should come from
    /// the MDX parser rather than from this extraction.
    #[test]
    fn extract_tag_handles_empty_and_absent_statement() {
        assert_eq!(
            extract_tag("<Statement></Statement>", "Statement"),
            Some(String::new())
        );
        assert_eq!(extract_tag("<Execute/>", "Statement"), None);
    }

    /// An *unclosed* CDATA marker is passed through untouched rather than
    /// truncated: silently dropping the tail would replace one confusing
    /// error with a wrong-but-plausible result.
    #[test]
    fn strip_cdata_leaves_unclosed_marker_alone() {
        assert_eq!(strip_cdata("<![CDATA[SELECT 1"), "<![CDATA[SELECT 1");
        assert_eq!(strip_cdata("plain"), "plain");
        assert_eq!(strip_cdata("<![CDATA[]]>"), "");
    }

    #[test]
    fn extract_restrictions_parses_pairs() {
        let xml = r#"<Restrictions><RestrictionList><CUBE_NAME>Sales</CUBE_NAME></RestrictionList></Restrictions>"#;
        let r = extract_restrictions(xml);
        assert_eq!(r, vec![("CUBE_NAME", "Sales")]);
    }

    #[test]
    fn extract_restrictions_empty_when_absent() {
        assert!(extract_restrictions("<Discover/>").is_empty());
    }
}
