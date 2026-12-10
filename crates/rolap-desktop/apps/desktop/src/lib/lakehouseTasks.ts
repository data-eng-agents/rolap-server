/**
 * Pure domain mappers, safeguard validators, and presentation helpers for
 * Iceberg / Lakehouse Maintenance & the Durable Task Engine.
 *
 * Kept dependency-free (no `@/` imports) so both Vite/Vue and `node --test`
 * execute the exact same logic.
 */

export type TaskStatusName =
  | 'queued'
  | 'running'
  | 'succeeded'
  | 'failed'
  | 'cancelled'
  | 'stale_recovered'

export type IcebergMaintenanceAction =
  | 'compact_data_files'
  | 'expire_snapshots'
  | 'remove_orphan_files'
  | 'rewrite_manifests'

export interface DurableTaskWire {
  task_id: string
  task_type: string
  status: TaskStatusName | string
  idempotency_key: string | null
  request_id: string | null
  actor: string | null
  target: string | null
  progress_pct: number
  checkpoint_json: string | null
  error_message: string | null
  created_at: string
  updated_at: string
  lease_expires_at: string | null
}

export interface TaskPageWire {
  entries: DurableTaskWire[] | null
  total: number
  page: number
  page_size: number
  has_next: boolean
  has_prev: boolean
}

export interface DurableTask {
  taskId: string
  taskType: string
  status: TaskStatusName | string
  idempotencyKey: string | null
  requestId: string | null
  actor: string
  target: string
  progressPct: number
  checkpointJson: string | null
  errorMessage: string | null
  createdAt: string
  updatedAt: string
  leaseExpiresAt: string | null
}

export interface TaskPage {
  entries: DurableTask[]
  total: number
  page: number
  pageSize: number
  hasNext: boolean
  hasPrev: boolean
}

export interface IcebergTableItem {
  schema: string
  name: string
  full_name: string
  estimated_rows: number | null
}

export interface IcebergSnapshotItem {
  sequence_number: number | null
  snapshot_id: string
  timestamp_ms: number | null
  manifest_list: string
}

export interface IcebergMaintenancePlanResult {
  dry_run: boolean
  queued: boolean
  action: IcebergMaintenanceAction | string
  datasource: string | null
  table: string
  safeguard_ok?: boolean
  older_than_hours?: number
  retain_last?: number
  target_file_size_mb?: number
  plan_sql?: string[]
  warnings?: string[]
  task?: DurableTaskWire
}

export const TASK_STATUS_OPTIONS: ReadonlyArray<{
  value: '' | TaskStatusName
  label: string
}> = [
  { value: '', label: 'All statuses' },
  { value: 'queued', label: 'Queued' },
  { value: 'running', label: 'Running' },
  { value: 'succeeded', label: 'Succeeded' },
  { value: 'failed', label: 'Failed' },
  { value: 'cancelled', label: 'Cancelled' },
  { value: 'stale_recovered', label: 'Stale recovered' },
]

export const ICEBERG_ACTION_OPTIONS: ReadonlyArray<{
  value: IcebergMaintenanceAction
  label: string
  description: string
}> = [
  {
    value: 'compact_data_files',
    label: 'Compact small files',
    description: 'Merge fragmented Parquet files up to the target file size.',
  },
  {
    value: 'expire_snapshots',
    label: 'Expire snapshots',
    description: 'Prune old table snapshots while preserving recent history.',
  },
  {
    value: 'remove_orphan_files',
    label: 'Remove orphan files',
    description: 'Clean unreferenced files older than the 72-hour active-writer safety floor.',
  },
  {
    value: 'rewrite_manifests',
    label: 'Rewrite manifests',
    description: 'Consolidate Iceberg manifest lists for faster metadata planning.',
  },
]

export function isTaskActive(status: string): boolean {
  return status === 'queued' || status === 'running'
}

export function taskStatusLabel(status: string): string {
  return (
    TASK_STATUS_OPTIONS.find((opt) => opt.value === status)?.label ??
    status.replace(/_/g, ' ')
  )
}

export function mapDurableTask(w: DurableTaskWire): DurableTask {
  return {
    taskId: w.task_id ?? '',
    taskType: w.task_type ?? '',
    status: w.status ?? 'queued',
    idempotencyKey: w.idempotency_key ?? null,
    requestId: w.request_id ?? null,
    actor: w.actor ?? 'system',
    target: w.target ?? '',
    progressPct: Math.max(0, Math.min(100, Number(w.progress_pct ?? 0))),
    checkpointJson: w.checkpoint_json ?? null,
    errorMessage: w.error_message ?? null,
    createdAt: w.created_at ?? '',
    updatedAt: w.updated_at ?? '',
    leaseExpiresAt: w.lease_expires_at ?? null,
  }
}

