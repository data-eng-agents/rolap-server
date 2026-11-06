<script setup lang="ts">
import { ref, onMounted, watch } from 'vue'
import { Server, Database, Boxes, Activity, RefreshCw } from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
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
  connected: boolean
}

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
  <div class="space-y-6">
    <div class="flex items-center justify-between">
      <div>
        <h1 class="text-3xl font-bold tracking-tight">Dashboard</h1>
        <p class="text-muted-foreground">Version 0.1.0</p>
      </div>
      <Button @click="fetchServerInfo" :disabled="loading">
        <RefreshCw class="mr-2 h-4 w-4" :class="{ 'animate-spin': loading }" />
        {{ loading ? 'Loading...' : 'Reload Schema' }}
      </Button>
    </div>

    <div class="grid gap-4 md:grid-cols-2 lg:grid-cols-4">
      <Card>
        <div class="flex items-center gap-4 p-4">
          <div class="flex h-12 w-12 items-center justify-center rounded-lg bg-primary/10">
            <Server class="h-6 w-6 text-primary" />
          </div>
          <div>
            <p class="text-sm font-medium text-muted-foreground">Connection</p>
            <p class="text-2xl font-bold">{{ serverInfo?.connected ? 'Online' : 'Offline' }}</p>
          </div>
        </div>
      </Card>

      <Card>
        <div class="flex items-center gap-4 p-4">
          <div class="flex h-12 w-12 items-center justify-center rounded-lg bg-success/10">
            <Database class="h-6 w-6 text-success" />
          </div>
          <div>
            <p class="text-sm font-medium text-muted-foreground">Databases</p>
            <p class="text-2xl font-bold">{{ serverInfo?.databases?.length || 0 }}</p>
          </div>
        </div>
      </Card>

      <Card>
        <div class="flex items-center gap-4 p-4">
          <div class="flex h-12 w-12 items-center justify-center rounded-lg bg-primary/10 dark:bg-primary/20">
            <Boxes class="h-6 w-6 text-primary" />
          </div>
          <div>
            <p class="text-sm font-medium text-muted-foreground">Cubes</p>
            <p class="text-2xl font-bold">{{ serverInfo?.cubes ?? 0 }}</p>
          </div>
        </div>
      </Card>

      <Card>
        <div class="flex items-center gap-4 p-4">
          <div class="flex h-12 w-12 items-center justify-center rounded-lg bg-warning/10 dark:bg-warning/20">
            <Activity class="h-6 w-6 text-warning" />
          </div>
          <div>
            <p class="text-sm font-medium text-muted-foreground">Active DB</p>
            <p class="text-2xl font-bold">{{ serverInfo?.active_db || 'No active database' }}</p>
          </div>
        </div>
      </Card>
    </div>

    <Card>
      <div class="p-4 border-b">
        <h2 class="text-lg font-semibold">Recent Queries</h2>
      </div>
      <div class="p-4">
        <p class="text-muted-foreground">No queries executed yet. Open the Query Console to run one.</p>
      </div>
    </Card>
  </div>
</template>