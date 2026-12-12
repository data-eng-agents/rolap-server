<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { useRoute } from 'vue-router'
import { Server, FileCode, Network, FileText, Terminal, Database, Copy, Check, Wand2, Download, FileSpreadsheet, Code2, FolderTree, Activity } from '@lucide/vue'
import Select from '@/components/ui/select.vue'
import Button from '@/components/ui/button.vue'
import DiscoverPanel from '@/components/xmla/DiscoverPanel.vue'
import CubeGraphPanel from '@/components/xmla/CubeGraphPanel.vue'
import XmlaExplorer from '@/components/xmla/XmlaExplorer.vue'
import FlightStreamDiagnosticsPanel from '@/components/xmla/FlightStreamDiagnosticsPanel.vue'
import { useSchemaStore } from '@/stores/schema'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import { invoke } from '@/lib/tauri'
import { emitWorkspaceEvent } from '@/lib/events'
import {
  buildOdcDocument,
  buildPbidsDocument,
  buildPowerQueryMAuthNotes,
  buildPowerQueryMDocument,
} from '@/lib/pivotMatrix'

type Tab = 'discover' | 'explorer' | 'schema' | 'graph' | 'connections' | 'flight'

const route = useRoute()
const store = useSchemaStore()

function parseTabQuery(raw: unknown): Tab | null {
  if (typeof raw !== 'string') return null
  const normalized = raw.trim().toLowerCase()
  if (
    normalized === 'discover' ||
    normalized === 'explorer' ||
    normalized === 'schema' ||
    normalized === 'graph' ||
    normalized === 'connections' ||
    normalized === 'flight'
  ) {
    return normalized
  }
  return null
}

const tab = ref<Tab>(parseTabQuery(route.query.tab) ?? 'discover')
const serverUrl = ref('http://127.0.0.1:8081')
const copiedKey = ref<string | null>(null)
const pbidsProtocol = ref<'postgresql' | 'flightsql'>('flightsql')
const pqAuthNotes = buildPowerQueryMAuthNotes()
const activeCubeSample = ref<{ cube: string; measure: string; dimLevel: string } | null>(null)

// The graph follows whichever schema file is active in the store, so the
// canvas and the Schema Studio editor never disagree about what is loaded.
const activePath = computed(() => store.activePath)

const fileOptions = computed(() =>
  store.files.map((f) => ({ value: f.path, label: f.name })),
)

const serverHost = computed(() => {
  try {
    return new URL(serverUrl.value).hostname || '127.0.0.1'
  } catch {
    return '127.0.0.1'
  }
})

const mcpEndpointUrl = computed(() => `${serverUrl.value.replace(/\/+$/, '')}/mcp`)

const mcpClaudeConfig = computed(() =>
  JSON.stringify(
    {
      mcpServers: {
        olapassist: {
          command: 'rolap-mcp-stdio',
          env: {
            ROLAP_URL: serverUrl.value,
            ROLAP_USERNAME: 'rolap',
            ROLAP_PASSWORD: '<your-password>',
          },
        },
      },
    },
    null,
    2,
  ),
)

const pgWireUri = computed(() => `postgresql://rolap@${serverHost.value}:5433/FoodMart`)

const pgWireEnvCmd = computed(() => {
  const sample = activeCubeSample.value
  const selectCol = sample?.dimLevel || 'Time.Year'
  const measureCol = (sample?.measure || 'Unit_Sales').replace(/\s+/g, '_')
  const cubeName = sample?.cube || 'Sales'
  return `ROLAP_PGWIRE_BIND=127.0.0.1:5433 rolap-server run\n\n-- Query any defined semantic cube as a governed PostgreSQL view:\nSELECT ${selectCol}, SUM(${measureCol}) AS ${measureCol}\nFROM ${cubeName}\nGROUP BY ${selectCol}\nLIMIT 20;`
})

const flightSqlUri = computed(() => `grpc://${serverHost.value}:8815`)

const flightMezSnippet = computed(() => {
  const sample = activeCubeSample.value
  const cubeName = sample?.cube || 'Sales'
  const measureCol = sample?.measure || 'Unit Sales'
  return `// Build OlapAssist.mez (Power BI Custom Connectors):
powershell -ExecutionPolicy Bypass -File scripts/build-powerbi-mez.ps1

// Power BI Tabular XMLA / DAX Live Endpoint (${serverUrl.value.replace(/\/+$/, '')}/xmla):
EVALUATE TOPN(25, SUMMARIZECOLUMNS("Cube", "${cubeName}", "Measure", [${measureCol}]))

// Server env:
ROLAP_FLIGHT_BIND=127.0.0.1:8815 ROLAP_XMLA_TABULAR=true rolap-server run`
})

