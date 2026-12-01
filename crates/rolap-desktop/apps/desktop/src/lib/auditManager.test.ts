import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  buildLogCorrelationRoute,
  eventStatusLabel,
  mapActiveQueries,
  mapAuditSummary,
  mapSystemEventPage,
  mergeRecentQueries,
  parseLogRouteQuery,
} from './auditManager.ts'

test('mapSystemEventPage converts snake_case wire payloads and tolerates null entries', () => {
  const empty = mapSystemEventPage({
    entries: null,
    total: 0,
    page: 0,
    page_size: 50,
    has_next: false,
    has_prev: false,
  })
  assert.deepEqual(empty.entries, [])
  assert.equal(empty.pageSize, 50)

  const page = mapSystemEventPage({
    entries: [
      {
        event_id: 'evt-1',
        event_type: 'schema_reloaded',
        actor: 'control_plane',
        target: 'schemas/foodmart.yaml',
        status: 'ok',
        detail: 'cubes=2',
        request_id: '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b',
        created_at: '2026-12-01T10:00:00Z',
      },
    ],
    total: 1,
    page: 0,
    page_size: 25,
    has_next: false,
    has_prev: false,
  })
  assert.equal(page.entries[0].id, 'evt-1')
  assert.equal(page.entries[0].eventType, 'schema_reloaded')
  assert.equal(page.entries[0].requestId, '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b')
  assert.equal(page.pageSize, 25)
})

test('mapAuditSummary computes cache totals and degrades gracefully on empty payloads', () => {
  const zero = mapAuditSummary({})
  assert.equal(zero.totalQueries, 0)
  assert.equal(zero.cacheHitRate, null)
  assert.equal(zero.cacheEntries, 0)

  const full = mapAuditSummary({
    audit: {
      total_queries: 120,
      success_queries: 114,
      error_queries: 4,
      cancelled_queries: 1,
      governor_rejected_queries: 1,
      total_events: 14,
      error_events: 1,
      avg_duration_ms: 42.6,
    },
    active_queries: 2,
    cache: {
      l0_schemas: { entries: 1, weighted_bytes: 1, hits: 5, misses: 1, hit_rate: 0.83 },
      l1_members: { entries: 4, weighted_bytes: 4, hits: 10, misses: 0, hit_rate: 1 },
      l2_plans: { entries: 10, weighted_bytes: 10, hits: 15, misses: 5, hit_rate: 0.75 },
      l3_results: { entries: 8, weighted_bytes: 4096, hits: 10, misses: 4, hit_rate: 0.71 },
      total_hits: 40,
      total_misses: 10,
      overall_hit_rate: 0.8,
    },
  })

  assert.equal(full.totalQueries, 120)
  assert.equal(full.failedQueries, 6)
  assert.equal(full.avgQueryDurationMs, 43)
  assert.equal(full.activeQueries, 2)
  assert.equal(full.cacheEntries, 23)
  assert.equal(full.cacheWeightedBytes, 4111)
  assert.equal(full.cacheHitRate, 80.0)
})

test('mapActiveQueries extracts running queries safely', () => {
  const list = mapActiveQueries({
    active: [
      {
        request_id: '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b',
        cube: 'Sales',
        user_id: 'alice',
        started_at: '2026-12-01T10:00:00Z',
        elapsed_ms: 1500,
      },
    ],
  })
  assert.equal(list.length, 1)
  assert.equal(list[0].requestId, '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b')
  assert.equal(list[0].status, 'running')
})

test('buildLogCorrelationRoute and parseLogRouteQuery round-trip request_id deep links', () => {
  const route = buildLogCorrelationRoute(' 8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b ')
  assert.equal(route.path, '/logs')
  assert.deepEqual(route.query, {
    tab: 'app',
    source: 'server',
    search: '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b',
  })

  const parsed = parseLogRouteQuery(route.query)
  assert.deepEqual(parsed, {
    tab: 'app',
    source: 'server',
    search: '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b',
  })

  assert.deepEqual(parseLogRouteQuery({ tab: 'invalid', source: 'bogus', search: '   ' }), {})
})

test('mergeRecentQueries prefers server entries when present and falls back to local console history', () => {
  const local = [
    {
      mdx: 'SELECT FROM [Local]',
      executedAt: 1700000000000,
      rowCount: 5,
      executionTimeMs: 9,
      success: true,
    },
  ]
  const fallback = mergeRecentQueries(local, [])
  assert.equal(fallback.length, 1)
  assert.equal(fallback[0].source, 'local')
  assert.equal(fallback[0].status, 'success')

  const preferred = mergeRecentQueries(local, [
    {
      requestId: 'req-1',
      cube: 'Sales',
      mdxText: 'SELECT FROM [Sales]',
      status: 'success',
      durationMs: 12,
      rowCount: 40,
      startedAt: '2026-11-09T09:00:00+00:00',
    },
  ])
  assert.equal(preferred.length, 1)
  assert.equal(preferred[0].source, 'server')
  assert.equal(preferred[0].requestId, 'req-1')
})

test('eventStatusLabel formats standard and unknown statuses', () => {
  assert.equal(eventStatusLabel('warn'), 'Warning')
  assert.equal(eventStatusLabel('custom_state'), 'custom state')
})
