//! Apache Arrow Flight SQL DirectQuery Server (`ADR-0018`, P3.1).
//!
//! Exposes OLAP semantic cubes over Apache Arrow Flight SQL gRPC so Power BI
//! Desktop / Power BI Service (`.mez` custom connector + `Odbc`/`Arrow Flight`)
//! and BI/Python clients execute DirectQuery SQL without any raw warehouse
//! bypass. Every SQL query translates through `rolap-pgwire::translate_cube_sql`
//! into `rolap-ir` + `QueryRunner`, enforcing `ADR-0001` row-level security,
//! `rolap-governor` guardrails, and `query_log` auditing.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use arrow::array::{BooleanArray, Float64Array, Int64Array, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use arrow_flight::encode::FlightDataEncoderBuilder;
use arrow_flight::flight_service_server::{FlightService, FlightServiceServer};
use arrow_flight::sql::metadata::SqlInfoDataBuilder;
use arrow_flight::sql::server::FlightSqlService;
use arrow_flight::sql::{
    CommandGetCatalogs, CommandGetDbSchemas, CommandGetSqlInfo, CommandGetTableTypes,
    CommandGetTables, CommandStatementQuery, ProstMessageExt, SqlInfo, TicketStatementQuery,
};
use arrow_flight::{
    FlightDescriptor, FlightEndpoint, FlightInfo, HandshakeRequest, HandshakeResponse, Ticket,
};
use chrono::Utc;
use futures_util::{stream, Stream, StreamExt};
use prost::bytes::Bytes;
use prost::Message;
use rolap_audit::{EventDispatcher, EventStatus, EventType, SystemEvent};
use rolap_pgwire::{
    translate_cube_sql, OrderBySpec, PgColumnDef, PgError, TranslatedPlan,
};
use rolap_semantic::rbac::UserPrincipal;
use rolap_xmla::execute::{self, ExecuteError};
use rolap_xmla::routes::AppState;
use rolap_xmla::runner::{QueryRequest, QueryRunner};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tonic::metadata::{MetadataMap, MetadataValue};
use tonic::transport::{Identity, Server, ServerTlsConfig};
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;

const MAX_SESSION_TOKENS: usize = 4096;
const MAX_STATEMENT_HANDLES: usize = 4096;
const MAX_RECENT_SAMPLES: usize = 128;

/// Single instrumented Arrow Flight SQL stream / operation timing sample.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlightStreamSample {
    pub id: String,
    pub operation: String,
    pub protocol: String,
    pub request_id: Option<String>,
    pub actor: String,
    pub catalog: String,
    pub cube: String,
    pub sql_preview: String,
    pub status: String,
    pub error_message: Option<String>,
    pub started_at: String,
    pub auth_ms: f64,
    pub plan_ms: f64,
    pub exec_ms: f64,
    pub encode_ms: f64,
    pub ttfb_ms: f64,
    pub total_ms: f64,
    pub rows: usize,
    pub batches: usize,
    pub ipc_bytes: u64,
    pub throughput_mb_s: f64,
}

/// Average per-stage durations across recorded streams.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FlightStageAverages {
    pub auth_ms: f64,
    pub plan_ms: f64,
    pub exec_ms: f64,
    pub encode_ms: f64,
}

/// Aggregated Arrow Flight SQL telemetry snapshot served over `/flight/diagnostics`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FlightDiagnosticsSnapshot {
    pub enabled: bool,
    pub listener_active: bool,
    pub bind: Option<String>,
    pub endpoint_uri: Option<String>,
    pub tls_enabled: bool,
    pub active_sessions: usize,
    pub statement_handles: usize,
    pub total_streams: u64,
    pub error_streams: u64,
    pub total_handshakes: u64,
    pub total_rows: u64,
    pub total_ipc_bytes: u64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub avg_ms: f64,
    pub min_ms: f64,
    pub max_ms: f64,
    pub avg_ttfb_ms: f64,
    pub avg_throughput_mb_s: f64,
    pub stage_averages: FlightStageAverages,
    pub recent_streams: Vec<FlightStreamSample>,
}

/// Thread-safe Arrow Flight SQL stream latency & throughput telemetry store.
#[derive(Debug)]
pub struct FlightMetrics {
    enabled: AtomicBool,
    listener_active: AtomicBool,
    tls_enabled: AtomicBool,
    bind: RwLock<Option<String>>,
    active_sessions: AtomicUsize,
    statement_handles: AtomicUsize,
    total_streams: AtomicU64,
    error_streams: AtomicU64,
    total_handshakes: AtomicU64,
    total_rows: AtomicU64,
    total_ipc_bytes: AtomicU64,
    recent: RwLock<VecDeque<FlightStreamSample>>,
}

impl Default for FlightMetrics {
    fn default() -> Self {
        Self::new(None, false, false)
    }
}

impl FlightMetrics {
    pub fn new(bind: Option<String>, tls_enabled: bool, enabled: bool) -> Self {
        Self {
            enabled: AtomicBool::new(enabled),
            listener_active: AtomicBool::new(false),
            tls_enabled: AtomicBool::new(tls_enabled),
            bind: RwLock::new(bind),
            active_sessions: AtomicUsize::new(0),
            statement_handles: AtomicUsize::new(0),
            total_streams: AtomicU64::new(0),
            error_streams: AtomicU64::new(0),
            total_handshakes: AtomicU64::new(0),
            total_rows: AtomicU64::new(0),
            total_ipc_bytes: AtomicU64::new(0),
            recent: RwLock::new(VecDeque::with_capacity(MAX_RECENT_SAMPLES)),
        }
    }

    pub fn set_listener_active(&self, active: bool) {
        self.listener_active.store(active, Ordering::Relaxed);
        if active {
            self.enabled.store(true, Ordering::Relaxed);
        }
    }

    pub fn set_bind(&self, bind: Option<String>, tls_enabled: bool) {
        self.tls_enabled.store(tls_enabled, Ordering::Relaxed);
        self.enabled.store(bind.is_some(), Ordering::Relaxed);
        let mut guard = self.bind.write().unwrap_or_else(|p| p.into_inner());
        *guard = bind;
    }

    pub fn set_session_count(&self, count: usize) {
        self.active_sessions.store(count, Ordering::Relaxed);
    }

    pub fn set_handle_count(&self, count: usize) {
        self.statement_handles.store(count, Ordering::Relaxed);
    }

