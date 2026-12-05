//! Central Event Dispatcher (`docs/adr/0022-central-event-dispatcher-and-log-correlation.md`).
//!
//! Single non-blocking hub uniting:
//! - Bounded in-memory recent-event ring buffer (`O(1)` lookup without DB reads),
//! - Live `tokio::sync::broadcast` stream for SSE / UI subscribers,
//! - Async bounded persistence queue drained to [`CentralAuditManager`],
//! - Structured `tracing` emission carrying `event_id` + `request_id`,
//! - Mandatory inline secret scrubbing before any payload leaves the dispatcher.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};

use crate::manager::{CentralAuditManager, EventStatus, SystemEvent};

const DEFAULT_RING_CAPACITY: usize = 1000;
const DEFAULT_BROADCAST_CAPACITY: usize = 256;
const DEFAULT_PERSIST_QUEUE: usize = 2048;

const SECRET_KEYS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "access_key",
    "secret_key",
    "authorization",
    "auth",
];

/// Mask `key=value` / `key: value` secret pairs in place while leaving context intact.
///
/// Mirrors `rolap_logging::redact_secret` semantics without adding a cyclic dependency
/// between `rolap-audit` and `rolap-logging`.
pub fn redact_basic_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some((idx, sep_len, matched_len)) = find_next_secret_key(rest) {
        out.push_str(&rest[..idx + matched_len + sep_len]);
        let after_sep = &rest[idx + matched_len + sep_len..];
        let trimmed_ws_len = after_sep.len() - after_sep.trim_start_matches(' ').len();
        out.push_str(&after_sep[..trimmed_ws_len]);
        let val_start = &after_sep[trimmed_ws_len..];

        let consumed = if let Some(stripped) = val_start.strip_prefix('"') {
            if let Some(end_q) = stripped.find('"') {
                end_q + 2
            } else {
                val_start.len()
            }
        } else if let Some(stripped) = val_start.strip_prefix('\'') {
            if let Some(end_q) = stripped.find('\'') {
                end_q + 2
            } else {
                val_start.len()
            }
        } else {
            val_start
                .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '&' | ')' | '}'))
                .unwrap_or(val_start.len())
        };

        out.push_str("***");
        rest = &val_start[consumed..];
    }

    out.push_str(rest);
    out
}

fn find_next_secret_key(haystack: &str) -> Option<(usize, usize, usize)> {
    let lower = haystack.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut best: Option<(usize, usize, usize)> = None;

    for &key in SECRET_KEYS {
        let mut search_from = 0;
        while let Some(rel) = lower[search_from..].find(key) {
            let pos = search_from + rel;
            let boundary_before = pos == 0 || {
                let prev = bytes[pos - 1] as char;
                !(prev.is_ascii_alphanumeric() || prev == '_')
            };
            let after_key = pos + key.len();
            if boundary_before && after_key < bytes.len() {
                let sep_char = bytes[after_key] as char;
                if sep_char == '=' || sep_char == ':' {
                    let cand = (pos, 1, key.len());
                    if best.is_none_or(|b| cand.0 < b.0) {
                        best = Some(cand);
                    }
                    break;
                }
            }
            search_from = pos + 1;
        }
    }

    best
}

fn sanitize_event(mut event: SystemEvent) -> SystemEvent {
    if let Some(detail) = event.detail.take() {
        event.detail = Some(redact_basic_secrets(&detail));
    }
    if let Some(target) = event.target.take() {
        event.target = Some(redact_basic_secrets(&target));
    }
    event
}

/// Runtime health counters for [`EventDispatcher`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DispatcherStats {
    pub dispatched: u64,
    pub persisted: u64,
    pub dropped: u64,
    pub ring_len: usize,
    pub ring_capacity: usize,
}

/// Non-blocking central event dispatcher shared across `rolap-server` control,
/// XMLA, MCP, PG-wire, and schema operations.
pub struct EventDispatcher {
    ring: Mutex<VecDeque<SystemEvent>>,
    ring_capacity: usize,
    tx: broadcast::Sender<SystemEvent>,
    persist_tx: Option<mpsc::Sender<SystemEvent>>,
    audit: Arc<CentralAuditManager>,
    dispatched: AtomicU64,
    persisted: Arc<AtomicU64>,
    dropped: AtomicU64,
}

