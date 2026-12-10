//! Durable background task model & persistence sink (`durable_tasks`).
//!
//! Designed for idempotent, crash-recoverable operational jobs (e.g. Iceberg
//! compaction, snapshot expiration, orphan cleanup) across restarts. Zero
//! `turso` or `sqlx` imports live here so `rolap-xmla` / `rolap-cli` compile
//! with `default-features = false`.

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use uuid::Uuid;

use super::Error;

/// Lifecycle state of a persisted [`DurableTask`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    StaleRecovered,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Queued => "queued",
            TaskStatus::Running => "running",
            TaskStatus::Succeeded => "succeeded",
            TaskStatus::Failed => "failed",
            TaskStatus::Cancelled => "cancelled",
            TaskStatus::StaleRecovered => "stale_recovered",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "queued" => Some(TaskStatus::Queued),
            "running" => Some(TaskStatus::Running),
            "succeeded" => Some(TaskStatus::Succeeded),
            "failed" => Some(TaskStatus::Failed),
            "cancelled" => Some(TaskStatus::Cancelled),
            "stale_recovered" => Some(TaskStatus::StaleRecovered),
            _ => None,
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, TaskStatus::Queued | TaskStatus::Running)
    }
}

/// Persisted long-running operational task record (`durable_tasks`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DurableTask {
    pub task_id: Uuid,
    pub task_type: String,
    pub status: TaskStatus,
    pub idempotency_key: Option<String>,
    pub request_id: Option<Uuid>,
    pub actor: Option<String>,
    pub target: Option<String>,
    pub progress_pct: u8,
    pub checkpoint_json: Option<String>,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub lease_expires_at: Option<DateTime<Utc>>,
}

impl DurableTask {
    pub fn new(task_type: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            task_id: Uuid::new_v4(),
            task_type: task_type.into(),
            status: TaskStatus::Queued,
            idempotency_key: None,
            request_id: None,
            actor: None,
            target: None,
            progress_pct: 0,
            checkpoint_json: None,
            error_message: None,
            created_at: now,
            updated_at: now,
            lease_expires_at: Some(now + chrono::Duration::minutes(15)),
        }
    }

    pub fn idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into());
        self
    }

    pub fn request_id(mut self, request_id: Uuid) -> Self {
        self.request_id = Some(request_id);
        self
    }

    pub fn actor(mut self, actor: impl Into<String>) -> Self {
        self.actor = Some(actor.into());
        self
    }

    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }

    pub fn checkpoint_json(mut self, json: impl Into<String>) -> Self {
        self.checkpoint_json = Some(json.into());
        self
    }
}

/// Filter & pagination criteria for querying `durable_tasks`.
#[derive(Debug, Clone, Default)]
pub struct TaskFilter {
    pub status: Option<TaskStatus>,
    pub task_type: Option<String>,
    pub page: usize,
    pub page_size: usize,
}

/// One page of [`DurableTask`] records plus total matching count.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskPage {
    pub entries: Vec<DurableTask>,
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
}

impl TaskPage {
    pub fn empty(filter: &TaskFilter) -> Self {
        Self {
            entries: Vec::new(),
            total: 0,
            page: filter.page,
            page_size: filter.page_size.max(1),
        }
    }
}

/// Persistence contract for durable background jobs (`TursoSink`, `PostgresSink`,
/// and `InMemoryTaskSink`).
#[async_trait]
pub trait DurableTaskSink: Send + Sync {
    async fn submit_task(&self, task: &DurableTask) -> Result<DurableTask, Error>;

    async fn update_task(
        &self,
        task_id: Uuid,
        status: TaskStatus,
        progress_pct: u8,
        checkpoint_json: Option<&str>,
        error_message: Option<&str>,
        lease_expires_at: Option<DateTime<Utc>>,
    ) -> Result<bool, Error>;

    async fn get_task(&self, task_id: Uuid) -> Result<Option<DurableTask>, Error>;

    async fn list_tasks(&self, filter: &TaskFilter) -> Result<TaskPage, Error>;

    async fn cancel_task(&self, task_id: Uuid, reason: Option<&str>) -> Result<bool, Error>;

    /// Mark stale in-flight tasks as `stale_recovered`.
    ///
    /// - `None` (process boot): recovers every task still marked `queued` or `running`.
    /// - `Some(now)` (periodic sweep): recovers active tasks whose `lease_expires_at <= now`.
    async fn recover_stale_tasks(&self, now: Option<DateTime<Utc>>)
        -> Result<Vec<DurableTask>, Error>;
}

/// Thread-safe in-memory [`DurableTaskSink`] used as fallback in dev/tests when
/// no embedded Turso or Postgres store is open.
#[derive(Default)]
pub struct InMemoryTaskSink {
    tasks: RwLock<HashMap<Uuid, DurableTask>>,
}