const tabs: Array<{ id: Tab; label: string; icon: typeof Server }> = [
  { id: 'discover', label: 'Discover', icon: Server },
  { id: 'explorer', label: 'XMLA Explorer', icon: FolderTree },
  { id: 'schema', label: 'Schema', icon: FileCode },
  { id: 'graph', label: 'Cube Graph', icon: Network },
  { id: 'flight', label: 'Flight Latency', icon: Activity },
  { id: 'connections', label: 'BI & Protocol Endpoints', icon: Terminal },
]

/**
 * `XMLA Studio > <section> > <schema file>`.
 *
 * The middle crumb is the section, so the trail shows which of the four views
 * is open - otherwise switching tabs changed the page with no change in the
 * trail to explain it. The schema file is included because Discover and the Cube
 * Graph both act on whichever file is active in the shared store.
 */
const { setBreadcrumbs } = useBreadcrumbs()

function syncBreadcrumbs() {
  const label = tabs.find((t) => t.id === tab.value)?.label ?? 'Discover'
  const file = store.files.find((f) => f.path === store.activePath)
  setBreadcrumbs([
    { label: 'XMLA Studio', to: '/xmla' },
    { label },
    ...(file ? [{ label: file.name, title: file.path }] : []),
  ])
}

watch(
  () => route.query.tab,
  (next) => {
    const parsed = parseTabQuery(next)
    if (parsed && parsed !== tab.value) {
      tab.value = parsed
    }
  },
)

watch([tab, () => store.activePath], syncBreadcrumbs, { immediate: true })

const onPickFile = async (path: string) => {
  try {
    await store.selectFile(path)
  } catch {
    // A file that cannot be read should not break the tab shell.
  }
}

async function copySnippet(key: string, text: string, target: string) {
  try {
    await navigator.clipboard.writeText(text)
    copiedKey.value = key
    const kind = key.includes('pg')
      ? 'pgwire'
      : key.includes('mcp')
        ? 'mcp'
        : key.includes('odc')
          ? 'odc'
          : 'xmla'
    emitWorkspaceEvent('connection:snippet-copied', { kind, target }, { source: 'xmla' })
    window.setTimeout(() => {
      if (copiedKey.value === key) copiedKey.value = null
    }, 1800)
  } catch (err) {
    emitWorkspaceEvent(
      'app:error',
      {
        context: `xmla:copy-snippet:${target}`,
        message: err instanceof Error ? err.message : String(err),
      },
      { source: 'xmla' },
    )
  }
}

function triggerFileDownload(data: string, mime: string, filename: string) {
  const blob = new Blob([data], { type: mime })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = filename
  a.click()
  URL.revokeObjectURL(url)
}

function downloadXmlaOdc() {
  const cube = activeCubeSample.value?.cube || 'Sales'
  const odc = buildOdcDocument({
    serverUrl: serverUrl.value,
    catalog: 'FoodMart',
    cube,
    title: `FoodMart - ${cube}`,
  })
  triggerFileDownload(odc, 'text/x-ms-odc', `${cube.toLowerCase()}.odc`)
  emitWorkspaceEvent('pivot:exported', { cube, format: 'odc' }, { source: 'xmla' })
}

function downloadXmlaPbids() {
  const cube = activeCubeSample.value?.cube || 'Sales'
  const protocol = pbidsProtocol.value
  const pbids = buildPbidsDocument({
    host: serverHost.value,
    port: protocol === 'flightsql' ? 8815 : 5433,
    catalog: 'FoodMart',
    mode: 'DirectQuery',
    protocol,
  })
  const suffix = protocol === 'flightsql' ? 'flightsql' : 'pgwire'
  triggerFileDownload(pbids, 'application/json;charset=utf-8', `foodmart-${suffix}.pbids`)
  emitWorkspaceEvent('pivot:exported', { cube, format: 'pbids' }, { source: 'xmla' })
}

