<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import {
  Activity,
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  Download,
  ExternalLink,
  Gauge,
  Pause,
  Play,
  RefreshCw,
  Search,
  Shield,
  Zap,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import { invoke, isTauriRuntime } from '@/lib/tauri'
import { buildLogCorrelationRoute } from '@/lib/auditManager'
import { useServerStatusStore } from '@/stores/serverStatus'
import { emitWorkspaceEvent } from '@/lib/events'
import {
  buildDefaultFlightProbeSql,
  buildProbePresets,
  classifyFlightHealth,
  computeStageSegments,
  dominantStage,
  flightTelemetryToCsv,
  formatBytes,
  formatLatencyMs,
  formatRateMbps,
  formatStreamTimestamp,
  normalizeFlightDiagnostics,
  normalizeFlightSample,
  operationLabel,
  type FlightDiagnosticsSnapshot,
  type FlightProbeResponse,
  type FlightStreamSample,
} from '@/lib/flightDiagnostics'

const POLL_INTERVAL_MS = 5000

const props = defineProps<{
  activeCubeSample?: { cube: string; measure: string; dimLevel: string } | null
}>()

const router = useRouter()
const serverStatus = useServerStatusStore()

const snapshot = ref<FlightDiagnosticsSnapshot>(normalizeFlightDiagnostics({}))
const loading = ref(true)
const probing = ref(false)
const error = ref<string | null>(null)
const lastProbe = ref<FlightStreamSample | null>(null)
const probeSql = ref(buildDefaultFlightProbeSql(props.activeCubeSample))
const userEditedSql = ref(false)
const autoPoll = ref(true)
const lastUpdatedAt = ref<string | null>(null)

const search = ref('')
const statusFilter = ref<'all' | 'ok' | 'error'>('all')
const expandedId = ref<string | null>(null)

let pollTimer: number | null = null

const presets = computed(() => buildProbePresets(props.activeCubeSample))
const health = computed(() => classifyFlightHealth(snapshot.value))
const stageSegments = computed(() => computeStageSegments(snapshot.value.stage_averages))
const bottleneck = computed(() => dominantStage(stageSegments.value))

const healthDotClass = computed(() => {
  switch (health.value.tone) {
    case 'ok':
      return 'bg-success'
    case 'warn':
      return 'bg-warning'
    case 'error':
      return 'bg-destructive'
    default:
      return 'bg-fg-disabled'
  }
})

const healthTextClass = computed(() => {
  switch (health.value.tone) {
    case 'ok':
      return 'text-success'
    case 'warn':
      return 'text-warning'
    case 'error':
      return 'text-destructive'
    default:
      return 'text-fg-secondary'
  }
})

const totalStageAvgMs = computed(() => {
  const s = snapshot.value.stage_averages
  return s.auth_ms + s.plan_ms + s.exec_ms + s.encode_ms
})

const filteredStreams = computed(() => {
  const needle = search.value.trim().toLowerCase()
  return snapshot.value.recent_streams.filter((stream) => {
    if (statusFilter.value === 'ok' && stream.status !== 'ok') return false
    if (statusFilter.value === 'error' && stream.status === 'ok') return false
    if (!needle) return true
    return (
      stream.cube.toLowerCase().includes(needle) ||
      stream.catalog.toLowerCase().includes(needle) ||
      stream.sql_preview.toLowerCase().includes(needle) ||
      stream.actor.toLowerCase().includes(needle) ||
      stream.operation.toLowerCase().includes(needle)
    )
  })
})

const errorRateLabel = computed(() => {
  const total = snapshot.value.total_streams
  if (total === 0) return '0.0% errors'
  const pct = (snapshot.value.error_streams / total) * 100
  return `${pct.toFixed(1)}% errors (${snapshot.value.error_streams}/${total})`
})

const unsupportedOnServer = computed(() => {
  const caps = serverStatus.status?.capabilities ?? []
  return caps.length > 0 && !caps.includes('flight.diagnostics')
})

watch(
  () => props.activeCubeSample,
  (next) => {
    if (!userEditedSql.value) {
      probeSql.value = buildDefaultFlightProbeSql(next)
    }
  },
)

function onSqlInput(val: string | number | null) {
  userEditedSql.value = true
  probeSql.value = val == null ? '' : String(val)
}

function applyPreset(sql: string) {
  userEditedSql.value = true
  probeSql.value = sql
}

async function loadDiagnostics(background = false) {
  if (!isTauriRuntime()) {
    loading.value = false
    error.value =
      'Desktop IPC bridge is inactive in browser preview mode. Launch OLAP Reaver Desktop connected to rolap-server to inspect live Arrow Flight SQL streams.'
    return
  }
  if (unsupportedOnServer.value) {
    loading.value = false
    error.value =
      'Connected rolap-server does not advertise the `flight.diagnostics` capability. Upgrade rolap-server to capture stream telemetry.'
    return
  }
  if (!background) loading.value = true
  try {
    const raw = await invoke<unknown>('get_flight_diagnostics')
    snapshot.value = normalizeFlightDiagnostics(raw)
    error.value = null
    lastUpdatedAt.value = new Date().toISOString()
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err)
  } finally {
    loading.value = false
  }
}

