<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch, type Component } from 'vue'
import { useRoute } from 'vue-router'
import {
  Bug, RefreshCw, Copy, Check, ChevronLeft, ChevronRight, FolderOpen,
  XCircle, AlertTriangle, Info, RotateCcw, AlertCircle, Trash2, Database,
  Server, Radio, Activity, ShieldAlert, Ban, ExternalLink, Download,
} from '@lucide/vue'
import { invoke } from '@/lib/tauri'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Input from '@/components/ui/input.vue'
import { useLogStore, LIVE_INTERVAL_MS, type LogEntry } from '@/stores/logs'
import { useQueryLogStore } from '@/stores/queryLog'
import { QUERY_STATUS_OPTIONS, queryStatusLabel, type QueryStatusName } from '@/lib/queryLog'
import {
  EVENT_STATUS_OPTIONS,
  EVENT_TYPE_OPTIONS,
  eventStatusLabel,
  eventTypeLabel,
  parseLogRouteQuery,
  type EventStatusName,
} from '@/lib/auditManager'
import {
  clientEventDispatcher,
  filterClientEvents,
  type ClientEventRecord,
} from '@/lib/eventDispatcher'
import { useToast } from '@/composables/useToast'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'

const route = useRoute()
const store = useLogStore()
const queryStore = useQueryLogStore()
const toast = useToast()
const expanded = ref<Set<string>>(new Set())
const expandedQueries = ref<Set<string>>(new Set())
const expandedEvents = ref<Set<string>>(new Set())
const copied = ref<string | null>(null)
const dirInput = ref('')
const savingDir = ref(false)
const exporting = ref(false)
const clientEvents = ref<ClientEventRecord[]>(clientEventDispatcher.recent(50))
let unsubClientEvents: (() => void) | null = null

/** Which view of the Centralized Log & Audit Manager is showing. */
const tab = ref<'app' | 'queries' | 'events'>('app')

/** Nothing is deleted until the dialog's confirm button is pressed. */
const purgeOpen = ref(false)
const purgeChoice = ref<'30' | '90' | 'all'>('30')
const purgeTarget = ref<'queries' | 'events'>('queries')

const LEVELS = [
  { value: 'problems', label: 'Errors + warnings' },
  { value: 'error', label: 'Errors only' },
  { value: 'warn', label: 'Warnings only' },
  { value: 'all', label: 'All levels' },
  { value: 'info', label: 'Info' },
  { value: 'debug', label: 'Debug' },
]

/** Capability gates from `/server/info`. */
const eventsAvailable = computed(() =>
  Boolean(store.serverCapabilities?.includes('logs.events')),
)
const activeQueriesAvailable = computed(() =>
  Boolean(store.serverCapabilities?.includes('queries.manage')),
)

/**
 * Where the lines come from (SPEC §5.1). `This machine` is always present; the
 * server entry appears only when that server advertises `logs.app`, and the
 * note below explains its absence instead of hiding the reason (§5.5).
 */
const sourceOptions = computed(() => {
  const options: { value: 'local' | 'server'; label: string; icon: Component }[] = [
    { value: 'local', label: 'This machine', icon: Bug },
  ]
  if (store.serverSourceAvailable) {
    options.push({ value: 'server', label: store.serverLabel, icon: Server })
  }
  return options
})

const showSourceNote = computed(
  () => !store.serverSourceAvailable && store.serverCapabilities !== null,
)

/** Where the file list came from, shown under the header for a remote source. */
const locationLine = computed(() => {
  if (store.source === 'server') {
    const dir = store.listing?.dir ?? ''
    const file = store.page?.file ?? store.selectedFile
    return [store.serverLabel, dir, file].filter(Boolean).join(' · ')
  }
  return `${store.page?.logDir ?? ''} · ${store.page?.files?.join(', ') || 'no log file yet'}`
})

