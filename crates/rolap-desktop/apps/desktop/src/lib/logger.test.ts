import { test } from 'node:test'
import assert from 'node:assert/strict'

import { OlapEventBus } from './events.ts'
import { formatLogForBridge, StructuredLogger, type StructuredLogRecord } from './logger.ts'

test('StructuredLogger respects minLevel and scoped child inheritance', () => {
  const bus = new OlapEventBus(null, 50)
  const log = new StructuredLogger({ minLevel: 'info', bus })
  const scoped = log.child('schema', { catalog: 'foodmart' })

  assert.equal(scoped.debug('noisy detail'), null)
  const infoRec = scoped.info('loaded schema', { cubes: 3 }, 'req-1')
  assert.ok(infoRec)
  assert.equal(infoRec.module, 'schema')
  assert.equal(infoRec.fields?.catalog, 'foodmart')
  assert.equal(infoRec.fields?.cubes, 3)
  assert.equal(infoRec.requestId, 'req-1')

  log.setLevel('debug')
  const dbgRec = scoped.debug('now visible')
  assert.ok(dbgRec)
  assert.equal(dbgRec.level, 'debug')

  // app:log emissions must never recursively re-log themselves
  assert.equal(log.recent().length, 2)
})

test('StructuredLogger integrates bidirectionally with OlapEventBus without duplicate entries', () => {
  const bus = new OlapEventBus(null, 50)
  const log = new StructuredLogger({ minLevel: 'info', bus })

  // 1. Domain event emitted on bus -> auto-recorded once in StructuredLogger with correlated eventId
  const activated = bus.emit(
    'connection:activated',
    { name: 'ClickHouse Prod', previous: 'ClickHouse Dev' },
    { source: 'connections', requestId: 'req-conn-1' },
  )
  // 2. State change recorded via logger -> logs once and emits workspace:state-changed once
  const stateRec = log.stateChange('server', 'Active backend switched', {
    key: 'activeDb',
    previous: 'dev',
    next: 'prod',
    requestId: 'req-state-1',
  })
  // 3. Error tracked via logger -> logs once and emits app:error once
  const errRec = log.trackError('query:execute', new Error('failed with token=secret_abc'), {
    module: 'query',
    code: 'MDX_ERR',
    requestId: 'req-err-1',
  })

  const records = log.recent()
  assert.equal(records.length, 3)

  assert.equal(records[0].id, errRec.id)
  assert.equal(records[0].level, 'error')
  assert.ok(!records[0].error?.message.includes('secret_abc'))
  assert.ok(records[0].error?.message.includes('token=***'))

  assert.equal(records[1].id, stateRec.id)
  assert.equal(records[1].module, 'server')

  assert.equal(records[2].eventId, activated.eventId)
  assert.equal(records[2].requestId, 'req-conn-1')

  const busHistory = bus.history()
  assert.equal(busHistory.some((e) => e.type === 'workspace:state-changed'), true)
  assert.equal(busHistory.some((e) => e.type === 'app:error'), true)
})

test('StructuredLogger host sink receives warn/error safely and formatLogForBridge scrubs secrets', () => {
  const bus = new OlapEventBus(null, 20)
  const forwarded: StructuredLogRecord[] = []
  const log = new StructuredLogger({
    minLevel: 'info',
    bus,
    hostSink: (rec) => {
      forwarded.push(rec)
    },
    hostSinkMinLevel: 'warn',
  })

  log.info('connections', 'refreshed list')
  log.warn('connections', 'slow probe latency', {
    url: 'clickhouse://rolap:topsecret@127.0.0.1:9000',
    password: 'should_be_masked',
  })

  assert.equal(forwarded.length, 1)
  const bridged = formatLogForBridge(forwarded[0])
  assert.equal(bridged.context, 'connections:warn')
  assert.ok(!bridged.message.includes('topsecret'))
  assert.ok(!bridged.message.includes('should_be_masked'))
  assert.ok(bridged.message.includes('clickhouse://rolap@127.0.0.1:9000'))
  assert.ok(bridged.message.includes('password=***'))

  // Failing host sink never throws to callers
  log.setHostSink(() => {
    throw new Error('sink failure')
  }, 'error')
  assert.doesNotThrow(() => log.error('ipc', 'command failed', new Error('boom')))
})
