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
    /// Governor limits applied to every Execute (SPEC §1.5 item 18). Defaults
    /// to [`rolap_governor::Limits::default`]; `rolap-server` overrides them
    /// from the environment.
    limits: rolap_governor::Limits,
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
            limits: rolap_governor::Limits::default(),
        }
    }

    /// Attach the durable query log. `rolap-server` builds a `TursoSink` and
    /// hands it here; without this the sink is constructed and dropped.
    pub fn with_query_log(mut self, sink: Arc<dyn QueryLogSink>) -> Self {
        self.query_log = sink;
        self
    }

    /// Apply the deployment's governor limits.
    pub fn with_limits(mut self, limits: rolap_governor::Limits) -> Self {
        self.limits = limits;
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
            limits: rolap_governor::Limits::default(),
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

    /// The durable query log.
    ///
    /// Exposed for the control plane's read/purge routes. It is deliberately
    /// read-mostly: the query path writes through this same sink, so a route
    /// cannot observe a different store than the one that recorded the query.
    pub fn query_log(&self) -> &Arc<dyn QueryLogSink> {
        &self.query_log
    }

    /// Schema file this server loaded, and the source for reload.
    pub fn schema_path(&self) -> &Path {
        &self.schema_path
    }

    /// Record which schema file this state was built from.
    ///
    /// [`AppState::new`] assumes [`default_schema_path`], which is right for a
    /// library user and for the relative default of a console run. A service
    /// loads an explicit file (`schema` in `rolap.toml`) and must both *report*
    /// and *reload* that file: reporting the relative default is how
    /// `/server/info` came to name a path the process never read, and a reload
    /// through it would silently fail with "cannot read schema".
    pub fn with_schema_path(mut self, path: impl Into<std::path::PathBuf>) -> Self {
        self.schema_path = path.into();
        self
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

    // Log what the client asked for. The handler has no other logging, so a
    // rejection here is otherwise invisible - MSOLAP reports "Bad Request"
    // while the server log shows nothing after the authenticated request.
    let detail = if action.contains("Discover") {
        format!(
            "RequestType={}",
            extract_tag(&body, "RequestType").unwrap_or_default()
        )
    } else if action.contains("Execute") {
        let stmt = extract_tag(&body, "Statement").unwrap_or_default();
        format!("Statement={}", &stmt[..stmt.len().min(120)])
    } else {
        String::new()
    };
    tracing::info!(
        target: "xmla",
        soap_action = %action,
        detail = %detail,
        body_head = %body.chars().take(1200).collect::<String>(),
        "xmla request"
    );

    let session = session_header(&body);

    if action.contains("Discover") {
        let resp = discover_handler(state, body, session).await;
        return log_response(resp, action);
    }
    if action.contains("Execute") {
        let resp = execute_handler(state, body, session).await;
        return log_response(resp, action);
    }
    Response::builder()
        .status(StatusCode::BAD_REQUEST)
        .header(header::CONTENT_TYPE, "text/xml")
        .body(Body::from(soap::fault(
            "XMLA",
            &format!("Unsupported SOAPAction: {action}"),
            session.as_deref(),
        )))
        .unwrap()
}

/// Log the response status **without touching the body**.
///
/// An earlier diagnostic version drained every response through
/// `to_bytes(..., usize::MAX)` to log a 300-character head. That copied the
/// entire MDDataSet for each request (doubling peak memory on a large cellset)
/// and made the logging path the most expensive part of a query. Status is the
/// part that answers "did the client get an answer", and it is free.
fn log_response(resp: Response<Body>, action: &str) -> Response<Body> {
    tracing::info!(
        target: "xmla",
        soap_action = %action,
        response_status = %resp.status(),
        "xmla response"
    );
    resp
}

/// Microsoft XMLA session protocol (MSOLAP).
///
/// MSOLAP opens every connection with the Microsoft session extension:
/// `<BeginGetSessionToken>` then `<BeginSession>`, both carried in the SOAP
/// header of an empty-statement `Execute`, and it *requires* the matching
/// answer - `<SessionToken>` / `<Session SessionId=…>` - or
/// `PCXMLAClient::BeginSession` throws "Internal error" and the user cannot
/// connect at all. Captured live 2026-10-08 from the real Excel connection
/// dialog (request bodies in the app log); eMondrian does not implement the
/// extension, which is why Excel never worked against it either on that
/// machine, and why this is the only server in the stack that can.
///
/// The server is stateless by design (module docs), so ids are minted per
/// request and never stored: what the protocol needs is a consistent,
/// echoed id, not affinity. A request that already carries a `SessionId`
/// gets the same one back verbatim, because a changed id reads to MSOLAP as
/// a session that moved under it. Clients that send none of this (the
/// desktop app, the harness) get no session header at all.
///
/// Only the SOAP `<Header>` is inspected. Scanning the whole envelope would
/// let the MDX `<Statement>` open a session by containing the word
/// `BeginSession`, which is user-controlled text.
fn session_header(body: &str) -> Option<String> {
    const MSXMLA: &str = "http://schemas.microsoft.com/analysisservices/2003/xmla";
    const SESSION_NS: &str = "urn:schemas-microsoft-com:xml-analysis";
    let header = soap_header(body)?;
    if header.contains("BeginGetSessionToken") {
        return Some(format!(
            r#"<SessionToken xmlns:msxmla="{MSXMLA}">{}</SessionToken>"#,
            uuid::Uuid::new_v4()
        ));
    }
    if header.contains("BeginSession") {
        return Some(format!(
            r#"<Session xmlns="{SESSION_NS}" SessionId="{}"/>"#,
            uuid::Uuid::new_v4()
        ));
    }
    extract_session_id(header)
        .map(|id| format!(r#"<Session xmlns="{SESSION_NS}" SessionId="{id}"/>"#))
}

/// Contents of the SOAP `<Header>` element, whichever prefix the client used.
///
/// Hand-rolled rather than parsed because the envelope may be a fragment in
/// tests and because the only client that sends a header is MSOLAP; the
/// permissive prefix list covers `soap:`, `SOAP-ENV:` and a default namespace.
fn soap_header(body: &str) -> Option<&str> {
    for (open, close) in [
        ("<soap:Header", "</soap:Header>"),
        ("<SOAP-ENV:Header", "</SOAP-ENV:Header>"),
        ("<Header", "</Header>"),
    ] {
        let Some(start) = body.find(open) else {
            continue;
        };
        let Some(tag_end) = body[start..].find('>').map(|i| start + i) else {
            continue;
        };
        let content_start = tag_end + 1;
        let Some(end) = body[content_start..].find(close) else {
            continue;
        };
        return Some(&body[content_start..content_start + end]);
    }
    None
}

/// Pull `SessionId="…"` out of the SOAP header.
fn extract_session_id(header: &str) -> Option<&str> {
    let needle = "SessionId=\"";
    let start = header.find(needle)? + needle.len();
    let end = header[start..].find('"')? + start;
    Some(&header[start..end])
}

async fn discover_handler(
    state: AppState,
    body: String,
    session: Option<String>,
) -> Response<Body> {
    let request_type = extract_tag(&body, "RequestType").unwrap_or_default();
    let restrictions = extract_restrictions(&body);
    let model = state.model_snapshot();
    let session = session.as_deref();
    match discover::rowset(
        &model,
        state.connector.as_ref(),
        &request_type,
        &restrictions,
    )
    .await
    {
        Ok(rowset) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/xml")
            .body(Body::from(soap::discover_response(&rowset, session)))
            .unwrap(),
        Err(e) => Response::builder()
            // 200 with a SOAP fault, the same rule as the Execute faults
            // below: a non-200 status is a transport error to MSOLAP and it
            // never reads the fault, so an unsupported request type becomes
            // "cannot obtain a list of databases" instead of a rowset the
            // client can fall back from. eMondrian answers 200 for these too.
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/xml")
            .body(Body::from(soap::fault("XMLA", &e.to_string(), session)))
            .unwrap(),
    }
}

async fn execute_handler(state: AppState, body: String, session: Option<String>) -> Response<Body> {
    let statement = extract_tag(&body, "Statement").unwrap_or_default();
    let session_map = std::collections::BTreeMap::new();
    // Minted before the query runs so it can be returned in a header on the
    // error path too, and so the response and the log row agree.
    let request_id = uuid::Uuid::new_v4();
    let started_at = chrono::Utc::now();
    let started = Instant::now();

    // Row security. XMLA carries a `Roles` property on the Execute request
    // (Power BI and Excel both send one), and the deployment default is the
    // most privileged role a client can ask for — so an unset role means
    // "no restriction", never "the RegionalManager predicate applies to
    // everyone". A role the model does not define is a resolve fault, which
    // is the right answer: it is a configuration error, not a silent pass.
    //
    // When the request names no role, the deployment's default applies:
    // `ROLAP_XMLA_ROLE` restricts every client that asks for nothing, and
    // an unset variable means admin. Request wins over environment: a
    // client that explicitly asks for a role must not be silently
    // downgraded to the deployment default (nor upgraded past it).
    let role = resolve_role(
        role_from_request(&body),
        std::env::var("ROLAP_XMLA_ROLE").ok(),
    );

    // Excel's connection test: MSOLAP sends an `Execute` with an empty
    // `<Statement>` to probe a new connection and expects an empty cellset,
    // not an error. The oracle answers 200 with
    // `<root xmlns="urn:schemas-microsoft-com:xml-analysis:empty"/>`; a
    // fault here (of any HTTP shape) makes Excel report "Unable to connect
    // to data source. Reason: Unable to locate database server", which is
    // how this was captured 2026-10-08 - the real Excel dialog against this
    // server, next to a live eMondrian comparison.
    if statement.trim().is_empty() {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/xml")
            .header(crate::audit::REQUEST_ID_HEADER, request_id.to_string())
            .body(Body::from(soap::execute_response(
                EMPTY_ROOT,
                session.as_deref(),
            )))
            .unwrap();
    }
    // Snapshot the model and drop the lock BEFORE the await below: run_mdx
    // awaits the connector, and a guard held across it is !Send.
    let model = state.model_snapshot();
    let backend = Some(state.connector.name().to_string());
    // The request id doubles as the backend query id: the log row, the
    // response header and a governor `KILL QUERY` all name the same query.
    let query_id = request_id.to_string();
    let outcome = execute::run_mdx_with_limits(
        &model,
        state.connector.as_ref(),
        &statement,
        role.as_deref(),
        &session_map,
        &state.limits,
        &query_id,
    )
    .await;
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
            let xml = soap::execute_response(&execute::encode_result(&result), session.as_deref());
            let mut builder = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/xml")
                .header(crate::audit::REQUEST_ID_HEADER, request_id.to_string());
            // The generated SQL rides in a header, never the body: Excel and
            // Power BI parse `<ExecuteResponse><return><root>` against the XMLA
            // schema, and they ignore unknown response headers. Putting it in
            // the body would risk the compatibility promise for no gain.
            if let Some(sql) = result.sql.as_deref().filter(|s| !s.is_empty()) {
                builder = builder.header(SQL_HEADER, crate::sqlheader::encode(sql));
            }
            builder.body(Body::from(xml)).unwrap()
        }
        Err(e) => {
            let (status, fault) = fault_for(&e, session.as_deref());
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

/// Extract `<RestrictionList>…</RestrictionList>` restrictions as
/// (name, value) pairs, in either of the two shapes XMLA allows.
///
/// The spec spells out the bare shape — `<CUBE_NAME>Sales</CUBE_NAME>` — and
/// that is what the eMondrian oracle echoes in our own tests. MSOLAP sends the
/// *wrapped* shape: `<CUBE_NAME><Value>Sales</Value></CUBE_NAME>`. Reading only
/// the bare shape silently produced an empty value for every wrapped
/// restriction, which is invisible in a unit test and fatal in Excel: the
/// restriction then matched nothing, so the Data Connection Wizard's database
/// dropdown came up empty.
///
/// A repeated `<Value>` is how a client asks for several names in one call
/// (MSOLAP sends five `PropertyName`s on a single `DISCOVER_PROPERTIES`), so
/// each `<Value>` becomes its own pair rather than being concatenated.
fn extract_restrictions(xml: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<RestrictionList>") {
        rest = &rest[start + "<RestrictionList>".len()..];
        let end = match rest.find("</RestrictionList>") {
            Some(e) => e,
            None => break,
        };
        out.extend(restriction_pairs(&rest[..end]));
        rest = &rest[end + "</RestrictionList>".len()..];
    }
    out
}

/// The restrictions inside one `<RestrictionList>` block: one (name, value)
/// pair per child element, or one pair per `<Value>` child when the restriction
/// is wrapped.
fn restriction_pairs(inner: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = inner;
    while let Some(open) = rest.find('<') {
        let after_open = open + 1;
        let gt = match rest[after_open..].find('>') {
            Some(g) => after_open + g,
            None => break,
        };
        let name = rest[after_open..gt].trim();
        if name.starts_with('/') || name.starts_with('?') || name.is_empty() {
            rest = &rest[gt + 1..];
            continue;
        }
        let close = format!("</{name}>");
        let content_start = gt + 1;
        let close_at = match rest[content_start..].find(&close) {
            Some(c) => content_start + c,
            // A self-closing `<KEY/>` carries no value at all: it is not a
            // restriction this request narrows by, so it is dropped rather than
            // reported as an empty one that would then match nothing.
            None => {
                rest = &rest[content_start..];
                continue;
            }
        };
        let content = &rest[content_start..close_at];
        rest = &rest[close_at + close.len()..];

        // `<KEY><Value>a</Value><Value>b</Value></KEY>`: each Value is one
        // restriction. Otherwise the element's own text is the value.
        if content.contains("<Value>") {
            let mut values = content;
            while let Some(vstart) = values.find("<Value>") {
                let from = vstart + "<Value>".len();
                let vend = match values[from..].find("</Value>") {
                    Some(v) => from + v,
                    None => break,
                };
                out.push((name, &values[from..vend]));
                values = &values[vend + "</Value>".len()..];
            }
        } else {
            out.push((name, content));
        }
    }
    out
}

/// Extract `<PropertyList><Name>..</Name><Value>..</Value></PropertyList>` pairs.
///
/// XMLA carries execution properties this way (Catalog, Format, Roles, …),
/// and `Roles` is the only one the Execute path consumes: it is what lets a
/// client ask for a specific role instead of the deployment's default. Both
/// child elements are optional in the spec, so a missing one skips the entry
/// rather than producing a half-built pair.
fn extract_properties(xml: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<PropertyList>") {
        rest = &rest[start + "<PropertyList>".len()..];
        let end = match rest.find("</PropertyList>") {
            Some(e) => e,
            None => break,
        };
        let inner = &rest[..end];
        let name = child_value(inner, "Name");
        let value = child_value(inner, "Value");
        if let (Some(name), Some(value)) = (name, value) {
            out.push((name, value));
        }
        rest = &rest[end + "</PropertyList>".len()..];
    }
    out
}

/// Text of the first `<TAG>…</TAG>` child of `xml`.
///
/// `tag` cannot be borrowed from: the tag *name* may come from anywhere,
/// while the returned text always borrows from `xml`, so it gets its own
/// explicit lifetime (two input references and one output defeat elision).
fn child_value<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(&xml[start..end])
}

/// The role the Execute request asked for, or `None`.
///
/// The XMLA property is spelled `Roles` in the spec, but a single-role
/// client (and older Power BI builds) send `Role`, so both spellings are
/// accepted case-insensitively. An empty value is treated as absent:
/// `<Roles></Roles>` means "no role named", not "the empty role".
fn role_from_request(xml: &str) -> Option<String> {
    extract_properties(xml)
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("roles") || k.eq_ignore_ascii_case("role"))
        .map(|(_, v)| v.trim().to_string())
        .filter(|r| !r.is_empty())
}