async function runProbe() {
  if (!isTauriRuntime()) {
    error.value = 'Stream probes require the desktop IPC bridge connected to rolap-server.'
    return
  }
  probing.value = true
  error.value = null
  try {
    const res = await invoke<FlightProbeResponse>('run_flight_stream_probe', {
      request: {
        sql: probeSql.value.trim() || undefined,
        cube: props.activeCubeSample?.cube || undefined,
      },
    })
    const sample = normalizeFlightSample(res.sample)
    lastProbe.value = sample
    if (res.diagnostics) {
      snapshot.value = normalizeFlightDiagnostics(res.diagnostics)
    } else {
      await loadDiagnostics(true)
    }
    lastUpdatedAt.value = new Date().toISOString()
    expandedId.value = sample.id
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err)
  } finally {
    probing.value = false
  }
}

function exportTelemetryCsv() {
  const streams = filteredStreams.value
  if (streams.length === 0) return
  const csv = flightTelemetryToCsv(streams)
  const blob = new Blob([csv], { type: 'text/csv;charset=utf-8' })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = 'olap-reaver-flight-latency.csv'
  a.click()
  URL.revokeObjectURL(url)
  emitWorkspaceEvent(
    'pivot:exported',
    { cube: props.activeCubeSample?.cube || 'flight_sql', format: 'csv' },
    { source: 'xmla' },
  )
}

function openStreamLog(requestId: string) {
  void router.push(buildLogCorrelationRoute(requestId))
}

function toggleExpanded(id: string) {
  expandedId.value = expandedId.value === id ? null : id
}

function startPolling() {
  stopPolling()
  if (!isTauriRuntime()) return
  pollTimer = window.setInterval(() => {
    if (autoPoll.value && document.visibilityState === 'visible') {
      void loadDiagnostics(true)
    }
  }, POLL_INTERVAL_MS)
}

function stopPolling() {
  if (pollTimer !== null) {
    window.clearInterval(pollTimer)
    pollTimer = null
  }
}

onMounted(() => {
  void loadDiagnostics()
  startPolling()
})

onUnmounted(() => {
  stopPolling()
})
</script>

