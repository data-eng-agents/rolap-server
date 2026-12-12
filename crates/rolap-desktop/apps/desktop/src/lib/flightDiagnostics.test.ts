import { describe, it } from 'node:test'
import assert from 'node:assert/strict'

import {
  buildDefaultFlightProbeSql,
  buildProbePresets,
  classifyFlightHealth,
  computeFlightPercentiles,
  computeStageSegments,
  dominantStage,
  escapeFlightCsvCell,
  flightTelemetryToCsv,
  formatBytes,
  formatLatencyMs,
  formatRateMbps,
  normalizeFlightDiagnostics,
  operationLabel,
} from './flightDiagnostics.ts'

describe('flightDiagnostics', () => {
  it('computes nearest-rank latency percentiles and summary bounds', () => {
    assert.deepEqual(computeFlightPercentiles([]), {
      p50_ms: 0,
      p95_ms: 0,
      p99_ms: 0,
      avg_ms: 0,
      min_ms: 0,
      max_ms: 0,
    })

    const res = computeFlightPercentiles([12, 4, 28, 9, 5, 19, 100, 7, 14, 16])
    assert.equal(res.min_ms, 4)
    assert.equal(res.max_ms, 100)
    assert.equal(res.p50_ms, 12)
    assert.equal(res.p95_ms, 100)
    assert.equal(res.p99_ms, 100)
    assert.equal(res.avg_ms, 21.4)
  })

  it('normalizes partial payloads safely without throwing', () => {
    const snap = normalizeFlightDiagnostics({
      enabled: true,
      listener_active: true,
      bind: '127.0.0.1:8815',
      endpoint_uri: 'grpc://127.0.0.1:8815',
      p50_ms: 8.4,
      p95_ms: 21.2,
      recent_streams: [
        {
          id: 's1',
          operation: 'do_get_statement',
          status: 'ok',
          total_ms: 14.2,
          ipc_bytes: 4096,
        },
      ],
    })
    assert.equal(snap.enabled, true)
    assert.equal(snap.listener_active, true)
    assert.equal(snap.stage_averages.exec_ms, 0)
    assert.equal(snap.recent_streams.length, 1)
    assert.equal(snap.recent_streams[0].ipc_bytes, 4096)
    assert.equal(snap.recent_streams[0].cube, '-')
  })

  it('computes stage segments using chart design tokens and identifies dominant bottleneck', () => {
    const segments = computeStageSegments({
      auth_ms: 1,
      plan_ms: 3,
      exec_ms: 12,
      encode_ms: 4,
    })
    assert.equal(segments.length, 4)
    assert.equal(segments[2].key, 'exec')
    assert.equal(segments[2].pct, 60)
    for (const s of segments) {
      assert.match(s.tokenClass, /^bg-chart-\d+$/)
    }
    const top = dominantStage(segments)
    assert.equal(top?.key, 'exec')
  })

  it('classifies Flight SQL listener health states explicitly', () => {
    const disabled = classifyFlightHealth(normalizeFlightDiagnostics({ enabled: false }))
    assert.equal(disabled.tone, 'idle')
    assert.equal(disabled.label, 'Disabled')

    const offline = classifyFlightHealth(
      normalizeFlightDiagnostics({ enabled: true, listener_active: false }),
    )
    assert.equal(offline.tone, 'error')
    assert.equal(offline.label, 'Offline')

    const listening = classifyFlightHealth(
      normalizeFlightDiagnostics({ enabled: true, listener_active: true, total_streams: 0 }),
    )
    assert.equal(listening.tone, 'ok')
    assert.equal(listening.label, 'Listening')

    const warn = classifyFlightHealth(
      normalizeFlightDiagnostics({
        enabled: true,
        listener_active: true,
        total_streams: 10,
        p95_ms: 620,
      }),
    )
    assert.equal(warn.tone, 'warn')

    const healthy = classifyFlightHealth(
      normalizeFlightDiagnostics({
        enabled: true,
        listener_active: true,
        total_streams: 10,
        p95_ms: 42.5,
        avg_throughput_mb_s: 36.2,
      }),
    )
    assert.equal(healthy.tone, 'ok')
    assert.equal(healthy.label, 'Healthy')
  })

  it('builds probe SQL from active cube metadata and neutralizes CSV formula injection', () => {
    assert.equal(
      buildDefaultFlightProbeSql({
        cube: 'Sales',
        measure: 'Unit Sales',
        dimLevel: 'Time.Year',
      }),
      'SELECT "Year", "Unit Sales" FROM "Sales" LIMIT 50',
    )
    assert.equal(buildDefaultFlightProbeSql(null), 'SELECT 1')

    const presets = buildProbePresets({
      cube: 'Sales',
      measure: 'Unit Sales',
      dimLevel: 'store.store_name',
    })
    assert.equal(presets.length, 3)
    assert.match(presets[0].sql, /"store_name", "Unit Sales" FROM "Sales"/)

    assert.equal(escapeFlightCsvCell('=cmd|calc'), "'=cmd|calc")
    assert.equal(escapeFlightCsvCell('+1+1'), "'+1+1")
    const csv = flightTelemetryToCsv([
      normalizeFlightDiagnostics({
        recent_streams: [
          {
            id: 'probe-1',
            operation: 'stream_probe',
            sql_preview: '=SELECT 1',
            total_ms: 5.5,
            ipc_bytes: 2048,
          },
        ],
      }).recent_streams[0],
    ])
    assert.match(csv, /^id,started_at,operation,/)
    assert.match(csv, /'=SELECT 1/)
  })

  it('formats latency, byte sizes, throughput, and operation names', () => {
    assert.equal(formatLatencyMs(0.456), '0.46 ms')
    assert.equal(formatLatencyMs(24.34), '24.3 ms')
    assert.equal(formatLatencyMs(1420), '1.42 s')
    assert.equal(formatBytes(512), '512 B')
    assert.equal(formatBytes(2048), '2.0 KiB')
    assert.equal(formatBytes(5 * 1024 * 1024), '5.00 MiB')
    assert.equal(formatRateMbps(12.44), '12.4 MiB/s')
    assert.equal(operationLabel('do_get_statement'), 'DoGet Statement')
  })
})
