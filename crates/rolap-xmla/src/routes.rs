//! Axum routes (Phase 3 Step 3.4).
//!
//! `POST /xmla` SOAP dispatch (Discover vs Execute) + fault mapping
//! (`Unauthorized` → Excel credential-prompt shape). Stateless: no
//! server-side sessions (the eMondrian session race in `test-workspace`
//! is the cautionary tale). See `PLAN.md` Step 3.4 and `SPEC.md` §1.4.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use axum::{
    body::Body,
    extract::State,
    http::{header, StatusCode},
    response::Response,
    routing::post,
    Extension, Router,
};
use rolap_audit::{NoopSink, QueryLogSink};
use rolap_cache::CacheManager;
use rolap_connector::DatabaseConnector;
use rolap_ir::{route_cube, ExecutionPath, RoutingPolicy};
use rolap_semantic::rbac::UserPrincipal;
use rolap_semantic::{
    CatalogRegistry, DatasourceConfig, DatasourceRegistry, DatasourceSummary, SemanticModel,
};
use serde::Serialize;
use uuid::Uuid;

use crate::{discover, execute};

/// Snapshot of a currently executing XMLA query exposed via `GET /queries/active`.
#[derive(Debug, Clone, Serialize)]
pub struct InFlightQuery {
    pub request_id: Uuid,
    pub cube: String,
    pub backend: Option<String>,
    pub mdx_preview: String,
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub elapsed_ms: u64,
}

#[derive(Clone)]
struct InFlightEntry {
    request_id: Uuid,
    cube: String,
    backend: Option<String>,
    mdx_preview: String,
    started_at: chrono::DateTime<chrono::Utc>,
    started: Instant,
}

#[derive(Clone, Default)]
struct InFlightStore {
    entries: HashMap<Uuid, InFlightEntry>,
    connectors: HashMap<Uuid, Arc<dyn DatabaseConnector + Send + Sync>>,
}

/// Thread-safe registry of currently running XMLA queries so the control plane
/// can inspect active work and issue `POST /queries/{request_id}/cancel`.
#[derive(Clone, Default)]
pub struct InFlightRegistry {
    inner: Arc<RwLock<InFlightStore>>,
}

impl InFlightRegistry {
    pub fn register(
        &self,
        request_id: Uuid,
        cube: String,
        backend: Option<String>,
        mdx: &str,
    ) -> InFlightGuard {
        self.register_internal(request_id, cube, backend, mdx, None)
    }

    pub fn register_with_connector(
        &self,
        request_id: Uuid,
        cube: String,
        backend: Option<String>,
        mdx: &str,
        connector: Arc<dyn DatabaseConnector + Send + Sync>,
    ) -> InFlightGuard {
        self.register_internal(request_id, cube, backend, mdx, Some(connector))
    }

    fn register_internal(
        &self,
        request_id: Uuid,
        cube: String,
        backend: Option<String>,
        mdx: &str,
        connector: Option<Arc<dyn DatabaseConnector + Send + Sync>>,
    ) -> InFlightGuard {
        let preview: String = mdx.trim().chars().take(160).collect();
        let entry = InFlightEntry {
            request_id,
            cube,
            backend,
            mdx_preview: preview,
            started_at: chrono::Utc::now(),
            started: Instant::now(),
        };
        let mut store = self.inner.write().unwrap_or_else(|p| p.into_inner());
        store.entries.insert(request_id, entry);
        if let Some(conn) = connector {
            store.connectors.insert(request_id, conn);
        }
        InFlightGuard {
            registry: self.clone(),
            request_id,
        }
    }

    pub fn list(&self) -> Vec<InFlightQuery> {
        let guard = self.inner.read().unwrap_or_else(|p| p.into_inner());
        let mut items: Vec<InFlightQuery> = guard
            .entries
            .values()
            .map(|e| InFlightQuery {
                request_id: e.request_id,
                cube: e.cube.clone(),
                backend: e.backend.clone(),
                mdx_preview: e.mdx_preview.clone(),
                started_at: e.started_at,
                elapsed_ms: e.started.elapsed().as_millis() as u64,
            })
            .collect();
        items.sort_by(|a, b| b.started_at.cmp(&a.started_at));
        items
    }

    pub fn get(&self, request_id: Uuid) -> Option<InFlightQuery> {
        self.inner
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .entries
            .get(&request_id)
            .map(|e| InFlightQuery {
                request_id: e.request_id,
                cube: e.cube.clone(),
                backend: e.backend.clone(),
                mdx_preview: e.mdx_preview.clone(),
                started_at: e.started_at,
                elapsed_ms: e.started.elapsed().as_millis() as u64,
            })
    }

    pub fn connector_for(&self, request_id: Uuid) -> Option<Arc<dyn DatabaseConnector + Send + Sync>> {
        self.inner
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .connectors
            .get(&request_id)
            .cloned()
    }

    pub fn remove(&self, request_id: Uuid) -> Option<InFlightQuery> {
        let mut store = self.inner.write().unwrap_or_else(|p| p.into_inner());
        store.connectors.remove(&request_id);
        store.entries.remove(&request_id).map(|e| InFlightQuery {
            request_id: e.request_id,
            cube: e.cube,
            backend: e.backend,
            mdx_preview: e.mdx_preview,
            started_at: e.started_at,
            elapsed_ms: e.started.elapsed().as_millis() as u64,
        })
    }

    pub fn count(&self) -> usize {
        self.inner
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .entries
            .len()
    }
}

