//! Optional non-blocking OTLP/HTTP JSON trace span exporter (`ROLAP_OTEL_ENDPOINT`).
//!
//! Operational spans flow through a bounded channel to a dedicated background
//! worker so an unreachable collector never stalls startup or query execution.
//! All attribute values pass through [`crate::redact_secret`], and endpoints
//! logged at startup pass through [`crate::redact_connection_string`].

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Metadata, Subscriber};
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::Layer;

const DEFAULT_SERVICE_NAME: &str = "rolap-server";
const DEFAULT_BATCH_SIZE: usize = 64;
const CHANNEL_CAPACITY: usize = 2048;

static SEQ_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Resolved OpenTelemetry OTLP/HTTP trace configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtelConfig {
    /// Target endpoint (`http://localhost:4318` or `http://localhost:4318/v1/traces`).
    pub endpoint: String,
    /// `service.name` resource attribute.
    pub service_name: String,
    /// Extra HTTP headers (`Authorization=Bearer ...`, etc.), never logged raw.
    pub headers: BTreeMap<String, String>,
    /// Maximum finished spans per HTTP batch.
    pub batch_size: usize,
}

impl OtelConfig {
    /// Parse OTLP exporter configuration from process environment variables.
    pub fn from_env() -> Option<Self> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// Testable parser using an injected lookup closure.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let raw_endpoint = lookup("ROLAP_OTEL_ENDPOINT")?;
        let trimmed = raw_endpoint.trim();
        if trimmed.is_empty() {
            return None;
        }
        let endpoint = normalize_traces_endpoint(trimmed);
        let service_name = lookup("ROLAP_OTEL_SERVICE_NAME")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_SERVICE_NAME.to_string());
        let headers = lookup("ROLAP_OTEL_HEADERS")
            .map(|raw| parse_headers(&raw))
            .unwrap_or_default();
        let batch_size = lookup("ROLAP_OTEL_BATCH_SIZE")
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(DEFAULT_BATCH_SIZE)
            .min(512);
        Some(Self {
            endpoint,
            service_name,
            headers,
            batch_size,
        })
    }

    /// Endpoint safe for startup logging with any URL credentials masked.
    pub fn redacted_endpoint(&self) -> String {
        crate::redact_connection_string(&self.endpoint)
    }
}

pub fn normalize_traces_endpoint(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.ends_with("/v1/traces") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/v1/traces")
    }
}

fn parse_headers(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in raw.split(',') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        if let Some((k, v)) = pair.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if !key.is_empty() && !val.is_empty() {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    map
}

/// Export-ready trace span captured upon span close.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedSpan {
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub name: String,
    pub target: String,
    pub start_time_unix_nano: u128,
    pub end_time_unix_nano: u128,
    pub attributes: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
struct ActiveSpanState {
    trace_id: String,
    span_id: String,
    parent_span_id: Option<String>,
    name: String,
    target: String,
    start_time_unix_nano: u128,
    attributes: BTreeMap<String, String>,
}

struct AttrVisitor<'a>(&'a mut BTreeMap<String, String>);

impl Visit for AttrVisitor<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let formatted = format!("{value:?}");
        let unquoted = formatted
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(&formatted);
        self.record_sanitized(field.name(), unquoted);
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_sanitized(field.name(), value);
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().to_string(), value.to_string());
    }
}

impl AttrVisitor<'_> {
    fn record_sanitized(&mut self, key: &str, raw: &str) {
        let lower = key.to_ascii_lowercase();
        let sensitive_key = matches!(
            lower.as_str(),
            "password"
                | "passwd"
                | "pwd"
                | "secret"
                | "token"
                | "api_key"
                | "apikey"
                | "access_key"
                | "secret_key"
                | "authorization"
                | "auth"
        );
        let safe = if sensitive_key {
            "***".to_string()
        } else {
            let conn_masked = crate::redact_connection_string(raw);
            crate::redact_secret(&conn_masked)
        };
        self.0.insert(key.to_string(), safe);
    }
}

/// Non-blocking `tracing` Layer forwarding closed spans to an OTLP HTTP/JSON worker.
#[derive(Clone)]
pub struct OtelLayer {
    tx: SyncSender<FinishedSpan>,
    dropped_spans: Arc<AtomicU64>,
}