const entries = computed(() => store.page?.entries ?? [])
/** Live is a poll, not a socket (SPEC §5.7); the title says how often. */
const LIVE_SECONDS = LIVE_INTERVAL_MS / 1000
/** An empty remote list means the server has not written a line yet. */
const emptyText = computed(() => {
  if (store.source === 'server' && !(store.listing?.files.length ?? 0)) {
    return 'The server has not written a log file yet.'
  }
  return 'No entries match the current filter.'
})
const sizeLabel = (bytes: number) => {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`
  return `${bytes} B`
}
const totalPages = computed(() => {
  const p = store.page
  if (!p || p.pageSize <= 0) return 1
  return Math.max(1, Math.ceil(p.total / p.pageSize))
})

const queryEntries = computed(() => queryStore.page?.entries ?? [])
const queryTotal = computed(() => queryStore.page?.total ?? 0)
const queryTotalPages = computed(() => {
  const p = queryStore.page
  if (!p || p.pageSize <= 0) return 1
  return Math.max(1, Math.ceil(p.total / p.pageSize))
})

const eventEntries = computed(() => queryStore.eventsPage?.entries ?? [])
const eventTotal = computed(() => queryStore.eventsPage?.total ?? 0)
const eventTotalPages = computed(() => {
  const p = queryStore.eventsPage
  if (!p || p.pageSize <= 0) return 1
  return Math.max(1, Math.ceil(p.total / p.pageSize))
})
const filteredClientEvents = computed(() =>
  filterClientEvents(clientEvents.value, {
    search: queryStore.eventsSearch,
    eventType: queryStore.eventsType,
  }),
)

const iconFor = (level: string) => {
  if (level === 'error') return XCircle
  if (level === 'warn' || level === 'warning') return AlertTriangle
  return Info
}
const colorFor = (level: string) => {
  if (level === 'error') return 'text-destructive'
  if (level === 'warn' || level === 'warning') return 'text-warning'
  return 'text-muted-foreground'
}
const statusClass = (status: string) => {
  if (status === 'success' || status === 'ok') return 'text-success'
  if (status === 'error') return 'text-destructive'
  if (status === 'governor_rejected' || status === 'warn' || status === 'cancelled') {
    return 'text-warning'
  }
  return 'text-muted-foreground'
}
const timeOf = (ts: string) => (ts ? ts.replace('T', ' ').replace('Z', '') : '')
const firstLine = (text: string) => text.split('\n')[0] ?? ''

const toggle = (id: string) => {
  const next = new Set(expanded.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  expanded.value = next
}

const toggleQuery = (id: string) => {
  const next = new Set(expandedQueries.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  expandedQueries.value = next
}

const toggleEvent = (id: string) => {
  const next = new Set(expandedEvents.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  expandedEvents.value = next
}

const copyEntry = async (entry: LogEntry) => {
  await navigator.clipboard.writeText(entry.raw)
  copied.value = entry.id
  setTimeout(() => (copied.value = null), 1500)
  toast.success('Log entry copied')
}

const saveDir = async () => {
  savingDir.value = true
  try {
    const dir = await store.setLogDir(dirInput.value)
    toast.success(`Logs now written to ${dir}`)
  } catch (e: any) {
    toast.error(String(e?.message ?? e))
  } finally {
    savingDir.value = false
  }
}

const selectTab = (next: 'app' | 'queries' | 'events') => {
  tab.value = next
  // Live belongs to the log table; the query/event logs are read on demand.
  if (next !== 'app') store.stopLive()
  if (next === 'queries') {
    if (!queryStore.page && !queryStore.loading) void queryStore.load(0)
    if (activeQueriesAvailable.value && !queryStore.activeLoading) {
      void queryStore.loadActiveQueries().catch(() => {})
    }
  } else if (next === 'events' && eventsAvailable.value) {
    if (!queryStore.eventsPage && !queryStore.eventsLoading) void queryStore.loadEvents(0)
  }
  syncBreadcrumbs()
}

/** Switch between this machine's log and the server's (SPEC §5.4). */
const selectSource = (next: 'local' | 'server') => {
  void store.setSource(next)
  syncBreadcrumbs()
}

/** Correlate a `request_id` from Queries/Events directly into Server App Logs. */
const inspectRequestInServerLogs = async (requestId: string) => {
  tab.value = 'app'
  store.search = requestId
  if (store.level === 'problems') {
    store.level = 'all'
  }
  if (store.serverSourceAvailable) {
    if (store.source !== 'server') {
      await store.setSource('server')
    } else {
      await store.load(0)
    }
  } else {
    await store.load(0)
  }
  syncBreadcrumbs()
}

const handleCancelQuery = async (requestId: string) => {
  try {
    await queryStore.cancelRunningQuery(requestId)
    toast.success(`Cancellation requested for ${requestId.slice(0, 8)}`)
  } catch (e: any) {
    toast.error(String(e?.message ?? e))
  }
}

const refresh = () => {
  if (tab.value === 'app') return store.retry()
  if (tab.value === 'events') return queryStore.loadEvents(queryStore.eventsCurrentPage)
  if (activeQueriesAvailable.value) void queryStore.loadActiveQueries().catch(() => {})
  return queryStore.load(queryStore.currentPage)
}

const triggerTextDownload = (filename: string, contentType: string, content: string) => {
  const blob = new Blob([content], { type: contentType || 'text/plain;charset=utf-8' })
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a')
  link.href = url
  link.download = filename
  document.body.appendChild(link)
  link.click()
  document.body.removeChild(link)
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}

const exportAudit = async (kind: 'queries' | 'events', format: 'csv' | 'jsonl') => {
  exporting.value = true
  try {
    const res =
      kind === 'queries'
        ? await invoke<{ filename: string; contentType: string; content: string }>(
            'export_query_logs',
            {
              filter: {
                search: queryStore.search,
                status: queryStore.status,
              },
              options: { format, limit: 2000 },
            },
          )
        : await invoke<{ filename: string; contentType: string; content: string }>(
            'export_system_events',
            {
              filter: {
                search: queryStore.eventsSearch,
                eventType: queryStore.eventsType,
                status: queryStore.eventsStatus,
              },
              options: { format, limit: 2000 },
            },
          )
    triggerTextDownload(res.filename, res.contentType, res.content)
    toast.success(`Exported ${res.filename}`)
  } catch (e: any) {
    toast.error(`Export failed: ${String(e?.message ?? e)}`)
  } finally {
    exporting.value = false
  }
}

const openPurge = (target: 'queries' | 'events') => {
  if (target === 'queries' && queryTotal.value === 0) return
  if (target === 'events' && eventTotal.value === 0) return
  purgeTarget.value = target
  purgeOpen.value = true
}

const confirmPurge = async () => {
  try {
    const scope =
      purgeChoice.value === 'all'
        ? { all: true }
        : { olderThanDays: Number(purgeChoice.value) }
    if (purgeTarget.value === 'events') {
      const deleted = await queryStore.purgeEvents(scope)
      purgeOpen.value = false
      toast.success(`Deleted ${deleted} events`)
    } else {
      const deleted = await queryStore.purge(scope)
      purgeOpen.value = false
      toast.success(`Deleted ${deleted} queries`)
    }
  } catch (e: any) {
    // The dialog stays open on failure: the server refused for a reason the
    // user may be able to fix (credentials, an unreachable server).
    toast.error(String(e?.message ?? e))
  }
}

const applyRouteCorrelation = async () => {
  const parsed = parseLogRouteQuery(route.query as Record<string, unknown>)
  if (!parsed.tab && !parsed.source && !parsed.search) return false

  if (parsed.tab === 'queries') {
    if (parsed.search) queryStore.search = parsed.search
    tab.value = 'queries'
    await queryStore.load(0)
    syncBreadcrumbs()
    return true
  }
  if (parsed.tab === 'events' && eventsAvailable.value) {
    if (parsed.search) queryStore.eventsSearch = parsed.search
    tab.value = 'events'
    await queryStore.loadEvents(0)
    syncBreadcrumbs()
    return true
  }
  if (parsed.search) {
    store.search = parsed.search
    store.level = 'all'
  }
  if (parsed.source === 'server' && store.serverSourceAvailable) {
    tab.value = 'app'
    await store.setSource('server')
    syncBreadcrumbs()
    return true
  }
  if (parsed.search) {
    await store.load(0)
    syncBreadcrumbs()
    return true
  }
  return false
}

onMounted(async () => {
  unsubClientEvents = clientEventDispatcher.subscribe(() => {
    clientEvents.value = clientEventDispatcher.recent(50)
  })
  // Local first: the page's own log must render even when the server is down.
  await store.load(0)
  try {
    const s = await store.loadSettings()
    dirInput.value = s?.dir ?? ''
  } catch (e: any) {
    // A settings read must not take the whole page down with it.
    toast.error(String(e?.message ?? e))
  }
  // Whether the server offers `logs.app` / `logs.events` is a capability question,
  // answered in the background (§5.5); the local table never waits on it.
  void store.loadServerInfo().then(async () => {
    await applyRouteCorrelation()
    syncBreadcrumbs()
  })
  syncBreadcrumbs()
})

onUnmounted(() => {
  store.stopLive()
  unsubClientEvents?.()
  unsubClientEvents = null
})

const { setBreadcrumbs } = useBreadcrumbs()

function syncBreadcrumbs() {
  if (tab.value === 'queries') {
    const total = queryStore.page?.total ?? 0
    const size = queryStore.page?.pageSize ?? queryStore.pageSize
    const pages = Math.max(1, Math.ceil(total / size))
    setBreadcrumbs([
      { label: 'Errors & Logs', to: '/logs' },
      { label: 'Queries' },
      { label: `Page ${queryStore.currentPage + 1} of ${pages}` },
    ])
    return
  }
  if (tab.value === 'events') {
    const total = queryStore.eventsPage?.total ?? 0
    const size = queryStore.eventsPage?.pageSize ?? queryStore.eventsPageSize
    const pages = Math.max(1, Math.ceil(total / size))
    setBreadcrumbs([
      { label: 'Errors & Logs', to: '/logs' },
      { label: 'System events' },
      { label: `Page ${queryStore.eventsCurrentPage + 1} of ${pages}` },
    ])
    return
  }
  const level = LEVELS.find((l) => l.value === store.level)?.label ?? store.level
  const total = store.page?.total ?? 0
  const size = store.page?.pageSize ?? store.pageSize ?? 50
  const pages = Math.max(1, Math.ceil(total / size))
  // The source is in the trail as well as the selector: a screenshot of the
  // header must say which machine these lines came from (§5.1).
  const source = store.source === 'server' ? store.serverLabel : 'This machine'
  setBreadcrumbs([
    { label: 'Errors & Logs', to: '/logs' },
    { label: `App log · ${source}` },
    { label: level },
    { label: `Page ${store.currentPage + 1} of ${pages}` },
  ])
}

watch(
  () => [
    tab.value,
    store.source,
    store.serverLabel,
    store.level,
    store.currentPage,
    store.page?.total,
    store.search,
    queryStore.currentPage,
    queryStore.page?.total,
    queryStore.eventsCurrentPage,
    queryStore.eventsPage?.total,
  ] as const,
  syncBreadcrumbs,
)
</script>

<template>
  <div class="space-y-4">
    <div class="flex items-center justify-between gap-4 flex-wrap">
      <div>
        <h1 class="flex items-center gap-2 text-lg font-semibold tracking-tight">
          <Bug class="h-5 w-5" /> Errors &amp; Logs
        </h1>
        <p v-if="tab === 'app'" class="text-sm text-muted-foreground">
          {{ locationLine }}
        </p>
        <p v-else-if="tab === 'events'" class="text-sm text-muted-foreground">
          Schema reloads, validation alerts, cancellations, and cache invalidations · newest first
        </p>
        <p v-else class="text-sm text-muted-foreground">
          Recorded by rolap-server on every XMLA execute · newest first
        </p>
      </div>
      <div class="flex items-center gap-2">
        <span v-if="tab === 'app'" class="text-xs text-muted-foreground">
          <template v-if="store.source === 'local'">
            {{ store.errorCount }} errors · {{ (store.page?.warnCount ?? 0) }} warnings
          </template>
          <!-- The server totals only matching lines, not per-level counts. -->
          <template v-else>{{ store.page?.total ?? 0 }} matching lines</template>
        </span>
        <span v-else-if="tab === 'events'" class="text-xs text-muted-foreground">
          {{ eventTotal }} system events
        </span>
        <span v-else class="text-xs text-muted-foreground">
          {{ queryTotal }} queries recorded
        </span>
        <Button
          v-if="tab === 'app'"
          variant="outline"
          size="sm"
          class="h-8 px-2 text-xs"
          :class="store.liveActive ? 'border-success/60 text-success' : ''"
          :aria-pressed="store.liveActive"
          :title="store.liveActive ? 'Stop refreshing automatically' : `Refresh every ${LIVE_SECONDS}s while this page is visible`"
          @click="store.toggleLive()"
        >
          <Radio class="mr-1 h-3.5 w-3.5" :class="{ 'animate-pulse': store.liveActive }" />
          Live
        </Button>
        <Button variant="outline" size="sm" class="h-8 px-2 text-xs" @click="refresh">
          <RefreshCw
            class="mr-1 h-3.5 w-3.5"
            :class="{
              'animate-spin':
                tab === 'app'
                  ? store.loading
                  : tab === 'events'
                    ? queryStore.eventsLoading
                    : queryStore.loading,
            }"
          /> Refresh
        </Button>
      </div>
    </div>

    <div
      class="inline-flex items-center gap-0.5 rounded-md border bg-muted/30 p-0.5"
      role="tablist"
      aria-label="Log view"
    >
      <button
        role="tab"
        :aria-selected="tab === 'app'"
        class="inline-flex items-center gap-1.5 rounded px-2.5 py-1 text-xs font-medium transition-colors"
        :class="tab === 'app' ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
        @click="selectTab('app')"
      >
        <Bug class="h-3.5 w-3.5" /> App log
      </button>
      <button
        role="tab"
        :aria-selected="tab === 'queries'"
        class="inline-flex items-center gap-1.5 rounded px-2.5 py-1 text-xs font-medium transition-colors"
        :class="tab === 'queries' ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
        @click="selectTab('queries')"
      >
        <Database class="h-3.5 w-3.5" /> Queries
      </button>
      <button
        v-if="eventsAvailable"
        role="tab"
        :aria-selected="tab === 'events'"
        class="inline-flex items-center gap-1.5 rounded px-2.5 py-1 text-xs font-medium transition-colors"
        :class="tab === 'events' ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
        @click="selectTab('events')"
      >
        <ShieldAlert class="h-3.5 w-3.5" /> System events
      </button>
    </div>

    <template v-if="tab === 'app'">
      <div class="flex items-center gap-3 flex-wrap">
        <div
          class="inline-flex items-center gap-0.5 rounded-md border bg-muted/30 p-0.5"
          role="group"
          aria-label="Log source"
        >
          <button
            v-for="option in sourceOptions"
            :key="option.value"
            type="button"
            :aria-pressed="store.source === option.value"
            class="inline-flex items-center gap-1.5 rounded px-2.5 py-1 text-xs font-medium transition-colors"
            :class="store.source === option.value ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
            @click="selectSource(option.value)"
          >
            <component :is="option.icon" class="h-3.5 w-3.5" /> {{ option.label }}
          </button>
        </div>
        <p v-if="showSourceNote" class="text-xs text-muted-foreground">
          {{ store.serverUnavailableReason }} — showing this machine's log only.
        </p>
        <p
          v-else-if="store.source === 'server' && store.serverInfoError"
          class="text-xs text-muted-foreground"
          :title="store.serverInfoError"
        >
          Server details could not be read; the log request below is the real test.
        </p>
      </div>

      <Card class="p-3">
        <div class="flex items-end gap-3 flex-wrap">
          <div>
            <label class="text-xs font-medium mb-1 block" for="level-filter">Level</label>
            <select
              id="level-filter"
              :value="store.level"
              class="h-8 rounded border bg-background px-2 text-xs"
              @change="store.setLevel(($event.target as HTMLSelectElement).value)"
            >
              <option v-for="l in LEVELS" :key="l.value" :value="l.value">{{ l.label }}</option>
            </select>
          </div>
          <div class="flex-1 min-w-[14rem]">
            <label class="text-xs font-medium mb-1 block">Filter</label>
            <Input
              :model-value="store.search"
              class="h-8 text-xs"
              placeholder="message, module or field"
              @update:model-value="store.setSearch(String($event ?? ''))"
            />
          </div>
          <!-- Remote: which file on the server, newest first (SPEC §5.2). -->
          <div v-if="store.source === 'server'" class="min-w-[18rem]">
            <label class="text-xs font-medium mb-1 block" for="server-file">File</label>
            <select
              id="server-file"
              :value="store.selectedFile"
              class="h-8 w-full rounded border bg-background px-2 text-xs font-mono"
              @change="store.setServerFile(($event.target as HTMLSelectElement).value)"
            >
              <option v-for="f in store.listing?.files ?? []" :key="f.name" :value="f.name">
                {{ f.name }} ({{ sizeLabel(f.size) }})
              </option>
              <option v-if="!(store.listing?.files ?? []).length" value="">no log files yet</option>
            </select>
            <p class="mt-1 text-[10px] text-muted-foreground font-mono">{{ store.listing?.dir }}</p>
          </div>
          <div v-else class="min-w-[20rem]">
            <label class="text-xs font-medium mb-1 block">Log folder</label>
            <div class="flex items-center gap-1">
              <Input v-model="dirInput" class="h-8 text-xs font-mono" placeholder="<project>\logs" />
              <Button
                variant="outline"
                size="icon"
                class="h-8 w-8"
                title="Use the project folder (logs/)"
                @click="dirInput = store.settings?.projectLogDir ?? store.settings?.configuredDir ?? ''"
              >
                <FolderOpen class="h-3.5 w-3.5" />
              </Button>
              <Button
                variant="outline"
                size="icon"
                class="h-8 w-8"
                :title="`Use the ${store.settings?.tempDirSource ?? '%TEMP%'} fallback`"
                @click="dirInput = store.settings?.tempDir ?? ''"
              >
                <RotateCcw class="h-3.5 w-3.5" />
              </Button>
              <Button size="sm" class="h-8 px-2 text-xs" :disabled="savingDir" @click="saveDir">
                Save
              </Button>
            </div>
            <p v-if="store.settings?.projectRoot" class="mt-1 text-[10px] text-muted-foreground">
              Project folder: {{ store.settings.projectRoot }} · logs default to
              <span class="font-mono">{{ store.settings.projectLogDir }}</span>
            </p>
            <p v-else class="mt-1 text-[10px] text-muted-foreground">
              No project folder set — falling back to
              <span class="font-mono">{{ store.settings?.tempDirSource }} → {{ store.settings?.tempDir }}</span>
            </p>
          </div>
        </div>
      </Card>

      <Card>
        <div
          v-if="store.loadError"
          class="flex items-start gap-2 border-b border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
        >
          <AlertCircle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span class="flex-1">Could not read the log: {{ store.loadError }}</span>
          <Button
            variant="outline"
            size="sm"
            class="h-7 px-2 text-[11px]"
            :disabled="store.loading"
            @click="store.retry()"
          >
            Retry
          </Button>
        </div>
        <div
          v-if="store.page?.truncated && !store.loadError"
          class="flex items-start gap-2 border-b border-warning/40 bg-warning/10 px-3 py-2 text-[11px] text-warning"
        >
          <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span>
            Only the newest part of {{ store.page?.file }} was scanned — narrow the filter
            (level or search) to reach older lines.
          </span>
        </div>
        <table class="w-full text-xs">
          <thead class="bg-muted/40">
            <tr class="text-left">
              <th v-if="store.source === 'server'" class="w-[8.5rem] px-2 py-2 font-medium">Source</th>
              <th class="w-[11rem] px-3 py-2 font-medium">Timestamp</th>
              <th class="w-[5rem] px-2 py-2 font-medium">Level</th>
              <th class="w-[11rem] px-2 py-2 font-medium">Module</th>
              <th class="px-2 py-2 font-medium">Message</th>
              <th class="w-10 px-2 py-2"></th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="e in entries"
              :key="e.id"
              class="border-t align-top hover:bg-accent/40 cursor-pointer"
              @click="toggle(e.id)"
            >
              <td v-if="store.source === 'server'" class="px-2 py-2">
                <span
                  class="inline-flex items-center gap-1 rounded bg-muted px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground"
                  :title="store.listing?.dir"
                >
                  <Server class="h-3 w-3 shrink-0" />
                  <span class="truncate max-w-[6rem]">{{ store.serverLabel }}</span>
                </span>
              </td>
              <td class="px-3 py-2 font-mono text-[11px] text-muted-foreground whitespace-nowrap">
                {{ timeOf(e.timestamp) }}
              </td>
              <td class="px-2 py-2">
                <span class="inline-flex items-center gap-1 uppercase" :class="colorFor(e.level)">
                  <component :is="iconFor(e.level)" class="h-3 w-3" />
                  {{ e.level }}
                </span>
              </td>
              <td class="px-2 py-2 font-mono text-[11px] text-muted-foreground truncate" :title="e.target">
                {{ e.target }}
              </td>
              <td class="px-2 py-2">
                <div>{{ e.message }}</div>
                <pre
                  v-if="expanded.has(e.id)"
                  class="mt-2 max-h-72 overflow-auto rounded bg-muted/60 p-2 font-mono text-[10px] leading-relaxed"
                >{{ e.raw }}</pre>
                <div v-else-if="e.extra" class="text-[10px] text-muted-foreground">{{ e.extra }}</div>
              </td>
              <td class="px-2 py-2">
                <Button
                  variant="ghost"
                  size="icon"
                  class="h-7 w-7"
                  :title="copied === e.id ? 'Copied' : 'Copy raw JSON'"
                  @click.stop="copyEntry(e)"
                >
                  <Check v-if="copied === e.id" class="h-3.5 w-3.5 text-success" />
                  <Copy v-else class="h-3.5 w-3.5" />
                </Button>
              </td>
            </tr>
            <tr v-if="!entries.length && !store.loadError">
              <td :colspan="store.source === 'server' ? 6 : 5" class="px-3 py-12 text-center text-muted-foreground">
                {{ emptyText }}
              </td>
            </tr>
          </tbody>
        </table>

        <div class="flex items-center justify-between border-t px-3 py-2 text-xs text-muted-foreground">
          <span>
            Page {{ (store.page?.page ?? 0) + 1 }} of {{ totalPages }} · {{ store.page?.total ?? 0 }} entries
          </span>
          <div class="flex items-center gap-1">
            <Button
              variant="outline"
              size="icon"
              class="h-8 w-8"
              :disabled="!store.page?.hasPrev || store.loading"
              title="Previous page"
              @click="store.prev()"
            >
              <ChevronLeft class="h-4 w-4" />
            </Button>
            <Button
              variant="outline"
              size="icon"
              class="h-8 w-8"
              :disabled="!store.page?.hasNext || store.loading"
              title="Next page"
              @click="store.next()"
            >
              <ChevronRight class="h-4 w-4" />
            </Button>
          </div>
        </div>
      </Card>
    </template>

    <template v-else-if="tab === 'queries'">
      <!-- Active in-flight queries bar (when server advertises queries.manage) -->
      <Card v-if="activeQueriesAvailable && queryStore.activeQueries.length > 0" class="border-warning/40 bg-warning/5 p-3">
        <div class="flex items-center justify-between gap-2 mb-2">
          <div class="flex items-center gap-1.5 text-xs font-semibold text-warning">
            <Activity class="h-3.5 w-3.5 animate-pulse" />
            Active running queries ({{ queryStore.activeQueries.length }})
          </div>
        </div>
        <div class="space-y-1.5">
          <div
            v-for="aq in queryStore.activeQueries"
            :key="aq.requestId"
            class="flex items-center justify-between gap-3 rounded border bg-background px-2.5 py-1.5 text-xs"
          >
            <div class="min-w-0 flex-1">
              <span class="font-medium">{{ aq.cube }}</span>
              <span class="ml-2 font-mono text-[10px] text-muted-foreground">{{ aq.requestId }}</span>
              <span class="ml-2 text-[10px] text-muted-foreground tabular-nums">{{ aq.elapsedMs }} ms</span>
            </div>
            <Button
              variant="destructive"
              size="sm"
              class="h-7 px-2 text-[11px]"
              :disabled="queryStore.cancellingId === aq.requestId"
              @click="handleCancelQuery(aq.requestId)"
            >
              <Ban class="mr-1 h-3 w-3" /> Cancel
            </Button>
          </div>
        </div>
      </Card>

      <Card class="p-3">
        <div class="flex items-end gap-3 flex-wrap">
          <div class="flex-1 min-w-[16rem]">
            <label class="text-xs font-medium mb-1 block" for="query-search">Search queries</label>
            <Input
              id="query-search"
              :model-value="queryStore.search"
              class="h-8 text-xs"
              placeholder="MDX, generated SQL, cube or error"
              @update:model-value="queryStore.setSearch(String($event ?? ''))"
            />
          </div>
          <div>
            <label class="text-xs font-medium mb-1 block" for="query-status">Status</label>
            <select
              id="query-status"
              :value="queryStore.status"
              class="h-8 rounded border bg-background px-2 text-xs"
              @change="queryStore.setStatus(($event.target as HTMLSelectElement).value as '' | QueryStatusName)"
            >
              <option v-for="option in QUERY_STATUS_OPTIONS" :key="option.value" :value="option.value">
                {{ option.label }}
              </option>
            </select>
          </div>
          <div class="ml-auto flex items-center gap-2">
            <Button
              variant="outline"
              size="sm"
              class="h-8 px-2 text-xs whitespace-nowrap"
              data-testid="logs-export-queries-csv"
              :disabled="queryTotal === 0 || exporting"
              @click="exportAudit('queries', 'csv')"
            >
              <Download class="mr-1 h-3.5 w-3.5" /> CSV
            </Button>
            <Button
              variant="outline"
              size="sm"
              class="h-8 px-2 text-xs whitespace-nowrap"
              data-testid="logs-export-queries-jsonl"
              :disabled="queryTotal === 0 || exporting"
              @click="exportAudit('queries', 'jsonl')"
            >
              <Download class="mr-1 h-3.5 w-3.5" /> JSONL
            </Button>
            <Button
              variant="destructive"
              size="sm"
              class="h-8 px-2 text-xs whitespace-nowrap"
              :disabled="queryTotal === 0 || queryStore.purging"
              title="Purge queries"
              @click="openPurge('queries')"
            >
              <Trash2 class="mr-1 h-3.5 w-3.5" /> Purge queries
            </Button>
          </div>
        </div>
      </Card>

      <Card>
        <div
          v-if="queryStore.loadError"
          class="flex items-start gap-2 border-b border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
        >
          <AlertCircle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span>Could not load query history: {{ queryStore.loadError }}</span>
        </div>
        <table class="w-full text-xs">
          <thead class="bg-muted/40">
            <tr class="text-left">
              <th class="w-[11rem] px-3 py-2 font-medium">Started</th>
              <th class="w-[8rem] px-2 py-2 font-medium">Status</th>
              <th class="w-[6rem] px-2 py-2 font-medium">Duration</th>
              <th class="w-[5rem] px-2 py-2 font-medium">Rows</th>
              <th class="w-[10rem] px-2 py-2 font-medium">Cube</th>
              <th class="px-2 py-2 font-medium">MDX</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="q in queryEntries"
              :key="q.requestId"
              class="border-t align-top hover:bg-accent/40 cursor-pointer"
              @click="toggleQuery(q.requestId)"
            >
              <td class="px-3 py-2 font-mono text-[11px] text-muted-foreground whitespace-nowrap">
                {{ timeOf(q.startedAt) }}
              </td>
              <td class="px-2 py-2">
                <span class="inline-flex items-center gap-1" :class="statusClass(q.status)">
                  {{ queryStatusLabel(q.status) }}
                </span>
              </td>
              <td class="px-2 py-2 font-mono text-[11px] text-muted-foreground">
                {{ q.durationMs == null ? '—' : `${q.durationMs} ms` }}
              </td>
              <td class="px-2 py-2 font-mono text-[11px] text-muted-foreground">
                {{ q.rowCount ?? '—' }}
              </td>
              <td class="px-2 py-2 truncate" :title="q.cube">{{ q.cube }}</td>
              <td class="px-2 py-2">
                <div class="truncate font-mono text-[11px]" :title="q.mdxText">{{ firstLine(q.mdxText) }}</div>
                <div v-if="expandedQueries.has(q.requestId)" class="mt-2 space-y-2">
                  <div>
                    <div class="text-[10px] uppercase tracking-wide text-muted-foreground">MDX</div>
                    <pre class="mt-1 max-h-56 overflow-auto rounded bg-muted/60 p-2 font-mono text-[10px] leading-relaxed whitespace-pre-wrap">{{ q.mdxText }}</pre>
                  </div>
                  <div>
                    <div class="text-[10px] uppercase tracking-wide text-muted-foreground">Generated SQL</div>
                    <pre
                      v-if="q.compiledSql"
                      class="mt-1 max-h-56 overflow-auto rounded bg-muted/60 p-2 font-mono text-[10px] leading-relaxed whitespace-pre-wrap"
                    >{{ q.compiledSql }}</pre>
                    <p v-else class="mt-1 text-[11px] italic text-muted-foreground">No SQL generated</p>
                  </div>
                  <div v-if="q.errorMessage">
                    <div class="text-[10px] uppercase tracking-wide text-muted-foreground">Error</div>
                    <p class="mt-1 text-[11px] text-destructive">{{ q.errorMessage }}</p>
                  </div>
                  <div class="flex flex-wrap items-center justify-between gap-2 text-[10px] text-muted-foreground">
                    <div>
                      Request <span class="font-mono">{{ q.requestId }}</span> · user
                      <span class="font-mono">{{ q.userId }}</span>
                      <template v-if="q.backend"> · {{ q.backend }}</template>
                    </div>
                    <button
                      v-if="q.requestId"
                      type="button"
                      class="inline-flex items-center gap-1 rounded border bg-background px-2 py-0.5 text-[10px] font-medium text-foreground hover:bg-accent"
                      @click.stop="inspectRequestInServerLogs(q.requestId)"
                    >
                      <ExternalLink class="h-3 w-3" /> Inspect in logs
                    </button>
                  </div>
                </div>
              </td>
            </tr>
            <tr v-if="!queryEntries.length && !queryStore.loadError">
              <td colspan="6" class="px-3 py-12 text-center text-muted-foreground">
                {{ queryStore.search || queryStore.status ? 'No queries match the current filter.' : 'No queries recorded yet.' }}
              </td>
            </tr>
          </tbody>
        </table>

        <div class="flex items-center justify-between border-t px-3 py-2 text-xs text-muted-foreground">
          <span>
            Page {{ (queryStore.page?.page ?? 0) + 1 }} of {{ queryTotalPages }} · {{ queryTotal }} queries
          </span>
          <div class="flex items-center gap-1">
            <Button
              variant="outline"
              size="icon"
              class="h-8 w-8"
              :disabled="!queryStore.page?.hasPrev || queryStore.loading"
              title="Previous query page"
              @click="queryStore.prev()"
            >
              <ChevronLeft class="h-4 w-4" />
            </Button>
            <Button
              variant="outline"
              size="icon"
              class="h-8 w-8"
              :disabled="!queryStore.page?.hasNext || queryStore.loading"
              title="Next query page"
              @click="queryStore.next()"
            >
              <ChevronRight class="h-4 w-4" />
            </Button>
          </div>
        </div>
      </Card>
    </template>

    <!-- Centralized System Events tab (when server advertises logs.events) -->
    <template v-else>
      <Card class="p-3">
        <div class="flex items-end gap-3 flex-wrap">
          <div class="flex-1 min-w-[16rem]">
            <label class="text-xs font-medium mb-1 block" for="event-search">Search events</label>
            <Input
              id="event-search"
              :model-value="queryStore.eventsSearch"
              class="h-8 text-xs"
              placeholder="Event type, actor, target, or detail"
              @update:model-value="queryStore.setEventsSearch(String($event ?? ''))"
            />
          </div>
          <div>
            <label class="text-xs font-medium mb-1 block" for="event-type">Event type</label>
            <select
              id="event-type"
              :value="queryStore.eventsType"
              class="h-8 rounded border bg-background px-2 text-xs"
              @change="queryStore.setEventsType(($event.target as HTMLSelectElement).value)"
            >
              <option v-for="option in EVENT_TYPE_OPTIONS" :key="option.value" :value="option.value">
                {{ option.label }}
              </option>
            </select>
          </div>
          <div>
            <label class="text-xs font-medium mb-1 block" for="event-status">Status</label>
            <select
              id="event-status"
              :value="queryStore.eventsStatus"
              class="h-8 rounded border bg-background px-2 text-xs"
              @change="queryStore.setEventsStatus(($event.target as HTMLSelectElement).value as '' | EventStatusName)"
            >
              <option v-for="option in EVENT_STATUS_OPTIONS" :key="option.value" :value="option.value">
                {{ option.label }}
              </option>
            </select>
          </div>
          <div class="ml-auto flex items-center gap-2">
            <Button
              variant="outline"
              size="sm"
              class="h-8 px-2 text-xs whitespace-nowrap shrink-0"
              data-testid="logs-export-events-csv"
              :disabled="eventTotal === 0 || exporting"
              @click="exportAudit('events', 'csv')"
            >
              <Download class="mr-1 h-3.5 w-3.5" /> CSV
            </Button>
            <Button
              variant="outline"
              size="sm"
              class="h-8 px-2 text-xs whitespace-nowrap shrink-0"
              data-testid="logs-export-events-jsonl"
              :disabled="eventTotal === 0 || exporting"
              @click="exportAudit('events', 'jsonl')"
            >
              <Download class="mr-1 h-3.5 w-3.5" /> JSONL
            </Button>
            <Button
              variant="destructive"
              size="sm"
              class="h-8 px-2 text-xs whitespace-nowrap shrink-0"
              :disabled="eventTotal === 0 || queryStore.eventsPurging"
              title="Purge events"
              @click="openPurge('events')"
            >
              <Trash2 class="mr-1 h-3.5 w-3.5" /> Purge events
            </Button>
          </div>
        </div>
      </Card>

      <Card v-if="filteredClientEvents.length > 0" class="p-3">
        <div class="flex items-center justify-between gap-2 mb-2">
          <div class="text-xs font-semibold">Studio client event dispatcher ({{ filteredClientEvents.length }})</div>
          <Button
            variant="ghost"
            size="sm"
            class="h-6 px-2 text-[11px] whitespace-nowrap"
            @click="clientEventDispatcher.clear(); clientEvents = []"
          >
            Clear local buffer
          </Button>
        </div>
        <div class="space-y-1 max-h-36 overflow-auto text-[11px]">
          <div
            v-for="cev in filteredClientEvents.slice(0, 12)"
            :key="cev.eventId"
            class="flex items-center justify-between gap-3 rounded border border-border bg-muted/20 px-2 py-1"
          >
            <div class="min-w-0 flex items-center gap-2 truncate">
              <span class="font-mono uppercase text-[10px]" :class="statusClass(cev.status)">{{ cev.status }}</span>
              <span class="font-mono">{{ cev.eventType }}</span>
              <span class="text-muted-foreground truncate">{{ cev.target }}</span>
              <span v-if="cev.detail" class="text-muted-foreground truncate">· {{ cev.detail }}</span>
            </div>
            <span class="font-mono text-[10px] text-muted-foreground tabular-nums shrink-0">{{ timeOf(cev.createdAt) }}</span>
          </div>
        </div>
      </Card>

      <Card>
        <div
          v-if="queryStore.eventsError"
          class="flex items-start gap-2 border-b border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
        >
          <AlertCircle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span>Could not load system events: {{ queryStore.eventsError }}</span>
        </div>
        <table class="w-full text-xs">
          <thead class="bg-muted/40">
            <tr class="text-left">
              <th class="w-[11rem] px-3 py-2 font-medium">Timestamp</th>
              <th class="w-[6rem] px-2 py-2 font-medium">Status</th>
              <th class="w-[11rem] px-2 py-2 font-medium">Event</th>
              <th class="w-[9rem] px-2 py-2 font-medium">Actor</th>
              <th class="w-[12rem] px-2 py-2 font-medium">Target</th>
              <th class="px-2 py-2 font-medium">Detail</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="ev in eventEntries"
              :key="ev.id"
              class="border-t align-top hover:bg-accent/40 cursor-pointer"
              @click="toggleEvent(ev.id)"
            >
              <td class="px-3 py-2 font-mono text-[11px] text-muted-foreground whitespace-nowrap">
                {{ timeOf(ev.createdAt) }}
              </td>
              <td class="px-2 py-2">
                <span class="inline-flex items-center gap-1" :class="statusClass(ev.status)">
                  {{ eventStatusLabel(ev.status) }}
                </span>
              </td>
              <td class="px-2 py-2 font-mono text-[11px]">
                {{ eventTypeLabel(ev.eventType) }}
              </td>
              <td class="px-2 py-2 font-mono text-[11px] text-muted-foreground truncate">
                {{ ev.actor }}
              </td>
              <td class="px-2 py-2 truncate" :title="ev.target">{{ ev.target }}</td>
              <td class="px-2 py-2">
                <div class="truncate text-[11px]">{{ ev.detail || '—' }}</div>
                <div v-if="expandedEvents.has(ev.id)" class="mt-2 flex flex-wrap items-center justify-between gap-2 text-[10px] text-muted-foreground">
                  <span v-if="ev.requestId">Request <span class="font-mono">{{ ev.requestId }}</span></span>
                  <button
                    v-if="ev.requestId"
                    type="button"
                    class="inline-flex items-center gap-1 rounded border bg-background px-2 py-0.5 text-[10px] font-medium text-foreground hover:bg-accent"
                    @click.stop="inspectRequestInServerLogs(ev.requestId)"
                  >
                    <ExternalLink class="h-3 w-3" /> Inspect in logs
                  </button>
                </div>
              </td>
            </tr>
            <tr v-if="!eventEntries.length && !queryStore.eventsError">
              <td colspan="6" class="px-3 py-12 text-center text-muted-foreground">
                {{ queryStore.eventsSearch || queryStore.eventsStatus ? 'No events match the current filter.' : 'No system events recorded yet.' }}
              </td>
            </tr>
          </tbody>
        </table>

        <div class="flex items-center justify-between border-t px-3 py-2 text-xs text-muted-foreground">
          <span>
            Page {{ (queryStore.eventsPage?.page ?? 0) + 1 }} of {{ eventTotalPages }} · {{ eventTotal }} events
          </span>
          <div class="flex items-center gap-1">
            <Button
              variant="outline"
              size="icon"
              class="h-8 w-8"
              :disabled="!queryStore.eventsPage?.hasPrev || queryStore.eventsLoading"
              title="Previous events page"
              @click="queryStore.prevEvents()"
            >
              <ChevronLeft class="h-4 w-4" />
            </Button>
            <Button
              variant="outline"
              size="icon"
              class="h-8 w-8"
              :disabled="!queryStore.eventsPage?.hasNext || queryStore.eventsLoading"
              title="Next events page"
              @click="queryStore.nextEvents()"
            >
              <ChevronRight class="h-4 w-4" />
            </Button>
          </div>
        </div>
      </Card>
    </template>

    <!-- Purge confirmation dialog -->
    <div
      v-if="purgeOpen"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      @click.self="purgeOpen = false"
    >
      <div
        role="dialog"
        aria-modal="true"
        :aria-label="purgeTarget === 'events' ? 'Purge events' : 'Purge queries'"
        class="w-full max-w-sm rounded-lg border bg-background p-4 shadow-lg"
      >
        <h2 class="text-sm font-semibold">
          {{ purgeTarget === 'events' ? 'Purge system events' : 'Purge query history' }}
        </h2>
        <p class="mt-1 text-xs text-muted-foreground">
          {{
            purgeTarget === 'events'
              ? 'This permanently deletes rows from the server\'s system event audit table. It cannot be undone.'
              : 'This permanently deletes rows from the server\'s query log. It cannot be undone.'
          }}
        </p>
        <div class="mt-3 space-y-2 text-xs">
          <label class="flex items-center gap-2">
            <input v-model="purgeChoice" type="radio" value="30" />
            Older than 30 days
          </label>
          <label class="flex items-center gap-2">
            <input v-model="purgeChoice" type="radio" value="90" />
            Older than 90 days
          </label>
          <label class="flex items-center gap-2">
            <input v-model="purgeChoice" type="radio" value="all" />
            Everything
          </label>
        </div>
        <div class="mt-4 flex justify-end gap-2">
          <Button variant="outline" size="sm" @click="purgeOpen = false">Cancel</Button>
          <Button
            variant="destructive"
            size="sm"
            :disabled="purgeTarget === 'events' ? queryStore.eventsPurging : queryStore.purging"
            @click="confirmPurge"
          >
            Confirm purge
          </Button>
        </div>
      </div>
    </div>
  </div>
</template>