    pub fn record_handshake(&self) {
        self.total_handshakes.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_sample(&self, sample: FlightStreamSample) {
        self.total_streams.fetch_add(1, Ordering::Relaxed);
        if sample.status != "ok" {
            self.error_streams.fetch_add(1, Ordering::Relaxed);
        }
        self.total_rows
            .fetch_add(sample.rows as u64, Ordering::Relaxed);
        self.total_ipc_bytes
            .fetch_add(sample.ipc_bytes, Ordering::Relaxed);
        let mut guard = self.recent.write().unwrap_or_else(|p| p.into_inner());
        guard.push_front(sample);
        while guard.len() > MAX_RECENT_SAMPLES {
            guard.pop_back();
        }
    }

    pub fn snapshot(&self) -> FlightDiagnosticsSnapshot {
        let bind = self.bind.read().unwrap_or_else(|p| p.into_inner()).clone();
        let tls_enabled = self.tls_enabled.load(Ordering::Relaxed);
        let endpoint_uri = bind.as_ref().map(|addr| {
            let scheme = if tls_enabled { "grpc+tls" } else { "grpc" };
            format!("{scheme}://{addr}")
        });
        let recent_streams: Vec<FlightStreamSample> = self
            .recent
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .cloned()
            .collect();

        let metric_pool: Vec<&FlightStreamSample> = {
            let ok_only: Vec<&FlightStreamSample> =
                recent_streams.iter().filter(|s| s.status == "ok").collect();
            if ok_only.is_empty() {
                recent_streams.iter().collect()
            } else {
                ok_only
            }
        };

        let mut totals: Vec<f64> = metric_pool
            .iter()
            .map(|s| s.total_ms.max(0.0))
            .collect();
        totals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

        let n = totals.len();
        let (p50_ms, p95_ms, p99_ms, avg_ms, min_ms, max_ms) = if n == 0 {
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
        } else {
            let sum: f64 = totals.iter().sum();
            (
                percentile_nearest(&totals, 50.0),
                percentile_nearest(&totals, 95.0),
                percentile_nearest(&totals, 99.0),
                round3(sum / n as f64),
                round3(totals[0]),
                round3(totals[n - 1]),
            )
        };

        let (avg_ttfb_ms, avg_throughput_mb_s, stage_averages) = if metric_pool.is_empty() {
            (0.0, 0.0, FlightStageAverages::default())
        } else {
            let len = metric_pool.len() as f64;
            let ttfb_sum: f64 = metric_pool.iter().map(|s| s.ttfb_ms).sum();
            let tp_items: Vec<f64> = metric_pool
                .iter()
                .filter(|s| s.throughput_mb_s > 0.0)
                .map(|s| s.throughput_mb_s)
                .collect();
            let tp_avg = if tp_items.is_empty() {
                0.0
            } else {
                round3(tp_items.iter().sum::<f64>() / tp_items.len() as f64)
            };
            let auth_sum: f64 = metric_pool.iter().map(|s| s.auth_ms).sum();
            let plan_sum: f64 = metric_pool.iter().map(|s| s.plan_ms).sum();
            let exec_sum: f64 = metric_pool.iter().map(|s| s.exec_ms).sum();
            let enc_sum: f64 = metric_pool.iter().map(|s| s.encode_ms).sum();
            (
                round3(ttfb_sum / len),
                tp_avg,
                FlightStageAverages {
                    auth_ms: round3(auth_sum / len),
                    plan_ms: round3(plan_sum / len),
                    exec_ms: round3(exec_sum / len),
                    encode_ms: round3(enc_sum / len),
                },
            )
        };

        FlightDiagnosticsSnapshot {
            enabled: self.enabled.load(Ordering::Relaxed),
            listener_active: self.listener_active.load(Ordering::Relaxed),
            bind,
            endpoint_uri,
            tls_enabled,
            active_sessions: self.active_sessions.load(Ordering::Relaxed),
            statement_handles: self.statement_handles.load(Ordering::Relaxed),
            total_streams: self.total_streams.load(Ordering::Relaxed),
            error_streams: self.error_streams.load(Ordering::Relaxed),
            total_handshakes: self.total_handshakes.load(Ordering::Relaxed),
            total_rows: self.total_rows.load(Ordering::Relaxed),
            total_ipc_bytes: self.total_ipc_bytes.load(Ordering::Relaxed),
            p50_ms,
            p95_ms,
            p99_ms,
            avg_ms,
            min_ms,
            max_ms,
            avg_ttfb_ms,
            avg_throughput_mb_s,
            stage_averages,
            recent_streams,
        }
    }
}

fn round3(v: f64) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    (v * 1000.0).round() / 1000.0
}

fn elapsed_ms(started: Instant) -> f64 {
    round3(started.elapsed().as_secs_f64() * 1000.0)
}

fn calc_throughput_mb_s(bytes: u64, total_ms: f64) -> f64 {
    if bytes == 0 || total_ms <= 0.0 {
        return 0.0;
    }
    let mib = bytes as f64 / (1024.0 * 1024.0);
    let secs = (total_ms / 1000.0).max(0.000_05);
    round3(mib / secs)
}

fn percentile_nearest(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((pct / 100.0) * (sorted.len() as f64))
        .ceil()
        .saturating_sub(1.0)
        .min((sorted.len() - 1) as f64) as usize;
    round3(sorted[idx])
}

fn sql_preview_text(sql: &str) -> String {
    let compact: String = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() > 160 {
        let mut s: String = compact.chars().take(157).collect();
        s.push_str("...");
        s
    } else {
        compact
    }
}

/// Transport-neutral authentication hook implemented by `rolap-server`
/// (supports `ROLAP_USERS_JSON` / `[[users]]` Basic credentials + OIDC/HS256 JWTs).
#[async_trait::async_trait]
pub trait FlightAuthenticator: Send + Sync {
    fn authenticate_basic(&self, username: &str, password: &str) -> Option<UserPrincipal>;
    async fn authenticate_bearer(&self, token: &str) -> Option<UserPrincipal>;
}

#[derive(Clone)]
pub struct RolapFlightSqlService {
    app: AppState,
    auth: Arc<dyn FlightAuthenticator>,
    dispatcher: Option<Arc<EventDispatcher>>,
    sessions: Arc<RwLock<HashMap<String, UserPrincipal>>>,
    handles: Arc<RwLock<HashMap<String, String>>>,
    metrics: Arc<FlightMetrics>,
}

impl RolapFlightSqlService {
    pub fn new(
        app: AppState,
        auth: Arc<dyn FlightAuthenticator>,
        dispatcher: Option<Arc<EventDispatcher>>,
    ) -> Self {
        Self::with_metrics(app, auth, dispatcher, Arc::new(FlightMetrics::default()))
    }

    pub fn with_metrics(
        app: AppState,
        auth: Arc<dyn FlightAuthenticator>,
        dispatcher: Option<Arc<EventDispatcher>>,
        metrics: Arc<FlightMetrics>,
    ) -> Self {
        Self {
            app,
            auth,
            dispatcher,
            sessions: Arc::new(RwLock::new(HashMap::new())),
            handles: Arc::new(RwLock::new(HashMap::new())),
            metrics,
        }
    }

    pub fn metrics(&self) -> Arc<FlightMetrics> {
        self.metrics.clone()
    }

    pub fn into_flight_server(self) -> FlightServiceServer<Self> {
        FlightServiceServer::new(self)
    }

    fn issue_session_token(&self, principal: UserPrincipal) -> String {
        let token = format!("rfs_{}", Uuid::new_v4().simple());
        let len = {
            let mut guard = self.sessions.write().unwrap_or_else(|p| p.into_inner());
            if guard.len() >= MAX_SESSION_TOKENS {
                if let Some(oldest_key) = guard.keys().next().cloned() {
                    guard.remove(&oldest_key);
                }
            }
            guard.insert(token.clone(), principal);
            guard.len()
        };
        self.metrics.set_session_count(len);
        token
    }

    fn store_statement_handle(&self, sql: &str) -> String {
        let handle = format!("stmt_{}", Uuid::new_v4().simple());
        let len = {
            let mut guard = self.handles.write().unwrap_or_else(|p| p.into_inner());
            if guard.len() >= MAX_STATEMENT_HANDLES {
                if let Some(oldest_key) = guard.keys().next().cloned() {
                    guard.remove(&oldest_key);
                }
            }
            guard.insert(handle.clone(), sql.to_string());
            guard.len()
        };
        self.metrics.set_handle_count(len);
        handle
    }

    fn resolve_statement_handle(&self, handle_bytes: &[u8]) -> Result<String, Status> {
        let raw = std::str::from_utf8(handle_bytes)
            .map_err(|_| Status::invalid_argument("statement_handle is not valid UTF-8"))?;
        let guard = self.handles.read().unwrap_or_else(|p| p.into_inner());
        if let Some(sql) = guard.get(raw) {
            return Ok(sql.clone());
        }
        if raw.starts_with("stmt_") {
            return Err(Status::not_found("unknown or expired Flight SQL statement handle"));
        }
        Ok(raw.to_string())
    }

    async fn authenticate_metadata(&self, metadata: &MetadataMap) -> Result<UserPrincipal, Status> {
        let auth_val = metadata
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .ok_or_else(|| Status::unauthenticated("missing authorization metadata"))?;

        if let Some(token) = auth_val
            .strip_prefix("Bearer ")
            .or_else(|| auth_val.strip_prefix("bearer "))
            .map(str::trim)
        {
            if let Some(session_principal) = self
                .sessions
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .get(token)
                .cloned()
            {
                return Ok(session_principal);
            }
            return self
                .auth
                .authenticate_bearer(token)
                .await
                .ok_or_else(|| Status::unauthenticated("invalid bearer token"));
        }

        if let Some(encoded) = auth_val
            .strip_prefix("Basic ")
            .or_else(|| auth_val.strip_prefix("basic "))
            .map(str::trim)
        {
            let decoded = base64_decode(encoded)
                .ok_or_else(|| Status::unauthenticated("malformed Basic auth encoding"))?;
            let text = String::from_utf8(decoded)
                .map_err(|_| Status::unauthenticated("Basic auth is not valid UTF-8"))?;
            let (user, pass) = text
                .split_once(':')
                .ok_or_else(|| Status::unauthenticated("Basic auth missing separator"))?;
            return self
                .auth
                .authenticate_basic(user, pass)
                .ok_or_else(|| Status::unauthenticated("invalid username or password"));
        }

        Err(Status::unauthenticated("unsupported authorization scheme"))
    }

