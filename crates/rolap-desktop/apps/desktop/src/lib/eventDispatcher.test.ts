import test from 'node:test'
import assert from 'node:assert/strict'

import {
  ClientEventDispatcher,
  filterClientEvents,
  redactSecrets,
} from './eventDispatcher.ts'

test('redactSecrets scrubs labeled credentials while keeping diagnostic fields', () => {
  const masked = redactSecrets(
    'connect failed host=sr.internal password="my secret!" token=abc123 api_key: secret_xyz',
  )
  assert.ok(!masked.includes('my secret!'))
  assert.ok(!masked.includes('abc123'))
  assert.ok(!masked.includes('secret_xyz'))
  assert.ok(masked.includes('host=sr.internal'))
  assert.ok(masked.includes('password=***'))
  assert.ok(masked.includes('token=***'))
  assert.ok(masked.includes('api_key: ***'))
})

test('ClientEventDispatcher maintains newest-first bounded ring buffer and notifies listeners', () => {
  const dispatcher = new ClientEventDispatcher(2)
  const received: string[] = []
  const unsub = dispatcher.subscribe((ev) => received.push(ev.target))

  const reqId = '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b'
  const first = dispatcher.dispatch({
    eventType: 'pivot_report_exported',
    category: 'pivot',
    target: 'Sales.xlsx',
    requestId: reqId,
    detail: 'format=xlsx token=hidden_tok',
  })
  dispatcher.dispatch({
    eventType: 'sql_view_imported',
    category: 'wizard',
    target: 'orders',
  })
  dispatcher.dispatch({
    eventType: 'pivot_report_shared',
    category: 'pivot',
    target: 'Q4 Summary',
  })

  assert.match(first.eventId, /^[0-9a-f-]{36}$/i)
  assert.equal(first.requestId, reqId)
  assert.ok(first.detail?.includes('token=***'))
  assert.ok(!first.detail?.includes('hidden_tok'))

  const recent = dispatcher.recent(10)
  assert.equal(recent.length, 2)
  assert.equal(recent[0].target, 'Q4 Summary')
  assert.equal(recent[1].target, 'orders')
  assert.deepEqual(received, ['Sales.xlsx', 'orders', 'Q4 Summary'])

  unsub()
  dispatcher.dispatch({ eventType: 'ui_action', target: 'after-unsub' })
  assert.equal(received.length, 3)
})

test('ClientEventDispatcher bridge sink faults do not crash callers and filters match accurately', () => {
  const dispatcher = new ClientEventDispatcher(10)
  dispatcher.setBridgeSink(() => {
    throw new Error('bridge offline')
  })

  const ev = dispatcher.dispatch({
    eventType: 'ipc_error',
    status: 'error',
    category: 'ipc',
    target: 'execute_mdx',
    detail: 'timeout exceeded',
  })
  assert.equal(ev.status, 'error')

  dispatcher.dispatch({
    eventType: 'sql_view_imported',
    status: 'ok',
    category: 'wizard',
    target: 'sales_cube',
  })

  const filtered = filterClientEvents(dispatcher.recent(), {
    eventType: 'ipc_error',
    status: 'error',
    search: 'timeout',
  })
  assert.equal(filtered.length, 1)
  assert.equal(filtered[0].target, 'execute_mdx')
})
