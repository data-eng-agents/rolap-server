//! Centralized Log & Audit Manager (`docs/adr/0019-centralized-log-and-audit-manager.md`).
//!
//! Unifies durable query auditing (`QueryLogSink`), operational system/schema
//! events (`EventLogSink`), summary telemetry (`AuditSummary`), and backend SQL
//! `request_id` comment tagging behind a single facade (`CentralAuditManager`).
//!
//! All types in this module are feature-independent (no `turso` or `sqlx`
//! dependency) so `rolap-xmla` and `rolap-cli` can depend on `rolap-audit` with
//! `default-features = false`.

use std::borrow::Cow;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use super::tasks::{
    DurableTask, DurableTaskSink, InMemoryTaskSink, TaskFilter, TaskPage, TaskStatus,
};
use super::{tag_sql_with_request_id, Error, NoopSink, QueryFilter, QueryLogEntry, QueryLogSink, QueryPage};

/// Taxonomy of operational events persisted to `system_events`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventType {
    ServerStarted,
    SchemaValidated,
    SchemaValidationFailed,
    SchemaReloaded,
    CatalogRegistered,
    DatasourceUpdated,
    QueryCancelled,
    AuditPurged,
    CacheInvalidated,
    DrillthroughExecuted,
    PivotReportShared,
    PivotReportExported,
    SqlViewImported,
    McpToolCalled,
    PgWireQueryExecuted,
    LakehouseMaintenance,
    ConnectionProbed,
    TaskQueued,
    TaskCompleted,
    TaskFailed,
    TaskCancelled,
    TaskRecovered,
    LicenseTrialStarted,
    LicenseActivated,
    LicenseDeactivated,
    Custom(String),
}

impl EventType {
    pub fn as_str(&self) -> &str {
        match self {
            EventType::ServerStarted => "server_started",
            EventType::SchemaValidated => "schema_validated",
            EventType::SchemaValidationFailed => "schema_validation_failed",
            EventType::SchemaReloaded => "schema_reloaded",
            EventType::CatalogRegistered => "catalog_registered",
            EventType::DatasourceUpdated => "datasource_updated",
            EventType::QueryCancelled => "query_cancelled",
            EventType::AuditPurged => "audit_purged",
            EventType::CacheInvalidated => "cache_invalidated",
            EventType::DrillthroughExecuted => "drillthrough_executed",
            EventType::PivotReportShared => "pivot_report_shared",
            EventType::PivotReportExported => "pivot_report_exported",
            EventType::SqlViewImported => "sql_view_imported",
            EventType::McpToolCalled => "mcp_tool_called",
            EventType::PgWireQueryExecuted => "pg_wire_query_executed",
            EventType::LakehouseMaintenance => "lakehouse_maintenance",
            EventType::ConnectionProbed => "connection_probed",
            EventType::TaskQueued => "task_queued",
            EventType::TaskCompleted => "task_completed",
            EventType::TaskFailed => "task_failed",
            EventType::TaskCancelled => "task_cancelled",
            EventType::TaskRecovered => "task_recovered",
            EventType::LicenseTrialStarted => "license_trial_started",
            EventType::LicenseActivated => "license_activated",
            EventType::LicenseDeactivated => "license_deactivated",
            EventType::Custom(s) => s.as_str(),
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "server_started" => EventType::ServerStarted,
            "schema_validated" => EventType::SchemaValidated,
            "schema_validation_failed" => EventType::SchemaValidationFailed,
            "schema_reloaded" => EventType::SchemaReloaded,
            "catalog_registered" => EventType::CatalogRegistered,
            "datasource_updated" => EventType::DatasourceUpdated,
            "query_cancelled" => EventType::QueryCancelled,
            "audit_purged" => EventType::AuditPurged,
            "cache_invalidated" => EventType::CacheInvalidated,
            "drillthrough_executed" => EventType::DrillthroughExecuted,
            "pivot_report_shared" => EventType::PivotReportShared,
            "pivot_report_exported" => EventType::PivotReportExported,
            "sql_view_imported" => EventType::SqlViewImported,
            "mcp_tool_called" => EventType::McpToolCalled,
            "pg_wire_query_executed" => EventType::PgWireQueryExecuted,
            "lakehouse_maintenance" => EventType::LakehouseMaintenance,
            "connection_probed" => EventType::ConnectionProbed,
            "task_queued" => EventType::TaskQueued,
            "task_completed" => EventType::TaskCompleted,
            "task_failed" => EventType::TaskFailed,
            "task_cancelled" => EventType::TaskCancelled,
            "task_recovered" => EventType::TaskRecovered,
            "license_trial_started" => EventType::LicenseTrialStarted,
            "license_activated" => EventType::LicenseActivated,
            "license_deactivated" => EventType::LicenseDeactivated,
            other => EventType::Custom(other.to_string()),
        }
    }
}

