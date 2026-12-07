<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { useRouter } from 'vue-router'
import {
  Activity,
  ArrowRight,
  ArrowUpRight,
  Boxes,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  CircleAlert,
  CircleCheck,
  Database,
  ExternalLink,
  Layers,
  RefreshCw,
  Server,
  ShieldCheck,
  Sparkles,
  Terminal,
  Upload,
  Wand2,
  Zap,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import { invoke, isTauriRuntime } from '@/lib/tauri'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import { useToast } from '@/composables/useToast'
import { useQueryTabsStore } from '@/stores/queryTabs'
import { useSchemaStore } from '@/stores/schema'
import { mapQueryPage, queryStatusLabel, type QueryEntry, type QueryHistoryWire } from '@/lib/queryLog'
import { computeOnboardingSteps } from '@/lib/wizardFlows'
import {
  CAPABILITY_GROUPS,
  STUDIO_SHORTCUTS,
  VALUE_PILLARS,
  validateDroppedSchemaFile,
  type StudioShortcutItem,
  type ValuePillar,
} from '@/lib/landingCatalog'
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
const toast = useToast()
const queryTabs = useQueryTabsStore()
const schemaStore = useSchemaStore()

const serverInfo = ref<DashboardState | null>(null)
const serverQueries = ref<QueryEntry[]>([])
const auditSummary = ref<AuditSummarySnapshot | null>(null)
const loading = ref(true)
const showRecentQueries = ref(true)

const isDraggingYaml = ref(false)
const importingYaml = ref(false)
const dropFeedback = ref<{ tone: 'ok' | 'error'; message: string } | null>(null)
const yamlFileInput = ref<HTMLInputElement | null>(null)

const recentQueries = computed(() =>
  mergeRecentQueries(queryTabs.history, serverQueries.value, 6),
)

const onboardingSummary = computed(() =>
  computeOnboardingSteps({
    databaseCount: serverInfo.value?.databases.length ?? 0,
    cubeCount: serverInfo.value?.cubes ?? 0,
    queryCount: recentQueries.value.length,
    serverConnected: Boolean(serverInfo.value?.connected),
  }),
)

const needsOnboarding = computed(
  () =>
    !loading.value &&
    Boolean(serverInfo.value) &&
    ((serverInfo.value?.databases.length ?? 0) === 0 || (serverInfo.value?.cubes ?? 0) === 0),
)

const fetchServerInfo = async () => {
  loading.value = true
  try {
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

const openCommandPalette = () => {
  if (typeof window === 'undefined') return
  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', ctrlKey: true, bubbles: true }))
}

const handleShortcutClick = (item: StudioShortcutItem) => {
  if (item.triggerCommandPalette) {
    openCommandPalette()
    return
  }
  if (item.route) {
    void router.push(item.route)
  }
}

const triggerYamlFilePicker = () => {
  yamlFileInput.value?.click()
}

const ingestSchemaFile = async (file: File) => {
  dropFeedback.value = null
  importingYaml.value = true
  try {
    const content = await file.text()
    const check = validateDroppedSchemaFile(file.name, content)
    if (!check.ok) {
      dropFeedback.value = { tone: 'error', message: check.error }
      toast.error(check.error)
      return
    }

    if (!isTauriRuntime()) {
      dropFeedback.value = {
        tone: 'ok',
        message: `Validated ${check.fileName}. Saving to ${check.targetPath} requires the desktop runtime.`,
      }
      toast.info(`Validated ${check.fileName} (preview mode)`)
      return
    }

    await schemaStore.createFile(check.targetPath, content)
    dropFeedback.value = {
      tone: 'ok',
      message: `Imported ${check.fileName} into ${check.targetPath}.`,
    }
    toast.success(`Imported ${check.fileName}`)
    await router.push('/schema')
  } catch (err: unknown) {
    const msg = typeof err === 'string' ? err : ((err as Error)?.message ?? 'Failed to import YAML schema')
    dropFeedback.value = { tone: 'error', message: msg }
    toast.error(msg)
  } finally {
    importingYaml.value = false
  }
}

const onYamlInputChange = async (event: Event) => {
  const input = event.target as HTMLInputElement | null
  const file = input?.files?.[0]
  if (file) {
    await ingestSchemaFile(file)
  }
  if (input) input.value = ''
}

const onDropZoneDragOver = (event: DragEvent) => {
  event.preventDefault()
  isDraggingYaml.value = true
}

const onDropZoneDragLeave = () => {
  isDraggingYaml.value = false
}

const onDropZoneDrop = async (event: DragEvent) => {
  event.preventDefault()
  isDraggingYaml.value = false
  const file = event.dataTransfer?.files?.[0]
  if (!file) return
  await ingestSchemaFile(file)
}

const pillarIcon = (id: ValuePillar['id']) => {
  switch (id) {
    case 'pushdown':
      return Zap
    case 'parity':
      return Layers
    case 'governance':
      return ShieldCheck
  }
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
    <!-- Informative Workbench Hero (DataReaver-inspired two-column composition) -->
    <section
      data-testid="studio-landing-hero"
      class="relative overflow-hidden rounded-xl border border-border bg-surface shadow-panel"
    >
      <!-- Subtle semantic ambient wash in upper-right -->
      <div
        aria-hidden="true"
        class="pointer-events-none absolute inset-y-0 right-0 w-2/3 bg-gradient-to-bl from-primary-soft/65 via-primary-soft/15 to-transparent"
      />

      <div class="relative grid grid-cols-1 items-stretch gap-6 p-6 lg:grid-cols-12 lg:p-7">
        <!-- Left Hero Column: Brand, Value Headline, Primary Actions & Architectural Trust Strip -->
        <div class="flex flex-col justify-between gap-5 lg:col-span-7">
          <div class="space-y-4">
            <div class="flex items-center gap-2.5 text-xs text-fg-secondary">
              <div
                class="flex h-7 w-7 shrink-0 items-center justify-center rounded-md bg-primary text-primary-foreground"
                aria-hidden="true"
              >
                <Boxes class="h-4 w-4" />
              </div>
              <span class="font-semibold text-foreground">OlapAssist Studio</span>
              <span aria-hidden="true" class="text-fg-disabled">·</span>
              <span>Semantic OLAP &amp; Lakehouse Workbench</span>
            </div>

            <div class="space-y-2.5">
              <h1 class="text-balance text-3xl font-bold leading-[1.12] tracking-tight text-foreground sm:text-[34px]">
                Slice live warehouses.
                <span class="block text-primary">Zero data copies.</span>
              </h1>
              <p class="max-w-xl text-[13px] leading-relaxed text-fg-secondary">
                Your daily semantic layer companion for ClickHouse, StarRocks, Apache Doris, DuckDB,
                and Polaris Iceberg — compiling MDX, PostgreSQL Wire SQL, and governed AI MCP
                directly to live SQL with native Excel PivotTable parity.
              </p>
            </div>

            <!-- Primary & Secondary CTA Row -->
            <div class="flex flex-wrap items-center gap-2.5 pt-1">
              <Button
                size="sm"
                class="h-9 gap-2 whitespace-nowrap px-4 text-xs font-medium"
                @click="router.push({ path: '/query', query: { mode: 'pivot' } })"
              >
                <Terminal class="h-3.5 w-3.5" />
                <span>Open Pivot &amp; MDX</span>
                <ArrowRight class="h-3.5 w-3.5" />
              </Button>
              <Button
                variant="outline"
                size="sm"
                class="h-9 gap-1.5 whitespace-nowrap px-3.5 text-xs font-medium"
                @click="router.push('/cubes/new')"
              >
                <Wand2 class="h-3.5 w-3.5" />
                <span>New Cube Wizard</span>
                <ArrowRight class="h-3.5 w-3.5 text-fg-tertiary" />
              </Button>
            </div>

            <!-- Compact Utility Links -->
            <div class="flex flex-wrap items-center gap-2">
              <Button
                variant="outline"
                size="sm"
                class="h-8 gap-1.5 whitespace-nowrap bg-surface px-3 text-xs text-fg-secondary hover:text-foreground"
                @click="router.push('/onboarding')"
              >
                <Sparkles class="h-3.5 w-3.5 text-primary" />
                <span>Setup Guide</span>
              </Button>
              <Button
                variant="outline"
                size="sm"
                class="h-8 gap-1.5 whitespace-nowrap bg-surface px-3 text-xs text-fg-secondary hover:text-foreground"
                @click="router.push('/connections/new')"
              >
                <Database class="h-3.5 w-3.5 text-primary" />
                <span>New Connection</span>
              </Button>
              <Button
                variant="outline"
                size="sm"
                class="h-8 gap-1.5 whitespace-nowrap bg-surface px-3 text-xs text-fg-secondary hover:text-foreground"
                @click="router.push('/xmla')"
              >
                <Server class="h-3.5 w-3.5 text-primary" />
                <span>XMLA &amp; Excel</span>
              </Button>
            </div>
          </div>

          <!-- Calm Unboxed Architectural Metadata Strip -->
          <p class="flex flex-wrap items-center gap-x-2 gap-y-1 text-[11px] text-fg-tertiary">
            <span>Drop any cube <code class="font-mono">.yaml</code> on the right</span>
            <span aria-hidden="true">·</span>
            <span>Live SQL pushdown</span>
            <span aria-hidden="true">·</span>
            <span>IR-enforced RLS</span>
            <span aria-hidden="true">·</span>
            <span>Rust + Apache Arrow</span>
          </p>
        </div>

        <!-- Right Hero Column: Dashed-Border YAML Drop Zone & Capability Matrix -->
        <div class="flex flex-col lg:col-span-5">
          <div
            data-testid="landing-yaml-dropzone"
            role="region"
            aria-label="Import semantic cube YAML and supported capabilities"
            class="flex h-full flex-col justify-between gap-4 rounded-xl border-2 border-dashed p-5 transition-colors"
            :class="
              isDraggingYaml
                ? 'border-primary bg-primary-soft/40'
                : 'border-border-strong/80 bg-surface-2/50 hover:border-primary/60'
            "
            @dragover="onDropZoneDragOver"
            @dragleave="onDropZoneDragLeave"
            @drop="onDropZoneDrop"
          >
            <input
              ref="yamlFileInput"
              type="file"
              accept=".yaml,.yml"
              class="sr-only"
              aria-label="Import semantic cube YAML file"
              @change="onYamlInputChange"
            />

            <div class="space-y-4">
              <!-- Drop Header -->
              <div class="flex items-start justify-between gap-3">
                <button
                  type="button"
                  class="group flex items-start gap-3 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring rounded-md"
                  :disabled="importingYaml"
                  @click="triggerYamlFilePicker"
                >
                  <div
                    class="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-primary-soft text-primary transition-colors group-hover:bg-primary group-hover:text-primary-foreground"
                  >
                    <Upload class="h-4 w-4" />
                  </div>
                  <div class="min-w-0">
                    <p class="text-xs font-semibold text-foreground">
                      {{ importingYaml ? 'Importing cube YAML…' : 'Drop any semantic cube YAML here' }}
                    </p>
                    <p class="mt-0.5 text-[11px] text-fg-tertiary">
                      Imports into Schema Studio with L1–L4 validation — or click to browse
                    </p>
                  </div>
                </button>
              </div>

              <p
                v-if="dropFeedback"
                role="status"
                class="rounded-md border px-2.5 py-1.5 text-[11px]"
                :class="
                  dropFeedback.tone === 'ok'
                    ? 'border-success/30 bg-success/10 text-success'
                    : 'border-destructive/30 bg-destructive/10 text-destructive'
                "
              >
                {{ dropFeedback.message }}
              </p>

              <!-- Categorized Monospace Capability Blocks -->
              <div class="divide-y divide-border/70 border-t border-border/70">
                <div
                  v-for="group in CAPABILITY_GROUPS"
                  :key="group.id"
                  class="py-2.5 first:pt-3 last:pb-1"
                >
                  <p class="text-[10px] font-semibold uppercase tracking-[0.12em] text-fg-tertiary">
                    {{ group.title }}
                  </p>
                  <p class="mt-1 font-mono text-[11px] leading-relaxed text-fg-secondary">
                    <template v-for="(item, idx) in group.items" :key="item">
                      <span>{{ item }}</span>
                      <span
                        v-if="idx < group.items.length - 1"
                        aria-hidden="true"
                        class="mx-1.5 text-fg-disabled"
                      >·</span>
                    </template>
                  </p>
                </div>
              </div>
            </div>

            <div class="flex flex-wrap items-center justify-between gap-2 border-t border-border/70 pt-3 text-[11px] text-fg-tertiary">
              <span>No YAML yet? Introspect a live table or SQL view.</span>
              <button
                type="button"
                class="inline-flex items-center gap-1 whitespace-nowrap font-medium text-primary hover:underline"
                @click="router.push('/cubes/new')"
              >
                <span>Open Cube Wizard</span>
                <ArrowRight class="h-3 w-3" />
              </button>
            </div>
          </div>
        </div>
      </div>
    </section>

    <!-- 3-Column Engineering Pillars Strip -->
    <section
      aria-label="Core platform architecture"
      class="grid grid-cols-1 gap-3 md:grid-cols-3"
    >
      <article
        v-for="pillar in VALUE_PILLARS"
        :key="pillar.id"
        class="flex items-start gap-3 rounded-xl border border-border bg-surface p-4 shadow-panel"
      >
        <div
          class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-primary-soft text-primary"
          aria-hidden="true"
        >
          <component :is="pillarIcon(pillar.id)" class="h-4 w-4" />
        </div>
        <div class="min-w-0 space-y-1">
          <h3 class="text-xs font-semibold text-foreground">{{ pillar.title }}</h3>
          <p class="text-[11px] leading-relaxed text-fg-secondary">{{ pillar.description }}</p>
        </div>
      </article>
    </section>

    <!-- Single-Row Keyboard Shortcuts Bar -->
    <section
      aria-label="Keyboard shortcuts"
      class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border bg-surface px-4 py-2.5 shadow-panel"
    >
      <div class="flex flex-wrap items-center gap-x-4 gap-y-2 text-xs">
        <span class="text-[10px] font-semibold uppercase tracking-[0.14em] text-fg-tertiary">
          Shortcuts
        </span>
        <button
          v-for="shortcut in STUDIO_SHORTCUTS"
          :key="shortcut.id"
          type="button"
          class="inline-flex items-center gap-1.5 whitespace-nowrap rounded-md px-1.5 py-0.5 text-fg-secondary transition-colors hover:bg-surface-2 hover:text-foreground"
          @click="handleShortcutClick(shortcut)"
        >
          <span class="inline-flex items-center gap-0.5">
            <kbd
              v-for="k in shortcut.keys"
              :key="k"
              class="inline-flex h-5 min-w-5 items-center justify-center rounded border border-border bg-surface-2 px-1.5 font-mono text-[10px] font-medium text-foreground"
            >
              {{ k }}
            </kbd>
          </span>
          <span class="text-[11px]">{{ shortcut.label }}</span>
        </button>
      </div>

      <button
        type="button"
        class="inline-flex items-center gap-1 whitespace-nowrap text-[11px] font-medium text-primary hover:underline"
        @click="openCommandPalette"
      >
        <span>Command palette</span>
        <ArrowRight class="h-3 w-3" />
      </button>
    </section>

    <!-- Live Control Plane Dashboard (Preserves J1 selectors & real-time telemetry) -->
    <section class="overflow-hidden rounded-xl border border-border bg-surface shadow-panel">
      <div class="flex flex-wrap items-center justify-between gap-3 border-b border-border px-5 py-3">
        <div class="flex items-center gap-2.5">
          <h2 class="text-sm font-semibold tracking-tight text-foreground">Dashboard</h2>
          <span aria-hidden="true" class="text-fg-disabled">·</span>
          <span class="text-xs text-fg-tertiary tabular-nums">
            Version {{ serverInfo?.connected ? serverInfo.version : '—' }} · semantic layer control plane
          </span>
        </div>
        <Button
          variant="outline"
          size="sm"
          class="h-7 gap-1.5 whitespace-nowrap px-2.5 text-xs"
          :disabled="loading"
          @click="fetchServerInfo"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': loading }" />
          {{ loading ? 'Checking…' : 'Refresh' }}
        </Button>
      </div>

      <div class="flex flex-wrap items-center gap-4 px-5 py-3.5">
        <div
          class="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg"
          :class="serverInfo?.connected ? 'bg-success/10 text-success' : 'bg-destructive/10 text-destructive'"
        >
          <CircleCheck v-if="serverInfo?.connected" class="h-4.5 w-4.5" />
          <CircleAlert v-else class="h-4.5 w-4.5" />
        </div>
        <div class="min-w-0 flex-1">
          <div class="flex items-center gap-2">
            <p class="text-xs font-semibold text-foreground">
              {{ serverInfo?.connected ? 'Control plane online' : 'Control plane unreachable' }}
            </p>
            <span
              class="inline-flex items-center gap-1.5 text-[11px] font-medium"
              :class="serverInfo?.connected ? 'text-success' : 'text-destructive'"
            >
              <span
                class="h-1.5 w-1.5 rounded-full"
                :class="serverInfo?.connected ? 'bg-success' : 'bg-destructive'"
              />
              {{ serverInfo?.connected ? 'Online' : 'Offline' }}
            </span>
          </div>
          <p class="mt-0.5 truncate text-xs text-fg-tertiary tabular-nums">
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
        <Button
          variant="outline"
          size="sm"
          class="h-7 gap-1.5 whitespace-nowrap px-2.5 text-xs"
          @click="router.push('/query')"
        >
          <Terminal class="h-3.5 w-3.5" />
          Open console
        </Button>
      </div>

      <!-- Stat strip: exact <p>Label</p><p>Value</p> pairs pinned by e2e/journeys/dashboard.spec.ts -->
      <div class="grid grid-cols-2 divide-x divide-border border-t border-border bg-surface-2/60 sm:grid-cols-4">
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

    <!-- Guided setup checklist when warehouse or semantic cubes are missing -->
    <section v-if="needsOnboarding" class="rounded-xl border border-border bg-surface px-5 py-4 shadow-panel">
      <div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
        <div>
          <h2 class="text-xs font-semibold text-foreground">Getting started checklist</h2>
          <p class="text-[11px] text-fg-tertiary">
            Connect a warehouse and generate your first semantic cube in minutes — no YAML required.
          </p>
        </div>
        <Button size="sm" class="h-7 gap-1.5 whitespace-nowrap px-2.5 text-xs" @click="router.push('/onboarding')">
          <Sparkles class="h-3.5 w-3.5" />
          Open Setup Guide
        </Button>
      </div>
      <div class="mt-3 grid gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
        <button
          v-for="(step, idx) in onboardingSummary.steps"
          :key="step.id"
          type="button"
          class="flex items-start gap-2.5 rounded-lg border border-border bg-surface-2/50 p-3 text-left transition-colors hover:border-border-strong hover:bg-surface-2"
          @click="router.push(step.route)"
        >
          <CheckCircle2 v-if="step.status === 'done'" class="mt-0.5 h-4 w-4 shrink-0 text-success" />
          <span
            v-else
            class="mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-full border border-border text-[10px] font-semibold text-fg-secondary tabular-nums"
          >
            {{ idx + 1 }}
          </span>
          <div class="min-w-0 flex-1">
            <div class="truncate text-xs font-medium text-foreground">{{ step.title }}</div>
            <div class="mt-0.5 line-clamp-2 text-[11px] text-fg-tertiary">{{ step.description }}</div>
          </div>
        </button>
      </div>
    </section>

    <!-- Collapsible Recent Queries Feed -->
    <section class="flex flex-1 flex-col rounded-xl border border-border bg-surface shadow-panel">
      <div class="flex items-center justify-between border-b border-border px-4 py-2.5">
        <div class="flex items-center gap-2">
          <h2 class="text-xs font-semibold text-foreground">Recent queries</h2>
          <span class="font-mono text-[11px] text-fg-tertiary tabular-nums">
            {{ recentQueries.length }}
          </span>
          <span
            v-if="auditSummary"
            class="text-[11px] text-fg-tertiary tabular-nums"
          >
            · {{ auditSummary.successfulQueries }} ok · {{ auditSummary.failedQueries }} failed
            <template v-if="auditSummary.avgQueryDurationMs !== null">
              · avg {{ auditSummary.avgQueryDurationMs }} ms
            </template>
          </span>
        </div>
        <div class="flex items-center gap-3">
          <button
            type="button"
            class="inline-flex items-center gap-1 whitespace-nowrap text-[11px] text-fg-tertiary transition-colors hover:text-foreground"
            @click="showRecentQueries = !showRecentQueries"
          >
            <span>{{ showRecentQueries ? 'Collapse' : 'Show all' }}</span>
            <ChevronUp v-if="showRecentQueries" class="h-3.5 w-3.5" />
            <ChevronDown v-else class="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            class="inline-flex items-center gap-1 whitespace-nowrap text-[11px] text-fg-tertiary transition-colors hover:text-foreground"
            @click="router.push(serverInfo?.connected ? { path: '/logs', query: { tab: 'queries' } } : '/query')"
          >
            <span>View all</span>
            <ArrowUpRight class="h-3 w-3" />
          </button>
        </div>
      </div>

      <template v-if="showRecentQueries">
        <div v-if="recentQueries.length > 0" class="divide-y divide-border">
          <div
            v-for="q in recentQueries"
            :key="q.id"
            class="flex items-center justify-between gap-3 px-4 py-2.5 text-xs hover:bg-surface-2/60"
          >
            <div class="min-w-0 flex-1">
              <div class="flex flex-wrap items-center gap-2">
                <span class="font-medium capitalize" :class="statusTone(q.status)">
                  {{ queryStatusLabel(q.status) }}
                </span>
                <span aria-hidden="true" class="text-fg-disabled">·</span>
                <span class="font-medium text-fg-secondary">
                  {{ q.cube }}
                </span>
                <span aria-hidden="true" class="text-fg-disabled">·</span>
                <span class="font-mono text-[10px] text-fg-tertiary tabular-nums">
                  {{ q.durationMs == null ? '—' : `${q.durationMs} ms` }}
                  <template v-if="q.rowCount !== null"> · {{ q.rowCount }} rows</template>
                </span>
                <span class="hidden font-mono text-[10px] text-fg-disabled sm:inline tabular-nums">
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
                class="inline-flex items-center gap-1 whitespace-nowrap rounded border border-border px-2 py-1 text-[10px] font-medium text-fg-secondary transition-colors hover:bg-surface-2 hover:text-foreground"
                @click="openQueryInConsole(q.mdx, q.cube)"
              >
                <Terminal class="h-3 w-3" />
                Run
              </button>
              <button
                v-if="q.requestId"
                type="button"
                class="inline-flex items-center gap-1 whitespace-nowrap rounded border border-border px-2 py-1 text-[10px] font-medium text-fg-secondary transition-colors hover:bg-surface-2 hover:text-foreground"
                @click="router.push(buildLogCorrelationRoute(q.requestId, { tab: 'app', source: 'server' }))"
              >
                <ExternalLink class="h-3 w-3" />
                Logs
              </button>
            </div>
          </div>
        </div>

        <div v-else class="flex flex-1 flex-col items-center justify-center gap-2 px-4 py-8 text-center">
          <div class="flex h-9 w-9 items-center justify-center rounded-full border border-border bg-surface-2 text-fg-tertiary">
            <Activity class="h-4 w-4" />
          </div>
          <p class="text-xs font-medium text-foreground">No queries executed yet</p>
          <p class="max-w-sm text-[11px] text-fg-tertiary">
            Run an MDX statement or explore a cube in Visual Pivot and its history will appear here.
          </p>
        </div>
      </template>
    </section>
  </div>
</template>
