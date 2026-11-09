import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  mapQueryPage,
  queryStatusLabel,
  QUERY_STATUS_OPTIONS,
  type QueryHistoryWire,
} from './queryLog.ts'

/**
 * The server's query-log response is snake_case and may contain nulls in any
 * optional field. The UI used to type such a response as its camelCase shape
 * and assign it straight through, which made every `rowCount`/`hasNext` read
 * `undefined` with no compiler error. These tests pin the mapping.
 */

function wire(overrides: Partial<QueryHistoryWire> = {}): QueryHistoryWire {
  return {
    entries: [
      {
        request_id: 'req-1',
        user_id: 'user-1',
        tenant_id: null,
        cube: 'Sales',
        mdx_text: 'SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]',
        compiled_sql: 'SELECT sum(unit_sales) FROM sales_fact',
        backend: 'clickhouse',
        started_at: '2026-11-09T09:00:00+00:00',
        duration_ms: 12,
        row_count: 40,
        status: 'success',
        error_message: null,
      },
    ],
    total: 1,
    page: 0,
    page_size: 50,
    has_next: false,
    has_prev: false,
    ...overrides,
  }
}

test('snake_case fields become the camelCase the page renders', () => {
  const page = mapQueryPage(wire())
  const entry = page.entries[0]
  assert.equal(entry.requestId, 'req-1')
  assert.equal(entry.mdxText, 'SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]')
  assert.equal(entry.compiledSql, 'SELECT sum(unit_sales) FROM sales_fact')
  assert.equal(entry.startedAt, '2026-11-09T09:00:00+00:00')
  assert.equal(entry.durationMs, 12)
  assert.equal(entry.rowCount, 40)
  assert.equal(page.pageSize, 50)
  assert.equal(page.hasNext, false)
  assert.equal(page.hasPrev, false)
})

test('a null entry list degrades to an empty page instead of throwing', () => {
  const page = mapQueryPage(wire({ entries: null, total: 0 }))
  assert.deepEqual(page.entries, [])
  assert.equal(page.total, 0)
})

test('null optionals survive the mapping as null, not undefined', () => {
  const page = mapQueryPage(
    wire({
      entries: [
        {
          request_id: 'req-2',
          user_id: 'user-2',
          tenant_id: 'tenant-1',
          cube: 'Inventory',
          mdx_text: 'SELECT [Measures].[Units] ON COLUMNS FROM [Inventory]',
          compiled_sql: null,
          backend: null,
          started_at: '2026-11-09T09:01:00+00:00',
          duration_ms: null,
          row_count: null,
          status: 'error',
          error_message: 'unknown member',
        },
      ],
    }),
  )
  const entry = page.entries[0]
  assert.equal(entry.compiledSql, null)
  assert.equal(entry.durationMs, null)
  assert.equal(entry.errorMessage, 'unknown member')
})

test('status labels cover the four API names and degrade for unknown ones', () => {
  assert.equal(QUERY_STATUS_OPTIONS.length, 5, 'All plus four statuses')
  assert.equal(queryStatusLabel('governor_rejected'), 'Governor rejected')
  assert.equal(queryStatusLabel('some_new_status'), 'some new status')
})