/// Drops the entry from [`InFlightRegistry`] when the Execute handler finishes
/// or is cancelled by the client.
pub struct InFlightGuard {
    registry: InFlightRegistry,
    request_id: Uuid,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.registry.remove(self.request_id);
    }
}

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
    query_log: Arc<dyn QueryLogSink>,
    /// Identity recorded for requests that carry none.
    audit_user: Uuid,
    audit_tenant: Option<Uuid>,
    /// Governor limits applied to every Execute (SPEC §1.5 item 18).
    limits: rolap_governor::Limits,
    /// Active executing XMLA requests tracked for `/queries/active` & cancel.
    in_flight: InFlightRegistry,
    /// Primary catalog name (defaults to `FoodMart`).
    catalog_name: Arc<RwLock<String>>,
    /// Multi-catalog registry (ADR-0017).
    catalogs: CatalogRegistry,
    /// Multi-datasource metadata registry (ADR-0016).
    datasources: DatasourceRegistry,
    /// Live connector handles keyed by logical datasource name.
    connectors: Arc<RwLock<HashMap<String, Arc<dyn DatabaseConnector + Send + Sync>>>>,
    /// Hybrid Path A/B routing guardrails.
    routing_policy: RoutingPolicy,
    /// Optional fallback principal when requests do not pass through auth middleware.
    default_principal: Option<UserPrincipal>,
    /// Shared L0-L3 query/plan/member/schema cache (`AUD-P0-5`).
    cache: Arc<CacheManager>,
    /// Enable XMLA Tabular Level 3 (`TMSCHEMA_*`, `DISCOVER_CSDL_METADATA`, DAX Execute).
    tabular_enabled: bool,
    /// Service accounts authorized to impersonate XMLA `EffectiveUserName`.
    trusted_service_principals: Vec<String>,
    /// Server-bound directory principals keyed by username for safe impersonation lookup.
    directory_users: Arc<RwLock<HashMap<String, UserPrincipal>>>,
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
        let catalogs = CatalogRegistry::from_single_model((*model).clone(), Some(schema_path.clone()));
        let primary = catalogs.primary_name();
        Self {
            model: Arc::new(RwLock::new((*model).clone())),
            connector,
            schema_path,
            started_at,
            query_log: Arc::new(NoopSink),
            audit_user: crate::audit::SINGLE_TENANT_USER,
            audit_tenant: None,
            limits: rolap_governor::Limits::default(),
            in_flight: InFlightRegistry::default(),
            catalog_name: Arc::new(RwLock::new(primary)),
            catalogs,
            datasources: DatasourceRegistry::new(),
            connectors: Arc::new(RwLock::new(HashMap::new())),
            routing_policy: RoutingPolicy::default(),
            default_principal: None,
            cache: Arc::new(CacheManager::default()),
            tabular_enabled: true,
            trusted_service_principals: Vec::new(),
            directory_users: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Attach a shared L0-L3 [`CacheManager`] (shared with the control plane).
    pub fn with_cache(mut self, cache: Arc<CacheManager>) -> Self {
        self.cache = cache;
        self
    }

    /// Borrow the state's L0-L3 cache manager.
    pub fn cache(&self) -> &Arc<CacheManager> {
        &self.cache
    }

    /// Attach the durable query log.
    pub fn with_query_log(mut self, sink: Arc<dyn QueryLogSink>) -> Self {
        self.query_log = sink;
        self
    }

    /// Apply the deployment's governor limits.
    pub fn with_limits(mut self, limits: rolap_governor::Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Configure Path A / Path B federation guardrails.
    pub fn with_routing_policy(mut self, policy: RoutingPolicy) -> Self {
        self.routing_policy = policy;
        self
    }

    /// Configure fallback principal used when no auth middleware attaches an extension.
    pub fn with_default_principal(mut self, principal: UserPrincipal) -> Self {
        self.default_principal = Some(principal);
        self
    }

    /// Enable or disable XMLA Tabular Level 3 discovery and DAX execution.
    pub fn with_tabular_enabled(mut self, enabled: bool) -> Self {
        self.tabular_enabled = enabled;
        self
    }

    /// Whether XMLA Tabular Level 3 is enabled on this instance.
    pub fn tabular_enabled(&self) -> bool {
        self.tabular_enabled
    }

    /// Register trusted service accounts allowed to pass XMLA `EffectiveUserName`.
    pub fn with_trusted_service_principals(mut self, principals: Vec<String>) -> Self {
        self.trusted_service_principals = principals;
        self
    }

    /// Check whether `username` is configured as a trusted impersonating service account.
    pub fn is_trusted_service_principal(&self, username: &str) -> bool {
        self.trusted_service_principals
            .iter()
            .any(|p| p == username)
    }

    /// Populate server-bound directory principals used when resolving `EffectiveUserName`.
    pub fn with_directory_users(self, users: impl IntoIterator<Item = UserPrincipal>) -> Self {
        {
            let mut guard = self
                .directory_users
                .write()
                .unwrap_or_else(|p| p.into_inner());
            for u in users {
                guard.insert(u.username.clone(), u);
            }
        }
        self
    }

    /// Look up a registered directory principal by username.
    pub fn directory_user(&self, username: &str) -> Option<UserPrincipal> {
        self.directory_users
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(username)
            .cloned()
    }

    /// Configure the primary catalog name (defaults to `"FoodMart"`).
    pub fn with_catalog_name(self, catalog: impl Into<String>) -> Self {
        let name = catalog.into();
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            let old_primary = self.primary_catalog_name();
            *self
                .catalog_name
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = trimmed.to_string();
            if old_primary != trimmed {
                if let Some(existing) = self.catalogs.remove(&old_primary) {
                    self.catalogs.register_or_replace(
                        trimmed.to_string(),
                        existing.model,
                        existing.schema_path,
                    );
                }
            }
            self.catalogs.set_primary(trimmed.to_string());
        }
        self
    }

    /// Register an additional (or updated) XMLA catalog and its model.
    pub fn register_catalog(
        &self,
        catalog_name: impl Into<String>,
        model: SemanticModel,
        schema_path: Option<PathBuf>,
    ) {
        let name = catalog_name.into();
        let primary = self.primary_catalog_name();
        if name == primary {
            self.replace_model(model.clone());
        }
        self.catalogs
            .register_or_replace(name.clone(), model, schema_path);
        self.cache.invalidate_catalog(&name);
    }

    /// Register a physical datasource and optionally bind its live connector.
    pub fn register_datasource(
        &self,
        cfg: DatasourceConfig,
        connector: Option<Arc<dyn DatabaseConnector + Send + Sync>>,
    ) {
        let ds_name = cfg.name.clone();
        self.datasources.register(cfg);
        if let Some(conn) = connector {
            self.register_connector(ds_name, conn);
        }
    }

    /// Register a live connector for a logical datasource name (e.g.
    /// `"doris_prod"`, `"duckdb_federated"`).
    pub fn register_connector(
        &self,
        datasource_name: impl Into<String>,
        connector: Arc<dyn DatabaseConnector + Send + Sync>,
    ) {
        self.connectors
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(datasource_name.into(), connector);
    }

    /// Secret-free summaries for `GET /datasources`.
    pub fn datasource_summaries(&self) -> Vec<DatasourceSummary> {
        self.datasources.summaries()
    }

    pub fn catalogs(&self) -> &CatalogRegistry {
        &self.catalogs
    }

    pub fn datasources(&self) -> &DatasourceRegistry {
        &self.datasources
    }

    /// Record requests against a specific identity.
    pub fn with_audit_identity(mut self, user_id: Uuid, tenant_id: Option<Uuid>) -> Self {
        self.audit_user = user_id;
        self.audit_tenant = tenant_id;
        self
    }

    /// Build state around an existing lock (tests).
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
            in_flight: InFlightRegistry::default(),
            catalog_name: Arc::new(RwLock::new("FoodMart".to_string())),
            catalogs: CatalogRegistry::new(),
            datasources: DatasourceRegistry::new(),
            connectors: Arc::new(RwLock::new(HashMap::new())),
            routing_policy: RoutingPolicy::default(),
            default_principal: None,
            cache: Arc::new(CacheManager::default()),
            tabular_enabled: true,
            trusted_service_principals: Vec::new(),
            directory_users: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    fn primary_catalog_name(&self) -> String {
        self.catalog_name
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Clone the primary model out of the lock. **Never hold the guard past this call.**
    pub fn model_snapshot(&self) -> SemanticModel {
        self.model
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Resolve a semantic model by optional XMLA catalog name (`None` or
    /// matching primary catalog returns the live primary model).
    pub fn model_for_catalog(&self, catalog_hint: Option<&str>) -> Option<SemanticModel> {
        let primary = self.primary_catalog_name();
        match catalog_hint.map(str::trim).filter(|s| !s.is_empty()) {
            None => Some(self.model_snapshot()),
            Some(cat) if cat == primary => Some(self.model_snapshot()),
            Some(cat) => self.catalogs.get(cat).map(|entry| entry.model),
        }
    }

    /// Swap in a new primary model and invalidate stale cached metadata/plans/results.
    pub fn replace_model(&self, model: SemanticModel) {
        let primary = self.primary_catalog_name();
        *self
            .model
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = model.clone();
        self.catalogs.register_or_replace(
            primary.clone(),
            model,
            Some(self.schema_path.clone()),
        );
        self.cache.invalidate_catalog(&primary);
    }

    pub fn connector(&self) -> &Arc<dyn DatabaseConnector + Send + Sync> {
        &self.connector
    }

    /// Resolve a live connector by logical datasource name, falling back to the primary connector.
    pub fn connector_for_datasource(
        &self,
        datasource: Option<&str>,
    ) -> Arc<dyn DatabaseConnector + Send + Sync> {
        let Some(name) = datasource.map(str::trim).filter(|s| !s.is_empty()) else {
            return self.connector.clone();
        };
        let connectors = self.connectors.read().unwrap_or_else(|p| p.into_inner());
        connectors
            .get(name)
            .cloned()
            .unwrap_or_else(|| self.connector.clone())
    }

    /// Resolve the backend connector and Path A/B routing plan for a cube.
    pub fn resolve_execution_target(
        &self,
        model: &SemanticModel,
        cube_hint: Option<&str>,
    ) -> (Arc<dyn DatabaseConnector + Send + Sync>, Option<ExecutionPath>) {
        let cube = cube_hint
            .and_then(|name| model.cube(name))
            .or_else(|| model.cubes().first());
        let Some(cube) = cube else {
            return (self.connector.clone(), None);
        };
        let path = route_cube(cube, &self.datasources.kinds_map(), &self.routing_policy);
        let connectors = self.connectors.read().unwrap_or_else(|p| p.into_inner());
        let chosen = match &path {
            ExecutionPath::NativePushdown { datasource, .. } => connectors
                .get(datasource)
                .cloned()
                .unwrap_or_else(|| self.connector.clone()),
            ExecutionPath::DuckDbFederation {
                federation_target,
                primary_datasource,
                remote_sources,
                ..
            } => {
                if remote_sources.is_empty() {
                    connectors
                        .get(primary_datasource)
                        .or_else(|| connectors.get(federation_target))
                        .cloned()
                        .unwrap_or_else(|| self.connector.clone())
                } else {
                    connectors
                        .get(federation_target)
                        .or_else(|| connectors.get(primary_datasource))
                        .cloned()
                        .unwrap_or_else(|| self.connector.clone())
                }
            }
        };
        (chosen, Some(path))
    }

    /// The durable query log.
    pub fn query_log(&self) -> &Arc<dyn QueryLogSink> {
        &self.query_log
    }

    /// Governor limits configured for query execution.
    pub fn limits(&self) -> &rolap_governor::Limits {
        &self.limits
    }

    /// Audit user UUID recorded for stateless requests.
    pub fn audit_user(&self) -> Uuid {
        self.audit_user
    }

    /// Optional tenant UUID recorded for audit events.
    pub fn audit_tenant(&self) -> Option<Uuid> {
        self.audit_tenant
    }

    /// In-flight Execute query registry for live monitoring and cancellation.
    pub fn in_flight(&self) -> &InFlightRegistry {
        &self.in_flight
    }

    /// Active catalog names served by this instance.
    pub fn catalog_names(&self) -> Vec<String> {
        let mut names = self.catalogs.catalog_names();
        let primary = self.primary_catalog_name();
        if !names.contains(&primary) {
            names.insert(0, primary);
        }
        names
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
        .route("/xmla", post(handle_xmla_route))
        .with_state(state)
}

async fn handle_xmla_route(
    State(state): State<AppState>,
    principal: Option<Extension<UserPrincipal>>,
    headers: axum::http::HeaderMap,
    raw_body: axum::body::Bytes,
) -> Response<Body> {
    let want_binxml = crate::binxml::accepts_ms_binxml(&headers);
    let body = if crate::binxml::is_ms_binxml_content_type(&headers) {
        match crate::binxml::decode(&raw_body) {
            Ok(xml) => xml,
            Err(err) => {
                return Response::builder()
                    .status(StatusCode::BAD_REQUEST)
                    .header(header::CONTENT_TYPE, "text/xml")
                    .body(Body::from(soap::fault(
                        "XMLA.BinXml",
                        &err.to_string(),
                        None,
                    )))
                    .unwrap();
            }
        }
    } else {
        match String::from_utf8(raw_body.to_vec()) {
            Ok(s) => s,
            Err(err) => {
                return Response::builder()
                    .status(StatusCode::BAD_REQUEST)
                    .header(header::CONTENT_TYPE, "text/xml")
                    .body(Body::from(soap::fault(
                        "XMLA",
                        &format!("Invalid UTF-8 XMLA body: {err}"),
                        None,
                    )))
                    .unwrap();
            }
        }
    };

    let resp = handle_xmla_with_principal(state, principal.map(|Extension(p)| p), headers, body).await;
    if !want_binxml {
        return resp;
    }

    let (mut parts, resp_body) = resp.into_parts();
    match axum::body::to_bytes(resp_body, usize::MAX).await {
        Ok(bytes) => {
            if let Ok(xml) = std::str::from_utf8(&bytes) {
                if let Ok(encoded) = crate::binxml::encode(xml) {
                    parts.headers.insert(
                        header::CONTENT_TYPE,
                        crate::binxml::MS_BINXML_CONTENT_TYPE.parse().unwrap(),
                    );
                    parts.headers.remove(header::CONTENT_LENGTH);
                    return Response::from_parts(parts, Body::from(encoded));
                }
            }
            Response::from_parts(parts, Body::from(bytes))
        }
        Err(_) => Response::from_parts(parts, Body::empty()),
    }
}

/// POST /xmla — dispatch Discover vs Execute (library entrypoint).
pub async fn handle_xmla(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: String,
) -> Response<Body> {
    handle_xmla_with_principal(state, None, headers, body).await
}

/// POST /xmla — dispatch Discover vs Execute under an explicit [`UserPrincipal`].
pub async fn handle_xmla_with_principal(
    state: AppState,
    principal: Option<UserPrincipal>,
    headers: axum::http::HeaderMap,
    body: String,
) -> Response<Body> {
    let action = headers
        .get("SOAPAction")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim_matches('"');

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
        let resp = discover_handler(state, principal, body, session).await;
        return log_response(resp, action);
    }
    if action.contains("Execute") {
        let resp = execute_handler(state, principal, body, session).await;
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
    principal_opt: Option<UserPrincipal>,
    body: String,
    session: Option<String>,
) -> Response<Body> {
    let request_type = extract_tag(&body, "RequestType").unwrap_or_default();
    let restrictions = extract_restrictions(&body);
    let catalog_prop = catalog_from_request(&body);
    let requested_catalog = restrictions
        .iter()
        .find(|(k, _)| *k == "CATALOG_NAME")
        .map(|(_, v)| *v)
        .or(catalog_prop.as_deref());
    let model = state
        .model_for_catalog(requested_catalog)
        .unwrap_or_else(|| state.model_snapshot());
    let cube_hint = restrictions
        .iter()
        .find(|(k, _)| *k == "CUBE_NAME")
        .map(|(_, v)| *v);
    let (connector, _) = state.resolve_execution_target(&model, cube_hint);
    let catalog_names = state.catalog_names();
    let catalog_refs: Vec<&str> = catalog_names.iter().map(String::as_str).collect();
    let base_principal = resolve_effective_principal(
        principal_opt,
        state.default_principal.clone(),
        std::env::var("ROLAP_XMLA_ROLE").ok(),
    );
    let requested_effective_user = effective_user_from_request(&body);
    let effective_principal = match resolve_impersonated_principal(
        &state,
        base_principal,
        requested_effective_user.as_deref(),
    ) {
        Ok(p) => p,
        Err(msg) => {
            tracing::warn!(target: "xmla.security", error = %msg, "rejected unauthorized EffectiveUserName on Discover");
            return Response::builder()
                .status(StatusCode::FORBIDDEN)
                .header(header::CONTENT_TYPE, "text/xml")
                .body(Body::from(soap::fault(
                    "XMLA.Security",
                    &msg,
                    session.as_deref(),
                )))
                .unwrap();
        }
    };
    let discovery_role = if effective_principal.is_admin {
        "admin".to_string()
    } else if let Some(def) = &effective_principal.default_role {
        def.clone()
    } else {
        format!(
            "user:{}:{}",
            effective_principal.username,
            effective_principal.allowed_roles.join(",")
        )
    };
    let session = session.as_deref();
    if !state.tabular_enabled() && discover::is_tabular_request(&request_type) {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/xml")
            .body(Body::from(soap::fault(
                "XMLA.Config",
                "Tabular XMLA discovery is disabled on this server",
                session,
            )))
            .unwrap();
    }
    match discover::rowset_with_catalogs_and_cache(
        &model,
        &catalog_refs,
        connector.as_ref(),
        &request_type,
        &restrictions,
        Some(state.cache.as_ref()),
        &discovery_role,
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

async fn execute_handler(
    state: AppState,
    principal_opt: Option<UserPrincipal>,
    body: String,
    session: Option<String>,
) -> Response<Body> {
    let statement = extract_tag(&body, "Statement").unwrap_or_default();
    let session_map = std::collections::BTreeMap::new();
    let runner = crate::runner::QueryRunner::new(&state);
    let request_id = runner.request_id();

    let requested_role = role_from_request(&body);
    let base_principal = resolve_effective_principal(
        principal_opt,
        state.default_principal.clone(),
        std::env::var("ROLAP_XMLA_ROLE").ok(),
    );
    let requested_effective_user = effective_user_from_request(&body);
    let effective_principal = match resolve_impersonated_principal(
        &state,
        base_principal,
        requested_effective_user.as_deref(),
    ) {
        Ok(p) => p,
        Err(msg) => {
            tracing::warn!(target: "xmla.security", error = %msg, "rejected unauthorized EffectiveUserName on Execute");
            let err = execute::ExecuteError::Resolve(msg.clone());
            runner.record_error(None, &statement, &err).await;
            return Response::builder()
                .status(StatusCode::FORBIDDEN)
                .header(header::CONTENT_TYPE, "text/xml")
                .header(crate::audit::REQUEST_ID_HEADER, request_id.to_string())
                .body(Body::from(soap::fault(
                    "XMLA.Security",
                    &msg,
                    session.as_deref(),
                )))
                .unwrap();
        }
    };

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

    let catalog_prop = catalog_from_request(&body);
    let model = match state.model_for_catalog(catalog_prop.as_deref()) {
        Some(m) => m,
        None => {
            let requested = catalog_prop.unwrap_or_default();
            let err = execute::ExecuteError::Resolve(format!("unknown catalog '{requested}'"));
            runner.record_error(None, &statement, &err).await;
            let (status, fault) = fault_for(&err, session.as_deref());
            return Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, "text/xml")
                .header(crate::audit::REQUEST_ID_HEADER, request_id.to_string())
                .body(Body::from(fault))
                .unwrap();
        }
    };

    let cube_hint = crate::audit::cube_from_mdx(&statement);
    let effective_catalog = catalog_prop
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| state.primary_catalog_name());
    let req = crate::runner::QueryRequest {
        model: &model,
        catalog_name: &effective_catalog,
        cube_hint: cube_hint.as_deref(),
        mdx: &statement,
        principal: &effective_principal,
        requested_role: requested_role.as_deref(),
        session: &session_map,
    };
    let is_dax = rolap_dax::is_dax_statement(&statement);
    let is_drillthrough = !is_dax
        && statement
            .trim_start()
            .get(..12)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("DRILLTHROUGH"));

    if is_dax {
        if !state.tabular_enabled() {
            return Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/xml")
                .header(crate::audit::REQUEST_ID_HEADER, request_id.to_string())
                .body(Body::from(soap::fault(
                    "XMLA.Config",
                    "Tabular DAX execution is disabled on this server",
                    session.as_deref(),
                )))
                .unwrap();
        }
        return match runner.run_dax_tabular(req).await {
            Ok(out) => {
                let xml = soap::execute_response(
                    &execute::encode_tabular_rowset(&out.value),
                    session.as_deref(),
                );
                let mut builder = Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/xml")
                    .header(crate::audit::REQUEST_ID_HEADER, out.request_id.to_string());
                if let Some(sql) = out.value.sql.as_deref().filter(|s| !s.is_empty()) {
                    builder = builder.header(SQL_HEADER, crate::sqlheader::encode(sql));
                }
                builder.body(Body::from(xml)).unwrap()
            }
            Err(err) => {
                let (status, fault) = fault_for(&err.error, session.as_deref());
                Response::builder()
                    .status(status)
                    .header(header::CONTENT_TYPE, "text/xml")
                    .header(crate::audit::REQUEST_ID_HEADER, err.request_id.to_string())
                    .body(Body::from(fault))
                    .unwrap()
            }
        };
    }

    if is_drillthrough {
        return match runner.run_drillthrough(req).await {
            Ok(out) => {
                let xml = soap::execute_response(
                    &execute::encode_tabular_rowset(&out.value),
                    session.as_deref(),
                );
                let mut builder = Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/xml")
                    .header(crate::audit::REQUEST_ID_HEADER, out.request_id.to_string());
                if let Some(sql) = out.value.sql.as_deref().filter(|s| !s.is_empty()) {
                    builder = builder.header(SQL_HEADER, crate::sqlheader::encode(sql));
                }
                builder.body(Body::from(xml)).unwrap()
            }
            Err(err) => {
                let (status, fault) = fault_for(&err.error, session.as_deref());
                Response::builder()
                    .status(status)
                    .header(header::CONTENT_TYPE, "text/xml")
                    .header(crate::audit::REQUEST_ID_HEADER, err.request_id.to_string())
                    .body(Body::from(fault))
                    .unwrap()
            }
        };
    }

    match runner
        .run_mdx_xmla_cached(req, Some(state.cache.as_ref()))
        .await
    {
        Ok(out) => {
            let xml = soap::execute_response(&out.value.root_xml, session.as_deref());
            let mut builder = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/xml")
                .header(crate::audit::REQUEST_ID_HEADER, out.request_id.to_string());
            // The generated SQL rides in a header, never the body: Excel and
            // Power BI parse `<ExecuteResponse><return><root>` against the XMLA
            // schema, and they ignore unknown response headers. Putting it in
            // the body would risk the compatibility promise for no gain.
            if let Some(sql) = out.value.sql.as_deref().filter(|s| !s.is_empty()) {
                builder = builder.header(SQL_HEADER, crate::sqlheader::encode(sql));
            }
            builder.body(Body::from(xml)).unwrap()
        }
        Err(err) => {
            let (status, fault) = fault_for(&err.error, session.as_deref());
            Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, "text/xml")
                // Carried on the failure path too: "it failed" is exactly when
                // you go looking for the row, and without the id you have only
                // a timestamp to search on.
                .header(crate::audit::REQUEST_ID_HEADER, err.request_id.to_string())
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

/// The catalog the Execute/Discover `<PropertyList>` asked for, supporting both
/// `<Name>Catalog</Name><Value>...</Value>` and direct `<Catalog>...</Catalog>`.
fn catalog_from_request(xml: &str) -> Option<String> {
    if let Some(val) = extract_properties(xml)
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("catalog"))
        .map(|(_, v)| v.trim().to_string())
        .filter(|c| !c.is_empty())
    {
        return Some(val);
    }
    let start = xml.find("<PropertyList>")? + "<PropertyList>".len();
    let end = xml[start..].find("</PropertyList>")? + start;
    child_value(&xml[start..end], "Catalog")
        .map(|v| v.trim().to_string())
        .filter(|c| !c.is_empty())
}

/// The `EffectiveUserName` property requested in XMLA `<PropertyList>`, if any.
fn effective_user_from_request(xml: &str) -> Option<String> {
    if let Some(val) = extract_properties(xml)
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("effectiveusername"))
        .map(|(_, v)| v.trim().to_string())
        .filter(|u| !u.is_empty())
    {
        return Some(val);
    }
    let mut rest = xml;
    while let Some(start) = rest.find("<PropertyList>") {
        rest = &rest[start + "<PropertyList>".len()..];
        let Some(end) = rest.find("</PropertyList>") else {
            break;
        };
        if let Some(val) = child_value(&rest[..end], "EffectiveUserName")
            .map(|v| v.trim().to_string())
            .filter(|u| !u.is_empty())
        {
            return Some(val);
        }
        rest = &rest[end + "</PropertyList>".len()..];
    }
    None
}

/// Resolve the effective [`UserPrincipal`] for an XMLA request.
///
/// Server deployments always pass `authenticated` via the auth middleware.
/// Unauthenticated library invocations fall back to `state_default`, else a
/// role-locked principal from `ROLAP_XMLA_ROLE`, else a non-admin principal
/// (failing closed on any cube with `roles:`).
fn resolve_effective_principal(
    authenticated: Option<UserPrincipal>,
    state_default: Option<UserPrincipal>,
    deployment_role: Option<String>,
) -> UserPrincipal {
    if let Some(p) = authenticated {
        return p;
    }
    if let Some(p) = state_default {
        return p;
    }
    if let Some(r) = deployment_role.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        return UserPrincipal::with_role("xmla", r);
    }
    if std::env::var("ROLAP_ALLOW_UNRESTRICTED_ADMIN").is_ok_and(|v| v.trim() == "1") {
        UserPrincipal::admin("xmla")
    } else {
        UserPrincipal::restricted("anonymous", Vec::new(), None)
    }
}

/// Enforce `EffectiveUserName` impersonation policy (`ADR-0001` / P3.2):
/// only `is_admin` callers or configured `trusted_service_principals` may pass
/// `EffectiveUserName`; impersonated principals never retain `is_admin`.
fn resolve_impersonated_principal(
    state: &AppState,
    caller: UserPrincipal,
    requested_effective_user: Option<&str>,
) -> Result<UserPrincipal, String> {
    let Some(target) = requested_effective_user
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(caller);
    };
    if !caller.is_admin && !state.is_trusted_service_principal(&caller.username) {
        return Err(format!(
            "principal '{}' is not permitted to impersonate EffectiveUserName",
            caller.username
        ));
    }

    let mut impersonated = match state.directory_user(target) {
        Some(mut dir) => {
            dir.is_admin = false;
            dir
        }
        None => UserPrincipal::restricted(target, Vec::new(), None),
    };
    impersonated
        .session_attrs
        .insert("effective_user".to_string(), target.to_string());
    impersonated
        .session_attrs
        .insert("impersonated_by".to_string(), caller.username);
    Ok(impersonated)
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
        )
        .with_default_principal(UserPrincipal::admin("test"));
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
        )
        .with_default_principal(UserPrincipal::admin("test"));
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
        .with_default_principal(UserPrincipal::admin("test"))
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

    #[test]
    fn resolve_effective_principal_fails_closed_and_locks_roles() {
        // Without authenticated principal, state default, or env role, principal is non-admin.
        let anonymous = resolve_effective_principal(None, None, None);
        assert!(!anonymous.is_admin);
        assert!(anonymous.allowed_roles.is_empty());

        // Deployment role locks principal strictly to that role.
        let deployed = resolve_effective_principal(None, None, Some("RegionalManager".to_string()));
        assert!(!deployed.is_admin);
        assert_eq!(deployed.default_role.as_deref(), Some("RegionalManager"));
        assert_eq!(deployed.allowed_roles, vec!["RegionalManager".to_string()]);

        // Authenticated principal always wins over state default or deployment env.
        let authed = resolve_effective_principal(
            Some(UserPrincipal::with_role("alice", "Analyst")),
            Some(UserPrincipal::admin("fallback")),
            Some("RegionalManager".to_string()),
        );
        assert_eq!(authed.username, "alice");
        assert_eq!(authed.allowed_roles, vec!["Analyst".to_string()]);
        assert!(!authed.is_admin);
    }

    #[tokio::test]
    async fn xmla_rejects_client_role_escalation_and_omitted_role_on_rls_cube() {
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

        // Omitting <Roles> as a non-admin with no role grant on an RLS cube fails closed.
        let body = format!(
            r#"<Execute xmlns="{XL}"><Command><Statement>SELECT {{[Measures].[Unit Sales]}} ON COLUMNS FROM [Sales]</Statement></Command></Execute>"#
        );
        let resp = handle_xmla_with_principal(
            state.clone(),
            Some(UserPrincipal::restricted("bob", Vec::new(), None)),
            headers.clone(),
            body.clone(),
        )
        .await;
        let text = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(text.contains("<faultstring>"), "must fault: {text}");

        // Trying to claim an unauthorized <Roles> tag is also rejected.
        let escalated = format!(
            r#"<Execute xmlns="{XL}"><Command><Statement>SELECT {{[Measures].[Unit Sales]}} ON COLUMNS FROM [Sales]</Statement></Command><Properties><PropertyList><Name>Roles</Name><Value>RegionalManager</Value></PropertyList></Properties></Execute>"#
        );
        let resp = handle_xmla_with_principal(
            state,
            Some(UserPrincipal::with_role("alice", "OtherRole")),
            headers,
            escalated,
        )
        .await;
        let text = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(text.contains("<faultstring>"), "must reject escalation: {text}");
    }

    #[test]
    fn in_flight_registry_tracks_and_cleans_up_on_drop() {
        let reg = InFlightRegistry::default();
        let id = Uuid::new_v4();
        assert_eq!(reg.count(), 0);
        {
            let _guard = reg.register(
                id,
                "Sales".into(),
                Some("clickhouse".into()),
                "SELECT {} ON COLUMNS FROM [Sales]",
            );
            assert_eq!(reg.count(), 1);
            let active = reg.list();
            assert_eq!(active.len(), 1);
            assert_eq!(active[0].request_id, id);
            assert_eq!(active[0].cube, "Sales");
        }
        assert_eq!(reg.count(), 0, "guard drop must unregister request");
        assert!(reg.get(id).is_none());
    }

    struct NamedConnector {
        label: &'static str,
        seen_sql: std::sync::Mutex<Vec<String>>,
    }

    impl NamedConnector {
        fn new(label: &'static str) -> Self {
            Self {
                label,
                seen_sql: std::sync::Mutex::new(Vec::new()),
            }
        }
        fn calls(&self) -> usize {
            self.seen_sql.lock().unwrap().len()
        }
    }

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for NamedConnector {
        async fn execute(
            &self,
            sql: &str,
        ) -> Result<Vec<arrow::record_batch::RecordBatch>, rolap_connector::Error> {
            self.seen_sql.lock().unwrap().push(sql.to_string());
            Ok(Vec::new())
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                dialect_id: self.label,
                ..Capabilities::default()
            }
        }
        fn name(&self) -> &'static str {
            self.label
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn multi_catalog_and_path_a_vs_path_b_routing_in_xmla() {
        let primary_conn = Arc::new(NamedConnector::new("clickhouse"));
        let doris_conn = Arc::new(NamedConnector::new("doris"));
        let duckdb_conn = Arc::new(NamedConnector::new("duckdb"));

        let state = AppState::from_parts(
            Arc::new(model()),
            primary_conn.clone(),
            default_schema_path(),
            Instant::now(),
        )
        .with_default_principal(UserPrincipal::admin("test"));
        state.register_datasource(
            DatasourceConfig {
                name: "doris_fin".to_string(),
                kind: rolap_semantic::DatasourceKind::Doris,
                endpoint: "http://doris:8030".to_string(),
                database: "finance".to_string(),
                username: String::new(),
                password_ref: None,
                options: Default::default(),
            },
            Some(doris_conn.clone()),
        );
        state.register_datasource(
            DatasourceConfig {
                name: "iceberg_lake".to_string(),
                kind: rolap_semantic::DatasourceKind::IcebergRest,
                endpoint: "http://polaris:8181".to_string(),
                database: "lake".to_string(),
                username: String::new(),
                password_ref: None,
                options: Default::default(),
            },
            None,
        );
        state.register_connector("duckdb_federated", duckdb_conn.clone());

        // Point Finance cube at Doris (Path A) and create a Lakehouse model.
        let doris_yaml = include_str!("../../../crates/rolap-ir/tests/fixtures/foodmart.yaml")
            .replace("datasource: clickhouse", "datasource: doris_fin")
            .replace("name: Sales", "name: FinanceSales");
        let finance_model = SemanticModel::load_str(&doris_yaml, "finance.yaml").unwrap();
        state.register_catalog("Finance", finance_model, None);

        let lake_yaml = include_str!("../../../crates/rolap-ir/tests/fixtures/foodmart.yaml")
            .replace("datasource: clickhouse", "datasource: iceberg_lake")
            .replace("name: Sales", "name: LakeSales");
        let lake_model = SemanticModel::load_str(&lake_yaml, "lake.yaml").unwrap();
        state.register_catalog("Lakehouse", lake_model, None);

        let (_status, cat_xml) = xmla(
            &state,
            "Discover",
            &discover("MDSCHEMA_CATALOGS", ""),
        )
        .await;
        assert!(cat_xml.contains("<CATALOG_NAME>FoodMart</CATALOG_NAME>"));
        assert!(cat_xml.contains("<CATALOG_NAME>Finance</CATALOG_NAME>"));
        assert!(cat_xml.contains("<CATALOG_NAME>Lakehouse</CATALOG_NAME>"));

        // Execute against Finance -> Path A routes to doris_conn.
        let (status, _) = xmla(
            &state,
            "Execute",
            r#"<Execute xmlns="urn:schemas-microsoft-com:xml-analysis"><Command><Statement>SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [FinanceSales]</Statement></Command><Properties><PropertyList><Catalog>Finance</Catalog></PropertyList></Properties></Execute>"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(doris_conn.calls(), 1);
        assert_eq!(duckdb_conn.calls(), 0);

        // Execute against Lakehouse -> Path B routes to duckdb_conn.
        let (status, _) = xmla(
            &state,
            "Execute",
            r#"<Execute xmlns="urn:schemas-microsoft-com:xml-analysis"><Command><Statement>SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [LakeSales]</Statement></Command><Properties><PropertyList><Catalog>Lakehouse</Catalog></PropertyList></Properties></Execute>"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(duckdb_conn.calls(), 1);
    }

    #[tokio::test]
    async fn xmla_execute_caches_l3_isolates_roles_and_session_attrs_and_invalidates_on_reload() {
        let conn = Arc::new(NamedConnector::new("clickhouse"));
        let state = AppState::from_parts(
            Arc::new(model()),
            conn.clone(),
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
        let mdx_body = r#"<Execute xmlns="urn:schemas-microsoft-com:xml-analysis"><Command><Statement>SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]</Statement></Command></Execute>"#.to_string();

        let usa_principal = UserPrincipal::with_role("alice", "RegionalManager")
            .with_session_attr("store_country", "USA");
        let canada_principal = UserPrincipal::with_role("carol", "RegionalManager")
            .with_session_attr("store_country", "Canada");

        // 1. First query executes on backend (cache miss).
        let resp1 = handle_xmla_with_principal(
            state.clone(),
            Some(usa_principal.clone()),
            headers.clone(),
            mdx_body.clone(),
        )
        .await;
        assert_eq!(resp1.status(), StatusCode::OK);
        assert_eq!(conn.calls(), 1);

        // 2. Identical principal/query hits L3 cache (backend NOT called again).
        let resp2 = handle_xmla_with_principal(
            state.clone(),
            Some(usa_principal.clone()),
            headers.clone(),
            mdx_body.clone(),
        )
        .await;
        assert_eq!(resp2.status(), StatusCode::OK);
        assert_eq!(conn.calls(), 1);
        assert_eq!(state.cache().stats().l3_results.hits, 1);

        // 3. Same role with different $user.* session attribute MUST NOT hit USA's cache entry.
        let resp3 = handle_xmla_with_principal(
            state.clone(),
            Some(canada_principal),
            headers.clone(),
            mdx_body.clone(),
        )
        .await;
        assert_eq!(resp3.status(), StatusCode::OK);
        assert_eq!(conn.calls(), 2, "different $user.* claims must never share cache entries");

        // 4. Replacing the model invalidates the catalog cache, forcing fresh execution.
        state.replace_model(model());
        let resp4 = handle_xmla_with_principal(
            state.clone(),
            Some(usa_principal),
            headers,
            mdx_body,
        )
        .await;
        assert_eq!(resp4.status(), StatusCode::OK);
        assert_eq!(conn.calls(), 3, "replace_model must invalidate catalog cache");
    }

    #[tokio::test]
    async fn effective_user_name_allows_trusted_service_and_forbids_untrusted_callers() {
        let conn = Arc::new(NamedConnector::new("clickhouse"));
        let dir_alice = UserPrincipal::with_role("alice@corp.local", "RegionalManager")
            .with_session_attr("store_country", "USA");
        let state = AppState::from_parts(
            Arc::new(model()),
            conn.clone(),
            default_schema_path(),
            Instant::now(),
        )
        .with_trusted_service_principals(vec!["pbi_gateway".to_string()])
        .with_directory_users(vec![dir_alice]);

        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "SOAPAction",
            "\"urn:schemas-microsoft-com:xml-analysis:Execute\""
                .parse()
                .unwrap(),
        );
        let body = r#"<Execute xmlns="urn:schemas-microsoft-com:xml-analysis"><Command><Statement>SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]</Statement></Command><Properties><PropertyList><EffectiveUserName>alice@corp.local</EffectiveUserName></PropertyList></Properties></Execute>"#.to_string();

        // Untrusted non-admin caller attempting EffectiveUserName -> 403 Forbidden.
        let regular_caller = UserPrincipal::with_role("mallory", "RegionalManager");
        let forbidden = handle_xmla_with_principal(
            state.clone(),
            Some(regular_caller),
            headers.clone(),
            body.clone(),
        )
        .await;
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
        assert_eq!(conn.calls(), 0);

        // Trusted service principal succeeds and binds alice's directory RLS attributes.
        let gateway_caller = UserPrincipal::restricted("pbi_gateway", Vec::new(), None);
        let allowed = handle_xmla_with_principal(
            state,
            Some(gateway_caller),
            headers,
            body,
        )
        .await;
        assert_eq!(allowed.status(), StatusCode::OK);
        assert_eq!(conn.calls(), 1);
    }

    #[tokio::test]
    async fn dax_execute_and_ms_binxml_route_work_with_effective_user_rls() {
        use tower::ServiceExt;

        let conn = Arc::new(NamedConnector::new("clickhouse"));
        let dir_alice = UserPrincipal::with_role("alice@corp.local", "RegionalManager")
            .with_session_attr("store_country", "Canada");
        let state = AppState::from_parts(
            Arc::new(model()),
            conn.clone(),
            default_schema_path(),
            Instant::now(),
        )
        .with_trusted_service_principals(vec!["pbi_gateway".to_string()])
        .with_directory_users(vec![dir_alice]);

        let soap = r#"<Execute xmlns="urn:schemas-microsoft-com:xml-analysis"><Command><Statement>EVALUATE TOPN(5, SUMMARIZECOLUMNS('Time'[Year], "Sales", [Unit Sales]), [Sales], 0)</Statement></Command><Properties><PropertyList><Catalog>FoodMart</Catalog><EffectiveUserName>alice@corp.local</EffectiveUserName></PropertyList></Properties></Execute>"#;
        let encoded_req = crate::binxml::encode(soap).unwrap();
        let app = router(state).layer(Extension(UserPrincipal::restricted(
            "pbi_gateway",
            Vec::new(),
            None,
        )));

        let req = axum::http::Request::builder()
            .method("POST")
            .uri("/xmla")
            .header("SOAPAction", "\"urn:schemas-microsoft-com:xml-analysis:Execute\"")
            .header(header::CONTENT_TYPE, crate::binxml::MS_BINXML_CONTENT_TYPE)
            .header(header::ACCEPT, crate::binxml::MS_BINXML_CONTENT_TYPE)
            .body(Body::from(encoded_req))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some(crate::binxml::MS_BINXML_CONTENT_TYPE)
        );
        let resp_bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let decoded = crate::binxml::decode(&resp_bytes).unwrap();
        assert!(decoded.contains("ExecuteResponse"), "{decoded}");
        assert!(decoded.contains("sql:field=\"Time[Year]\""), "{decoded}");
        let recorded_sql = conn.seen_sql.lock().unwrap().clone();
        assert_eq!(recorded_sql.len(), 1);
        assert!(recorded_sql[0].contains("Canada"), "{recorded_sql:?}");
        assert!(recorded_sql[0].contains("LIMIT 5"), "{recorded_sql:?}");
    }
}