    async fn authenticate_handshake(
        &self,
        metadata: &MetadataMap,
        payload: &[u8],
    ) -> Result<UserPrincipal, Status> {
        if metadata.get("authorization").is_some() {
            return self.authenticate_metadata(metadata).await;
        }
        let text = std::str::from_utf8(payload)
            .map_err(|_| Status::unauthenticated("handshake payload is not valid UTF-8"))?
            .trim();
        if let Some(token) = text
            .strip_prefix("Bearer ")
            .or_else(|| text.strip_prefix("bearer "))
            .map(str::trim)
        {
            return self
                .auth
                .authenticate_bearer(token)
                .await
                .ok_or_else(|| Status::unauthenticated("invalid handshake bearer token"));
        }
        if let Some(encoded) = text
            .strip_prefix("Basic ")
            .or_else(|| text.strip_prefix("basic "))
            .map(str::trim)
        {
            let decoded = base64_decode(encoded)
                .ok_or_else(|| Status::unauthenticated("malformed handshake Basic auth"))?;
            let creds = String::from_utf8(decoded)
                .map_err(|_| Status::unauthenticated("handshake Basic auth is not UTF-8"))?;
            let (u, p) = creds
                .split_once(':')
                .ok_or_else(|| Status::unauthenticated("handshake credentials missing ':'"))?;
            return self
                .auth
                .authenticate_basic(u, p)
                .ok_or_else(|| Status::unauthenticated("invalid credentials"));
        }
        if let Some((u, p)) = text.split_once(':') {
            return self
                .auth
                .authenticate_basic(u, p)
                .ok_or_else(|| Status::unauthenticated("invalid credentials"));
        }
        Err(Status::unauthenticated("Flight SQL handshake requires credentials"))
    }
}

/// Start an Arrow Flight SQL DirectQuery gRPC server on `addr` with optional TLS.
pub async fn serve(
    addr: SocketAddr,
    app: AppState,
    auth: Arc<dyn FlightAuthenticator>,
    dispatcher: Option<Arc<EventDispatcher>>,
    tls_pem: Option<(Vec<u8>, Vec<u8>)>,
) -> anyhow::Result<()> {
    let metrics = Arc::new(FlightMetrics::new(
        Some(addr.to_string()),
        tls_pem.is_some(),
        true,
    ));
    serve_with_metrics(addr, app, auth, dispatcher, tls_pem, metrics).await
}

/// Start an Arrow Flight SQL DirectQuery gRPC server publishing live telemetry into `metrics`.
pub async fn serve_with_metrics(
    addr: SocketAddr,
    app: AppState,
    auth: Arc<dyn FlightAuthenticator>,
    dispatcher: Option<Arc<EventDispatcher>>,
    tls_pem: Option<(Vec<u8>, Vec<u8>)>,
    metrics: Arc<FlightMetrics>,
) -> anyhow::Result<()> {
    metrics.set_bind(Some(addr.to_string()), tls_pem.is_some());
    metrics.set_listener_active(true);
    let service = RolapFlightSqlService::with_metrics(app, auth, dispatcher, metrics.clone());
    let mut builder = Server::builder();
    if let Some((cert, key)) = tls_pem {
        let tls = ServerTlsConfig::new().identity(Identity::from_pem(cert, key));
        builder = builder.tls_config(tls)?;
    }
    tracing::info!(target: "flight", bind = %addr, "Arrow Flight SQL DirectQuery server listening");
    let res = builder
        .add_service(FlightServiceServer::new(service))
        .serve(addr)
        .await;
    metrics.set_listener_active(false);
    res.map_err(|e| anyhow::anyhow!("Arrow Flight SQL server stopped: {e}"))
}

/// Build a default read-only DirectQuery probe SQL statement targeting the first cube.
pub fn default_probe_sql(app: &AppState, catalog: Option<&str>, cube_hint: Option<&str>) -> String {
    let resolved_cat = catalog
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| app.primary_catalog_name());
    if let Some(model) = app.model_for_catalog(Some(&resolved_cat)) {
        let target_cube = cube_hint
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|name| model.cubes().iter().find(|c| c.name.eq_ignore_ascii_case(name)))
            .or_else(|| model.cubes().first());
        if let Some(cube) = target_cube {
            let dim_col = cube
                .dimensions
                .first()
                .and_then(|d| d.hierarchies.first())
                .and_then(|h| h.levels.first())
                .map(|l| l.name.clone());
            let measure_col = cube.measures.first().map(|m| m.name.clone());
            match (dim_col, measure_col) {
                (Some(dim), Some(meas)) => {
                    return format!(
                        "SELECT \"{dim}\", \"{meas}\" FROM \"{}\" LIMIT 50",
                        cube.name
                    );
                }
                (None, Some(meas)) => {
                    return format!("SELECT \"{meas}\" FROM \"{}\" LIMIT 50", cube.name);
                }
                _ => {}
            }
        }
    }
    "SELECT 1".to_string()
}

