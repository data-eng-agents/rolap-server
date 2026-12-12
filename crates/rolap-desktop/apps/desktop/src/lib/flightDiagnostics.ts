/**
 * Pure utilities for the Arrow Flight SQL data stream latency diagnostic panel.
 *
 * Mirrors the wire contract of `GET /flight/diagnostics` and
 * `POST /flight/probe` (`crates/rolap-flight/src/lib.rs` and
 * `crates/rolap-server/src/control.rs`).
 */

import type { StatusTone } from './serverStatus'

export interface FlightStreamSample {
  id: string
  operation: string
  protocol: string
  request_id: string | null
  actor: string
  catalog: string
  cube: string
  sql_preview: string
  status: 'ok' | 'error' | string
  error_message: string | null
  started_at: string
  auth_ms: number
  plan_ms: number
  exec_ms: number
  encode_ms: number
  ttfb_ms: number
  total_ms: number
  rows: number
  batches: number
  ipc_bytes: number
  throughput_mb_s: number
}

export interface FlightStageAverages {
  auth_ms: number
  plan_ms: number
  exec_ms: number
  encode_ms: number
}

export interface FlightDiagnosticsSnapshot {
  enabled: boolean
  listener_active: boolean
  bind: string | null
  endpoint_uri: string | null
  tls_enabled: boolean
  active_sessions: number
  statement_handles: number
  total_streams: number
  error_streams: number
  total_handshakes: number
  total_rows: number
  total_ipc_bytes: number
  p50_ms: number
  p95_ms: number
  p99_ms: number
  avg_ms: number
  min_ms: number
  max_ms: number
  avg_ttfb_ms: number
  avg_throughput_mb_s: number
  stage_averages: FlightStageAverages
  recent_streams: FlightStreamSample[]
}

export interface FlightProbeResponse {
  ok: boolean
  sample: FlightStreamSample
  diagnostics: FlightDiagnosticsSnapshot
}

export interface FlightHealthVerdict {
  tone: StatusTone
  label: string
  reason: string
}

export interface FlightStageSegment {
  key: 'auth' | 'plan' | 'exec' | 'encode'
  label: string
  ms: number
  pct: number
  tokenClass: string
}

export interface FlightProbePreset {
  id: string
  label: string
  description: string
  sql: string
}

function asNum(v: unknown, fallback = 0): number {
  return typeof v === 'number' && Number.isFinite(v) ? v : fallback
}

function asBool(v: unknown, fallback = false): boolean {
  return typeof v === 'boolean' ? v : fallback
}

function asStr(v: unknown, fallback = ''): string {
  return typeof v === 'string' ? v : fallback
}

function asNullableStr(v: unknown): string | null {
  return typeof v === 'string' && v.trim().length > 0 ? v : null
}

function round3(n: number): number {
  if (!Number.isFinite(n)) return 0
  return Math.round(n * 1000) / 1000
}

export function normalizeFlightSample(raw: unknown): FlightStreamSample {
  const r = (raw && typeof raw === 'object' ? raw : {}) as Record<string, unknown>
  return {
    id: asStr(r.id, 'sample'),
    operation: asStr(r.operation, 'do_get_statement'),
    protocol: asStr(r.protocol, 'arrow_flight_sql'),
    request_id: asNullableStr(r.request_id),
    actor: asStr(r.actor, 'system'),
    catalog: asStr(r.catalog, '-'),
    cube: asStr(r.cube, '-'),
    sql_preview: asStr(r.sql_preview, ''),
    status: asStr(r.status, 'ok'),
    error_message: asNullableStr(r.error_message),
    started_at: asStr(r.started_at, ''),
    auth_ms: asNum(r.auth_ms),
    plan_ms: asNum(r.plan_ms),
    exec_ms: asNum(r.exec_ms),
    encode_ms: asNum(r.encode_ms),
    ttfb_ms: asNum(r.ttfb_ms),
    total_ms: asNum(r.total_ms),
    rows: Math.max(0, Math.trunc(asNum(r.rows))),
    batches: Math.max(0, Math.trunc(asNum(r.batches))),
    ipc_bytes: Math.max(0, Math.trunc(asNum(r.ipc_bytes))),
    throughput_mb_s: asNum(r.throughput_mb_s),
  }
}