<template>
  <div class="space-y-4" data-testid="flight-diagnostics-panel">
    <!-- Listener Status & Toolbar -->
    <div class="rounded-lg border border-border bg-card p-4 space-y-3">
      <div class="flex flex-wrap items-start justify-between gap-3">
        <div class="space-y-1">
          <div class="flex flex-wrap items-center gap-2">
            <Activity class="h-4 w-4 text-primary shrink-0" />
            <h2 class="text-sm font-semibold text-foreground">
              Arrow Flight SQL Stream Latency Diagnostics
            </h2>
            <span
              data-testid="flight-health-badge"
              class="inline-flex items-center gap-1.5 rounded border border-border bg-surface-2 px-2 py-0.5 text-[11px] font-semibold"
              :class="healthTextClass"
            >
              <span class="h-1.5 w-1.5 rounded-full" :class="healthDotClass" aria-hidden="true" />
              {{ health.label }}
            </span>
          </div>
          <p class="text-xs text-muted-foreground">
            {{ health.reason }}
          </p>
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <Button
            variant="outline"
            size="sm"
            class="h-7 gap-1.5 px-2.5 text-xs"
            :title="autoPoll ? 'Pause 5s telemetry polling' : 'Resume 5s telemetry polling'"
            @click="autoPoll = !autoPoll"
          >
            <Pause v-if="autoPoll" class="h-3 w-3" />
            <Play v-else class="h-3 w-3" />
            {{ autoPoll ? 'Live 5s' : 'Paused' }}
          </Button>
          <Button
            variant="outline"
            size="sm"
            class="h-7 gap-1.5 px-2.5 text-xs"
            :disabled="filteredStreams.length === 0"
            data-testid="flight-export-csv"
            @click="exportTelemetryCsv"
          >
            <Download class="h-3 w-3" />
            Export CSV
          </Button>
          <Button
            variant="outline"
            size="sm"
            class="h-7 gap-1.5 px-2.5 text-xs"
            :disabled="loading"
            data-testid="flight-refresh-btn"
            @click="loadDiagnostics(false)"
          >
            <RefreshCw class="h-3 w-3" :class="{ 'animate-spin': loading }" />
            Refresh
          </Button>
          <Button
            size="sm"
            class="h-7 gap-1.5 px-2.5 text-xs"
            :disabled="probing"
            data-testid="flight-run-probe-btn"
            @click="runProbe"
          >
            <Zap class="h-3 w-3" :class="{ 'animate-pulse': probing }" />
            {{ probing ? 'Probing…' : 'Run Stream Probe' }}
          </Button>
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-x-5 gap-y-1.5 border-t border-border/70 pt-2.5 text-xs text-fg-secondary">
        <div class="flex items-center gap-1.5">
          <span class="text-fg-tertiary">Endpoint:</span>
          <code class="font-mono text-[11px] text-foreground">
            {{ snapshot.endpoint_uri || snapshot.bind || 'Not bound (ROLAP_FLIGHT_BIND unset)' }}
          </code>
        </div>
        <div class="flex items-center gap-1.5">
          <Shield class="h-3 w-3 text-fg-tertiary" />
          <span class="text-fg-tertiary">Transport:</span>
          <span class="font-medium text-foreground">
            {{ snapshot.tls_enabled ? 'gRPC + TLS' : 'gRPC Loopback Cleartext' }}
          </span>
        </div>
        <div class="flex items-center gap-1.5 tabular-nums">
          <span class="text-fg-tertiary">Sessions:</span>
          <span class="font-mono font-medium text-foreground">{{ snapshot.active_sessions }}</span>
        </div>
        <div class="flex items-center gap-1.5 tabular-nums">
          <span class="text-fg-tertiary">Handles:</span>
          <span class="font-mono font-medium text-foreground">{{ snapshot.statement_handles }}</span>
        </div>
        <div class="flex items-center gap-1.5 tabular-nums">
          <span class="text-fg-tertiary">Handshakes:</span>
          <span class="font-mono font-medium text-foreground">{{ snapshot.total_handshakes }}</span>
        </div>
        <div v-if="lastUpdatedAt" class="ml-auto flex items-center gap-1 text-[11px] text-fg-tertiary tabular-nums">
          Updated {{ formatStreamTimestamp(lastUpdatedAt) }}
        </div>
      </div>
    </div>

    <!-- Error Notice -->
    <div
      v-if="error"
      class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-destructive/40 bg-destructive/10 px-4 py-3 text-xs"
      data-testid="flight-error-banner"
    >
      <div class="flex items-center gap-2 text-foreground">
        <AlertTriangle class="h-4 w-4 text-destructive shrink-0" />
        <span>{{ error }}</span>
      </div>
      <Button
        variant="outline"
        size="sm"
        class="h-7 px-2.5 text-xs shrink-0"
        @click="loadDiagnostics(false)"
      >
        Retry
      </Button>
    </div>

    <!-- DirectQuery Stream Probe Bar -->
    <div class="rounded-lg border border-border bg-card p-4 space-y-2.5">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h3 class="text-xs font-semibold text-foreground">
            DirectQuery Arrow IPC Latency Probe
          </h3>
          <p class="text-[11px] text-fg-tertiary">
            Executes SQL through <code class="font-mono">translate_cube_sql → rolap-ir → QueryRunner → FlightDataEncoder</code> and records stage timings.
          </p>
        </div>
        <div class="flex flex-wrap items-center gap-1.5">
          <button
            v-for="preset in presets"
            :key="preset.id"
            type="button"
            class="rounded border border-border bg-surface-2 px-2 py-1 text-[11px] font-medium text-fg-secondary transition-colors hover:bg-accent hover:text-foreground"
            :title="preset.description"
            @click="applyPreset(preset.sql)"
          >
            {{ preset.label }}
          </button>
        </div>
      </div>

      <form class="flex flex-wrap items-center gap-2" @submit.prevent="runProbe">
        <Input
          :model-value="probeSql"
          aria-label="DirectQuery probe SQL statement"
          placeholder='SELECT "Year", "Unit Sales" FROM "Sales" LIMIT 50'
          class="flex-1 min-w-[260px] h-8 font-mono text-xs"
          data-testid="flight-probe-sql-input"
          @update:model-value="onSqlInput"
        />
        <Button
          type="submit"
          size="sm"
          class="h-8 gap-1.5 px-3 text-xs shrink-0"
          :disabled="probing"
        >
          <Gauge class="h-3.5 w-3.5" />
          {{ probing ? 'Running…' : 'Execute Probe' }}
        </Button>
      </form>

      <div
        v-if="lastProbe"
        class="flex flex-wrap items-center gap-x-4 gap-y-1 rounded border border-border/70 bg-surface-2/60 px-3 py-1.5 text-[11px] tabular-nums"
        data-testid="flight-last-probe-summary"
      >
        <span
          class="font-semibold"
          :class="lastProbe.status === 'ok' ? 'text-success' : 'text-destructive'"
        >
          Last Probe: {{ lastProbe.status === 'ok' ? 'OK' : 'ERROR' }}
        </span>
        <span>Total <strong class="font-mono text-foreground">{{ formatLatencyMs(lastProbe.total_ms) }}</strong></span>
        <span>TTFB <strong class="font-mono text-foreground">{{ formatLatencyMs(lastProbe.ttfb_ms) }}</strong></span>
        <span>Plan <strong class="font-mono text-foreground">{{ formatLatencyMs(lastProbe.plan_ms) }}</strong></span>
        <span>Exec <strong class="font-mono text-foreground">{{ formatLatencyMs(lastProbe.exec_ms) }}</strong></span>
        <span>IPC Encode <strong class="font-mono text-foreground">{{ formatLatencyMs(lastProbe.encode_ms) }}</strong></span>
        <span>Rows <strong class="font-mono text-foreground">{{ lastProbe.rows }}</strong></span>
        <span>IPC Size <strong class="font-mono text-foreground">{{ formatBytes(lastProbe.ipc_bytes) }}</strong></span>
        <span>Rate <strong class="font-mono text-foreground">{{ formatRateMbps(lastProbe.throughput_mb_s) }}</strong></span>
        <span v-if="lastProbe.error_message" class="text-destructive truncate max-w-md">
          {{ lastProbe.error_message }}
        </span>
      </div>
    </div>

    <!-- KPI Summary Strip -->
    <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-4" data-testid="flight-kpi-grid">
      <div class="rounded-lg border border-border bg-card p-3.5 space-y-1">
        <div class="text-[11px] font-medium text-fg-tertiary">Median Stream Latency (p50)</div>
        <div
          v-if="loading && snapshot.total_streams === 0"
          class="h-6 w-24 animate-pulse rounded bg-surface-2"
        />
        <div v-else class="text-xl font-semibold font-mono tabular-nums text-foreground">
          {{ snapshot.total_streams > 0 ? formatLatencyMs(snapshot.p50_ms) : '—' }}
        </div>
        <div class="text-[11px] text-fg-secondary tabular-nums">
          Avg {{ snapshot.total_streams > 0 ? formatLatencyMs(snapshot.avg_ms) : '—' }} · TTFB
          {{ snapshot.total_streams > 0 ? formatLatencyMs(snapshot.avg_ttfb_ms) : '—' }}
        </div>
      </div>

      <div class="rounded-lg border border-border bg-card p-3.5 space-y-1">
        <div class="text-[11px] font-medium text-fg-tertiary">Tail Latency (p95 / p99)</div>
        <div
          v-if="loading && snapshot.total_streams === 0"
          class="h-6 w-28 animate-pulse rounded bg-surface-2"
        />
        <div v-else class="text-xl font-semibold font-mono tabular-nums text-foreground">
          {{ snapshot.total_streams > 0 ? formatLatencyMs(snapshot.p95_ms) : '—' }}
        </div>
        <div class="text-[11px] text-fg-secondary tabular-nums">
          p99 {{ snapshot.total_streams > 0 ? formatLatencyMs(snapshot.p99_ms) : '—' }} · Max
          {{ snapshot.total_streams > 0 ? formatLatencyMs(snapshot.max_ms) : '—' }}
        </div>
      </div>

      <div class="rounded-lg border border-border bg-card p-3.5 space-y-1">
        <div class="text-[11px] font-medium text-fg-tertiary">Arrow IPC Throughput</div>
        <div
          v-if="loading && snapshot.total_streams === 0"
          class="h-6 w-28 animate-pulse rounded bg-surface-2"
        />
        <div v-else class="text-xl font-semibold font-mono tabular-nums text-foreground">
          {{ snapshot.total_streams > 0 ? formatRateMbps(snapshot.avg_throughput_mb_s) : '—' }}
        </div>
        <div class="text-[11px] text-fg-secondary tabular-nums">
          {{ formatBytes(snapshot.total_ipc_bytes) }} serialized across streams
        </div>
      </div>

      <div class="rounded-lg border border-border bg-card p-3.5 space-y-1">
        <div class="text-[11px] font-medium text-fg-tertiary">Captured Streams</div>
        <div
          v-if="loading && snapshot.total_streams === 0"
          class="h-6 w-20 animate-pulse rounded bg-surface-2"
        />
        <div v-else class="text-xl font-semibold font-mono tabular-nums text-foreground">
          {{ snapshot.total_streams.toLocaleString() }}
        </div>
        <div class="text-[11px] text-fg-secondary tabular-nums">
          {{ snapshot.total_rows.toLocaleString() }} rows · {{ errorRateLabel }}
        </div>
      </div>
    </div>

    <!-- Stage Pipeline Latency Breakdown -->
    <div class="rounded-lg border border-border bg-card p-4 space-y-3" data-testid="flight-stage-breakdown">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h3 class="text-xs font-semibold text-foreground">
            Pipeline Stage Latency Breakdown
          </h3>
          <p class="text-[11px] text-fg-tertiary">
            Average millisecond budget split across Flight SQL handshake/auth, SQL-to-IR translation, warehouse execution, and Arrow IPC batch encoding.
          </p>
        </div>
        <div class="text-xs font-medium tabular-nums">
          <span v-if="bottleneck" class="text-foreground">
            Primary stage: <strong class="font-semibold">{{ bottleneck.label }}</strong> ({{ bottleneck.pct }}%)
          </span>
          <span v-else class="text-fg-tertiary">No stage breakdown yet</span>
        </div>
      </div>

      <div class="h-3 w-full overflow-hidden rounded bg-surface-2 flex">
        <template v-if="totalStageAvgMs > 0">
          <div
            v-for="seg in stageSegments"
            :key="seg.key"
            class="h-full transition-all duration-300"
            :class="seg.tokenClass"
            :style="{ width: `${Math.max(seg.pct, seg.ms > 0 ? 1.5 : 0)}%` }"
            :title="`${seg.label}: ${formatLatencyMs(seg.ms)} (${seg.pct}%)`"
          />
        </template>
      </div>

      <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <div
          v-for="seg in stageSegments"
          :key="seg.key"
          class="flex items-center justify-between rounded border border-border/70 bg-surface-2/40 px-3 py-2 text-xs"
        >
          <div class="flex items-center gap-2 min-w-0">
            <span class="h-2.5 w-2.5 rounded-sm shrink-0" :class="seg.tokenClass" aria-hidden="true" />
            <span class="truncate text-fg-secondary">{{ seg.label }}</span>
          </div>
          <div class="font-mono tabular-nums text-foreground shrink-0">
            {{ formatLatencyMs(seg.ms) }}
            <span class="text-[10px] text-fg-tertiary ml-1">{{ seg.pct }}%</span>
          </div>
        </div>
      </div>
    </div>

    <!-- Recent Stream Telemetry Table -->
    <div class="rounded-lg border border-border bg-card overflow-hidden">
      <div class="flex flex-wrap items-center justify-between gap-3 border-b border-border px-4 py-3">
        <div class="flex items-center gap-2">
          <h3 class="text-xs font-semibold text-foreground">
            Recent Arrow Flight SQL Data Streams
          </h3>
          <span class="rounded border border-border bg-surface-2 px-1.5 py-0.5 font-mono text-[10px] tabular-nums text-fg-secondary">
            {{ filteredStreams.length }}
          </span>
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <div class="relative">
            <Search class="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-fg-tertiary" />
            <Input
              :model-value="search"
              placeholder="Filter cube, SQL, actor…"
              class="h-7 w-48 pl-7 text-xs"
              data-testid="flight-stream-search"
              @update:model-value="search = String($event)"
            />
          </div>
          <div class="inline-flex rounded-md border border-border bg-surface-2 p-0.5 text-[11px]">
            <button
              v-for="opt in (['all', 'ok', 'error'] as const)"
              :key="opt"
              type="button"
              class="rounded px-2 py-0.5 font-medium transition-colors"
              :class="statusFilter === opt ? 'bg-card text-foreground shadow-sm' : 'text-fg-tertiary hover:text-foreground'"
              @click="statusFilter = opt"
            >
              {{ opt === 'all' ? 'All' : opt === 'ok' ? 'OK' : 'Errors' }}
            </button>
          </div>
        </div>
      </div>

      <div v-if="loading && snapshot.recent_streams.length === 0" class="p-6 space-y-2">
        <div class="h-7 w-full animate-pulse rounded bg-surface-2" />
        <div class="h-7 w-full animate-pulse rounded bg-surface-2" />
        <div class="h-7 w-3/4 animate-pulse rounded bg-surface-2" />
      </div>

      <div
        v-else-if="filteredStreams.length === 0"
        class="p-8 text-center space-y-2"
        data-testid="flight-empty-streams"
      >
        <p class="text-xs font-medium text-foreground">
          {{
            snapshot.recent_streams.length === 0
              ? 'No Arrow Flight SQL streams captured yet'
              : 'No streams match the current filter'
          }}
        </p>
        <p class="text-[11px] text-fg-tertiary">
          {{
            snapshot.recent_streams.length === 0
              ? 'Connect Power BI / Python ADBC to port 8815 or run an on-demand DirectQuery stream probe above.'
              : 'Clear the search filter or switch back to All streams.'
          }}
        </p>
      </div>

      <div v-else class="overflow-x-auto">
        <table class="w-full text-left text-xs border-collapse" data-testid="flight-streams-table">
          <thead>
            <tr class="border-b border-border bg-surface-2/60 text-[11px] font-medium text-fg-tertiary">
              <th class="w-7 px-2 py-2"></th>
              <th class="px-3 py-2">Time</th>
              <th class="px-3 py-2">Operation</th>
              <th class="px-3 py-2">Target Cube</th>
              <th class="px-3 py-2 text-right">Rows · Frames</th>
              <th class="px-3 py-2 text-right">IPC Bytes</th>
              <th class="px-3 py-2 text-right">Rate</th>
              <th class="px-3 py-2 text-right">Auth / Plan / Exec / IPC</th>
              <th class="px-3 py-2 text-right">Total</th>
              <th class="px-3 py-2">Status</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border/70">
            <template v-for="stream in filteredStreams" :key="stream.id">
              <tr
                class="cursor-pointer transition-colors hover:bg-accent/40"
                @click="toggleExpanded(stream.id)"
              >
                <td class="px-2 py-2 text-fg-tertiary">
                  <ChevronDown v-if="expandedId === stream.id" class="h-3.5 w-3.5" />
                  <ChevronRight v-else class="h-3.5 w-3.5" />
                </td>
                <td class="px-3 py-2 font-mono text-[11px] tabular-nums text-fg-secondary whitespace-nowrap">
                  {{ formatStreamTimestamp(stream.started_at) }}
                </td>
                <td class="px-3 py-2 font-medium text-foreground whitespace-nowrap">
                  {{ operationLabel(stream.operation) }}
                </td>
                <td class="px-3 py-2 text-fg-secondary whitespace-nowrap">
                  <span class="font-medium text-foreground">{{ stream.cube }}</span>
                  <span v-if="stream.catalog && stream.catalog !== '-'" class="text-fg-tertiary">
                    · {{ stream.catalog }}
                  </span>
                </td>
                <td class="px-3 py-2 text-right font-mono tabular-nums text-fg-secondary whitespace-nowrap">
                  {{ stream.rows.toLocaleString() }} · {{ stream.batches }}
                </td>
                <td class="px-3 py-2 text-right font-mono tabular-nums text-fg-secondary whitespace-nowrap">
                  {{ formatBytes(stream.ipc_bytes) }}
                </td>
                <td class="px-3 py-2 text-right font-mono tabular-nums text-fg-secondary whitespace-nowrap">
                  {{ formatRateMbps(stream.throughput_mb_s) }}
                </td>
                <td class="px-3 py-2 text-right font-mono text-[11px] tabular-nums text-fg-tertiary whitespace-nowrap">
                  {{ stream.auth_ms.toFixed(1) }} · {{ stream.plan_ms.toFixed(1) }} ·
                  {{ stream.exec_ms.toFixed(1) }} · {{ stream.encode_ms.toFixed(1) }} ms
                </td>
                <td class="px-3 py-2 text-right font-mono font-semibold tabular-nums text-foreground whitespace-nowrap">
                  {{ formatLatencyMs(stream.total_ms) }}
                </td>
                <td class="px-3 py-2 whitespace-nowrap">
                  <span
                    class="font-semibold"
                    :class="stream.status === 'ok' ? 'text-success' : 'text-destructive'"
                  >
                    {{ stream.status === 'ok' ? 'OK' : 'Error' }}
                  </span>
                </td>
              </tr>

              <tr v-if="expandedId === stream.id" class="bg-surface-2/40">
                <td colspan="10" class="px-4 py-3 space-y-2">
                  <div class="flex flex-wrap items-center justify-between gap-2 text-[11px] text-fg-secondary">
                    <div class="flex flex-wrap items-center gap-x-4 gap-y-1">
                      <span>Actor: <strong class="font-mono text-foreground">{{ stream.actor }}</strong></span>
                      <span>TTFB: <strong class="font-mono tabular-nums text-foreground">{{ formatLatencyMs(stream.ttfb_ms) }}</strong></span>
                      <span v-if="stream.request_id">
                        Request ID: <code class="font-mono text-foreground">{{ stream.request_id }}</code>
                      </span>
                    </div>
                    <Button
                      v-if="stream.request_id"
                      variant="ghost"
                      size="sm"
                      class="h-6 gap-1 px-2 text-[11px]"
                      @click.stop="openStreamLog(stream.request_id)"
                    >
                      <ExternalLink class="h-3 w-3" />
                      Correlate in Logs
                    </Button>
                  </div>
                  <pre class="rounded border border-border bg-card p-2.5 font-mono text-[11px] text-foreground overflow-x-auto">{{ stream.sql_preview || '(no SQL payload)' }}</pre>
                  <div
                    v-if="stream.error_message"
                    class="rounded border border-destructive/40 bg-destructive/10 px-3 py-2 text-[11px] text-destructive"
                  >
                    {{ stream.error_message }}
                  </div>
                </td>
              </tr>
            </template>
          </tbody>
        </table>
      </div>
    </div>
  </div>
</template>
