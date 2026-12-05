import { test } from 'node:test'
import assert from 'node:assert/strict'

import { OlapEventBus } from '../lib/events.ts'
import { StructuredLogger } from '../lib/logger.ts'
import {
  useInteractionLogger,
  useLifecycleLogger,
  useLogger,
  useLogStream,
} from './useLogger.ts'

test('useLogger records UI interactions, lifecycle phases, and alerts into StructuredLogger', () => {
  const bus = new OlapEventBus(null, 50)
  const log = new StructuredLogger({ minLevel: 'debug', bus })

  const compLog = useLogger('CubeExplorer', {
    route: '/explorer',
    baseFields: { catalog: 'foodmart' },
    bus,
    structuredLogger: log,
  })

  const received: string[] = []
  compLog.onPattern('ui:*', (ev) => received.push(ev.type))

  compLog.trackLifecycle('mounted', 'rendered tree', { elapsedMs: 14 })
  compLog.trackInteraction('click', {
    target: 'Sales',
    metadata: { token: 'secret_tok' },
    requestId: 'req-ui-1',
  })
  compLog.raiseAlert({
    severity: 'warning',
    title: 'Metadata stale',
    message: 'Reload catalog to see new cubes',
  })

  assert.deepEqual(received, ['ui:lifecycle', 'ui:interaction'])

  const records = log.recent()
  assert.equal(records.length, 3)
  assert.equal(records[0].level, 'warn')
  assert.equal(records[0].module, 'CubeExplorer')
  assert.equal(records[1].requestId, 'req-ui-1')
  assert.equal(records[1].fields?.token, '***')
  assert.equal(records[2].level, 'debug')
  assert.equal(records[2].fields?.elapsedMs, 14)

  compLog.dispose()
})

test('useLogger.trackAction times success and tracks thrown errors cleanly', async () => {
  const bus = new OlapEventBus(null, 50)
  const log = new StructuredLogger({ minLevel: 'info', bus })
  const compLog = useLogger('SchemaStudio', { bus, structuredLogger: log })

  const out = await compLog.trackAction('validateSchema', async () => 42, {
    target: 'sales.yaml',
  })
  assert.equal(out, 42)

  await assert.rejects(
    () =>
      compLog.trackAction('deploySchema', async () => {
        throw new Error('server offline password=bad')
      }),
    /server offline/,
  )

  const errs = log.recent({ level: 'error' })
  assert.equal(errs.length, 1)
  assert.ok(errs[0].error?.message.includes('password=***'))
  assert.ok(!errs[0].error?.message.includes('password=bad'))
})

test('useInteractionLogger, useLifecycleLogger, and useLogStream manage feeds and dismissals', () => {
  const bus = new OlapEventBus(null, 50)
  const log = new StructuredLogger({ minLevel: 'info', bus })

  const stream = useLogStream({ bus, structuredLogger: log, maxRecords: 20, maxAlerts: 10 })
  const ui = useInteractionLogger('PivotToolbar', { cube: 'Sales' }, { bus, structuredLogger: log })
  const life = useLifecycleLogger('PivotToolbar', { bus, structuredLogger: log })

  ui.logClick('export-xlsx', { rows: 120 })
  ui.logToggle('compact-mode', true)
  life.trackPhase('activated', 'tab focused')

  log.raiseAlert({
    alertId: 'alert-1',
    severity: 'error',
    title: 'Query Timeout',
    message: 'Exceeded 30s limit',
  })

  assert.equal(stream.alerts.value.length, 1)
  assert.equal(stream.alerts.value[0].alertId, 'alert-1')
  assert.ok(stream.records.value.length >= 3)

  stream.dismissAlert('alert-1', 'user')
  assert.equal(stream.alerts.value.length, 0)

  stream.dispose()
  life.dispose()
})