impl OtelLayer {
    /// Start the background exporter thread and return the `tracing` Layer.
    pub fn spawn(config: OtelConfig) -> Self {
        let (tx, rx) = mpsc::sync_channel::<FinishedSpan>(CHANNEL_CAPACITY);
        let dropped_spans = Arc::new(AtomicU64::new(0));
        let _ = std::thread::Builder::new()
            .name("rolap-otel-exporter".to_string())
            .spawn(move || exporter_loop(config, rx));
        Self { tx, dropped_spans }
    }

    pub fn dropped_count(&self) -> u64 {
        self.dropped_spans.load(Ordering::Relaxed)
    }
}

impl<S> Layer<S> for OtelLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else {
            return;
        };
        let mut parent_trace_id: Option<String> = None;
        let mut parent_span_id: Option<String> = None;

        if let Some(parent_ref) = span.parent() {
            let exts = parent_ref.extensions();
            if let Some(parent_state) = exts.get::<ActiveSpanState>() {
                parent_trace_id = Some(parent_state.trace_id.clone());
                parent_span_id = Some(parent_state.span_id.clone());
            }
        }

        let trace_id = parent_trace_id.unwrap_or_else(next_trace_id);
        let span_id = next_span_id();
        let meta: &Metadata<'_> = span.metadata();
        let mut attributes = BTreeMap::new();
        attrs.record(&mut AttrVisitor(&mut attributes));

        let state = ActiveSpanState {
            trace_id,
            span_id,
            parent_span_id,
            name: meta.name().to_string(),
            target: meta.target().to_string(),
            start_time_unix_nano: now_unix_nano(),
            attributes,
        };
        span.extensions_mut().insert(state);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else {
            return;
        };
        let mut exts = span.extensions_mut();
        if let Some(state) = exts.get_mut::<ActiveSpanState>() {
            values.record(&mut AttrVisitor(&mut state.attributes));
        }
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(&id) else {
            return;
        };
        let state = {
            let mut exts = span.extensions_mut();
            exts.remove::<ActiveSpanState>()
        };
        let Some(state) = state else {
            return;
        };
        let finished = FinishedSpan {
            trace_id: state.trace_id,
            span_id: state.span_id,
            parent_span_id: state.parent_span_id,
            name: state.name,
            target: state.target,
            start_time_unix_nano: state.start_time_unix_nano,
            end_time_unix_nano: now_unix_nano().max(state.start_time_unix_nano),
            attributes: state.attributes,
        };
        if self.tx.try_send(finished).is_err() {
            self.dropped_spans.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Encode finished spans into an OTLP/HTTP JSON `ExportTraceServiceRequest`.
pub fn build_otlp_payload(service_name: &str, spans: &[FinishedSpan]) -> Value {
    let encoded_spans: Vec<Value> = spans
        .iter()
        .map(|s| {
            let mut attrs: Vec<Value> = Vec::with_capacity(s.attributes.len() + 1);
            attrs.push(json!({
                "key": "code.namespace",
                "value": { "stringValue": s.target },
            }));
            for (k, v) in &s.attributes {
                attrs.push(json!({
                    "key": k,
                    "value": { "stringValue": v },
                }));
            }
            let mut obj = json!({
                "traceId": s.trace_id,
                "spanId": s.span_id,
                "name": s.name,
                "kind": 1,
                "startTimeUnixNano": s.start_time_unix_nano.to_string(),
                "endTimeUnixNano": s.end_time_unix_nano.to_string(),
                "attributes": attrs,
                "status": { "code": 1 },
            });
            if let Some(parent) = &s.parent_span_id {
                obj["parentSpanId"] = json!(parent);
            }
            obj
        })
        .collect();

    json!({
        "resourceSpans": [{
            "resource": {
                "attributes": [{
                    "key": "service.name",
                    "value": { "stringValue": service_name },
                }]
            },
            "scopeSpans": [{
                "scope": {
                    "name": "rolap-logging",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "spans": encoded_spans,
            }]
        }]
    })
}

fn exporter_loop(config: OtelConfig, rx: mpsc::Receiver<FinishedSpan>) {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
    else {
        return;
    };

    let mut batch: Vec<FinishedSpan> = Vec::with_capacity(config.batch_size);
    loop {
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(span) => {
                batch.push(span);
                while batch.len() < config.batch_size {
                    match rx.try_recv() {
                        Ok(more) => batch.push(more),
                        Err(_) => break,
                    }
                }
                if batch.len() >= config.batch_size {
                    flush_batch(&rt, &client, &config, &mut batch);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if !batch.is_empty() {
                    flush_batch(&rt, &client, &config, &mut batch);
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                if !batch.is_empty() {
                    flush_batch(&rt, &client, &config, &mut batch);
                }
                break;
            }
        }
    }
}

fn flush_batch(
    rt: &tokio::runtime::Runtime,
    client: &reqwest::Client,
    config: &OtelConfig,
    batch: &mut Vec<FinishedSpan>,
) {
    let payload = build_otlp_payload(&config.service_name, batch);
    batch.clear();
    let mut req = client.post(&config.endpoint).json(&payload);
    for (k, v) in &config.headers {
        req = req.header(k, v);
    }
    let _ = rt.block_on(req.send());
}

fn now_unix_nano() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn next_trace_id() -> String {
    let seq = SEQ_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = now_unix_nano() as u64;
    let hi = splitmix64(nanos ^ seq);
    let lo = splitmix64(nanos.wrapping_mul(31) ^ seq.wrapping_add(0xa5a5_5a5a));
    format!("{hi:016x}{lo:016x}")
}

fn next_span_id() -> String {
    let seq = SEQ_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = now_unix_nano() as u64;
    let id = splitmix64(nanos ^ seq.rotate_left(17));
    format!("{id:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn otel_config_defaults_and_normalizes_endpoint() {
        assert!(OtelConfig::from_lookup(|_| None).is_none());
        assert!(OtelConfig::from_lookup(|_| Some("  ".to_string())).is_none());

        let cfg = OtelConfig::from_lookup(|k| match k {
            "ROLAP_OTEL_ENDPOINT" => Some("http://127.0.0.1:4318/".to_string()),
            "ROLAP_OTEL_SERVICE_NAME" => Some("olap-prod".to_string()),
            "ROLAP_OTEL_HEADERS" => Some("Authorization=Bearer tok, x-tenant=acme".to_string()),
            "ROLAP_OTEL_BATCH_SIZE" => Some("32".to_string()),
            _ => None,
        })
        .expect("config should resolve");

        assert_eq!(cfg.endpoint, "http://127.0.0.1:4318/v1/traces");
        assert_eq!(cfg.service_name, "olap-prod");
        assert_eq!(cfg.batch_size, 32);
        assert_eq!(
            cfg.headers.get("Authorization").map(String::as_str),
            Some("Bearer tok")
        );
        assert_eq!(
            cfg.headers.get("x-tenant").map(String::as_str),
            Some("acme")
        );

        let full = normalize_traces_endpoint("https://otel.example.com/collector/v1/traces");
        assert_eq!(full, "https://otel.example.com/collector/v1/traces");
    }

    #[test]
    fn otlp_json_payload_preserves_hierarchy_and_redacts_secrets() {
        let mut attrs = BTreeMap::new();
        AttrVisitor(&mut attrs).record_sanitized("password", "hunter2");
        AttrVisitor(&mut attrs).record_sanitized("dsn", "clickhouse://user:hunter2@db:9000/main");
        assert_eq!(attrs.get("password").map(String::as_str), Some("***"));
        assert_eq!(
            attrs.get("dsn").map(String::as_str),
            Some("clickhouse://user:***@db:9000/main")
        );

        let payload = build_otlp_payload(
            "rolap-server",
            &[FinishedSpan {
                trace_id: "0123456789abcdef0123456789abcdef".to_string(),
                span_id: "0123456789abcdef".to_string(),
                parent_span_id: Some("fedcba9876543210".to_string()),
                name: "xmla.execute".to_string(),
                target: "rolap_xmla".to_string(),
                start_time_unix_nano: 1_000,
                end_time_unix_nano: 2_500,
                attributes: attrs,
            }],
        );
        let serialized = payload.to_string();
        assert!(!serialized.contains("hunter2"), "secret leaked: {serialized}");
        assert!(serialized.contains("\"service.name\""));
        assert!(serialized.contains("\"parentSpanId\":\"fedcba9876543210\""));
    }
}