/// Execute an in-process Arrow Flight SQL pipeline probe (`SQL -> IR -> QueryRunner -> Arrow IPC`)
/// and record exact stage timings and encoded IPC byte payload size into [`FlightMetrics`].
pub async fn run_flight_probe(
    app: &AppState,
    metrics: &Arc<FlightMetrics>,
    sql: Option<&str>,
    catalog: Option<&str>,
    cube_hint: Option<&str>,
    principal: &UserPrincipal,
) -> FlightStreamSample {
    let t_total = Instant::now();
    let started_at = Utc::now().to_rfc3339();
    let effective_sql = sql
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| default_probe_sql(app, catalog, cube_hint));
    let preview = sql_preview_text(&effective_sql);
    let default_cat = catalog
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| app.primary_catalog_name());
    let default_cube = cube_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("-");

    // Auth stage: verify principal identity & context creation
    let t_auth = Instant::now();
    let actor = format!("probe:{}", principal.username);
    let auth_ms = elapsed_ms(t_auth);

    // Plan stage: translate BI SQL -> MDX / OLAP-IR
    let t_plan = Instant::now();
    let plan = match translate_cube_sql(app, &effective_sql) {
        Ok(p) => p,
        Err(err) => {
            let plan_ms = elapsed_ms(t_plan);
            let total_ms = elapsed_ms(t_total);
            let sample = FlightStreamSample {
                id: Uuid::new_v4().to_string(),
                operation: "stream_probe".to_string(),
                protocol: "arrow_flight_sql".to_string(),
                request_id: None,
                actor,
                catalog: default_cat,
                cube: default_cube.to_string(),
                sql_preview: preview,
                status: "error".to_string(),
                error_message: Some(err.to_string()),
                started_at,
                auth_ms,
                plan_ms,
                exec_ms: 0.0,
                encode_ms: 0.0,
                ttfb_ms: total_ms,
                total_ms,
                rows: 0,
                batches: 0,
                ipc_bytes: 0,
                throughput_mb_s: 0.0,
            };
            metrics.record_sample(sample.clone());
            return sample;
        }
    };
    let plan_ms = elapsed_ms(t_plan);

    match plan {
        TranslatedPlan::Noop { .. } => {
            let total_ms = elapsed_ms(t_total);
            let sample = FlightStreamSample {
                id: Uuid::new_v4().to_string(),
                operation: "stream_probe".to_string(),
                protocol: "arrow_flight_sql".to_string(),
                request_id: None,
                actor,
                catalog: default_cat,
                cube: "-".to_string(),
                sql_preview: preview,
                status: "ok".to_string(),
                error_message: None,
                started_at,
                auth_ms,
                plan_ms,
                exec_ms: 0.0,
                encode_ms: 0.0,
                ttfb_ms: total_ms,
                total_ms,
                rows: 0,
                batches: 0,
                ipc_bytes: 0,
                throughput_mb_s: 0.0,
            };
            metrics.record_sample(sample.clone());
            sample
        }
        TranslatedPlan::StaticResult { columns, rows, .. } => {
            let t_encode = Instant::now();
            let schema = Arc::new(schema_from_pg_defs(&columns));
            let row_count = rows.len();
            match static_rows_to_record_batch(schema.clone(), &columns, &rows) {
                Ok(batch) => {
                    let (frames, ipc_bytes, encode_err) =
                        drain_encoded_ipc_metrics(schema, vec![batch]).await;
                    let encode_ms = elapsed_ms(t_encode);
                    let total_ms = elapsed_ms(t_total);
                    let (status, error_message) = match encode_err {
                        None => ("ok".to_string(), None),
                        Some(msg) => ("error".to_string(), Some(msg)),
                    };
                    let sample = FlightStreamSample {
                        id: Uuid::new_v4().to_string(),
                        operation: "stream_probe".to_string(),
                        protocol: "arrow_flight_sql".to_string(),
                        request_id: None,
                        actor,
                        catalog: default_cat,
                        cube: "metadata".to_string(),
                        sql_preview: preview,
                        status,
                        error_message,
                        started_at,
                        auth_ms,
                        plan_ms,
                        exec_ms: 0.0,
                        encode_ms,
                        ttfb_ms: round3(auth_ms + plan_ms),
                        total_ms,
                        rows: row_count,
                        batches: frames,
                        ipc_bytes,
                        throughput_mb_s: calc_throughput_mb_s(ipc_bytes, total_ms),
                    };
                    metrics.record_sample(sample.clone());
                    sample
                }
                Err(err) => {
                    let encode_ms = elapsed_ms(t_encode);
                    let total_ms = elapsed_ms(t_total);
                    let sample = FlightStreamSample {
                        id: Uuid::new_v4().to_string(),
                        operation: "stream_probe".to_string(),
                        protocol: "arrow_flight_sql".to_string(),
                        request_id: None,
                        actor,
                        catalog: default_cat,
                        cube: "metadata".to_string(),
                        sql_preview: preview,
                        status: "error".to_string(),
                        error_message: Some(err.to_string()),
                        started_at,
                        auth_ms,
                        plan_ms,
                        exec_ms: 0.0,
                        encode_ms,
                        ttfb_ms: total_ms,
                        total_ms,
                        rows: 0,
                        batches: 0,
                        ipc_bytes: 0,
                        throughput_mb_s: 0.0,
                    };
                    metrics.record_sample(sample.clone());
                    sample
                }
            }
        }
        TranslatedPlan::CubeQuery {
            catalog: resolved_cat,
            cube,
            mdx,
            limit,
            output_aliases: _,
            column_defs,
            order_by,
        } => {
            let Some(model) = app.model_for_catalog(Some(&resolved_cat)) else {
                let total_ms = elapsed_ms(t_total);
                let sample = FlightStreamSample {
                    id: Uuid::new_v4().to_string(),
                    operation: "stream_probe".to_string(),
                    protocol: "arrow_flight_sql".to_string(),
                    request_id: None,
                    actor,
                    catalog: resolved_cat.clone(),
                    cube,
                    sql_preview: preview,
                    status: "error".to_string(),
                    error_message: Some(format!("unknown catalog '{resolved_cat}'")),
                    started_at,
                    auth_ms,
                    plan_ms,
                    exec_ms: 0.0,
                    encode_ms: 0.0,
                    ttfb_ms: total_ms,
                    total_ms,
                    rows: 0,
                    batches: 0,
                    ipc_bytes: 0,
                    throughput_mb_s: 0.0,
                };
                metrics.record_sample(sample.clone());
                return sample;
            };

            let t_exec = Instant::now();
            let session = BTreeMap::new();
            let outcome = QueryRunner::new(app)
                .run_mdx(QueryRequest {
                    model: &model,
                    catalog_name: &resolved_cat,
                    cube_hint: Some(&cube),
                    mdx: &mdx,
                    principal,
                    requested_role: None,
                    session: &session,
                })
                .await;
            let exec_ms = elapsed_ms(t_exec);

            match outcome {
                Ok(out) => {
                    let t_encode = Instant::now();
                    let req_id = out.request_id.to_string();
                    let res = out.value;
                    let pre_sort_limit = if order_by.is_empty() { limit } else { None };
                    let tabular = execute::batches_to_tabular(
                        cube.clone(),
                        &res.batches,
                        pre_sort_limit,
                        res.sql,
                    );
                    let mut rows = tabular.rows;
                    if !order_by.is_empty() {
                        sort_json_rows(&mut rows, &column_defs, &order_by);
                        if let Some(n) = limit {
                            rows.truncate(n);
                        }
                    }
                    let row_count = rows.len();
                    let schema = Arc::new(schema_from_pg_defs(&column_defs));
                    let ttfb_ms = round3(auth_ms + plan_ms + exec_ms);
                    match json_rows_to_record_batch(schema.clone(), &column_defs, &rows) {
                        Ok(batch) => {
                            let (frames, ipc_bytes, encode_err) =
                                drain_encoded_ipc_metrics(schema, vec![batch]).await;
                            let encode_ms = elapsed_ms(t_encode);
                            let total_ms = elapsed_ms(t_total);
                            let (status, error_message) = match encode_err {
                                None => ("ok".to_string(), None),
                                Some(msg) => ("error".to_string(), Some(msg)),
                            };
                            let sample = FlightStreamSample {
                                id: Uuid::new_v4().to_string(),
                                operation: "stream_probe".to_string(),
                                protocol: "arrow_flight_sql".to_string(),
                                request_id: Some(req_id),
                                actor,
                                catalog: resolved_cat,
                                cube,
                                sql_preview: preview,
                                status,
                                error_message,
                                started_at,
                                auth_ms,
                                plan_ms,
                                exec_ms,
                                encode_ms,
                                ttfb_ms,
                                total_ms,
                                rows: row_count,
                                batches: frames,
                                ipc_bytes,
                                throughput_mb_s: calc_throughput_mb_s(ipc_bytes, total_ms),
                            };
                            metrics.record_sample(sample.clone());
                            sample
                        }
                        Err(err) => {
                            let encode_ms = elapsed_ms(t_encode);
                            let total_ms = elapsed_ms(t_total);
                            let sample = FlightStreamSample {
                                id: Uuid::new_v4().to_string(),
                                operation: "stream_probe".to_string(),
                                protocol: "arrow_flight_sql".to_string(),
                                request_id: Some(req_id),
                                actor,
                                catalog: resolved_cat,
                                cube,
                                sql_preview: preview,
                                status: "error".to_string(),
                                error_message: Some(err.to_string()),
                                started_at,
                                auth_ms,
                                plan_ms,
                                exec_ms,
                                encode_ms,
                                ttfb_ms,
                                total_ms,
                                rows: 0,
                                batches: 0,
                                ipc_bytes: 0,
                                throughput_mb_s: 0.0,
                            };
                            metrics.record_sample(sample.clone());
                            sample
                        }
                    }
                }
                Err(err) => {
                    let total_ms = elapsed_ms(t_total);
                    let sample = FlightStreamSample {
                        id: Uuid::new_v4().to_string(),
                        operation: "stream_probe".to_string(),
                        protocol: "arrow_flight_sql".to_string(),
                        request_id: Some(err.request_id.to_string()),
                        actor,
                        catalog: resolved_cat,
                        cube,
                        sql_preview: preview,
                        status: "error".to_string(),
                        error_message: Some(err.error.to_string()),
                        started_at,
                        auth_ms,
                        plan_ms,
                        exec_ms,
                        encode_ms: 0.0,
                        ttfb_ms: total_ms,
                        total_ms,
                        rows: 0,
                        batches: 0,
                        ipc_bytes: 0,
                        throughput_mb_s: 0.0,
                    };
                    metrics.record_sample(sample.clone());
                    sample
                }
            }
        }
    }
}

async fn drain_encoded_ipc_metrics(
    schema: Arc<Schema>,
    batches: Vec<RecordBatch>,
) -> (usize, u64, Option<String>) {
    let input = stream::iter(batches.into_iter().map(Ok));
    let mut encoded = FlightDataEncoderBuilder::new()
        .with_schema(schema)
        .build(input);
    let mut frames = 0usize;
    let mut ipc_bytes = 0u64;
    while let Some(item) = encoded.next().await {
        match item {
            Ok(fd) => {
                frames += 1;
                ipc_bytes += fd.encoded_len() as u64;
            }
            Err(err) => {
                return (frames, ipc_bytes, Some(err.to_string()));
            }
        }
    }
    (frames, ipc_bytes, None)
}

#[async_trait::async_trait]
impl FlightSqlService for RolapFlightSqlService {
    type FlightService = Self;

    async fn register_sql_info(&self, _id: i32, _result: &SqlInfo) {}