function downloadXmlaPq() {
  const cube = activeCubeSample.value?.cube || 'Sales'
  const measure = activeCubeSample.value?.measure || 'Unit Sales'
  const pq = buildPowerQueryMDocument({
    serverUrl: serverUrl.value,
    catalog: 'FoodMart',
    cube,
    values: [measure],
  })
  triggerFileDownload(pq, 'text/plain;charset=utf-8', `${cube.toLowerCase()}-query.pq`)
  emitWorkspaceEvent('pivot:exported', { cube, format: 'pq' }, { source: 'xmla' })
}

watch(
  activePath,
  async (path) => {
    if (!path) {
      activeCubeSample.value = null
      return
    }
    try {
      const graph = await invoke<{
        cubes?: Array<{
          name: string
          measures?: Array<{ name: string }>
          dimensions?: Array<{ name: string; hierarchies?: Array<{ levels?: Array<{ name: string }> }> }>
        }>
      }>('get_cube_graph', { path })
      const cube = graph.cubes?.[0]
      if (!cube) {
        activeCubeSample.value = null
        return
      }
      const dim = cube.dimensions?.[0]
      const lvl = dim?.hierarchies?.[0]?.levels?.[0]
      activeCubeSample.value = {
        cube: cube.name,
        measure: cube.measures?.[0]?.name || 'sales_amount',
        dimLevel: dim && lvl ? `${dim.name}.${lvl.name.replace(/\s+/g, '_')}` : 'store.Store_Name',
      }
    } catch {
      activeCubeSample.value = null
    }
  },
  { immediate: true },
)

onMounted(async () => {
  if (store.files.length === 0) {
    try {
      await store.loadFiles()
    } catch {
      // Workspace may have no schemas/ yet; the tabs still work.
    }
  }
  try {
    const settings = await invoke<{ url?: string }>('get_server_settings')
    if (settings?.url && settings.url.trim()) {
      serverUrl.value = settings.url.trim()
    }
  } catch {
    // Keep loopback default when server settings are unset.
  }
})
</script>