/// Combine the request's role with the deployment default
/// (`ROLAP_XMLA_ROLE`): request wins, environment fills in for a request
/// that names none, and two absent values mean admin (no restriction).
///
/// Splitting the environment read out of this function keeps it a pure
/// mapping: the tests do not mutate the process environment, which would
/// race every other test in this binary that reads it.
fn resolve_role(requested: Option<String>, deployment: Option<String>) -> Option<String> {
    requested.or_else(|| deployment.filter(|r| !r.trim().is_empty()))
}

/// Map an ExecuteError to a SOAP fault + HTTP status.
///
/// Request-level errors (the MDX never ran: parse, resolve, lower) answer
/// **200 with a SOAP fault**, not a 4xx/5xx transport status. MSOLAP turns
/// any non-200 into a transport "Bad Request" dialog *before it can read the
/// body*, so a fault carried behind a 400 is invisible to the client - the
/// user gets "Bad Request" instead of "Failed to parse MDX: …". This is also
/// what the eMondrian oracle does for the same request (verified live in
/// `test-workspace/`). The eMondrian comparison and a reproduction of the
/// Excel handshake are in the tests below.
///
/// Backend failures (compile/execute/materialize) keep 500: those are
/// genuine server failures, and nothing about them is a client-side
/// transport error to paper over.
///
/// `session` is the SOAP `<Header>` content from [`session_header`], carried
/// on the fault so a session-opening request that fails still answers with
/// its session header.
fn fault_for(err: &execute::ExecuteError, session: Option<&str>) -> (StatusCode, String) {
    match err {
        execute::ExecuteError::Parse(m) => (
            StatusCode::OK,
            soap::fault("XMLA", &format!("Failed to parse MDX: {m}"), session),
        ),
        execute::ExecuteError::Resolve(m) => (
            StatusCode::OK,
            soap::fault("XMLA", &format!("Failed to resolve: {m}"), session),
        ),
        execute::ExecuteError::Lower(m) => (
            StatusCode::OK,
            soap::fault("XMLA", &format!("Failed to lower: {m}"), session),
        ),
        execute::ExecuteError::Compile(m) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            soap::fault("XMLA", &format!("Failed to compile: {m}"), session),
        ),
        execute::ExecuteError::Execute(m) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            soap::fault("XMLA", &format!("Backend error: {m}"), session),
        ),
        execute::ExecuteError::Materialize(m) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            soap::fault("XMLA", &format!("Failed to materialize: {m}"), session),
        ),
        // A governor refusal is a policy answer about *this query*, not a
        // server failure: it belongs in front of the user ("query too
        // large", "timed out"), and MSOLAP can only show it if the status is
        // 200 and the fault is in the body.
        execute::ExecuteError::Governance(m) => (
            StatusCode::OK,
            soap::fault("XMLA", &format!("Query refused: {m}"), session),
        ),
    }
}