    async fn do_handshake(
        &self,
        request: Request<Streaming<HandshakeRequest>>,
    ) -> Result<
        Response<Pin<Box<dyn Stream<Item = Result<HandshakeResponse, Status>> + Send>>>,
        Status,
    > {
        let t_total = Instant::now();
        let metadata = request.metadata().clone();
        let mut stream = request.into_inner();
        let first = stream
            .next()
            .await
            .transpose()?
            .unwrap_or(HandshakeRequest {
                protocol_version: 0,
                payload: Bytes::new(),
            });

        let principal = match self.authenticate_handshake(&metadata, &first.payload).await {
            Ok(p) => p,
            Err(status) => {
                let auth_ms = elapsed_ms(t_total);
                self.metrics.record_sample(FlightStreamSample {
                    id: Uuid::new_v4().to_string(),
                    operation: "do_handshake".to_string(),
                    protocol: "arrow_flight_sql".to_string(),
                    request_id: None,
                    actor: "anonymous".to_string(),
                    catalog: "-".to_string(),
                    cube: "-".to_string(),
                    sql_preview: "FlightSql Handshake".to_string(),
                    status: "error".to_string(),
                    error_message: Some(status.message().to_string()),
                    started_at: Utc::now().to_rfc3339(),
                    auth_ms,
                    plan_ms: 0.0,
                    exec_ms: 0.0,
                    encode_ms: 0.0,
                    ttfb_ms: auth_ms,
                    total_ms: auth_ms,
                    rows: 0,
                    batches: 0,
                    ipc_bytes: 0,
                    throughput_mb_s: 0.0,
                });
                return Err(status);
            }
        };
        self.metrics.record_handshake();
        let actor = principal.username.clone();
        let token = self.issue_session_token(principal);
        let bearer_header = format!("Bearer {token}");

        let reply = HandshakeResponse {
            protocol_version: first.protocol_version,
            payload: Bytes::from(token),
        };
        let out_stream = stream::iter(vec![Ok(reply)]);
        let mut resp = Response::new(Box::pin(out_stream)
            as Pin<Box<dyn Stream<Item = Result<HandshakeResponse, Status>> + Send>>);
        if let Ok(mv) = MetadataValue::try_from(&bearer_header) {
            resp.metadata_mut().insert("authorization", mv);
        }
        let total_ms = elapsed_ms(t_total);
        self.metrics.record_sample(FlightStreamSample {
            id: Uuid::new_v4().to_string(),
            operation: "do_handshake".to_string(),
            protocol: "arrow_flight_sql".to_string(),
            request_id: None,
            actor,
            catalog: "-".to_string(),
            cube: "-".to_string(),
            sql_preview: "FlightSql Handshake".to_string(),
            status: "ok".to_string(),
            error_message: None,
            started_at: Utc::now().to_rfc3339(),
            auth_ms: total_ms,
            plan_ms: 0.0,
            exec_ms: 0.0,
            encode_ms: 0.0,
            ttfb_ms: total_ms,
            total_ms,
            rows: 0,
            batches: 1,
            ipc_bytes: 0,
            throughput_mb_s: 0.0,
        });
        Ok(resp)
    }

    async fn get_flight_info_catalogs(
        &self,
        query: CommandGetCatalogs,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let descriptor = request.into_inner();
        let schema = catalogs_schema();
        let info = build_flight_info(descriptor, &schema, query.as_any().encode_to_vec())?;
        Ok(Response::new(info))
    }

