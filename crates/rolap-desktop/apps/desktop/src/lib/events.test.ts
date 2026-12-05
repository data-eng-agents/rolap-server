import { test } from 'node:test'
import assert from 'node:assert/strict'

import { ClientEventDispatcher } from './eventDispatcher.ts'
import { OlapEventBus, redactStringSecrets, sanitizeEventValue } from './events.ts'

test('redactStringSecrets strips URI passwords and labeled secrets safely', () => {
  const scrubbed = redactStringSecrets(
    'Failed connecting clickhouse://admin:s3cr3tPass@db.internal:9000 token=tok_live_123',
  )
  assert.ok(!scrubbed.includes('s3cr3tPass'))
  assert.ok(!scrubbed.includes('tok_live_123'))
  assert.ok(scrubbed.includes('clickhouse://admin@db.internal:9000'))
  assert.ok(scrubbed.includes('token=***'))
})

test('sanitizeEventValue recursively redacts sensitive keys without mutating input', () => {
  const raw = {
    name: 'prod-ch',
    password: 'hunter2',
    nested: { api_key: 'ak_999', endpoint: 'postgresql://rolap:pw@127.0.0.1:5433/FoodMart' },
  }
  const clean = sanitizeEventValue(raw)
  assert.equal(raw.password, 'hunter2')
  assert.equal(clean.password, '***')
  assert.equal(clean.nested.api_key, '***')
  assert.equal(clean.nested.endpoint, 'postgresql://rolap@127.0.0.1:5433/FoodMart')
})

test('OlapEventBus dispatches exact, once, namespace, and wildcard subscribers with fault isolation', () => {
  const clientDisp = new ClientEventDispatcher(20)
  const bus = new OlapEventBus(clientDisp, 4)

  const hits: string[] = []
  bus.on('schema:saved', (ev) => hits.push(`exact:${ev.payload.path}`))
  bus.once('schema:saved', () => hits.push('once'))
  bus.onPattern('schema:*', (ev) => hits.push(`ns:${ev.type}`))
  bus.onAny((ev) => hits.push(`any:${ev.type}`))
  bus.on('schema:saved', () => {
    throw new Error('broken listener')
  })

  bus.emit('schema:saved', { path: 'cubes/sales.yaml', archivePath: 'sales.bak' }, { source: 'schema' })
  bus.emit('schema:saved', { path: 'cubes/orders.yaml', noop: false }, { source: 'schema' })

  assert.ok(hits.includes('exact:cubes/sales.yaml'))
  assert.ok(hits.includes('exact:cubes/orders.yaml'))
  assert.equal(hits.filter((h) => h === 'once').length, 1)
  assert.equal(hits.filter((h) => h === 'ns:schema:saved').length, 2)
  assert.equal(hits.filter((h) => h === 'any:schema:saved').length, 2)

  // Bridged into ClientEventDispatcher
  const clientRecent = clientDisp.recent()
  assert.equal(clientRecent.length, 2)
  assert.equal(clientRecent[0].eventType, 'schema_saved')
})

test('OlapEventBus waitFor resolves matching events and filters ring history', async () => {
  const bus = new OlapEventBus(null, 3)

  const pending = bus.waitFor('query:executed', {
    timeoutMs: 1000,
    predicate: (ev) => ev.payload.rowCount > 10,
  })

  bus.emit('query:executed', { rowCount: 2, elapsedMs: 5 })
  bus.emit('query:executed', { rowCount: 42, elapsedMs: 18, requestId: 'req-42' })

  const resolved = await pending
  assert.equal(resolved.payload.rowCount, 42)
  assert.equal(resolved.requestId, 'req-42')

  bus.emit('connection:activated', { name: 'ClickHouse Prod' })
  bus.emit('schema:deployed', { path: 'sales.yaml', cubesCount: 2 })

  // Capacity = 3: first query event was evicted
  assert.equal(bus.history().length, 3)
  assert.equal(bus.history({ namespace: 'query' }).length, 1)
  assert.equal(bus.history({ type: 'query:executed', requestId: 'req-42' })[0]?.payload.rowCount, 42)
})