export function normalizeFlightDiagnostics(raw: unknown): FlightDiagnosticsSnapshot {
  const r = (raw && typeof raw === 'object' ? raw : {}) as Record<string, unknown>
  const sa = (r.stage_averages && typeof r.stage_averages === 'object'
    ? r.stage_averages
    : {}) as Record<string, unknown>
  const streamsRaw = Array.isArray(r.recent_streams) ? r.recent_streams : []

  return {
    enabled: asBool(r.enabled, false),
    listener_active: asBool(r.listener_active, false),
    bind: asNullableStr(r.bind),
    endpoint_uri: asNullableStr(r.endpoint_uri),
    tls_enabled: asBool(r.tls_enabled, false),
    active_sessions: Math.max(0, Math.trunc(asNum(r.active_sessions))),
    statement_handles: Math.max(0, Math.trunc(asNum(r.statement_handles))),
    total_streams: Math.max(0, Math.trunc(asNum(r.total_streams))),
    error_streams: Math.max(0, Math.trunc(asNum(r.error_streams))),
    total_handshakes: Math.max(0, Math.trunc(asNum(r.total_handshakes))),
    total_rows: Math.max(0, Math.trunc(asNum(r.total_rows))),
    total_ipc_bytes: Math.max(0, Math.trunc(asNum(r.total_ipc_bytes))),
    p50_ms: asNum(r.p50_ms),
    p95_ms: asNum(r.p95_ms),
    p99_ms: asNum(r.p99_ms),
    avg_ms: asNum(r.avg_ms),
    min_ms: asNum(r.min_ms),
    max_ms: asNum(r.max_ms),
    avg_ttfb_ms: asNum(r.avg_ttfb_ms),
    avg_throughput_mb_s: asNum(r.avg_throughput_mb_s),
    stage_averages: {
      auth_ms: asNum(sa.auth_ms),
      plan_ms: asNum(sa.plan_ms),
      exec_ms: asNum(sa.exec_ms),
      encode_ms: asNum(sa.encode_ms),
    },
    recent_streams: streamsRaw.map(normalizeFlightSample),
  }
}

export function computeFlightPercentiles(latenciesMs: number[]): {
  p50_ms: number
  p95_ms: number
  p99_ms: number
  avg_ms: number
  min_ms: number
  max_ms: number
} {
  const valid = latenciesMs.filter((n) => Number.isFinite(n) && n >= 0).sort((a, b) => a - b)
  if (valid.length === 0) {
    return { p50_ms: 0, p95_ms: 0, p99_ms: 0, avg_ms: 0, min_ms: 0, max_ms: 0 }
  }
  const pick = (pct: number) => {
    const idx = Math.min(
      valid.length - 1,
      Math.max(0, Math.ceil((pct / 100) * valid.length) - 1),
    )
    return round3(valid[idx])
  }
  const sum = valid.reduce((acc, n) => acc + n, 0)
  return {
    p50_ms: pick(50),
    p95_ms: pick(95),
    p99_ms: pick(99),
    avg_ms: round3(sum / valid.length),
    min_ms: round3(valid[0]),
    max_ms: round3(valid[valid.length - 1]),
  }
}