    async fn do_get_catalogs(
        &self,
        _query: CommandGetCatalogs,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let schema = Arc::new(catalogs_schema());
        let names = self.app.catalog_names();
        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![Arc::new(StringArray::from(names))],
        )
        .map_err(|e| Status::internal(e.to_string()))?;
        encode_batches(schema, vec![batch])
    }

    async fn get_flight_info_schemas(
        &self,
        query: CommandGetDbSchemas,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let descriptor = request.into_inner();
        let schema = schemas_schema();
        let info = build_flight_info(descriptor, &schema, query.as_any().encode_to_vec())?;
        Ok(Response::new(info))
    }

    async fn do_get_schemas(
        &self,
        query: CommandGetDbSchemas,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let schema = Arc::new(schemas_schema());
        let mut catalog_col: Vec<Option<String>> = Vec::new();
        let mut db_schema_col: Vec<String> = Vec::new();
        for cat in self.app.catalog_names() {
            if query
                .catalog
                .as_deref()
                .is_some_and(|want| !want.eq_ignore_ascii_case(&cat))
            {
                continue;
            }
            if query
                .db_schema_filter_pattern
                .as_deref()
                .is_some_and(|pat| !sql_like_matches(pat, &cat))
            {
                continue;
            }
            catalog_col.push(Some(cat.clone()));
            db_schema_col.push(cat);
        }
        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![
                Arc::new(StringArray::from(catalog_col)),
                Arc::new(StringArray::from(db_schema_col)),
            ],
        )
        .map_err(|e| Status::internal(e.to_string()))?;
        encode_batches(schema, vec![batch])
    }

    async fn get_flight_info_tables(
        &self,
        query: CommandGetTables,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let descriptor = request.into_inner();
        let schema = tables_schema();
        let info = build_flight_info(descriptor, &schema, query.as_any().encode_to_vec())?;
        Ok(Response::new(info))
    }

    async fn do_get_tables(
        &self,
        query: CommandGetTables,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let schema = Arc::new(tables_schema());
        let mut cat_names: Vec<Option<String>> = Vec::new();
        let mut schema_names: Vec<Option<String>> = Vec::new();
        let mut table_names: Vec<String> = Vec::new();
        let mut table_types: Vec<String> = Vec::new();

        for cat in self.app.catalog_names() {
            if query
                .catalog
                .as_deref()
                .is_some_and(|want| !want.eq_ignore_ascii_case(&cat))
            {
                continue;
            }
            if query
                .db_schema_filter_pattern
                .as_deref()
                .is_some_and(|pat| !sql_like_matches(pat, &cat))
            {
                continue;
            }
            let Some(model) = self.app.model_for_catalog(Some(&cat)) else {
                continue;
            };
            for cube in model.cubes() {
                if query
                    .table_name_filter_pattern
                    .as_deref()
                    .is_some_and(|pat| !sql_like_matches(pat, &cube.name))
                {
                    continue;
                }
                if !query.table_types.is_empty()
                    && !query
                        .table_types
                        .iter()
                        .any(|t| t.eq_ignore_ascii_case("VIEW"))
                {
                    continue;
                }
                cat_names.push(Some(cat.clone()));
                schema_names.push(Some(cat.clone()));
                table_names.push(cube.name.clone());
                table_types.push("VIEW".to_string());
            }
        }

        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![
                Arc::new(StringArray::from(cat_names)),
                Arc::new(StringArray::from(schema_names)),
                Arc::new(StringArray::from(table_names)),
                Arc::new(StringArray::from(table_types)),
            ],
        )
        .map_err(|e| Status::internal(e.to_string()))?;
        encode_batches(schema, vec![batch])
    }

    async fn get_flight_info_table_types(
        &self,
        query: CommandGetTableTypes,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let descriptor = request.into_inner();
        let schema = table_types_schema();
        let info = build_flight_info(descriptor, &schema, query.as_any().encode_to_vec())?;
        Ok(Response::new(info))
    }

    async fn do_get_table_types(
        &self,
        _query: CommandGetTableTypes,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let schema = Arc::new(table_types_schema());
        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![Arc::new(StringArray::from(vec!["VIEW"]))],
        )
        .map_err(|e| Status::internal(e.to_string()))?;
        encode_batches(schema, vec![batch])
    }

    async fn get_flight_info_sql_info(
        &self,
        query: CommandGetSqlInfo,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let descriptor = request.into_inner();
        let data = build_sql_info_data()?;
        let payload = query.as_any().encode_to_vec();
        let batch = query
            .into_builder(&data)
            .build()
            .map_err(|e| Status::internal(e.to_string()))?;
        let schema = batch.schema();
        let info = build_flight_info(descriptor, &schema, payload)?;
        Ok(Response::new(info))
    }

    async fn do_get_sql_info(
        &self,
        query: CommandGetSqlInfo,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let data = build_sql_info_data()?;
        let batch = query
            .into_builder(&data)
            .build()
            .map_err(|e| Status::internal(e.to_string()))?;
        let schema = batch.schema();
        encode_batches(schema, vec![batch])
    }

    async fn get_flight_info_statement(
        &self,
        query: CommandStatementQuery,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        let t_total = Instant::now();
        let principal = self.authenticate_metadata(request.metadata()).await?;
        let auth_ms = elapsed_ms(t_total);
        let descriptor = request.into_inner();
        let t_plan = Instant::now();
        let plan = match translate_cube_sql(&self.app, &query.query) {
            Ok(p) => p,
            Err(err) => {
                let plan_ms = elapsed_ms(t_plan);
                let total_ms = elapsed_ms(t_total);
                self.metrics.record_sample(FlightStreamSample {
                    id: Uuid::new_v4().to_string(),
                    operation: "get_flight_info_statement".to_string(),
                    protocol: "arrow_flight_sql".to_string(),
                    request_id: None,
                    actor: principal.username,
                    catalog: self.app.primary_catalog_name(),
                    cube: "-".to_string(),
                    sql_preview: sql_preview_text(&query.query),
                    status: "error".to_string(),
                    error_message: Some(err.to_string()),
                    started_at: Utc::now().to_rfc3339(),
                    auth_ms,
                    plan_ms,
                    exec_ms: 0.0,
                    encode_ms: 0.0,
                    ttfb_ms: total_ms,
                    total_ms,
                    rows: 0,
                    batches: 0,
                    ipc_bytes: 0,
                    throughput_mb_s: 0.0,
                });
                return Err(pg_err_to_status(err));
            }
        };
        let plan_ms = elapsed_ms(t_plan);
        let (cat, cube_name) = match &plan {
            TranslatedPlan::CubeQuery { catalog, cube, .. } => (catalog.clone(), cube.clone()),
            _ => (self.app.primary_catalog_name(), "metadata".to_string()),
        };
        let schema = schema_for_plan(&plan);
        let handle = self.store_statement_handle(&query.query);
        let ticket = TicketStatementQuery {
            statement_handle: Bytes::from(handle),
        };
        let info = build_flight_info(descriptor, &schema, ticket.as_any().encode_to_vec())?;
        let total_ms = elapsed_ms(t_total);
        self.metrics.record_sample(FlightStreamSample {
            id: Uuid::new_v4().to_string(),
            operation: "get_flight_info_statement".to_string(),
            protocol: "arrow_flight_sql".to_string(),
            request_id: None,
            actor: principal.username,
            catalog: cat,
            cube: cube_name,
            sql_preview: sql_preview_text(&query.query),
            status: "ok".to_string(),
            error_message: None,
            started_at: Utc::now().to_rfc3339(),
            auth_ms,
            plan_ms,
            exec_ms: 0.0,
            encode_ms: 0.0,
            ttfb_ms: total_ms,
            total_ms,
            rows: 0,
            batches: 0,
            ipc_bytes: 0,
            throughput_mb_s: 0.0,
        });
        Ok(Response::new(info))
    }

    async fn do_get_statement(
        &self,
        ticket: TicketStatementQuery,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        let t_total = Instant::now();
        let started_at = Utc::now().to_rfc3339();
        let principal = self.authenticate_metadata(request.metadata()).await?;
        let auth_ms = elapsed_ms(t_total);
        let t_plan = Instant::now();
        let sql = self.resolve_statement_handle(&ticket.statement_handle)?;
        let preview = sql_preview_text(&sql);
        let plan = translate_cube_sql(&self.app, &sql).map_err(pg_err_to_status)?;
        let plan_ms = elapsed_ms(t_plan);
        let expected_schema = Arc::new(schema_for_plan(&plan));
        let default_cat = self.app.primary_catalog_name();

        match plan {
            TranslatedPlan::Noop { .. } => {
                let total_ms = elapsed_ms(t_total);
                self.metrics.record_sample(FlightStreamSample {
                    id: Uuid::new_v4().to_string(),
                    operation: "do_get_statement".to_string(),
                    protocol: "arrow_flight_sql".to_string(),
                    request_id: None,
                    actor: principal.username,
                    catalog: default_cat,
                    cube: "-".to_string(),
                    sql_preview: preview,
                    status: "ok".to_string(),
                    error_message: None,
                    started_at,
                    auth_ms,
                    plan_ms,
                    exec_ms: 0.0,
                    encode_ms: 0.0,
                    ttfb_ms: total_ms,
                    total_ms,
                    rows: 0,
                    batches: 0,
                    ipc_bytes: 0,
                    throughput_mb_s: 0.0,
                });
                encode_batches(expected_schema, Vec::new())
            }
            TranslatedPlan::StaticResult { columns, rows, .. } => {
                let t_encode = Instant::now();
                let schema = Arc::new(schema_from_pg_defs(&columns));
                let row_count = rows.len();
                let batch = static_rows_to_record_batch(schema.clone(), &columns, &rows)
                    .map_err(|e| Status::internal(e.to_string()))?;
                let ipc_bytes = batch.get_array_memory_size() as u64;
                let resp = encode_batches(schema, vec![batch])?;
                let encode_ms = elapsed_ms(t_encode);
                let total_ms = elapsed_ms(t_total);
                self.metrics.record_sample(FlightStreamSample {
                    id: Uuid::new_v4().to_string(),
                    operation: "do_get_statement".to_string(),
                    protocol: "arrow_flight_sql".to_string(),
                    request_id: None,
                    actor: principal.username,
                    catalog: default_cat,
                    cube: "metadata".to_string(),
                    sql_preview: preview,
                    status: "ok".to_string(),
                    error_message: None,
                    started_at,
                    auth_ms,
                    plan_ms,
                    exec_ms: 0.0,
                    encode_ms,
                    ttfb_ms: round3(auth_ms + plan_ms),
                    total_ms,
                    rows: row_count,
                    batches: 1,
                    ipc_bytes,
                    throughput_mb_s: calc_throughput_mb_s(ipc_bytes, total_ms),
                });
                Ok(resp)
            }
            TranslatedPlan::CubeQuery {
                catalog,
                cube,
                mdx,
                limit,
                output_aliases: _,
                column_defs,
                order_by,
            } => {
                let model = self
                    .app
                    .model_for_catalog(Some(&catalog))
                    .ok_or_else(|| Status::not_found(format!("unknown catalog '{catalog}'")))?;
                let session = BTreeMap::new();
                let t_exec = Instant::now();
                let outcome = QueryRunner::new(&self.app)
                    .run_mdx(QueryRequest {
                        model: &model,
                        catalog_name: &catalog,
                        cube_hint: Some(&cube),
                        mdx: &mdx,
                        principal: &principal,
                        requested_role: None,
                        session: &session,
                    })
                    .await;
                let exec_ms = elapsed_ms(t_exec);

                match outcome {
                    Ok(out) => {
                        let t_encode = Instant::now();
                        let req_id = out.request_id;
                        let res = out.value;
                        let pre_sort_limit = if order_by.is_empty() { limit } else { None };
                        let tabular = execute::batches_to_tabular(
                            cube.clone(),
                            &res.batches,
                            pre_sort_limit,
                            res.sql,
                        );
                        let mut rows = tabular.rows;
                        if !order_by.is_empty() {
                            sort_json_rows(&mut rows, &column_defs, &order_by);
                            if let Some(n) = limit {
                                rows.truncate(n);
                            }
                        }
                        let row_count = rows.len();
                        let schema = Arc::new(schema_from_pg_defs(&column_defs));
                        let batch = json_rows_to_record_batch(schema.clone(), &column_defs, &rows)
                            .map_err(|e| Status::internal(e.to_string()))?;
                        let ipc_bytes = batch.get_array_memory_size() as u64;

                        if let Some(d) = &self.dispatcher {
                            d.dispatch_and_persist(
                                SystemEvent::new(EventType::PgWireQueryExecuted, EventStatus::Ok)
                                    .actor(format!("flightsql:{}", principal.username))
                                    .target(format!("{catalog}.{cube}"))
                                    .request_id(req_id)
                                    .detail(format!("protocol=flight_sql rows={row_count}")),
                            )
                            .await;
                        }
                        let resp = encode_batches(schema, vec![batch])?;
                        let encode_ms = elapsed_ms(t_encode);
                        let total_ms = elapsed_ms(t_total);
                        self.metrics.record_sample(FlightStreamSample {
                            id: Uuid::new_v4().to_string(),
                            operation: "do_get_statement".to_string(),
                            protocol: "arrow_flight_sql".to_string(),
                            request_id: Some(req_id.to_string()),
                            actor: principal.username,
                            catalog,
                            cube,
                            sql_preview: preview,
                            status: "ok".to_string(),
                            error_message: None,
                            started_at,
                            auth_ms,
                            plan_ms,
                            exec_ms,
                            encode_ms,
                            ttfb_ms: round3(auth_ms + plan_ms + exec_ms),
                            total_ms,
                            rows: row_count,
                            batches: 1,
                            ipc_bytes,
                            throughput_mb_s: calc_throughput_mb_s(ipc_bytes, total_ms),
                        });
                        Ok(resp)
                    }
                    Err(err) => {
                        let msg = err.error.to_string();
                        if let Some(d) = &self.dispatcher {
                            d.dispatch_and_persist(
                                SystemEvent::new(
                                    EventType::PgWireQueryExecuted,
                                    EventStatus::Error,
                                )
                                .actor(format!("flightsql:{}", principal.username))
                                .target(format!("{catalog}.{cube}"))
                                .request_id(err.request_id)
                                .detail(format!("protocol=flight_sql {msg}")),
                            )
                            .await;
                        }
                        let total_ms = elapsed_ms(t_total);
                        self.metrics.record_sample(FlightStreamSample {
                            id: Uuid::new_v4().to_string(),
                            operation: "do_get_statement".to_string(),
                            protocol: "arrow_flight_sql".to_string(),
                            request_id: Some(err.request_id.to_string()),
                            actor: principal.username,
                            catalog,
                            cube,
                            sql_preview: preview,
                            status: "error".to_string(),
                            error_message: Some(msg.clone()),
                            started_at,
                            auth_ms,
                            plan_ms,
                            exec_ms,
                            encode_ms: 0.0,
                            ttfb_ms: total_ms,
                            total_ms,
                            rows: 0,
                            batches: 0,
                            ipc_bytes: 0,
                            throughput_mb_s: 0.0,
                        });
                        Err(execute_err_to_status(err.error))
                    }
                }
            }
        }
    }
}