impl EventDispatcher {
    pub fn new(audit: Arc<CentralAuditManager>) -> Arc<Self> {
        Self::with_capacity(audit, DEFAULT_RING_CAPACITY)
    }

    pub fn with_capacity(audit: Arc<CentralAuditManager>, ring_capacity: usize) -> Arc<Self> {
        let cap = ring_capacity.max(1);
        let (tx, _) = broadcast::channel(DEFAULT_BROADCAST_CAPACITY);
        let persisted = Arc::new(AtomicU64::new(0));

        let persist_tx = if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let (ptx, mut prx) = mpsc::channel::<SystemEvent>(DEFAULT_PERSIST_QUEUE);
            let worker_audit = audit.clone();
            let worker_persisted = persisted.clone();
            handle.spawn(async move {
                while let Some(ev) = prx.recv().await {
                    worker_audit.emit_event(ev).await;
                    worker_persisted.fetch_add(1, Ordering::Relaxed);
                }
            });
            Some(ptx)
        } else {
            None
        };

        Arc::new(Self {
            ring: Mutex::new(VecDeque::with_capacity(cap)),
            ring_capacity: cap,
            tx,
            persist_tx,
            audit,
            dispatched: AtomicU64::new(0),
            persisted,
            dropped: AtomicU64::new(0),
        })
    }

    pub fn noop() -> Arc<Self> {
        Self::new(Arc::new(CentralAuditManager::noop()))
    }

    /// Non-blocking dispatch: sanitizes secrets, pushes into ring buffer, logs
    /// a structured `tracing` event carrying `event_id`/`request_id`, broadcasts
    /// to live subscribers, and enqueues durable persistence.
    pub fn dispatch(&self, raw_event: SystemEvent) -> SystemEvent {
        let event = sanitize_event(raw_event);
        self.dispatched.fetch_add(1, Ordering::Relaxed);

        emit_tracing(&event);

        if let Ok(mut guard) = self.ring.lock() {
            if guard.len() >= self.ring_capacity {
                guard.pop_front();
            }
            guard.push_back(event.clone());
        }

        // Ignore SendError when no live subscribers are currently listening.
        let _ = self.tx.send(event.clone());

        if let Some(ptx) = &self.persist_tx {
            if ptx.try_send(event.clone()).is_err() {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }

        event
    }

    /// Synchronously record + dispatch (useful in deterministic tests or startup events).
    pub async fn dispatch_and_persist(&self, raw_event: SystemEvent) -> SystemEvent {
        let event = sanitize_event(raw_event);
        self.dispatched.fetch_add(1, Ordering::Relaxed);
        emit_tracing(&event);

        if let Ok(mut guard) = self.ring.lock() {
            if guard.len() >= self.ring_capacity {
                guard.pop_front();
            }
            guard.push_back(event.clone());
        }
        let _ = self.tx.send(event.clone());
        self.audit.emit_event(event.clone()).await;
        self.persisted.fetch_add(1, Ordering::Relaxed);
        event
    }

    /// Return recent events newest-first from the in-memory ring buffer.
    pub fn recent(
        &self,
        limit: usize,
        event_type: Option<&str>,
        status: Option<EventStatus>,
    ) -> Vec<SystemEvent> {
        let cap = limit.clamp(1, self.ring_capacity);
        let guard = match self.ring.lock() {
            Ok(g) => g,
            Err(_) => return Vec::new(),
        };
        guard
            .iter()
            .rev()
            .filter(|ev| {
                if let Some(et) = event_type.map(str::trim).filter(|s| !s.is_empty()) {
                    if !ev.event_type.as_str().eq_ignore_ascii_case(et) {
                        return false;
                    }
                }
                if let Some(st) = status {
                    if ev.status != st {
                        return false;
                    }
                }
                true
            })
            .take(cap)
            .cloned()
            .collect()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SystemEvent> {
        self.tx.subscribe()
    }

    pub fn audit(&self) -> &Arc<CentralAuditManager> {
        &self.audit
    }

    pub fn stats(&self) -> DispatcherStats {
        let ring_len = self.ring.lock().map(|g| g.len()).unwrap_or(0);
        DispatcherStats {
            dispatched: self.dispatched.load(Ordering::Relaxed),
            persisted: self.persisted.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            ring_len,
            ring_capacity: self.ring_capacity,
        }
    }
}

fn emit_tracing(event: &SystemEvent) {
    let req_str = event
        .request_id
        .map(|u| u.to_string())
        .unwrap_or_else(|| "-".to_string());
    let actor = event.actor.as_deref().unwrap_or("system");
    let target = event.target.as_deref().unwrap_or("-");
    let detail = event.detail.as_deref().unwrap_or("");

    match event.status {
        EventStatus::Error => {
            tracing::error!(
                target: "dispatcher",
                event_id = %event.event_id,
                event_type = %event.event_type.as_str(),
                request_id = %req_str,
                actor = %actor,
                entity = %target,
                detail = %detail,
                "system event dispatched"
            );
        }
        EventStatus::Warn => {
            tracing::warn!(
                target: "dispatcher",
                event_id = %event.event_id,
                event_type = %event.event_type.as_str(),
                request_id = %req_str,
                actor = %actor,
                entity = %target,
                detail = %detail,
                "system event dispatched"
            );
        }
        EventStatus::Ok => {
            tracing::info!(
                target: "dispatcher",
                event_id = %event.event_id,
                event_type = %event.event_type.as_str(),
                request_id = %req_str,
                actor = %actor,
                entity = %target,
                detail = %detail,
                "system event dispatched"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::EventType;
    use uuid::Uuid;

    #[test]
    fn redacts_labeled_secrets_while_preserving_context() {
        let raw = "connect failed password=\"s3cret pass\" host=db.internal token=abc123 api_key: xyz_99";
        let masked = redact_basic_secrets(raw);
        assert!(!masked.contains("s3cret pass"), "{masked}");
        assert!(!masked.contains("abc123"), "{masked}");
        assert!(!masked.contains("xyz_99"), "{masked}");
        assert!(masked.contains("host=db.internal"), "{masked}");
        assert!(masked.contains("password=***"), "{masked}");
        assert!(masked.contains("token=***"), "{masked}");
        assert!(masked.contains("api_key: ***"), "{masked}");
    }

    #[tokio::test]
    async fn dispatcher_orders_newest_first_evicts_ring_and_broadcasts() {
        let dispatcher = EventDispatcher::with_capacity(Arc::new(CentralAuditManager::noop()), 3);
        let mut rx = dispatcher.subscribe();
        let req_id = Uuid::new_v4();

        for i in 1..=4 {
            dispatcher.dispatch(
                SystemEvent::new(EventType::McpToolCalled, EventStatus::Ok)
                    .actor("agent")
                    .target(format!("cube_{i}"))
                    .request_id(req_id)
                    .detail(format!("step={i} password=secret_{i}")),
            );
        }

        let recent = dispatcher.recent(10, None, None);
        assert_eq!(recent.len(), 3);
        assert_eq!(recent[0].target.as_deref(), Some("cube_4"));
        assert_eq!(recent[1].target.as_deref(), Some("cube_3"));
        assert_eq!(recent[2].target.as_deref(), Some("cube_2"));
        assert!(recent[0].detail.as_deref().unwrap().contains("password=***"));
        assert!(!recent[0].detail.as_deref().unwrap().contains("secret_4"));
        assert_eq!(recent[0].request_id, Some(req_id));

        let streamed = rx.recv().await.unwrap();
        assert_eq!(streamed.target.as_deref(), Some("cube_1"));
        assert_eq!(dispatcher.stats().dispatched, 4);
    }

    #[tokio::test]
    async fn recent_filters_by_event_type_and_status() {
        let dispatcher = EventDispatcher::noop();
        dispatcher.dispatch(
            SystemEvent::new(EventType::DrillthroughExecuted, EventStatus::Ok).target("Sales"),
        );
        dispatcher.dispatch(
            SystemEvent::new(EventType::SchemaValidationFailed, EventStatus::Warn).target("Bad"),
        );

        let only_warn = dispatcher.recent(10, None, Some(EventStatus::Warn));
        assert_eq!(only_warn.len(), 1);
        assert_eq!(only_warn[0].target.as_deref(), Some("Bad"));

        let only_drill = dispatcher.recent(10, Some("drillthrough_executed"), None);
        assert_eq!(only_drill.len(), 1);
        assert_eq!(only_drill[0].target.as_deref(), Some("Sales"));
    }
}
