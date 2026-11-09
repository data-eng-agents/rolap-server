<script setup lang="ts">
import { ref, onMounted, watch } from 'vue'
import { useRouter } from 'vue-router'
import {
  Server, Boxes, Activity, RefreshCw, ArrowUpRight, Terminal,
  CircleCheck, CircleAlert, Sparkles,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import { invoke } from '@/lib/tauri'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'

/**
 * Everything the dashboard shows is read from the control plane.
 *
 * This used to call `xmla_discover` with request type `DISCOVER_DATASOURCES` -
 * a DSO request the server does not implement, so it rejected - and then either
 * fell into the Offline branch or invented the numbers:
 * `databases: ['foodmart']`, `queries_executed: 0`. The dashboard could therefore
 * report "Online, 1 database, 0 queries" for a server it had never reached, and
 * would keep claiming 1 database after a second was configured.
 *
 * The three sources are:
 *   - `get_server_info`      GET /server/info    - reachability, version, backend
 *   - `list_databases`       OlapAssist.yaml    - the configured connections
 *   - `get_active_database`  OlapAssist.yaml    - the selected connection
 *
 * `connected` is derived from whether `get_server_info` succeeded, which makes
 * it a real probe rather than a label.
 *
 * Note there is no query counter anywhere in the control plane, so the old
 * "Queries" tile was permanently 0 - indistinguishable from "nothing has run
 * yet". It is replaced by the cube count, which /server/info does report.
 */
interface ServerInfoResponse {
  version: string
  backend: string
  uptime: string
  schema_path: string
  cube_count: number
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
  active_db?: string
  active_host?: string
  connected: boolean
}

const router = useRouter()
const serverInfo = ref<DashboardState | null>(null)
const loading = ref(true)

const fetchServerInfo = async () => {
  loading.value = true
  try {
    // Reachability and identity first: if this fails there is nothing to report,
    // and the remaining calls would only add two more error paths.
    const info = await invoke<ServerInfoResponse>('get_server_info')

    // These come from the local config rather than the server, so a failure
    // here degrades the two figures it feeds rather than the whole page.
    const [dbs, active] = await Promise.all([
      invoke<{ databases: DatabaseEntry[] }>('list_databases').catch(() => ({ databases: [] })),
      invoke<ActiveDatabase>('get_active_database').catch(() => undefined),
    ])

    serverInfo.value = {
      version: info.version,
      backend: info.backend,
      databases: dbs.databases.map((d) => d.name),
      cubes: info.cube_count,
      active_db: active?.name,
      active_host: active ? `${active.host}:${active.port}` : undefined,
      connected: true,
    }
  } catch {
    serverInfo.value = {
      version: 'unknown',
      backend: 'unknown',
      databases: [],
      cubes: 0,
      connected: false,
    }
  } finally {
    loading.value = false
  }
}

onMounted(() => {
  fetchServerInfo()
  syncBreadcrumbs()
})

/**
 * `Dashboard > <connection state>`, with the active database when there is one.
 *
 * The dashboard is the landing page, so its trail has to carry the one fact that
 * matters before clicking anything - whether the server is reachable and which
 * connection it is - because the tiles below are all derived from that.
 */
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
  <!--
    Full width, full height. The page used `mx-auto max-w-6xl`, which on a
    maximised window left a wide dead margin on both sides and a large empty
    block below the last card - the layout looked unfinished rather than dense.
    A flex column that grows means the last panel fills the leftover height
    instead of the page ending halfway down.
  -->
  <div class="flex min-h-full w-full flex-col gap-5">
    <!-- Page header -->
    <div class="flex flex-wrap items-end justify-between gap-3">
      <div>
        <p class="text-[10px] font-semibold uppercase tracking-[0.14em] text-fg-tertiary">Workspace</p>
        <h1 class="mt-0.5 text-xl font-semibold tracking-tight">Dashboard</h1>
        <p class="mt-0.5 text-xs text-fg-tertiary">Version 0.1.0 · semantic layer control plane</p>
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
        <h2 class="text-xs font-semibold">Recent queries</h2>
        <button
          class="inline-flex items-center gap-1 text-[11px] text-fg-tertiary transition-colors hover:text-foreground"
          @click="router.push('/query')"
        >
          View all
          <ArrowUpRight class="h-3 w-3" />
        </button>
      </div>
      <div class="flex flex-1 flex-col items-center justify-center gap-2 px-4 py-10 text-center">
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