fn build_flight_info(
    descriptor: FlightDescriptor,
    schema: &Schema,
    ticket_bytes: Vec<u8>,
) -> Result<FlightInfo, Status> {
    let endpoint = FlightEndpoint::new().with_ticket(Ticket::new(ticket_bytes));
    FlightInfo::new()
        .with_descriptor(descriptor)
        .with_endpoint(endpoint)
        .try_with_schema(schema)
        .map_err(|e| Status::internal(format!("encode FlightInfo schema: {e}")))
}

fn encode_batches(
    schema: Arc<Schema>,
    batches: Vec<RecordBatch>,
) -> Result<Response<<RolapFlightSqlService as FlightService>::DoGetStream>, Status> {
    let input = stream::iter(batches.into_iter().map(Ok));
    let encoded = FlightDataEncoderBuilder::new()
        .with_schema(schema)
        .build(input)
        .map(|item| item.map_err(|e| Status::internal(e.to_string())));
    Ok(Response::new(Box::pin(encoded)))
}

fn catalogs_schema() -> Schema {
    Schema::new(vec![Field::new("catalog_name", DataType::Utf8, false)])
}

fn schemas_schema() -> Schema {
    Schema::new(vec![
        Field::new("catalog_name", DataType::Utf8, true),
        Field::new("db_schema_name", DataType::Utf8, false),
    ])
}

fn tables_schema() -> Schema {
    Schema::new(vec![
        Field::new("catalog_name", DataType::Utf8, true),
        Field::new("db_schema_name", DataType::Utf8, true),
        Field::new("table_name", DataType::Utf8, false),
        Field::new("table_type", DataType::Utf8, false),
    ])
}

fn table_types_schema() -> Schema {
    Schema::new(vec![Field::new("table_type", DataType::Utf8, false)])
}

fn build_sql_info_data() -> Result<arrow_flight::sql::metadata::SqlInfoData, Status> {
    let mut builder = SqlInfoDataBuilder::new();
    builder.append(SqlInfo::FlightSqlServerName, "OlapAssist Semantic Engine");
    builder.append(SqlInfo::FlightSqlServerVersion, env!("CARGO_PKG_VERSION"));
    builder.append(SqlInfo::FlightSqlServerArrowVersion, "57.0.0");
    builder.append(SqlInfo::FlightSqlServerReadOnly, true);
    builder
        .build()
        .map_err(|e| Status::internal(format!("build SqlInfo metadata: {e}")))
}

fn schema_for_plan(plan: &TranslatedPlan) -> Schema {
    match plan {
        TranslatedPlan::Noop { .. } => Schema::empty(),
        TranslatedPlan::StaticResult { columns, .. } => schema_from_pg_defs(columns),
        TranslatedPlan::CubeQuery { column_defs, .. } => schema_from_pg_defs(column_defs),
    }
}

fn schema_from_pg_defs(defs: &[PgColumnDef]) -> Schema {
    let fields: Vec<Field> = defs
        .iter()
        .map(|c| {
            let dt = match c.type_oid {
                16 => DataType::Boolean,
                20 | 23 => DataType::Int64,
                701 => DataType::Float64,
                _ => DataType::Utf8,
            };
            Field::new(&c.name, dt, true)
        })
        .collect();
    Schema::new(fields)
}

fn static_rows_to_record_batch(
    schema: Arc<Schema>,
    columns: &[PgColumnDef],
    rows: &[Vec<Option<String>>],
) -> anyhow::Result<RecordBatch> {
    let json_rows: Vec<Vec<Value>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .map(|(i, cell)| match cell {
                    None => Value::Null,
                    Some(text) => match columns.get(i).map(|c| c.type_oid) {
                        Some(16) => Value::Bool(text.eq_ignore_ascii_case("true") || text == "t"),
                        Some(20 | 23) => text
                            .parse::<i64>()
                            .map(|n| Value::Number(n.into()))
                            .unwrap_or_else(|_| Value::String(text.clone())),
                        Some(701) => text
                            .parse::<f64>()
                            .ok()
                            .and_then(serde_json::Number::from_f64)
                            .map(Value::Number)
                            .unwrap_or_else(|| Value::String(text.clone())),
                        _ => Value::String(text.clone()),
                    },
                })
                .collect()
        })
        .collect();
    json_rows_to_record_batch(schema, columns, &json_rows)
}

fn json_rows_to_record_batch(
    schema: Arc<Schema>,
    columns: &[PgColumnDef],
    rows: &[Vec<Value>],
) -> anyhow::Result<RecordBatch> {
    let mut arrays: Vec<arrow::array::ArrayRef> = Vec::with_capacity(columns.len());
    for (col_idx, def) in columns.iter().enumerate() {
        match def.type_oid {
            16 => {
                let vals: Vec<Option<bool>> = rows
                    .iter()
                    .map(|r| match r.get(col_idx) {
                        Some(Value::Bool(b)) => Some(*b),
                        Some(Value::String(s)) => {
                            Some(s.eq_ignore_ascii_case("true") || s == "1")
                        }
                        _ => None,
                    })
                    .collect();
                arrays.push(Arc::new(BooleanArray::from(vals)));
            }
            20 | 23 => {
                let vals: Vec<Option<i64>> = rows
                    .iter()
                    .map(|r| match r.get(col_idx) {
                        Some(Value::Number(n)) => n
                            .as_i64()
                            .or_else(|| n.as_f64().map(|f| f as i64)),
                        Some(Value::String(s)) => s.parse::<i64>().ok(),
                        _ => None,
                    })
                    .collect();
                arrays.push(Arc::new(Int64Array::from(vals)));
            }
            701 => {
                let vals: Vec<Option<f64>> = rows
                    .iter()
                    .map(|r| match r.get(col_idx) {
                        Some(Value::Number(n)) => n.as_f64(),
                        Some(Value::String(s)) => s.parse::<f64>().ok(),
                        _ => None,
                    })
                    .collect();
                arrays.push(Arc::new(Float64Array::from(vals)));
            }
            _ => {
                let vals: Vec<Option<String>> = rows
                    .iter()
                    .map(|r| match r.get(col_idx) {
                        None | Some(Value::Null) => None,
                        Some(Value::String(s)) => Some(s.clone()),
                        Some(other) => Some(other.to_string()),
                    })
                    .collect();
                arrays.push(Arc::new(StringArray::from(vals)));
            }
        }
    }
    Ok(RecordBatch::try_new(schema, arrays)?)
}

fn sort_json_rows(rows: &mut [Vec<Value>], columns: &[PgColumnDef], order_by: &[OrderBySpec]) {
    let indices: Vec<(usize, bool)> = order_by
        .iter()
        .filter_map(|o| {
            columns
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(&o.column))
                .map(|idx| (idx, o.desc))
        })
        .collect();
    if indices.is_empty() {
        return;
    }
    rows.sort_by(|a, b| {
        for &(idx, desc) in &indices {
            let va = a.get(idx).unwrap_or(&Value::Null);
            let vb = b.get(idx).unwrap_or(&Value::Null);
            let ord = match (va, vb) {
                (Value::Null, Value::Null) => std::cmp::Ordering::Equal,
                (Value::Null, _) => std::cmp::Ordering::Greater,
                (_, Value::Null) => std::cmp::Ordering::Less,
                (Value::Number(x), Value::Number(y)) => {
                    let fx = x.as_f64().unwrap_or(0.0);
                    let fy = y.as_f64().unwrap_or(0.0);
                    fx.partial_cmp(&fy).unwrap_or(std::cmp::Ordering::Equal)
                }
                _ => va.to_string().cmp(&vb.to_string()),
            };
            if ord != std::cmp::Ordering::Equal {
                return if desc { ord.reverse() } else { ord };
            }
        }
        std::cmp::Ordering::Equal
    });
}

