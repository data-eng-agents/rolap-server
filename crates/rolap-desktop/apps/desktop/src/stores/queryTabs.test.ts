import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  tabSignature,
  historySignature,
  savedSignature,
  type QueryTab,
} from './queryTabs.ts'

/**
 * Regression tests for the Query page freeze.
 *
 * The store used to `watch([tabs, ...], scheduleSave, { deep: true })`.
 * A deep watcher walks every property of every tab, including each result
 * grid's `rows`. Once a query had run, opening another example re-walked all
 * those cells on the main thread and the page became unresponsive — even
 * though `snapshot()` persists no result data at all.
 *
 * These tests pin the property that makes the fix safe: the persistence
 * signatures read only the persisted fields, never `result`.
 */

/** A tab whose `result` explodes if anything reads it. */
function tabWithPoisonedResult(): QueryTab {
  const tab: QueryTab = {
    id: 'tab-1',
    title: 'Query 1',
    mdx: 'SELECT {} ON COLUMNS FROM [Sales]',
    lastExecutedMdx: 'SELECT {} ON COLUMNS FROM [Sales]',
    result: null as never,
    error: null,
    running: false,
    cancelled: false,
    executedAt: 1,
  }
  Object.defineProperty(tab, 'result', {
    enumerable: true,
    get() {
      throw new Error('persistence signature must not read tab.result')
    },
  })
  return tab
}

test('tabSignature never reads tab.result', () => {
  const sig = tabSignature(tabWithPoisonedResult())
  assert.match(sig, /tab-1/)
  assert.match(sig, /SELECT/)
})

test('tabSignature changes when a persisted field changes', () => {
  const base: QueryTab = {
    id: 'tab-1',
    title: 'Query 1',
    mdx: 'SELECT 1',
    lastExecutedMdx: '',
    result: null,
    error: null,
    running: false,
    cancelled: false,
    executedAt: null,
  }
  const before = tabSignature(base)

  assert.notEqual(tabSignature({ ...base, mdx: 'SELECT 2' }), before, 'mdx edit')
  assert.notEqual(tabSignature({ ...base, title: 'Renamed' }), before, 'rename')
  assert.notEqual(
    tabSignature({ ...base, lastExecutedMdx: 'SELECT 1' }),
    before,
    'dirty-state flip after run',
  )
  assert.notEqual(tabSignature({ ...base, executedAt: 42 }), before, 'run timestamp')
})

test('tabSignature ignores transient execution flags', () => {
  // running/cancelled/result are deliberately not persisted, so flipping
  // them must not schedule a save.
  const base: QueryTab = {
    id: 'tab-1',
    title: 'Query 1',
    mdx: 'SELECT 1',
    lastExecutedMdx: '',
    result: null,
    error: 'boom',
    running: false,
    cancelled: false,
    executedAt: null,
  }
  assert.equal(
    tabSignature({ ...base, running: true }),
    tabSignature({ ...base, running: false }),
  )
  assert.equal(
    tabSignature({ ...base, error: null }),
    tabSignature({ ...base, error: 'boom' }),
  )
})

test('two tabs with identical fields but different ids do not collide', () => {
  const mk = (id: string): QueryTab => ({
    id,
    title: 'Query 1',
    mdx: 'SELECT 1',
    lastExecutedMdx: '',
    result: null,
    error: null,
    running: false,
    cancelled: false,
    executedAt: null,
  })
  assert.notEqual(tabSignature(mk('a')), tabSignature(mk('b')))
})

test('history and saved signatures reflect their persisted fields', () => {
  const h = { mdx: 'SELECT 1', executedAt: 1, rowCount: 5, executionTimeMs: 3, success: true }
  assert.notEqual(historySignature(h), historySignature({ ...h, rowCount: 6 }))
  assert.notEqual(historySignature(h), historySignature({ ...h, success: false }))

  const q = {
    id: 'sq-1',
    name: 'Q',
    mdx: 'SELECT 1',
    database: '',
    pinned: false,
    createdAt: 1,
    updatedAt: 1,
  }
  assert.notEqual(savedSignature(q), savedSignature({ ...q, name: 'Q2' }))
  assert.notEqual(savedSignature(q), savedSignature({ ...q, pinned: true }))
  assert.notEqual(savedSignature(q), savedSignature({ ...q, mdx: 'SELECT 2' }))
})

test('signature computation stays fast with a large result attached', () => {
  // 50k cells: the old deep watch walked all of these on every mutation.
  const rows = Array.from({ length: 5_000 }, (_, i) => [i, `v${i}`, null, i * 2])
  const tab: QueryTab = {
    id: 'tab-1',
    title: 'Query 1',
    mdx: 'SELECT {} ON COLUMNS FROM [Sales]',
    lastExecutedMdx: 'SELECT {} ON COLUMNS FROM [Sales]',
    result: { columns: ['a', 'b', 'c', 'd'].map((name, i) => ({ name, type: i % 2 === 0 ? 'INT32' : null })), rows, rowCount: rows.length, executionTimeMs: 12 },
    error: null,
    running: false,
    cancelled: false,
    executedAt: 7,
  }
  const started = process.hrtime.bigint()
  for (let i = 0; i < 1_000; i++) tabSignature(tab)
  const ms = Number(process.hrtime.bigint() - started) / 1e6
  assert.ok(ms < 50, `1000 signature calls took ${ms.toFixed(1)}ms`)
})