impl Serialize for EventType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for EventType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(EventType::parse(&s))
    }
}

/// Severity / outcome of a [`SystemEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    Ok,
    Warn,
    Error,
}

impl EventStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            EventStatus::Ok => "ok",
            EventStatus::Warn => "warn",
            EventStatus::Error => "error",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "ok" => Some(EventStatus::Ok),
            "warn" => Some(EventStatus::Warn),
            "error" => Some(EventStatus::Error),
            _ => None,
        }
    }
}

/// Durable operational event row stored alongside `query_log`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemEvent {
    pub event_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub event_type: EventType,
    pub status: EventStatus,
    pub actor: Option<String>,
    pub target: Option<String>,
    pub request_id: Option<Uuid>,
    pub detail: Option<String>,
}

impl SystemEvent {
    pub fn new(event_type: EventType, status: EventStatus) -> Self {
        Self {
            event_id: Uuid::new_v4(),
            created_at: Utc::now(),
            event_type,
            status,
            actor: None,
            target: None,
            request_id: None,
            detail: None,
        }
    }

    pub fn actor(mut self, actor: impl Into<String>) -> Self {
        self.actor = Some(actor.into());
        self
    }

    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }

    pub fn request_id(mut self, request_id: Uuid) -> Self {
        self.request_id = Some(request_id);
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// Filter & pagination criteria for querying `system_events`.
#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    pub search: Option<String>,
    pub event_type: Option<String>,
    pub status: Option<EventStatus>,
    pub request_id: Option<Uuid>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub page: usize,
    pub page_size: usize,
}

/// One page of [`SystemEvent`] rows plus total matching count.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventPage {
    pub entries: Vec<SystemEvent>,
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
}

impl EventPage {
    pub fn empty(filter: &EventFilter) -> Self {
        Self {
            entries: Vec::new(),
            total: 0,
            page: filter.page,
            page_size: filter.page_size,
        }
    }
}

/// Aggregated query + event summary served by `/logs/summary`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AuditSummary {
    pub total_queries: usize,
    pub success_queries: usize,
    pub error_queries: usize,
    pub cancelled_queries: usize,
    pub governor_rejected_queries: usize,
    pub avg_duration_ms: Option<f64>,
    pub total_events: usize,
    pub error_events: usize,
    pub last_query_at: Option<DateTime<Utc>>,
    pub last_event_at: Option<DateTime<Utc>>,
}

/// Sink trait for operational system events (`system_events`).
#[async_trait]
pub trait EventLogSink: Send + Sync {
    async fn record_event(&self, event: &SystemEvent) -> Result<(), Error>;

    async fn list_events(&self, filter: &EventFilter) -> Result<EventPage, Error> {
        Ok(EventPage::empty(filter))
    }

    async fn purge_events(&self, cutoff: Option<DateTime<Utc>>) -> Result<usize, Error> {
        let _ = cutoff;
        Ok(0)
    }

    async fn audit_summary(&self) -> Result<AuditSummary, Error> {
        Ok(AuditSummary::default())
    }
}

/// Fallback no-op event sink used when no durable control-plane store is open.
pub struct NoopEventSink;

#[async_trait]
impl EventLogSink for NoopEventSink {
    async fn record_event(&self, event: &SystemEvent) -> Result<(), Error> {
        tracing::debug!(
            event_id = %event.event_id,
            event_type = %event.event_type.as_str(),
            status = ?event.status,
            "system_event (noop sink, not persisted)"
        );
        Ok(())
    }
}