export function computeStageSegments(stages: FlightStageAverages): FlightStageSegment[] {
  const auth = Math.max(0, stages.auth_ms)
  const plan = Math.max(0, stages.plan_ms)
  const exec = Math.max(0, stages.exec_ms)
  const encode = Math.max(0, stages.encode_ms)
  const total = auth + plan + exec + encode

  const pct = (value: number) => (total > 0 ? Math.round((value / total) * 1000) / 10 : 0)

  return [
    {
      key: 'auth',
      label: 'Auth & Session',
      ms: round3(auth),
      pct: pct(auth),
      tokenClass: 'bg-chart-2',
    },
    {
      key: 'plan',
      label: 'SQL -> IR Plan',
      ms: round3(plan),
      pct: pct(plan),
      tokenClass: 'bg-chart-1',
    },
    {
      key: 'exec',
      label: 'Backend Execution',
      ms: round3(exec),
      pct: pct(exec),
      tokenClass: 'bg-chart-4',
    },
    {
      key: 'encode',
      label: 'Arrow IPC Encode',
      ms: round3(encode),
      pct: pct(encode),
      tokenClass: 'bg-chart-3',
    },
  ]
}

export function dominantStage(segments: FlightStageSegment[]): FlightStageSegment | null {
  const active = segments.filter((s) => s.ms > 0)
  if (active.length === 0) return null
  return active.reduce((best, cur) => (cur.ms > best.ms ? cur : best))
}

export function classifyFlightHealth(snap: FlightDiagnosticsSnapshot): FlightHealthVerdict {
  if (!snap.enabled) {
    return {
      tone: 'idle',
      label: 'Disabled',
      reason: 'Arrow Flight SQL listener is off. Configure ROLAP_FLIGHT_BIND to enable DirectQuery streaming.',
    }
  }
  if (!snap.listener_active) {
    return {
      tone: 'error',
      label: 'Offline',
      reason: 'Flight SQL gRPC listener is configured but not actively accepting streams.',
    }
  }
  const errorRate = snap.total_streams > 0 ? snap.error_streams / snap.total_streams : 0
  if (errorRate >= 0.25 && snap.error_streams > 0) {
    return {
      tone: 'error',
      label: 'Degraded Errors',
      reason: `${snap.error_streams} of ${snap.total_streams} recent Flight SQL streams failed.`,
    }
  }
  if (snap.p95_ms >= 500) {
    return {
      tone: 'warn',
      label: 'Elevated Tail Latency',
      reason: `p95 stream latency is ${formatLatencyMs(snap.p95_ms)} (above 500 ms target).`,
    }
  }
  if (snap.total_streams === 0) {
    return {
      tone: 'ok',
      label: 'Listening',
      reason: 'gRPC endpoint is active. Run a stream probe to establish baseline DirectQuery latency.',
    }
  }
  return {
    tone: 'ok',
    label: 'Healthy',
    reason: `p95 stream latency is ${formatLatencyMs(snap.p95_ms)} at ${formatRateMbps(snap.avg_throughput_mb_s)} avg Arrow IPC throughput.`,
  }
}

export function buildDefaultFlightProbeSql(
  sample?: { cube: string; measure: string; dimLevel: string } | null,
): string {
  if (!sample?.cube) {
    return 'SELECT 1'
  }
  const levelCol = sample.dimLevel.includes('.')
    ? sample.dimLevel.split('.').slice(1).join('.')
    : sample.dimLevel
  const meas = sample.measure?.trim()
  if (levelCol && meas) {
    return `SELECT "${levelCol}", "${meas}" FROM "${sample.cube}" LIMIT 50`
  }
  if (meas) {
    return `SELECT "${meas}" FROM "${sample.cube}" LIMIT 50`
  }
  return 'SELECT 1'
}

export function buildProbePresets(
  sample?: { cube: string; measure: string; dimLevel: string } | null,
): FlightProbePreset[] {
  const cubeSql = buildDefaultFlightProbeSql(sample)
  return [
    {
      id: 'cube-sample',
      label: sample?.cube ? `Cube Sample (${sample.cube})` : 'Cube Sample',
      description: 'Measures SQL -> OLAP-IR -> backend -> Arrow IPC batch encoding.',
      sql: cubeSql,
    },
    {
      id: 'ipc-ping',
      label: 'IPC Framing Ping',
      description: 'Baseline Arrow Flight metadata + single-batch IPC frame serialization latency.',
      sql: 'SELECT 1',
    },
    {
      id: 'catalog-schemata',
      label: 'Catalog Schemata',
      description: 'Measures Power BI catalog discovery latency via information_schema.schemata.',
      sql: 'SELECT schema_name FROM information_schema.schemata',
    },
  ]
}

