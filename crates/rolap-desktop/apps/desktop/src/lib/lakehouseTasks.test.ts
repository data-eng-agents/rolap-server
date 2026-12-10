import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  isTaskActive,
  mapDurableTask,
  mapTaskPage,
  parseCheckpointSummary,
  summarizeSnapshotHealth,
  validateMaintenanceParams,
} from './lakehouseTasks.ts'

test('validateMaintenanceParams enforces snapshot and orphan-file safety floors', () => {
  const okCompact = validateMaintenanceParams({
    action: 'compact_data_files',
    table: 'rustfs_catalog.sales.orders',
    olderThanHours: 0,
    retainLast: 5,
    targetFileSizeMb: 256,
  })
  assert.equal(okCompact.valid, true)
  assert.equal(okCompact.errors.length, 0)

  const shortExpire = validateMaintenanceParams({
    action: 'expire_snapshots',
    table: 'sales.orders',
    olderThanHours: 6,
    retainLast: 3,
    targetFileSizeMb: 256,
    forceOverride: false,
  })
  assert.equal(shortExpire.valid, false)
  assert.match(shortExpire.errors[0], /24 hours/)

  const overrideExpire = validateMaintenanceParams({
    action: 'expire_snapshots',
    table: 'sales.orders',
    olderThanHours: 6,
    retainLast: 3,
    targetFileSizeMb: 256,
    forceOverride: true,
  })
  assert.equal(overrideExpire.valid, true)
  assert.equal(overrideExpire.warnings.length, 1)

  const shortOrphan = validateMaintenanceParams({
    action: 'remove_orphan_files',
    table: 'sales.orders',
    olderThanHours: 48,
    retainLast: 5,
    targetFileSizeMb: 256,
    forceOverride: true,
  })
  assert.equal(shortOrphan.valid, false)
  assert.match(shortOrphan.errors[0], /72-hour/)
})

test('mapTaskPage normalizes durable task records and active status check', () => {
  const page = mapTaskPage({
    entries: [
      {
        task_id: '11111111-2222-3333-4444-555555555555',
        task_type: 'iceberg_compact_data_files',
        status: 'running',
        idempotency_key: 'iceberg:lake:sales.orders:compact_data_files',
        request_id: '99999999-2222-3333-4444-555555555555',
        actor: 'admin',
        target: 'lake:sales.orders',
        progress_pct: 120,
        checkpoint_json: '{"action":"compact_data_files","completed_statements":1,"total_statements":2}',
        error_message: null,
        created_at: '2026-12-10T01:00:00Z',
        updated_at: '2026-12-10T01:01:00Z',
        lease_expires_at: null,
      },
    ],
    total: 1,
    page: 0,
    page_size: 50,
    has_next: false,
    has_prev: false,
  })

  assert.equal(page.entries.length, 1)
  assert.equal(page.entries[0].progressPct, 100)
  assert.equal(isTaskActive(page.entries[0].status), true)
  assert.equal(isTaskActive('stale_recovered'), false)
  assert.equal(
    parseCheckpointSummary(page.entries[0].checkpointJson),
    'compact_data_files · 1/2 statements',
  )
  assert.equal(
    mapDurableTask({
      ...(page.entries[0] as any),
      task_id: 'x',
      task_type: 't',
      status: 'succeeded',
      actor: null,
      progress_pct: 100,
      created_at: '',
      updated_at: '',
    }).actor,
    'system',
  )
})

test('summarizeSnapshotHealth classifies snapshot bloat thresholds', () => {
  const healthy = summarizeSnapshotHealth([
    { sequence_number: 1, snapshot_id: '100', timestamp_ms: 1_733_800_000_000, manifest_list: 'm1.avro' },
  ])
  assert.equal(healthy.tier, 'healthy')
  assert.ok(healthy.latestIso)

  const warnList = Array.from({ length: 26 }, (_, i) => ({
    sequence_number: i + 1,
    snapshot_id: String(1000 + i),
    timestamp_ms: 1_733_800_000_000 + i * 1000,
    manifest_list: `m${i}.avro`,
  }))
  assert.equal(summarizeSnapshotHealth(warnList).tier, 'warn')
})