/// Unified Centralized Log & Audit Manager combining query logs, operational
/// system events, summary aggregation, and backend SQL request-id tagging.
#[derive(Clone)]
pub struct CentralAuditManager {
    query_sink: Arc<dyn QueryLogSink>,
    event_sink: Arc<dyn EventLogSink>,
    task_sink: Arc<dyn DurableTaskSink>,
    sql_tagging_enabled: bool,
}

impl CentralAuditManager {
    pub fn new(
        query_sink: Arc<dyn QueryLogSink>,
        event_sink: Arc<dyn EventLogSink>,
    ) -> Self {
        Self {
            query_sink,
            event_sink,
            task_sink: Arc::new(InMemoryTaskSink::new()),
            sql_tagging_enabled: false,
        }
    }

    pub fn noop() -> Self {
        Self::new(Arc::new(NoopSink), Arc::new(NoopEventSink))
    }

    pub fn with_task_sink(mut self, task_sink: Arc<dyn DurableTaskSink>) -> Self {
        self.task_sink = task_sink;
        self
    }

    pub fn with_sql_tagging(mut self, enabled: bool) -> Self {
        self.sql_tagging_enabled = enabled;
        self
    }

    pub fn query_sink(&self) -> &Arc<dyn QueryLogSink> {
        &self.query_sink
    }

    pub fn event_sink(&self) -> &Arc<dyn EventLogSink> {
        &self.event_sink
    }

    pub fn task_sink(&self) -> &Arc<dyn DurableTaskSink> {
        &self.task_sink
    }

    pub fn sql_tagging_enabled(&self) -> bool {
        self.sql_tagging_enabled
    }

    /// Tag outgoing backend SQL with `/* rolap_request_id=<uuid> */` when enabled.
    /// Idempotent if already tagged.
    pub fn prepare_backend_sql<'a>(&self, sql: &'a str, request_id: Uuid) -> Cow<'a, str> {
        if !self.sql_tagging_enabled {
            return Cow::Borrowed(sql);
        }
        let trimmed = sql.trim_start();
        if trimmed.starts_with("/* rolap_request_id=") {
            return Cow::Borrowed(sql);
        }
        Cow::Owned(tag_sql_with_request_id(sql, request_id))
    }

    pub async fn record_query(&self, entry: &QueryLogEntry) -> Result<(), Error> {
        self.query_sink.record(entry).await
    }

    pub async fn query_page(&self, filter: &QueryFilter) -> Result<QueryPage, Error> {
        self.query_sink.query_page(filter).await
    }

    pub async fn purge_queries(&self, cutoff: Option<DateTime<Utc>>) -> Result<usize, Error> {
        self.query_sink.purge(cutoff).await
    }

    pub async fn record_event(&self, event: &SystemEvent) -> Result<(), Error> {
        self.event_sink.record_event(event).await
    }

    /// Best-effort helper: logs a warning on sink failure without aborting callers.
    pub async fn emit_event(&self, event: SystemEvent) {
        if let Err(err) = self.event_sink.record_event(&event).await {
            tracing::warn!(
                event_id = %event.event_id,
                event_type = %event.event_type.as_str(),
                error = %err,
                "failed to record system_event"
            );
        }
    }

    pub async fn list_events(&self, filter: &EventFilter) -> Result<EventPage, Error> {
        self.event_sink.list_events(filter).await
    }

    pub async fn purge_events(&self, cutoff: Option<DateTime<Utc>>) -> Result<usize, Error> {
        self.event_sink.purge_events(cutoff).await
    }

    pub async fn summary(&self) -> Result<AuditSummary, Error> {
        self.event_sink.audit_summary().await
    }

    /// Enforce a retention window across both `query_log` and `system_events`,
    /// returning the counts deleted and emitting an `audit_purged` system event
    /// when any rows were removed.
    pub async fn enforce_retention(&self, retention_days: u32) -> Result<RetentionReport, Error> {
        if retention_days == 0 {
            return Err(Error::Sink(
                "retention_days must be a positive integer".to_string(),
            ));
        }
        let cutoff = Utc::now() - chrono::Duration::days(i64::from(retention_days));
        let deleted_queries = self.purge_queries(Some(cutoff)).await?;
        let deleted_events = self.purge_events(Some(cutoff)).await?;
        if deleted_queries > 0 || deleted_events > 0 {
            self.emit_event(
                SystemEvent::new(EventType::AuditPurged, EventStatus::Ok)
                    .actor("retention_policy")
                    .target("audit")
                    .detail(format!(
                        "retention_days={retention_days} deleted_queries={deleted_queries} deleted_events={deleted_events}"
                    )),
            )
            .await;
        }
        Ok(RetentionReport {
            retention_days,
            cutoff,
            deleted_queries,
            deleted_events,
        })
    }

    pub async fn submit_task(&self, task: &DurableTask) -> Result<DurableTask, Error> {
        self.task_sink.submit_task(task).await
    }

    pub async fn update_task(
        &self,
        task_id: Uuid,
        status: TaskStatus,
        progress_pct: u8,
        checkpoint_json: Option<&str>,
        error_message: Option<&str>,
        lease_expires_at: Option<DateTime<Utc>>,
    ) -> Result<bool, Error> {
        self.task_sink
            .update_task(
                task_id,
                status,
                progress_pct,
                checkpoint_json,
                error_message,
                lease_expires_at,
            )
            .await
    }

    pub async fn get_task(&self, task_id: Uuid) -> Result<Option<DurableTask>, Error> {
        self.task_sink.get_task(task_id).await
    }

    pub async fn list_tasks(&self, filter: &TaskFilter) -> Result<TaskPage, Error> {
        self.task_sink.list_tasks(filter).await
    }

    pub async fn cancel_task(&self, task_id: Uuid, reason: Option<&str>) -> Result<bool, Error> {
        self.task_sink.cancel_task(task_id, reason).await
    }

    pub async fn recover_stale_tasks(
        &self,
        now: Option<DateTime<Utc>>,
    ) -> Result<Vec<DurableTask>, Error> {
        self.task_sink.recover_stale_tasks(now).await
    }
}