export function formatLatencyMs(ms: number | null | undefined): string {
  if (ms == null || !Number.isFinite(ms)) return '—'
  if (ms >= 1000) return `${(ms / 1000).toFixed(2)} s`
  if (ms >= 100) return `${ms.toFixed(0)} ms`
  if (ms >= 10) return `${ms.toFixed(1)} ms`
  return `${ms.toFixed(2)} ms`
}

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) return '—'
  if (bytes < 1024) return `${Math.round(bytes)} B`
  const kib = bytes / 1024
  if (kib < 1024) return `${kib.toFixed(1)} KiB`
  const mib = kib / 1024
  if (mib < 1024) return `${mib.toFixed(2)} MiB`
  return `${(mib / 1024).toFixed(2)} GiB`
}

export function formatRateMbps(mbps: number | null | undefined): string {
  if (mbps == null || !Number.isFinite(mbps)) return '—'
  if (mbps <= 0) return '0.00 MiB/s'
  if (mbps >= 100) return `${mbps.toFixed(0)} MiB/s`
  if (mbps >= 10) return `${mbps.toFixed(1)} MiB/s`
  return `${mbps.toFixed(2)} MiB/s`
}

export function formatStreamTimestamp(iso: string | null | undefined): string {
  if (!iso) return '—'
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso
  const hh = String(d.getHours()).padStart(2, '0')
  const mm = String(d.getMinutes()).padStart(2, '0')
  const ss = String(d.getSeconds()).padStart(2, '0')
  const ms = String(d.getMilliseconds()).padStart(3, '0')
  return `${hh}:${mm}:${ss}.${ms}`
}

export function operationLabel(op: string): string {
  switch (op) {
    case 'stream_probe':
      return 'Stream Probe'
    case 'do_get_statement':
      return 'DoGet Statement'
    case 'get_flight_info_statement':
      return 'GetFlightInfo'
    case 'do_handshake':
      return 'Handshake'
    default:
      return op || 'Unknown'
  }
}

export function escapeFlightCsvCell(raw: string): string {
  const first = raw.charAt(0)
  const neutralized =
    first === '=' || first === '+' || first === '-' || first === '@' || first === '\t' || first === '\r'
      ? `'${raw}`
      : raw
  if (neutralized.includes(',') || neutralized.includes('"') || neutralized.includes('\n')) {
    return `"${neutralized.replace(/"/g, '""')}"`
  }
  return neutralized
}

export function flightTelemetryToCsv(streams: FlightStreamSample[]): string {
  const header = [
    'id',
    'started_at',
    'operation',
    'status',
    'catalog',
    'cube',
    'actor',
    'auth_ms',
    'plan_ms',
    'exec_ms',
    'encode_ms',
    'ttfb_ms',
    'total_ms',
    'rows',
    'batches',
    'ipc_bytes',
    'throughput_mb_s',
    'sql_preview',
    'error_message',
  ].join(',')

  const rows = streams.map((s) =>
    [
      s.id,
      s.started_at,
      s.operation,
      s.status,
      s.catalog,
      s.cube,
      s.actor,
      String(s.auth_ms),
      String(s.plan_ms),
      String(s.exec_ms),
      String(s.encode_ms),
      String(s.ttfb_ms),
      String(s.total_ms),
      String(s.rows),
      String(s.batches),
      String(s.ipc_bytes),
      String(s.throughput_mb_s),
      s.sql_preview,
      s.error_message ?? '',
    ]
      .map(escapeFlightCsvCell)
      .join(','),
  )

  return [header, ...rows].join('\n') + '\n'
}