export function mapTaskPage(w: TaskPageWire): TaskPage {
  return {
    entries: (w.entries ?? []).map(mapDurableTask),
    total: w.total ?? 0,
    page: w.page ?? 0,
    pageSize: w.page_size ?? 50,
    hasNext: w.has_next ?? false,
    hasPrev: w.has_prev ?? false,
  }
}

export interface MaintenanceValidationInput {
  action: IcebergMaintenanceAction
  table: string
  olderThanHours: number
  retainLast: number
  targetFileSizeMb: number
  forceOverride?: boolean
}

export interface MaintenanceValidationResult {
  valid: boolean
  errors: string[]
  warnings: string[]
}

const SAFE_TABLE_RE = /^[A-Za-z_][A-Za-z0-9_-]*(\.[A-Za-z_][A-Za-z0-9_-]*){0,2}$/

export function validateMaintenanceParams(
  input: MaintenanceValidationInput,
): MaintenanceValidationResult {
  const errors: string[] = []
  const warnings: string[] = []
  const table = input.table.trim()

  if (!table || !SAFE_TABLE_RE.test(table)) {
    errors.push(
      'Enter a valid Iceberg table name (table, schema.table, or catalog.schema.table).',
    )
  }

  if (input.action === 'expire_snapshots') {
    if (!Number.isFinite(input.retainLast) || input.retainLast < 1) {
      errors.push('Retain at least 1 snapshot.')
    }
    if (!Number.isFinite(input.olderThanHours) || input.olderThanHours < 0) {
      errors.push('Retention age (hours) must be non-negative.')
    } else if (input.olderThanHours < 24 && !input.forceOverride) {
      errors.push(
        'Snapshot expiration requires at least 24 hours retention unless override is checked.',
      )
    } else if (input.olderThanHours < 24 && input.forceOverride) {
      warnings.push(
        `Safety override enabled: expiring snapshots younger than 24h (${input.olderThanHours}h).`,
      )
    }
  }

  if (input.action === 'remove_orphan_files') {
    if (!Number.isFinite(input.olderThanHours) || input.olderThanHours < 72) {
      errors.push(
        'Orphan file removal enforces a hard 72-hour safety floor to protect active writers.',
      )
    } else {
      warnings.push(
        'Verify no external ingestion pipelines have uncommitted staging files.',
      )
    }
  }

  if (input.action === 'compact_data_files') {
    if (
      !Number.isFinite(input.targetFileSizeMb) ||
      input.targetFileSizeMb < 16 ||
      input.targetFileSizeMb > 4096
    ) {
      errors.push('Target Parquet file size must be between 16 MB and 4096 MB.')
    }
  }

  return {
    valid: errors.length === 0,
    errors,
    warnings,
  }
}

export interface SnapshotHealthSummary {
  count: number
  latestIso: string | null
  tier: 'healthy' | 'moderate' | 'warn'
  summaryText: string
}

export function summarizeSnapshotHealth(
  snapshots: IcebergSnapshotItem[],
): SnapshotHealthSummary {
  const count = snapshots.length
  const latestMs = snapshots.reduce<number | null>((acc, s) => {
    if (typeof s.timestamp_ms !== 'number' || !Number.isFinite(s.timestamp_ms)) return acc
    return acc === null || s.timestamp_ms > acc ? s.timestamp_ms : acc
  }, null)
  const latestIso = latestMs !== null ? new Date(latestMs).toISOString() : null

  if (count >= 25) {
    return {
      count,
      latestIso,
      tier: 'warn',
      summaryText: `${count} active snapshots — consider expiring older snapshots and rewriting manifests.`,
    }
  }
  if (count >= 10) {
    return {
      count,
      latestIso,
      tier: 'moderate',
      summaryText: `${count} snapshots retained — moderate metadata footprint.`,
    }
  }
  return {
    count,
    latestIso,
    tier: 'healthy',
    summaryText:
      count === 0
        ? 'No snapshots recorded yet.'
        : `${count} snapshot${count === 1 ? '' : 's'} — metadata footprint looks healthy.`,
  }
}

export function parseCheckpointSummary(raw: string | null): string {
  if (!raw) return '—'
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>
    const step = typeof parsed.step === 'string' ? parsed.step : ''
    const done =
      typeof parsed.completed_statements === 'number' &&
      typeof parsed.total_statements === 'number'
        ? `${parsed.completed_statements}/${parsed.total_statements} statements`
        : ''
    const action = typeof parsed.action === 'string' ? parsed.action : ''
    return [action, step, done].filter(Boolean).join(' · ') || raw
  } catch {
    return raw
  }
}