impl InMemoryTaskSink {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl DurableTaskSink for InMemoryTaskSink {
    async fn submit_task(&self, task: &DurableTask) -> Result<DurableTask, Error> {
        let mut guard = self.tasks.write().await;
        if let Some(key) = task.idempotency_key.as_deref().filter(|k| !k.is_empty()) {
            if let Some(existing) = guard
                .values()
                .find(|t| t.status.is_active() && t.idempotency_key.as_deref() == Some(key))
            {
                return Err(Error::Conflict(format!(
                    "an active task ({}) already holds idempotency key '{key}'",
                    existing.task_id
                )));
            }
        }
        guard.insert(task.task_id, task.clone());
        Ok(task.clone())
    }

    async fn update_task(
        &self,
        task_id: Uuid,
        status: TaskStatus,
        progress_pct: u8,
        checkpoint_json: Option<&str>,
        error_message: Option<&str>,
        lease_expires_at: Option<DateTime<Utc>>,
    ) -> Result<bool, Error> {
        let mut guard = self.tasks.write().await;
        let Some(task) = guard.get_mut(&task_id) else {
            return Ok(false);
        };
        if !task.status.is_active() && task.status != status {
            return Ok(false);
        }
        task.status = status;
        task.progress_pct = progress_pct.min(100);
        if let Some(cp) = checkpoint_json {
            task.checkpoint_json = Some(cp.to_string());
        }
        if let Some(err) = error_message {
            task.error_message = Some(err.to_string());
        }
        task.lease_expires_at = lease_expires_at;
        task.updated_at = Utc::now();
        Ok(true)
    }

    async fn get_task(&self, task_id: Uuid) -> Result<Option<DurableTask>, Error> {
        Ok(self.tasks.read().await.get(&task_id).cloned())
    }

    async fn list_tasks(&self, filter: &TaskFilter) -> Result<TaskPage, Error> {
        let guard = self.tasks.read().await;
        let mut matched: Vec<DurableTask> = guard
            .values()
            .filter(|t| {
                if let Some(st) = filter.status {
                    if t.status != st {
                        return false;
                    }
                }
                if let Some(tt) = filter.task_type.as_deref().filter(|s| !s.is_empty()) {
                    if t.task_type != tt {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();
        matched.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.task_id.cmp(&a.task_id))
        });
        let total = matched.len();
        let page_size = filter.page_size.max(1);
        let start = filter.page.saturating_mul(page_size);
        let entries = if start >= total {
            Vec::new()
        } else {
            matched.into_iter().skip(start).take(page_size).collect()
        };
        Ok(TaskPage {
            entries,
            total,
            page: filter.page,
            page_size,
        })
    }

    async fn cancel_task(&self, task_id: Uuid, reason: Option<&str>) -> Result<bool, Error> {
        let mut guard = self.tasks.write().await;
        let Some(task) = guard.get_mut(&task_id) else {
            return Ok(false);
        };
        if !task.status.is_active() {
            return Ok(false);
        }
        task.status = TaskStatus::Cancelled;
        task.error_message = reason.map(ToString::to_string).or_else(|| {
            Some("cancelled via control plane".to_string())
        });
        task.lease_expires_at = None;
        task.updated_at = Utc::now();
        Ok(true)
    }

    async fn recover_stale_tasks(
        &self,
        now: Option<DateTime<Utc>>,
    ) -> Result<Vec<DurableTask>, Error> {
        let mut guard = self.tasks.write().await;
        let ts = Utc::now();
        let mut recovered = Vec::new();
        for task in guard.values_mut() {
            if !task.status.is_active() {
                continue;
            }
            let expired = match now {
                None => true,
                Some(cutoff) => task.lease_expires_at.is_some_and(|exp| exp <= cutoff),
            };
            if expired {
                task.status = TaskStatus::StaleRecovered;
                task.error_message = Some(
                    "recovered after server restart or lease expiration".to_string(),
                );
                task.lease_expires_at = None;
                task.updated_at = ts;
                recovered.push(task.clone());
            }
        }
        Ok(recovered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_status_round_trips() {
        for status in [
            TaskStatus::Queued,
            TaskStatus::Running,
            TaskStatus::Succeeded,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
            TaskStatus::StaleRecovered,
        ] {
            assert_eq!(TaskStatus::parse(status.as_str()), Some(status));
        }
        assert_eq!(TaskStatus::parse("unknown"), None);
    }

    #[tokio::test]
    async fn in_memory_task_sink_enforces_idempotency_and_stale_recovery() {
        let sink = InMemoryTaskSink::new();
        let mut task = DurableTask::new("iceberg_compact_data_files")
            .idempotency_key("iceberg:lake:sales.orders:compact_data_files")
            .target("lake:sales.orders");
        task.status = TaskStatus::Running;
        sink.submit_task(&task).await.expect("first submit");

        let dup = DurableTask::new("iceberg_compact_data_files")
            .idempotency_key("iceberg:lake:sales.orders:compact_data_files");
        let conflict = sink.submit_task(&dup).await.expect_err("duplicate must conflict");
        assert!(matches!(conflict, Error::Conflict(_)));

        let recovered = sink.recover_stale_tasks(None).await.expect("recover");
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].status, TaskStatus::StaleRecovered);

        // After recovery, the idempotency slot is free again.
        let resubmit = sink.submit_task(&dup).await.expect("resubmit after recovery");
        assert_eq!(resubmit.status, TaskStatus::Queued);
    }
}