/// Root element of an empty MDDataSet. The `xml-analysis:empty` namespace
/// (with the companion namespaces the reference servers emit) is what MSOLAP
/// expects from a successful `Execute` that has nothing to return.
const EMPTY_ROOT: &str = r#"<root xmlns="urn:schemas-microsoft-com:xml-analysis:empty" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns:EX="urn:schemas-microsoft-com:xml-analysis:exception"/>"#;

/// SOAP envelope builders.
pub mod soap {
    /// Wrap inner `<root>` content in a DiscoverResponse envelope.
    ///
    /// `session` is optional SOAP `<Header>` content (see `session_header`).
    /// It is emitted only when the client asked for a session, so the
    /// headerless envelope that plain clients see is unchanged.
    pub fn discover_response(root: &str, session: Option<&str>) -> String {
        envelope(
            header(session),
            &format!(
                r#"<DiscoverResponse xmlns="urn:schemas-microsoft-com:xml-analysis">
  <return>
    {root}
  </return>
</DiscoverResponse>"#
            ),
        )
    }

    /// Wrap inner `<root>` content in an ExecuteResponse envelope.
    ///
    /// `root` is already an indented document (`mddataset::encode` places
    /// `<root>` at column 4 to match eMondrian), so it is inserted at column
    /// zero of its line rather than being re-indented here — otherwise the
    /// first line alone would drift four columns right of its own children.
    ///
    /// The trailing newline `encode` leaves on `<root>` is the one the
    /// template needs; keeping both would emit a blank line before
    /// `</return>`, which eMondrian does not have.
    pub fn execute_response(root: &str, session: Option<&str>) -> String {
        let root = root.trim_end_matches(['\r', '\n']);
        envelope(
            header(session),
            &format!(
                r#"<ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis">
  <return>
{root}
  </return>
</ExecuteResponse>"#
            ),
        )
    }