/// Summary returned by [`CentralAuditManager::enforce_retention`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetentionReport {
    pub retention_days: u32,
    pub cutoff: DateTime<Utc>,
    pub deleted_queries: usize,
    pub deleted_events: usize,
}

impl Default for CentralAuditManager {
    fn default() -> Self {
        Self::noop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_type_serializes_as_flat_snake_case_string() {
        let json = serde_json::to_string(&EventType::SchemaReloaded).unwrap();
        assert_eq!(json, "\"schema_reloaded\"");
        let parsed: EventType = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, EventType::SchemaReloaded);

        let custom = EventType::parse("lakehouse_sync");
        assert_eq!(custom.as_str(), "lakehouse_sync");
        assert_eq!(
            serde_json::to_string(&custom).unwrap(),
            "\"lakehouse_sync\""
        );
    }

    #[test]
    fn prepare_backend_sql_tags_only_when_enabled_and_is_idempotent() {
        let req_id = Uuid::new_v4();
        let raw = "SELECT 1";

        let off = CentralAuditManager::noop();
        assert_eq!(off.prepare_backend_sql(raw, req_id), "SELECT 1");

        let on = CentralAuditManager::noop().with_sql_tagging(true);
        let tagged = on.prepare_backend_sql(raw, req_id);
        assert!(tagged.starts_with(&format!("/* rolap_request_id={req_id} */")));
        assert!(tagged.ends_with("SELECT 1"));

        // Second pass does not double-wrap.
        let again = on.prepare_backend_sql(&tagged, req_id);
        assert_eq!(again, tagged);
    }

    #[tokio::test]
    async fn noop_manager_returns_empty_events_and_default_summary() {
        let mgr = CentralAuditManager::noop();
        let ev = SystemEvent::new(EventType::CacheInvalidated, EventStatus::Ok)
            .actor("studio")
            .target("FoodMart");
        mgr.record_event(&ev).await.unwrap();

        let page = mgr
            .list_events(&EventFilter {
                page: 1,
                page_size: 25,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 0);
        assert_eq!(page.page, 1);
        assert_eq!(page.page_size, 25);
        assert_eq!(mgr.summary().await.unwrap().total_queries, 0);
    }
}