<template>
  <div class="space-y-4">
    <div class="flex items-center justify-between gap-4 flex-wrap">
      <div>
        <h1 class="text-lg font-semibold tracking-tight">XMLA Studio</h1>
        <p class="text-sm text-muted-foreground">Protocol · Schema · Cube model · AI &amp; SQL Endpoints</p>
      </div>
      <div class="flex items-center gap-2">
        <Select
          v-if="fileOptions.length"
          :model-value="activePath ?? undefined"
          :options="fileOptions"
          class="w-[220px]"
          @update:model-value="onPickFile"
        />
      </div>
    </div>

    <div class="flex items-center gap-1 border-b overflow-x-auto">
      <button
        v-for="t in tabs"
        :key="t.id"
        class="flex items-center gap-2 px-3 py-2 text-sm font-medium border-b-2 -mb-px transition-colors whitespace-nowrap"
        :class="tab === t.id
          ? 'border-primary text-foreground'
          : 'border-transparent text-muted-foreground hover:text-foreground'"
        @click="tab = t.id"
      >
        <component :is="t.icon" class="h-4 w-4" />
        {{ t.label }}
      </button>
    </div>

    <DiscoverPanel v-if="tab === 'discover'" />

    <XmlaExplorer v-else-if="tab === 'explorer'" :active-schema-path="activePath" />

    <div v-else-if="tab === 'schema'" class="py-2">
      <div class="rounded-lg border bg-muted/30 p-8 text-center space-y-3">
        <FileText class="h-8 w-8 mx-auto text-muted-foreground" />
        <div>
          <p class="text-sm font-medium">Schema editing lives in Schema Studio</p>
          <p class="text-sm text-muted-foreground mt-1">
            Editing, validation, archiving and deploy are handled there — or use the New Cube Wizard without writing YAML.
          </p>
        </div>
        <div class="flex flex-wrap items-center justify-center gap-2">
          <RouterLink to="/schema">
            <Button variant="outline" size="sm" class="h-8 px-2.5 text-xs">Open Schema Studio</Button>
          </RouterLink>
          <RouterLink to="/cubes/new">
            <Button size="sm" class="h-8 gap-1.5 px-2.5 text-xs">
              <Wand2 class="h-3.5 w-3.5" />
              New Cube Wizard
            </Button>
          </RouterLink>
        </div>
      </div>
    </div>

    <CubeGraphPanel v-else-if="tab === 'graph'" :path="activePath" />

    <FlightStreamDiagnosticsPanel
      v-else-if="tab === 'flight'"
      :active-cube-sample="activeCubeSample"
    />

    <div v-else class="grid gap-4 lg:grid-cols-2">
      <div class="rounded-lg border bg-card p-5 space-y-3">
        <div class="flex items-start justify-between gap-3">
          <div class="flex items-center gap-2.5">
            <Terminal class="h-5 w-5 text-primary shrink-0" />
            <div>
              <h2 class="text-sm font-semibold">Governed MCP Server (Claude Desktop / Cursor)</h2>
              <p class="text-xs text-muted-foreground">
                Exposes <code class="font-mono">list_cubes</code>, <code class="font-mono">describe_cube</code>,
                <code class="font-mono">query_cube</code>, and <code class="font-mono">drillthrough_cube</code>
                with ADR-0001 RLS enforced.
              </p>
            </div>
          </div>
          <Button
            variant="outline"
            size="sm"
            class="h-7 px-2 text-xs shrink-0"
            data-testid="copy-mcp-config"
            @click="copySnippet('mcp-config', mcpClaudeConfig, mcpEndpointUrl)"
          >
            <Check v-if="copiedKey === 'mcp-config'" class="h-3.5 w-3.5 mr-1 text-primary" />
            <Copy v-else class="h-3.5 w-3.5 mr-1" />
            {{ copiedKey === 'mcp-config' ? 'Copied' : 'Copy JSON' }}
          </Button>
        </div>

        <div class="rounded border bg-muted/40 px-3 py-2 flex items-center justify-between gap-2 text-xs">
          <span class="text-muted-foreground">HTTP JSON-RPC 2.0 Endpoint:</span>
          <code class="font-mono text-foreground select-all">{{ mcpEndpointUrl }}</code>
        </div>

        <pre class="rounded-md border bg-muted/50 p-3 text-xs font-mono overflow-x-auto text-foreground">{{ mcpClaudeConfig }}</pre>
      </div>

      <div class="rounded-lg border bg-card p-5 space-y-3">
        <div class="flex items-start justify-between gap-3">
          <div class="flex items-center gap-2.5">
            <Database class="h-5 w-5 text-primary shrink-0" />
            <div>
              <h2 class="text-sm font-semibold">PostgreSQL Wire v3 BI (DBeaver / Grafana / Metabase / psql)</h2>
              <p class="text-xs text-muted-foreground">
                Virtual read-only cube views compiled to MDX and executed through
                <code class="font-mono">rolap-ir</code>. Joins and DML fail closed (<code class="font-mono">SQLSTATE 0A000</code>).
              </p>
            </div>
          </div>
          <Button
            variant="outline"
            size="sm"
            class="h-7 px-2 text-xs shrink-0"
            data-testid="copy-pgwire-uri"
            @click="copySnippet('pgwire-uri', pgWireUri, pgWireUri)"
          >
            <Check v-if="copiedKey === 'pgwire-uri'" class="h-3.5 w-3.5 mr-1 text-primary" />
            <Copy v-else class="h-3.5 w-3.5 mr-1" />
            {{ copiedKey === 'pgwire-uri' ? 'Copied' : 'Copy URI' }}
          </Button>
        </div>

        <div class="rounded border bg-muted/40 px-3 py-2 flex items-center justify-between gap-2 text-xs">
          <span class="text-muted-foreground">Connection URI:</span>
          <code class="font-mono text-foreground select-all" data-testid="pgwire-uri-code">{{ pgWireUri }}</code>
        </div>

        <pre class="rounded-md border bg-muted/50 p-3 text-xs font-mono overflow-x-auto text-foreground">{{ pgWireEnvCmd }}</pre>
      </div>

      <div class="lg:col-span-2 rounded-lg border bg-card p-5 space-y-3" data-testid="powerbi-flight-dax-panel">
        <div class="flex items-start justify-between gap-3">
          <div class="flex items-center gap-2.5">
            <Database class="h-5 w-5 text-primary shrink-0" />
            <div>
              <h2 class="text-sm font-semibold">Power BI DirectQuery (Arrow Flight SQL) &amp; Tabular XMLA/DAX</h2>
              <p class="text-xs text-muted-foreground">
                Columnar Apache Arrow DirectQuery via <code class="font-mono">OlapAssist.mez</code> plus Level 3
                <code class="font-mono">TMSCHEMA_*</code> / <code class="font-mono">ms-binxml</code> &amp; OIDC dynamic RLS.
              </p>
            </div>
          </div>
          <div class="flex items-center gap-2 shrink-0">
            <Button
              variant="outline"
              size="sm"
              class="h-7 gap-1.5 px-2 text-xs"
              data-testid="open-flight-diagnostics-from-connections"
              @click="tab = 'flight'"
            >
              <Activity class="h-3.5 w-3.5 text-primary" />
              Flight Latency
            </Button>
            <Button
              variant="outline"
              size="sm"
              class="h-7 px-2 text-xs"
              data-testid="copy-flightsql-uri"
              @click="copySnippet('flightsql-uri', flightSqlUri, flightSqlUri)"
            >
              <Check v-if="copiedKey === 'flightsql-uri'" class="h-3.5 w-3.5 mr-1 text-primary" />
              <Copy v-else class="h-3.5 w-3.5 mr-1" />
              {{ copiedKey === 'flightsql-uri' ? 'Copied' : 'Copy Flight URI' }}
            </Button>
          </div>
        </div>

        <div class="grid gap-2 sm:grid-cols-2 text-xs">
          <div class="rounded border bg-muted/40 px-3 py-2 flex items-center justify-between gap-2">
            <span class="text-muted-foreground">Arrow Flight SQL:</span>
            <code class="font-mono text-foreground select-all">{{ flightSqlUri }}</code>
          </div>
          <div class="rounded border bg-muted/40 px-3 py-2 flex items-center justify-between gap-2">
            <span class="text-muted-foreground">Tabular XMLA (DAX / CSDL):</span>
            <code class="font-mono text-foreground select-all">{{ serverUrl.replace(/\/+$/, '') }}/xmla</code>
          </div>
        </div>

        <pre class="rounded-md border bg-muted/50 p-3 text-xs font-mono overflow-x-auto text-foreground">{{ flightMezSnippet }}</pre>
      </div>

      <div class="lg:col-span-2 rounded-lg border bg-card p-5 space-y-3" data-testid="bi-onboarding-downloads">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 class="text-sm font-semibold">BI Client Onboarding Downloads (.odc · .pbids · .pq)</h2>
            <p class="text-xs text-muted-foreground">
              Zero-secret connection files bound to <code class="font-mono">{{ serverUrl }}</code> and cube
              <code class="font-mono">{{ activeCubeSample?.cube || 'Sales' }}</code>.
            </p>
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <Button
              variant="outline"
              size="sm"
              class="h-7 gap-1.5 px-2.5 text-xs"
              data-testid="xmla-download-odc"
              @click="downloadXmlaOdc"
            >
              <FileSpreadsheet class="h-3.5 w-3.5 text-success" />
              <Download class="h-3 w-3" />
              Excel .odc
            </Button>
            <div class="inline-flex items-center rounded-md border border-input bg-background">
              <select
                v-model="pbidsProtocol"
                aria-label="Power BI .pbids transport"
                class="h-7 rounded-l-md bg-transparent px-2 text-xs font-medium text-muted-foreground outline-none"
              >
                <option value="flightsql">Flight SQL :8815</option>
                <option value="postgresql">PG-Wire :5433</option>
              </select>
              <Button
                variant="ghost"
                size="sm"
                class="h-7 gap-1.5 px-2.5 text-xs rounded-l-none border-l border-input"
                data-testid="xmla-download-pbids"
                @click="downloadXmlaPbids"
              >
                <Database class="h-3.5 w-3.5 text-primary" />
                <Download class="h-3 w-3" />
                Power BI .pbids
              </Button>
            </div>
            <Button
              variant="outline"
              size="sm"
              class="h-7 gap-1.5 px-2.5 text-xs"
              data-testid="xmla-download-pq"
              @click="downloadXmlaPq"
            >
              <Code2 class="h-3.5 w-3.5 text-primary" />
              <Download class="h-3 w-3" />
              Power Query .pq
            </Button>
          </div>
        </div>

        <div class="grid gap-2.5 md:grid-cols-3 pt-1" data-testid="xmla-pq-auth-notes">
          <div
            v-for="note in pqAuthNotes"
            :key="note.mode"
            class="rounded-md border border-border bg-muted/30 p-3 space-y-1 text-xs"
          >
            <div class="font-medium text-foreground">{{ note.label }}</div>
            <p class="text-[11px] text-muted-foreground">{{ note.powerBiPrompt }}</p>
            <p class="font-mono text-[10px] text-muted-foreground">{{ note.serverRequirement }}</p>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