    /// Build a SOAP fault.
    pub fn fault(code: &str, message: &str, session: Option<&str>) -> String {
        envelope(
            header(session),
            &format!(
                r#"<SOAP-ENV:Fault>
  <faultcode>{code}</faultcode>
  <faultstring>{message}</faultstring>
</SOAP-ENV:Fault>"#
            ),
        )
    }

    /// `<Header>` element for the given session content.
    ///
    /// eMondrian always emits the element, even empty (`<SOAP-ENV:Header>`
    /// then `</SOAP-ENV:Header>` on their own lines), and the corpus golden
    /// files are byte-compared against it — so a session-less response gets
    /// an empty header rather than omitting the element.
    fn header(session: Option<&str>) -> String {
        match session {
            Some(inner) => format!("<SOAP-ENV:Header>{inner}</SOAP-ENV:Header>"),
            None => "<SOAP-ENV:Header>\n</SOAP-ENV:Header>".to_string(),
        }
    }

    /// XML declaration + envelope around a body, with the declaration and
    /// encoding attribute exactly as the reference servers emit them.
    fn envelope(header: String, body: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/" SOAP-ENV:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/" >
{header}
<SOAP-ENV:Body>
{body}
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>
"#
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rolap_connector::Capabilities;
    use rolap_semantic::SemanticModel;

    struct FakeConnector;

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for FakeConnector {
        async fn execute(
            &self,
            _sql: &str,
        ) -> Result<Vec<arrow::record_batch::RecordBatch>, rolap_connector::Error> {
            Err(rolap_connector::Error::NotImplemented("fake"))
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Err(rolap_connector::Error::NotImplemented("fake"))
        }
    }

    fn model() -> SemanticModel {
        SemanticModel::load_str(
            include_str!("../../../crates/rolap-ir/tests/fixtures/foodmart.yaml"),
            "foodmart.yaml",
        )
        .unwrap()
    }

    #[test]
    fn fault_shape() {
        let f = soap::fault("XMLA", "bad", None);
        assert!(f.contains("<faultcode>XMLA</faultcode>"), "{f}");
        assert!(f.contains("<faultstring>bad</faultstring>"), "{f}");
        // No session asked for -> empty <Header>, which is what eMondrian
        // emits (the corpus golden files compare the envelope byte-for-byte).
        assert!(f.contains("<SOAP-ENV:Header>\n</SOAP-ENV:Header>"), "{f}");
    }

    #[test]
    fn session_header_is_carried_on_a_fault() {
        let f = soap::fault("XMLA", "bad", Some(r#"<Session SessionId="x"/>"#));
        assert!(
            f.contains(r#"<SOAP-ENV:Header><Session SessionId="x"/></SOAP-ENV:Header>"#),
            "{f}"
        );
    }

    #[test]
    fn discover_response_wraps_root() {
        let r = soap::discover_response("<root/>", None);
        assert!(r.contains("<DiscoverResponse"), "{r}");
        assert!(r.contains("<root/>"), "{r}");
    }

    #[test]
    fn execute_response_wraps_root() {
        let r = soap::execute_response("<root/>", None);
        assert!(r.contains("<ExecuteResponse"), "{r}");
        assert!(r.contains("<root/>"), "{r}");
    }

    /// `mddataset::encode` already terminates `<root>` with a newline. The
    /// template must not add a second one, or every response carries a blank
    /// line before `</return>` that eMondrian does not have (and that the
    /// MDDataSet parity test sees as the only remaining difference).
    #[test]
    fn execute_response_does_not_double_the_root_newline() {
        let r = soap::execute_response("    <root>\n    </root>\n", None);
        assert!(
            r.contains("    </root>\n  </return>"),
            "blank line before </return>:\n{r}"
        );
        assert!(!r.contains("</root>\n\n"), "{r}");
        // A root without a trailing newline still gets exactly one.
        let bare = soap::execute_response("    <root/>", None);
        assert!(bare.contains("    <root/>\n  </return>"), "{bare}");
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

    /// Excel's connection handshake ends with an `Execute` carrying an empty
    /// `<Statement>`. MSOLAP answers any non-200 with a transport "Bad
    /// Request" dialog before it parses the body, so a request-level MDX
    /// error has to travel as a SOAP fault inside a 200 - exactly what the
    /// eMondrian oracle does for the same request. Captured 2026-10-08 from
    /// a live Excel session against a running server: the handshake reached
    /// DISCOVER_PROPERTIES successfully, then aborted on that empty Execute,
    /// which the user saw only as "Bad Request".
    #[test]
    fn request_level_mdx_errors_are_soap_faults_over_http_200() {
        let (status, fault) = fault_for(
            &execute::ExecuteError::Parse("found end of input".into()),
            None,
        );
        assert_eq!(
            status,
            StatusCode::OK,
            "MSOLAP never parses a fault carried behind a non-200"
        );
        assert!(fault.contains("Failed to parse MDX"), "{fault}");

        for err in [
            execute::ExecuteError::Resolve("no such cube".into()),
            execute::ExecuteError::Lower("unbound $user.store_country".into()),
        ] {
            let (status, fault) = fault_for(&err, None);
            assert_eq!(
                status,
                StatusCode::OK,
                "{err} must not fail as a transport error"
            );
            assert!(fault.contains("<faultstring>"), "{fault}");
        }

        // A backend failure is still a server failure and keeps 500.
        let (status, _) = fault_for(&execute::ExecuteError::Execute("backend down".into()), None);
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }

    /// Excel's connection handshake ends with an `Execute` carrying an empty
    /// `<Statement>`. The oracle answers **200 with an empty cellset** -
    /// `<root xmlns="urn:schemas-microsoft-com:xml-analysis:empty"/>`,
    /// captured live from eMondrian - and MSOLAP treats a fault here as a
    /// failed connection: the user sees "Unable to connect to data source.
    /// Reason: Unable to locate database server". Verified 2026-10-08 by
    /// driving the real Excel connection dialog against this server.
    #[tokio::test]
    async fn execute_empty_statement_returns_an_empty_cellset_like_the_oracle() {
        let state = AppState::from_parts(
            Arc::new(model()),
            Arc::new(FakeConnector),
            default_schema_path(),
            Instant::now(),
        );
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "SOAPAction",
            "\"urn:schemas-microsoft-com:xml-analysis:Execute\""
                .parse()
                .unwrap(),
        );
        // `<Statement></Statement>` is what MSOLAP sends while testing the
        // connection, so the answer must not be an error.
        let body = "<Execute><Command><Statement></Statement></Command>\
                    <Properties><PropertyList><Catalog>FoodMart</Catalog></PropertyList>\
                    </Properties></Execute>";
        let resp = handle_xmla(State(state), headers, body.to_string()).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let text = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            text.contains("urn:schemas-microsoft-com:xml-analysis:empty"),
            "must answer with an empty cellset, the way the oracle does: {text}"
        );
        assert!(!text.contains("<faultstring>"), "{text}");
    }

    /// The same fault-over-200 rule as above, but for MDX that is present
    /// and genuinely broken: the fault must be readable by the client,
    /// which is impossible behind a 4xx/5xx transport status.
    #[tokio::test]
    async fn execute_malformed_mdx_answers_a_soap_fault_over_200() {
        let state = AppState::from_parts(
            Arc::new(model()),
            Arc::new(FakeConnector),
            default_schema_path(),
            Instant::now(),
        );
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "SOAPAction",
            "\"urn:schemas-microsoft-com:xml-analysis:Execute\""
                .parse()
                .unwrap(),
        );
        let body = "<Execute><Command><Statement>SELECT FROM WHERE</Statement>\
                    </Command></Execute>";
        let resp = handle_xmla(State(state), headers, body.to_string()).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let text = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(text.contains("<faultstring>Failed to parse MDX"), "{text}");
    }

    /// Excel (MSOLAP) runs the Microsoft XMLA session protocol during its
    /// connection handshake before any data request, and it *requires* the
    /// answer: without a `SessionToken`/`Session` SOAP header in the
    /// response, `PCXMLAClient::BeginSession` throws "Internal error" and
    /// the user cannot connect at all. Captured live 2026-10-08 from the
    /// real Excel connection dialog (bodies in the log): `<BeginGetSessionToken
    /// xmlns:msxmla="http://schemas.microsoft.com/analysisservices/2003/xmla"/>`
    /// then `<BeginSession xmlns="urn:schemas-microsoft-com:xml-analysis"/>`,
    /// each with an empty `<Statement/>`.
    #[tokio::test]
    async fn begin_get_session_token_is_answered_with_a_session_token() {
        let state = AppState::from_parts(
            Arc::new(model()),
            Arc::new(FakeConnector),
            default_schema_path(),
            Instant::now(),
        );
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "SOAPAction",
            "\"urn:schemas-microsoft-com:xml-analysis:Execute\""
                .parse()
                .unwrap(),
        );
        let body = r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Header>\
            <BeginGetSessionToken xmlns:msxmla="http://schemas.microsoft.com/analysisservices/2003/xmla"/>\
            </soap:Header><soap:Body><Execute xmlns="urn:schemas-microsoft-com:xml-analysis">\
            <Command><Statement/></Command></Execute></soap:Body></soap:Envelope>"#;
        let resp = handle_xmla(State(state), headers, body.to_string()).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let text = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            text.contains(r#"<SessionToken xmlns:msxmla="http://schemas.microsoft.com/analysisservices/2003/xmla">"#),
            "the msxmla SessionToken header is what lets MSOLAP open a session: {text}"
        );
        // Still a valid ExecuteResponse beside the header.
        assert!(text.contains("ExecuteResponse"), "{text}");
    }

    #[tokio::test]
    async fn begin_session_is_answered_with_a_session_id() {
        let state = AppState::from_parts(
            Arc::new(model()),
            Arc::new(FakeConnector),
            default_schema_path(),
            Instant::now(),
        );
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "SOAPAction",
            "\"urn:schemas-microsoft-com:xml-analysis:Execute\""
                .parse()
                .unwrap(),
        );
        let body = r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Header>\
            <BeginSession xmlns="urn:schemas-microsoft-com:xml-analysis"/>\
            </soap:Header><soap:Body><Execute xmlns="urn:schemas-microsoft-com:xml-analysis">\
            <Command><Statement/></Command></Execute></soap:Body></soap:Envelope>"#;
        let resp = handle_xmla(State(state), headers, body.to_string()).await;
        let text = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            text.contains(r#"<Session xmlns="urn:schemas-microsoft-com:xml-analysis" SessionId=""#),
            "MSOLAP fails its BeginSession without a SessionId header: {text}"
        );
        assert!(text.contains("ExecuteResponse"), "{text}");
    }

