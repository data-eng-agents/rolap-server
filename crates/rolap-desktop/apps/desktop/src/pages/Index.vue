<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { useRouter } from 'vue-router'
import {
  Server, Boxes, Activity, RefreshCw, ArrowUpRight, Terminal,
  CircleCheck, CircleAlert, Sparkles, ExternalLink,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import { invoke } from '@/lib/tauri'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import { useQueryTabsStore } from '@/stores/queryTabs'
import { mapQueryPage, queryStatusLabel, type QueryEntry, type QueryHistoryWire } from '@/lib/queryLog'
import {
  buildLogCorrelationRoute,
  mapAuditSummary,
  mergeRecentQueries,
  type AuditSummarySnapshot,
  type AuditSummaryWire,
} from '@/lib/auditManager'

interface ServerInfoResponse {
  version: string
  backend: string
  uptime: string
  schema_path: string
  cube_count: number
  capabilities?: string[]
  catalogs?: string[]
  active_queries?: number
}

interface DatabaseEntry {
  name: string
  type: string
  host: string
  port: number
  database: string
}

interface ActiveDatabase {
  name: string
  type: string
  host: string
  port: number
  user?: string
  database: string
  schema?: string
}

interface DashboardState {
  version: string
  backend: string
  databases: string[]
  cubes: number
  catalogs: string[]
  capabilities: string[]
  active_db?: string
  active_host?: string
  connected: boolean
}

const router = useRouter()
const queryTabs = useQueryTabsStore()
const serverInfo = ref<DashboardState | null>(null)
const serverQueries = ref<QueryEntry[]>([])
const auditSummary = ref<AuditSummarySnapshot | null>(null)
const loading = ref(true)

const recentQueries = computed(() =>
  mergeRecentQueries(queryTabs.history, serverQueries.value, 6),
)

const fetchServerInfo = async () => {
  loading.value = true
  try {
    // Reachability and identity first: if this fails there is nothing to report,
    // and the remaining calls would only add error paths.
    const info = await invoke<ServerInfoResponse>('get_server_info')
    const capabilities = Array.isArray(info.capabilities) ? info.capabilities : []

    const [dbs, active] = await Promise.all([
      invoke<{ databases: DatabaseEntry[] }>('list_databases').catch(() => ({ databases: [] })),
      invoke<ActiveDatabase>('get_active_database').catch(() => undefined),
    ])

    serverInfo.value = {
      version: info.version || '—',
      backend: info.backend,
      databases: dbs.databases.map((d) => d.name),
      cubes: info.cube_count,
      catalogs: Array.isArray(info.catalogs) ? info.catalogs : [],
      capabilities,
      active_db: active?.name,
      active_host: active ? `${active.host}:${active.port}` : undefined,
      connected: true,
    }

    // Load recent query telemetry & audit summary strictly when capabilities
    // confirm the connected server supports them.
    const optionalFetches: Promise<void>[] = []
    if (capabilities.includes('logs.queries')) {
      optionalFetches.push(
        invoke<QueryHistoryWire>('query_history', { filter: { page: 0, page_size: 6 } })
          .then((res) => {
            serverQueries.value = mapQueryPage(res).entries
          })
          .catch(() => {
            serverQueries.value = []
          }),
      )
    } else {
      serverQueries.value = []
    }

    if (capabilities.includes('logs.summary')) {
      optionalFetches.push(
        invoke<AuditSummaryWire>('get_audit_summary')
          .then((res) => {
            auditSummary.value = mapAuditSummary(res)
          })
          .catch(() => {
            auditSummary.value = null
          }),
      )
    } else {
      auditSummary.value = null
    }

    await Promise.all(optionalFetches)
  } catch {
    serverQueries.value = []
    auditSummary.value = null
    serverInfo.value = {
      version: '—',
      backend: 'unknown',
      databases: [],
      cubes: 0,
      catalogs: [],
      capabilities: [],
      connected: false,
    }
  } finally {
    loading.value = false
  }
}

const openQueryInConsole = (mdx: string, cube: string) => {
  queryTabs.createTab(mdx, cube && cube !== '—' ? cube : undefined)
  void router.push('/query')
}

const statusTone = (status: string) => {
  if (status === 'success') return 'text-success'
  if (status === 'error') return 'text-destructive'
  if (status === 'governor_rejected' || status === 'cancelled') return 'text-warning'
  return 'text-fg-tertiary'
}

const shortTime = (ts: string) => (ts ? ts.replace('T', ' ').slice(0, 19) : '')
const firstLine = (text: string) => text.split('\n')[0] ?? ''

onMounted(() => {
  void fetchServerInfo()
  syncBreadcrumbs()
})

const { setBreadcrumbs } = useBreadcrumbs()

function syncBreadcrumbs() {
  const info = serverInfo.value
  setBreadcrumbs([
    { label: 'Dashboard', to: '/' },
    {
      label: info?.connected ? 'Online' : 'Offline',
      ...(info?.connected && info.active_db ? { title: info.active_db } : {}),
    },
    ...(info?.connected && info.active_db ? [{ label: info.active_db }] : []),
  ])
}

watch(() => serverInfo.value, syncBreadcrumbs, { deep: true })
</script>

<template>
  <div class="flex min-h-full w-full flex-col gap-5">
    <!-- Page header -->
    <div class="flex flex-wrap items-end justify-between gap-3">
      <div>
        <p class="text-[10px] font-semibold uppercase tracking-[0.14em] text-fg-tertiary">Workspace</p>
        <h1 class="mt-0.5 text-xl font-semibold tracking-tight">Dashboard</h1>
        <p class="mt-0.5 text-xs text-fg-tertiary">
          Version {{ serverInfo?.connected ? serverInfo.version : '—' }} · semantic layer control plane
        </p>
      </div>
      <Button variant="outline" size="sm" @click="fetchServerInfo" :disabled="loading" class="h-7 gap-1.5 px-2.5 text-xs">
        <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': loading }" />
        {{ loading ? 'Checking…' : 'Refresh' }}
      </Button>
    </div>

    <!-- Connection hero -->
    <section class="overflow-hidden rounded-xl border bg-surface shadow-panel">
      <div class="flex flex-wrap items-center gap-4 px-5 py-4">
        <div
          class="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg"
          :class="serverInfo?.connected ? 'bg-success/10 text-success' : 'bg-destructive/10 text-destructive'"
        >
          <CircleCheck v-if="serverInfo?.connected" class="h-5 w-5" />
          <CircleAlert v-else class="h-5 w-5" />
        </div>
        <div class="min-w-0 flex-1">
          <div class="flex items-center gap-2">
            <p class="text-sm font-semibold">
              {{ serverInfo?.connected ? 'Control plane online' : 'Control plane unreachable' }}
            </p>
            <span
              class="inline-flex items-center rounded-full border px-1.5 py-0.5 text-[10px] font-medium uppercase tracking-wide"
              :class="serverInfo?.connected ? 'border-success/30 text-success' : 'border-destructive/30 text-destructive'"
            >
              {{ serverInfo?.connected ? 'Healthy' : 'Offline' }}
            </span>
          </div>
          <p class="mt-0.5 truncate text-xs text-fg-tertiary">
            <template v-if="serverInfo?.connected">
              {{ serverInfo.backend }} · {{ serverInfo.active_db ?? 'no active database' }}
              <span v-if="serverInfo.active_host" class="text-fg-disabled">· {{ serverInfo.active_host }}</span>
              <span v-if="auditSummary" class="text-fg-disabled">
                · {{ auditSummary.totalQueries }} queries
                <template v-if="auditSummary.cacheHitRate !== null">
                  · {{ auditSummary.cacheHitRate }}% cache hit
                </template>
                <template v-if="auditSummary.activeQueries > 0">
                  · {{ auditSummary.activeQueries }} running
                </template>
              </span>
            </template>
            <template v-else>
              Start rolap-server, then refresh. Check the log for the connection error.
            </template>
          </p>
        </div>
        <div class="flex items-center gap-2">
          <Button variant="outline" size="sm" class="h-7 gap-1.5 px-2.5 text-xs" @click="router.push('/settings')">
            <Sparkles class="h-3.5 w-3.5" />
            Configure
          </Button>
          <Button size="sm" class="h-7 gap-1.5 px-2.5 text-xs" @click="router.push('/query')">
            <Terminal class="h-3.5 w-3.5" />
            Open console
          </Button>
        </div>
      </div>

      <!-- Stat strip: compact, divided, never invented -->
      <div class="grid grid-cols-2 divide-x divide-border border-t bg-surface-2/60 sm:grid-cols-4">
        <div class="px-5 py-3">
          <p class="text-[10px] font-medium uppercase tracking-[0.12em] text-fg-tertiary">Connection</p>
          <p class="mt-0.5 text-lg font-semibold leading-tight tabular-nums">{{ serverInfo?.connected ? 'Online' : 'Offline' }}</p>
        </div>
        <div class="px-5 py-3">
          <p class="text-[10px] font-medium uppercase tracking-[0.12em] text-fg-tertiary">Databases</p>
          <p class="mt-0.5 text-lg font-semibold leading-tight tabular-nums">{{ serverInfo?.databases?.length || 0 }}</p>
        </div>
        <div class="px-5 py-3">
          <p class="text-[10px] font-medium uppercase tracking-[0.12em] text-fg-tertiary">Cubes</p>
          <p class="mt-0.5 text-lg font-semibold leading-tight tabular-nums">{{ serverInfo?.cubes ?? 0 }}</p>
        </div>
        <div class="px-5 py-3">
          <p class="text-[10px] font-medium uppercase tracking-[0.12em] text-fg-tertiary">Active DB</p>
          <p class="mt-0.5 truncate text-lg font-semibold leading-tight">{{ serverInfo?.active_db || '—' }}</p>
        </div>
      </div>
    </section>

    <!-- Quick starts -->
    <div class="grid gap-3 md:grid-cols-3">
      <button
        v-for="action in [
          { label: 'Query console', hint: 'Write MDX against the active cube', icon: Terminal, to: '/query' },
          { label: 'Schema studio', hint: 'Edit, validate and deploy models', icon: Boxes, to: '/schema' },
          { label: 'XMLA studio', hint: 'Inspect Discover rowsets and Excel wiring', icon: Server, to: '/xmla' },
        ]"
        :key="action.label"
        @click="router.push(action.to)"
        class="group flex items-center gap-3 rounded-lg border bg-surface px-4 py-3 text-left shadow-panel transition-colors hover:border-border-strong hover:bg-surface-2"
      >
        <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-primary-soft text-primary">
          <component :is="action.icon" class="h-4 w-4" />
        </div>
        <div class="min-w-0 flex-1">
          <p class="text-xs font-medium">{{ action.label }}</p>
          <p class="truncate text-[11px] text-fg-tertiary">{{ action.hint }}</p>
        </div>
        <ArrowUpRight class="h-3.5 w-3.5 text-fg-disabled transition-colors group-hover:text-foreground" />
      </button>
    </div>

    <!-- Recent activity -->
    <section class="flex flex-1 flex-col rounded-xl border bg-surface shadow-panel">
      <div class="flex items-center justify-between border-b px-4 py-2.5">
        <div class="flex items-center gap-2">
          <h2 class="text-xs font-semibold">Recent queries</h2>
          <span
            v-if="auditSummary"
            class="text-[11px] text-fg-tertiary tabular-nums"
          >
            {{ auditSummary.successfulQueries }} ok · {{ auditSummary.failedQueries }} failed
            <template v-if="auditSummary.avgQueryDurationMs !== null">
              · avg {{ auditSummary.avgQueryDurationMs }} ms
            </template>
          </span>
        </div>
        <button
          class="inline-flex items-center gap-1 text-[11px] text-fg-tertiary transition-colors hover:text-foreground"
          @click="router.push(serverInfo?.connected ? { path: '/logs', query: { tab: 'queries' } } : '/query')"
        >
          View all
          <ArrowUpRight class="h-3 w-3" />
        </button>
      </div>

      <div v-if="recentQueries.length > 0" class="divide-y divide-border">
        <div
          v-for="q in recentQueries"
          :key="q.id"
          class="flex items-center justify-between gap-3 px-4 py-2.5 text-xs hover:bg-surface-2/60"
        >
          <div class="min-w-0 flex-1">
            <div class="flex items-center gap-2">
              <span class="font-medium capitalize" :class="statusTone(q.status)">
                {{ queryStatusLabel(q.status) }}
              </span>
              <span class="rounded bg-surface-2 px-1.5 py-0.5 text-[10px] font-medium text-fg-secondary">
                {{ q.cube }}
              </span>
              <span class="font-mono text-[10px] text-fg-tertiary tabular-nums">
                {{ q.durationMs == null ? '—' : `${q.durationMs} ms` }}
                <template v-if="q.rowCount !== null"> · {{ q.rowCount }} rows</template>
              </span>
              <span class="hidden font-mono text-[10px] text-fg-disabled sm:inline">
                {{ shortTime(q.startedAt) }}
              </span>
            </div>
            <p class="mt-0.5 truncate font-mono text-[11px] text-fg-secondary" :title="q.mdx">
              {{ firstLine(q.mdx) }}
            </p>
          </div>
          <div class="flex shrink-0 items-center gap-1.5">
            <button
              type="button"
              class="inline-flex items-center gap-1 rounded border px-2 py-1 text-[10px] font-medium text-fg-secondary transition-colors hover:bg-surface-2 hover:text-foreground"
              @click="openQueryInConsole(q.mdx, q.cube)"
            >
              <Terminal class="h-3 w-3" />
              Run
            </button>
            <button
              v-if="q.requestId"
              type="button"
              class="inline-flex items-center gap-1 rounded border px-2 py-1 text-[10px] font-medium text-fg-secondary transition-colors hover:bg-surface-2 hover:text-foreground"
              @click="router.push(buildLogCorrelationRoute(q.requestId, { tab: 'app', source: 'server' }))"
            >
              <ExternalLink class="h-3 w-3" />
              Logs
            </button>
          </div>
        </div>
      </div>

      <div v-else class="flex flex-1 flex-col items-center justify-center gap-2 px-4 py-10 text-center">
        <div class="flex h-9 w-9 items-center justify-center rounded-full border bg-surface-2 text-fg-tertiary">
          <Activity class="h-4 w-4" />
        </div>
        <p class="text-xs font-medium">No queries executed yet</p>
        <p class="max-w-sm text-[11px] text-fg-tertiary">
          Run an MDX statement in the Query console and its history will appear here.
        </p>
      </div>
    </section>
  </div>
</template>