fn pg_err_to_status(err: PgError) -> Status {
    match err.code {
        "28P01" => Status::unauthenticated(err.message),
        "42501" => Status::permission_denied(err.message),
        "42P01" | "42703" => Status::not_found(err.message),
        "54000" => Status::resource_exhausted(err.message),
        "0A000" | "42601" => Status::invalid_argument(err.message),
        _ => Status::internal(err.message),
    }
}

fn execute_err_to_status(err: ExecuteError) -> Status {
    match err {
        ExecuteError::Resolve(m) if m.to_ascii_lowercase().contains("access denied") => {
            Status::permission_denied(m)
        }
        ExecuteError::Resolve(m) | ExecuteError::Parse(m) | ExecuteError::Lower(m) => {
            Status::invalid_argument(m)
        }
        ExecuteError::Governance(m) => Status::resource_exhausted(m),
        other => Status::internal(other.to_string()),
    }
}

fn sql_like_matches(pattern: &str, value: &str) -> bool {
    if pattern == "%" || pattern.is_empty() {
        return true;
    }
    if !pattern.contains('%') && !pattern.contains('_') {
        return value.eq_ignore_ascii_case(pattern);
    }
    let pat = pattern.trim_matches('%');
    value.to_ascii_lowercase().contains(&pat.to_ascii_lowercase())
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for &b in input.as_bytes() {
        if b == b'=' {
            break;
        }
        if b.is_ascii_whitespace() {
            continue;
        }
        acc = (acc << 6) | (val(b)? as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_flight::sql::client::FlightSqlServiceClient;
    use arrow_flight::utils::flight_data_to_batches;
    use rolap_connector::Capabilities;
    use rolap_semantic::SemanticModel;
    use std::sync::Mutex;
    use tonic::transport::Endpoint;

    struct StubAuth;

    #[async_trait::async_trait]
    impl FlightAuthenticator for StubAuth {
        fn authenticate_basic(&self, username: &str, password: &str) -> Option<UserPrincipal> {
            match (username, password) {
                ("alice", "alice-pw") => Some(UserPrincipal::with_role("alice", "USOnly")),
                ("noaccess", "pw") => Some(UserPrincipal::restricted("noaccess", Vec::new(), None)),
                _ => None,
            }
        }
        async fn authenticate_bearer(&self, token: &str) -> Option<UserPrincipal> {
            if token == "oidc-alice-jwt" {
                Some(
                    UserPrincipal::with_role("alice", "USOnly")
                        .with_session_attr("region", "US"),
                )
            } else {
                None
            }
        }
    }

    struct CaptureConnector(Arc<Mutex<Vec<String>>>);

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for CaptureConnector {
        async fn execute(&self, sql: &str) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            self.0.lock().unwrap().push(sql.to_string());
            let schema = Arc::new(Schema::new(vec![
                Field::new("country", DataType::Utf8, true),
                Field::new("unit_sales", DataType::Float64, true),
            ]));
            Ok(vec![RecordBatch::try_new(
                schema,
                vec![
                    Arc::new(StringArray::from(vec!["USA"])),
                    Arc::new(Float64Array::from(vec![123.5])),
                ],
            )
            .unwrap()])
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                dialect_id: "clickhouse",
                ..Capabilities::default()
            }
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    const SAMPLE_YAML: &str = r#"
cube:
  name: Sales
  datasource: clickhouse
  fact_table: sales_fact
  grain: one row per order line
  measures:
    - name: Unit Sales
      column: unit_sales
      aggregation: sum
  dimensions:
    - name: Store
      hierarchies:
        - name: Store
          levels:
            - name: Country
              column: country
  roles:
    - name: USOnly
      row_security:
        dimension: Store
        predicate: "country = 'USA'"
"#;

    #[tokio::test]
    async fn flight_sql_authenticates_enforces_rls_and_streams_directquery_batches() {
        let model = SemanticModel::load_str(SAMPLE_YAML, "sales.yaml").unwrap();
        let captured_sql = Arc::new(Mutex::new(Vec::new()));
        let app = AppState::new(
            Arc::new(model),
            Arc::new(CaptureConnector(captured_sql.clone())),
        );
        let svc = RolapFlightSqlService::new(app, Arc::new(StubAuth), None);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let incoming = tokio_stream_from_listener(listener);
        tokio::spawn(async move {
            let _ = Server::builder()
                .add_service(svc.into_flight_server())
                .serve_with_incoming(incoming)
                .await;
        });

        let channel = Endpoint::from_shared(format!("http://{addr}"))
            .unwrap()
            .connect()
            .await
            .unwrap();
        let mut client = FlightSqlServiceClient::new(channel);

        // 1. Unauthenticated metadata call fails closed.
        let unauth = client.get_catalogs().await;
        assert!(unauth.is_err(), "unauthenticated Flight SQL call must fail");

        // 2. Basic handshake authorizes Alice and issues Bearer session token.
        let _ = client.handshake("alice", "alice-pw").await.unwrap();

        let tables_info = client
            .get_tables(CommandGetTables::default())
            .await
            .unwrap();
        let tables_ticket = tables_info.endpoint[0].ticket.clone().unwrap();
        let tables_stream = client.do_get(tables_ticket).await.unwrap();
        let tables_data: Vec<_> = tables_stream
            .map(|r| r.unwrap())
            .collect()
            .await;
        let tables_batches = flight_data_to_batches(&tables_data).unwrap();
        assert_eq!(tables_batches[0].num_rows(), 1);

        // 3. DirectQuery statement streams RecordBatch with ADR-0001 RLS injected in SQL.
        let info = client
            .execute(
                "SELECT Country, \"Unit Sales\" FROM Sales".to_string(),
                None,
            )
            .await
            .unwrap();
        let ticket = info.endpoint[0].ticket.clone().unwrap();
        let stream = client.do_get(ticket).await.unwrap();
        let flight_data: Vec<_> = stream.map(|r| r.unwrap()).collect().await;
        let batches = flight_data_to_batches(&flight_data).unwrap();
        assert_eq!(batches[0].num_rows(), 1);

        let sqls = captured_sql.lock().unwrap();
        assert!(
            sqls[0].contains("country = 'USA'"),
            "Flight SQL must enforce ADR-0001 RLS predicate: {}",
            sqls[0]
        );

        let snap = svc.metrics().snapshot();
        assert!(snap.total_handshakes >= 1, "handshake metric must increment");
        assert!(snap.total_streams >= 3, "expected handshake + flight_info + do_get telemetry samples");
        assert!(
            snap.recent_streams
                .iter()
                .any(|s| s.operation == "do_get_statement" && s.status == "ok" && s.rows == 1),
            "expected recorded do_get_statement telemetry sample"
        );
    }

    #[tokio::test]
    async fn flight_probe_measures_stages_and_arrow_ipc_bytes() {
        let model = SemanticModel::load_str(SAMPLE_YAML, "sales.yaml").unwrap();
        let captured_sql = Arc::new(Mutex::new(Vec::new()));
        let app = AppState::new(
            Arc::new(model),
            Arc::new(CaptureConnector(captured_sql)),
        );
        let metrics = Arc::new(FlightMetrics::new(
            Some("127.0.0.1:8815".to_string()),
            false,
            true,
        ));
        metrics.set_listener_active(true);

        let principal = UserPrincipal::with_role("alice", "USOnly");
        let sample = run_flight_probe(&app, &metrics, None, None, None, &principal).await;
        assert_eq!(sample.status, "ok");
        assert_eq!(sample.operation, "stream_probe");
        assert_eq!(sample.cube, "Sales");
        assert!(sample.ipc_bytes > 0, "encoded Arrow IPC payload bytes must be > 0");
        assert!(sample.batches >= 2, "expected schema frame + record batch frame");
        assert!(sample.total_ms >= 0.0);

        let snap = metrics.snapshot();
        assert_eq!(snap.total_streams, 1);
        assert_eq!(snap.endpoint_uri.as_deref(), Some("grpc://127.0.0.1:8815"));
        assert_eq!(snap.total_ipc_bytes, sample.ipc_bytes);
    }

    fn tokio_stream_from_listener(
        listener: tokio::net::TcpListener,
    ) -> impl Stream<Item = Result<tokio::net::TcpStream, std::io::Error>> {
        stream::unfold(listener, |l| async move {
            match l.accept().await {
                Ok((s, _)) => Some((Ok(s), l)),
                Err(e) => Some((Err(e), l)),
            }
        })
    }
}