    /// A session already open is carried by the client on every later
    /// request; the server echoes the same id back, because a changed id
    /// looks to MSOLAP like a session that moved under it.
    #[tokio::test]
    async fn established_session_id_is_echoed() {
        let state = AppState::from_parts(
            Arc::new(model()),
            Arc::new(FakeConnector),
            default_schema_path(),
            Instant::now(),
        );
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "SOAPAction",
            "\"urn:schemas-microsoft-com:xml-analysis:Execute\""
                .parse()
                .unwrap(),
        );
        let body = r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Header>\
            <Session xmlns="urn:schemas-microsoft-com:xml-analysis" SessionId="AABBCC-1234"/>\
            </soap:Header><soap:Body><Execute xmlns="urn:schemas-microsoft-com:xml-analysis">\
            <Command><Statement>SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]</Statement>\
            </Command></Execute></soap:Body></soap:Envelope>"#;
        let resp = handle_xmla(State(state), headers, body.to_string()).await;
        let text = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            text.contains(r#"SessionId="AABBCC-1234""#),
            "the open session id must be echoed verbatim: {text}"
        );
    }

    /// The same rule as the Execute faults, for Discover: an unknown request
    /// type is a readable SOAP fault over 200, not a transport error. Excel
    /// probes several schema rowsets it does not know are unsupported
    /// (the wizard got "unknown Discover request type 'MDSCHEMA_CATALOGS'"
    /// `MDSCHEMA_ACTIONS` is now in SUPPORTED and returns an empty rowset,
    /// so use a truly unknown request type for this test.
    #[tokio::test]
    async fn unknown_discover_request_type_is_a_soap_fault_over_200() {
        let state = AppState::from_parts(
            Arc::new(model()),
            Arc::new(FakeConnector),
            default_schema_path(),
            Instant::now(),
        );
        let mut headers = axum::http::HeaderMap::new();
        let soap_action = "\"urn:schemas-microsoft-com:xml-analysis:Discover\""
            .parse()
            .unwrap();
        headers.insert("SOAPAction", soap_action);
        let body = r#"<Discover xmlns="urn:schemas-microsoft-com:xml-analysis"><RequestType>MDSCHEMA_FOO_BAR</RequestType></Discover>"#;
        let resp = handle_xmla(State(state), headers, body.to_string()).await;
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "a 400 here reads to MSOLAP as a dead data source"
        );
        let text = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            text.contains("<faultstring>unknown Discover request type 'MDSCHEMA_FOO_BAR'"),
            "{text}"
        );
    }

    /// Plain clients (the desktop app, the harness) get no session header:
    /// adding one unconditionally would put elements in responses that no
    /// one asked for.
    #[tokio::test]
    async fn session_less_request_gets_no_session_header() {
        let state = AppState::from_parts(
            Arc::new(model()),
            Arc::new(FakeConnector),
            default_schema_path(),
            Instant::now(),
        );
        let mut headers = axum::http::HeaderMap::new();
        let soap_action = "\"urn:schemas-microsoft-com:xml-analysis:Discover\""
            .parse()
            .unwrap();
        headers.insert("SOAPAction", soap_action);
        let body = r#"<Discover xmlns="urn:schemas-microsoft-com:xml-analysis"><RequestType>MDSCHEMA_CUBES</RequestType></Discover>"#;
        let resp = handle_xmla(State(state), headers, body.to_string()).await;
        let text = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(!text.contains("SessionId"), "{text}");
        assert!(!text.contains("SessionToken"), "{text}");
    }

    // ── The Excel handshake, in the order MSOLAP sends it ──────────────
    //
    // Each step below is a separate test elsewhere; this one exists because
    // the *sequence* is what fails in a client, and this machine cannot
    // reproduce it with a real Excel (the MSOLAP provider fails COM
    // activation: docs/EXCEL-PROVIDER-0xC1030001.md). A server that answers
    // every step in isolation but refuses the third one still cannot be
    // connected to, and that is invisible to per-step tests.

    fn test_state() -> AppState {
        AppState::from_parts(
            Arc::new(model()),
            Arc::new(FakeConnector),
            default_schema_path(),
            Instant::now(),
        )
    }

    /// One XMLA call, with the SOAPAction the client would send.
    async fn xmla(state: &AppState, action: &str, body: &str) -> (StatusCode, String) {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "SOAPAction",
            format!("\"urn:schemas-microsoft-com:xml-analysis:{action}\"")
                .parse()
                .unwrap(),
        );
        let resp = handle_xmla(State(state.clone()), headers, body.to_string()).await;
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    fn envelope(header: &str, inner: &str) -> String {
        format!(
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">\
            <soap:Header>{header}</soap:Header><soap:Body>{inner}</soap:Body></soap:Envelope>"#
        )
    }

    fn discover(request_type: &str, restrictions: &str) -> String {
        format!(
            r#"<Discover xmlns="urn:schemas-microsoft-com:xml-analysis">\
            <RequestType>{request_type}</RequestType>{restrictions}</Discover>"#
        )
    }

    const XL: &str = "urn:schemas-microsoft-com:xml-analysis";

    fn session_header_in(body: &str) -> String {
        envelope(
            r#"<Session xmlns="urn:schemas-microsoft-com:xml-analysis" SessionId="SESS-E2E"/>"#,
            body,
        )
    }

    #[tokio::test]
    async fn excel_connection_handshake_sequence_is_answered_in_order() {
        let state = test_state();

        // 1. BeginGetSessionToken. Without the answer MSOLAP throws
        //    "Internal error" before it ever asks for a catalog.
        let (status, text) = xmla(
            &state,
            "Execute",
            &envelope(
                r#"<BeginGetSessionToken xmlns:msxmla="http://schemas.microsoft.com/analysisservices/2003/xmla"/>"#,
                &format!(r#"<Execute xmlns="{XL}"><Command><Statement/></Command></Execute>"#),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            text.contains("SessionToken"),
            "step 1 (BeginGetSessionToken) must answer a token: {text}"
        );

        // 2. BeginSession: the id the client repeats on every later request.
        let (status, text) = xmla(
            &state,
            "Execute",
            &envelope(
                &format!(r#"<BeginSession xmlns="{XL}"/>"#),
                &format!(r#"<Execute xmlns="{XL}"><Command><Statement/></Command></Execute>"#),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            text.contains(r#"<Session xmlns="urn:schemas-microsoft-com:xml-analysis" SessionId=""#),
            "step 2 (BeginSession) must answer a session id: {text}"
        );

        // 3. DISCOVER_DATASOURCES, so the wizard can list a data source.
        let (status, text) = xmla(
            &state,
            "Discover",
            &session_header_in(&discover("DISCOVER_DATASOURCES", "")),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(text.contains("<DataSourceName>"), "step 3: {text}");
        assert!(
            text.contains(r#"SessionId="SESS-E2E""#),
            "step 3 session: {text}"
        );

        // 4. MDSCHEMA_CATALOGS: the database dropdown. Answering this with a
        //    fault is "cannot obtain a list of databases".
        let (status, text) = xmla(
            &state,
            "Discover",
            &session_header_in(&discover("MDSCHEMA_CATALOGS", "")),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            text.contains("<CATALOG_NAME>FoodMart</CATALOG_NAME>"),
            "step 4: {text}"
        );

        // 5. MDSCHEMA_CUBES restricted by the catalog the user picked.
        let (status, text) = xmla(
            &state,
            "Discover",
            &session_header_in(&discover(
                "MDSCHEMA_CUBES",
                "<Restrictions><RestrictionList><CATALOG_NAME>FoodMart</CATALOG_NAME></RestrictionList></Restrictions>",
            )),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(text.contains("<CUBE_NAME>"), "step 5: {text}");

        // 6. DISCOVER_PROPERTIES, the last schema probe before the test query.
        let (status, text) = xmla(
            &state,
            "Discover",
            &session_header_in(&discover("DISCOVER_PROPERTIES", "")),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(text.contains("<root"), "step 6: {text}");
        assert!(!text.contains("<faultstring>"), "step 6 faulted: {text}");

        // 7. The connection test itself: an Execute with an empty Statement,
        //    which must be an empty cellset and never a fault.
        let (status, text) = xmla(
            &state,
            "Execute",
            &session_header_in(&format!(
                r#"<Execute xmlns="{XL}"><Command><Statement/></Command></Execute>"#
            )),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            text.contains("urn:schemas-microsoft-com:xml-analysis:empty"),
            "step 7 must be an empty cellset: {text}"
        );
        assert!(!text.contains("<faultstring>"), "step 7 faulted: {text}");
        assert!(
            text.contains(r#"SessionId="SESS-E2E""#),
            "step 7 session: {text}"
        );
    }

    /// A query whose MDX text happens to contain `BeginSession` is still a
    /// query. Session detection must read the SOAP header, never the body.
    #[tokio::test]
    async fn mdx_text_cannot_open_a_session() {
        let (status, text) = xmla(
            &test_state(),
            "Execute",
            &format!(
                r#"<Execute xmlns="{XL}"><Command><Statement>\
                SELECT {{[Measures].[BeginSession]}} ON COLUMNS FROM [Sales]\
                </Statement></Command></Execute>"#
            ),
        )
        .await;
        // The query itself is invalid, so a fault is expected - but no session.
        assert_eq!(status, StatusCode::OK);
        assert!(!text.contains("SessionId"), "{text}");
        assert!(!text.contains("SessionToken"), "{text}");
    }

    #[test]
    fn soap_header_is_extracted_with_any_prefix() {
        let body = r#"<soap:Envelope><soap:Header><BeginSession/></soap:Header><soap:Body/></soap:Envelope>"#;
        assert_eq!(soap_header(body), Some("<BeginSession/>"));
        let env = r#"<SOAP-ENV:Envelope><SOAP-ENV:Header><Session SessionId="x"/></SOAP-ENV:Header></SOAP-ENV:Envelope>"#;
        assert_eq!(soap_header(env), Some(r#"<Session SessionId="x"/>"#));
        assert_eq!(soap_header("<Discover/>"), None);
        // A self-closing header has no content to inspect.
        assert_eq!(soap_header("<soap:Header/><soap:Body/>"), None);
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

    /// MSOLAP does not send `<CUBE_NAME>Sales</CUBE_NAME>`; it sends
    /// `<CUBE_NAME><Value>Sales</Value></CUBE_NAME>`. Reading only the bare
    /// shape silently produced an *empty* restriction value, which is how the
    /// Data Connection Wizard's database list came up empty: MSOLAP narrowed
    /// `MDSCHEMA_CATALOGS` with `<CATALOG_NAME><Value>FoodMart</Value>…`, the
    /// restriction matched nothing, and the dropdown showed nothing at all.
    #[test]
    fn extract_restrictions_reads_the_value_wrapped_shape() {
        let xml = r#"<Restrictions><RestrictionList><CATALOG_NAME><Value>FoodMart</Value></CATALOG_NAME></RestrictionList></Restrictions>"#;
        assert_eq!(
            extract_restrictions(xml),
            vec![("CATALOG_NAME", "FoodMart")]
        );
    }

    /// A repeated `<Value>` is how MSOLAP asks for several names at once (it
    /// sends five `PropertyName`s on one `DISCOVER_PROPERTIES`), so each value
    /// is its own restriction rather than a concatenation.
    #[test]
    fn extract_restrictions_reads_repeated_value_children() {
        let xml = r#"<Restrictions><RestrictionList><PropertyName><Value>Catalog</Value><Value>Format</Value><Value>Roles</Value></PropertyName></RestrictionList></Restrictions>"#;
        assert_eq!(
            extract_restrictions(xml),
            vec![
                ("PropertyName", "Catalog"),
                ("PropertyName", "Format"),
                ("PropertyName", "Roles"),
            ]
        );
    }

    /// The bare shape is the one the XMLA spec spells out, so both must work:
    /// the oracle and our own tests use it, and MSOLAP uses the wrapped one.
    #[test]
    fn extract_restrictions_reads_mixed_shapes() {
        let xml = r#"<Restrictions><RestrictionList><CATALOG_NAME>FoodMart</CATALOG_NAME><CUBE_NAME><Value>Sales</Value></CUBE_NAME><LEVEL_NUMBER><Value>0</Value></LEVEL_NUMBER></RestrictionList></Restrictions>"#;
        assert_eq!(
            extract_restrictions(xml),
            vec![
                ("CATALOG_NAME", "FoodMart"),
                ("CUBE_NAME", "Sales"),
                ("LEVEL_NUMBER", "0"),
            ]
        );
    }

    /// The end-to-end symptom of reading only the bare shape: Excel's Data
    /// Connection Wizard narrows `MDSCHEMA_CATALOGS` with the wrapped shape, the
    /// restriction came back empty, the catalog matched nothing, and the
    /// database dropdown was empty -- reported from a live Excel session as
    /// "after connection, the modal in excel asked for database and the db list
    /// was empty".
    #[tokio::test]
    async fn catalogs_answer_the_value_wrapped_restriction() {
        let state = AppState::from_parts(
            Arc::new(model()),
            Arc::new(FakeConnector),
            default_schema_path(),
            Instant::now(),
        );
        let mut headers = axum::http::HeaderMap::new();
        let soap_action = "\"urn:schemas-microsoft-com:xml-analysis:Discover\""
            .parse()
            .unwrap();
        headers.insert("SOAPAction", soap_action);
        let body = r#"<Discover xmlns="urn:schemas-microsoft-com:xml-analysis"><RequestType>MDSCHEMA_CATALOGS</RequestType><Restrictions><RestrictionList><CATALOG_NAME><Value>FoodMart</Value></CATALOG_NAME></RestrictionList></Restrictions><Properties><PropertyList><Catalog>FoodMart</Catalog></PropertyList></Properties></Discover>"#;
        let resp = handle_xmla(State(state), headers, body.to_string()).await;
        let text = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            text.contains("<CATALOG_NAME>FoodMart</CATALOG_NAME>"),
            "the wrapper must not empty the catalog row: {text}"
        );
    }

    // ── Row security: the role an Execute runs under (SPEC §3 item 5) ──

    fn execute_with_properties(properties: &str) -> String {
        format!("<Execute><Command><Statement>SELECT 1</Statement></Command><Properties>{properties}</Properties></Execute>")
    }

    #[test]
    fn role_from_request_reads_the_roles_property() {
        let body = execute_with_properties(
            "<PropertyList><Name>Roles</Name><Value>RegionalManager</Value></PropertyList>",
        );
        assert_eq!(role_from_request(&body).as_deref(), Some("RegionalManager"));
    }

    /// Some clients spell it `Role`, and the XMLA spec is case-insensitive
    /// about the name; both must land, or those clients silently run as
    /// admin with the deployment default never applying.
    #[test]
    fn role_from_request_accepts_the_singular_spelling_and_any_case() {
        let body = execute_with_properties(
            "<PropertyList><Name>role</Name><Value>RegionalManager</Value></PropertyList>",
        );
        assert_eq!(role_from_request(&body).as_deref(), Some("RegionalManager"));
        let body = execute_with_properties(
            "<PropertyList><Name>ROLES</Name><Value> RegionalManager </Value></PropertyList>",
        );
        assert_eq!(
            role_from_request(&body).as_deref(),
            Some("RegionalManager"),
            "surrounding whitespace must not become part of the role name"
        );
    }

    /// An empty value names no role, and "the empty role" is not a thing:
    /// falling through to the deployment default is the honest reading.
    #[test]
    fn role_from_request_treats_an_empty_value_as_absent() {
        let body = execute_with_properties(
            "<PropertyList><Name>Roles</Name><Value>   </Value></PropertyList>",
        );
        assert_eq!(role_from_request(&body), None);
        assert_eq!(
            role_from_request("<Execute><Statement>SELECT 1</Statement></Execute>"),
            None
        );
    }

    /// The deployment default (`ROLAP_XMLA_ROLE`) restricts requests that
    /// name no role; unset means admin. A request that names a role must
    /// never be silently replaced by the environment value.
    #[test]
    fn resolve_role_prefers_the_request_then_the_deployment_default() {
        let admin = resolve_role(None, None);
        assert_eq!(admin, None, "no role anywhere means no restriction");

        let deployed = resolve_role(None, Some("RegionalManager".to_string()));
        assert_eq!(deployed.as_deref(), Some("RegionalManager"));

        let requested = resolve_role(
            Some("SalesManager".to_string()),
            Some("RegionalManager".to_string()),
        );
        assert_eq!(
            requested.as_deref(),
            Some("SalesManager"),
            "the client's explicit role must win over the deployment default"
        );

        // A blank environment value is as good as unset.
        assert_eq!(resolve_role(None, Some("  ".to_string())), None);
    }
}
