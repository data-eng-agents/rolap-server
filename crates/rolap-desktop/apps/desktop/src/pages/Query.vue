<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { useRoute, RouterLink } from 'vue-router'
import { Play, Square, Plus, X, Copy, Download, Trash2, CheckCircle2, XCircle, Loader2, Save, Pin, ChevronUp, ChevronDown, Hash, Type, Calendar, ToggleLeft, List, Binary, CircleHelp, PanelLeft, Table2, Code2, Sparkles } from '@lucide/vue'
import { createColumnHelper, getCoreRowModel, useVueTable } from '@tanstack/vue-table'
import { useVirtualizer } from '@tanstack/vue-virtual'
import { useQueryTabsStore, type QueryTab } from '@/stores/queryTabs'
import { useToast } from '@/composables/useToast'
import { invoke } from '@/lib/tauri'
import { emitWorkspaceEvent } from '@/lib/events'
import { kindOf } from '@/lib/columnKinds'
import { buildCsv } from '@/lib/csv'
import { formatSql } from '@/lib/sqlFormat'
import { formatCell } from '@/lib/formatCell'
import { computeColumnWidths } from '@/lib/computeColumnWidths'
import type { CubeMeta } from '@/lib/mdxLanguage'
import { decodePivotShareState, type PivotZoneConfig } from '@/lib/pivotMatrix'
import { buildStarterQueriesForCube } from '@/lib/wizardFlows'
import Editor from '@/components/QueryEditor.vue'
import CubeExplorer from '@/components/CubeExplorer.vue'
import PivotMatrix from '@/components/PivotMatrix.vue'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import Dialog from '@/components/ui/dialog.vue'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'

const route = useRoute()
const store = useQueryTabsStore()
const toast = useToast()

const editorRef = ref<InstanceType<typeof Editor> | null>(null)
const semanticCubes = ref<CubeMeta[]>([])
const showExplorer = ref(true)
const consoleMode = ref<'console' | 'pivot'>('console')
const initialPivotConfig = ref<PivotZoneConfig | null>(null)
const initialPivotCube = ref<string | null>(null)
const historySearch = ref('')
const rightPane = ref<'history' | 'saved'>('history')
const saveDialogOpen = ref(false)
const saveName = ref('')
const renamingSavedId = ref<string | null>(null)
const renameValue = ref('')
const historyPage = ref(0)
const historyPageSize = 20
const wrapSql = ref(true)

const examples = [
  {
    name: 'Unit Sales by Brand',
    mdx: `SELECT
  {[Measures].[Unit Sales]} ON COLUMNS,
  {[Product].[Brand].Members} ON ROWS
FROM [Sales]`
  },
  {
    name: 'Unit and Store Sales by Brand and Quarter',
    mdx: `SELECT
  {[Measures].[Unit Sales], [Measures].[Store Sales]} ON COLUMNS,
  CROSSJOIN(
    {[Product].[Brand].Members},
    {[Time].[Quarter].Members}
  ) ON ROWS
FROM [Sales]`
  },
  {
    name: 'Store Sales by Year',
    mdx: `SELECT
  {[Measures].[Store Sales]} ON COLUMNS,
  {[Time].[Year].Members} ON ROWS
FROM [Sales]`
  }
]

const activeCubeStarters = computed(() => {
  if (semanticCubes.value.length === 0) return []
  const target =
    (initialPivotCube.value
      ? semanticCubes.value.find(
          (c) => c.name.toLowerCase() === initialPivotCube.value!.toLowerCase(),
        )
      : undefined) ?? semanticCubes.value[0]
  return buildStarterQueriesForCube(target)
})

const filteredHistory = computed(() => {
  if (!historySearch.value) return store.history
  const q = historySearch.value.toLowerCase()
  return store.history.filter(h => h.mdx.toLowerCase().includes(q))
})

const pagedHistory = computed(() => {
  const start = historyPage.value * historyPageSize
  return filteredHistory.value.slice(start, start + historyPageSize)
})

const totalHistoryPages = computed(() => Math.ceil(filteredHistory.value.length / historyPageSize))

const activeTab = computed(() => store.activeTab)

// The generated statement is shown through the deterministic formatter
// (`sqlFormat.ts`, T-UNIT-09): the warehouse receives the raw one-liner, but a
// human reads a clause-per-line statement. `copySql` still copies the raw text —
// a formatted copy would no longer be the statement that ran.
const formattedSql = computed(() => formatSql(activeTab.value?.result?.sql ?? ''))

/**
 * `Query Console > <tab title> > <state>`.
 *
 * The tab title matters here more than on other pages: the console holds several
 * independent statements side by side, and without it in the trail there is no
 * way to tell from the header which one is on screen. The third crumb carries
 * the run state (Ready / N rows / Running / Error / Cancelled) so the outcome of
 * a query is visible without scrolling back to the toolbar.
 */
const { setBreadcrumbs } = useBreadcrumbs()

function tabState(tab: QueryTab): string {
  if (tab.running) return 'Running'
  if (tab.cancelled) return 'Cancelled'
  if (tab.error) return 'Error'
  if (tab.result) return `${tab.result.rowCount} rows`
  return 'Ready'
}

function syncBreadcrumbs() {
  const tab = activeTab.value
  setBreadcrumbs([
    { label: 'Query Console', to: '/query' },
    { label: tab?.title ?? 'No query' },
    ...(tab ? [{ label: tabState(tab) }] : []),
  ])
}

watch(() => [activeTab.value?.id, activeTab.value?.title] as const, syncBreadcrumbs)
watch(
  () => {
    const t = activeTab.value
    return [t?.running, t?.cancelled, t?.error, t?.result?.rowCount] as const
  },
  syncBreadcrumbs,
)

/** Max rows rendered in the grid (full data stays in memory for CSV export). */
const RESULT_RENDER_LIMIT = 500

const truncatedRowCount = computed(() => {
  const total = activeTab.value?.result?.rows.length || 0
  return Math.max(0, total - RESULT_RENDER_LIMIT)
})

// ── TanStack Table v8 + vue-virtual results grid ─────────────────────────

const tableRef = ref<HTMLElement | null>(null)

// Row data is any[][]. Column helper indexes by position.
const columnHelper = createColumnHelper<any[]>()

// Column definitions rebuilt whenever the result schema changes.
const gridColumns = computed(() => {
  const cols = activeTab.value?.result?.columns || []
  return cols.map((c, i) =>
    columnHelper.accessor((row: any[]) => row[i], {
      id: `col-${i}`,
      header: c.name,
      // Enable sorting on every column; the actual sort is delegated to
      // the server in a later step. For now we sort client-side.
      enableSorting: true,
      meta: { type: c.type, colIdx: i },
    })
  )
})

const table = useVueTable({
  // Getters, not snapshots: `useVueTable` re-reads these when the store
  // changes, so a new result set actually reaches the row model.
  get columns() {
    return gridColumns.value
  },
  get data() {
    return activeTab.value?.result?.rows || []
  },
  getRowId: (_: any, index: number) => index.toString(),
  getCoreRowModel: getCoreRowModel(),
})

// Virtual row scroller
const rowVirtualizer = useVirtualizer(
  computed(() => ({
    count: table.getRowModel().rows.length,
    getScrollElement: () => tableRef.value,
    estimateSize: () => 30, // row pitch in px; matches the cell height below
    overscan: 10,
  })),
)

const virtualItems = computed(() => rowVirtualizer.value.getVirtualItems())
const totalSize = computed(() => rowVirtualizer.value.getTotalSize())

// Sorted rows honoring gridSort state
const sortedRows = computed(() => {
  const rows = table.getRowModel().rows.map((r: any) => r.original)
  if (!gridSort.value) return rows
  const { colIdx, desc } = gridSort.value
  const dir = desc ? -1 : 1
  return [...rows].sort((a, b) => {
    const av = a[colIdx]
    const bv = b[colIdx]
    if (av === null || av === undefined) return dir
    if (bv === null || bv === undefined) return -dir
    if (av < bv) return -dir
    if (av > bv) return dir
    return 0
  })
})

const gridSort = ref<{ colIdx: number; desc: boolean } | null>(null)
const columnWidths = computed(() => {
  const cols = activeTab.value?.result?.columns || []
  const rows = activeTab.value?.result?.rows || []
  const sample = rows.slice(0, 200)
  const inputs = cols.map((c, i) => ({
    column: `col-${i}`,
    type: c.type ?? null,
    header: c.name,
    sampleValues: sample.map(r => r[i]),
    fontPx: 13,
  }))
  return computeColumnWidths(inputs, (text: string, fontPx: number) =>
    text.length * 7 * (fontPx / 13),
  )
})

// Format a cell using formatCell, with NULL vs empty-string distinction
const formatCellFor = (cell: unknown, colIdx: number) => {
  const type = activeTab.value?.result?.columns[colIdx]?.type ?? null
  return formatCell(cell, type)
}

// Kind icon per column
const kindIconFor = (colIdx: number) => {
  const col = activeTab.value?.result?.columns[colIdx]
  const type = col?.type ?? null
  const info = kindOf(type ?? '')
  const iconMap: Record<string, object> = {
    Hash, Type, Calendar, ToggleLeft, List, Binary, CircleHelp,
  }
  return (iconMap[info.icon] ?? CircleHelp) as object
}

/** Numeric cells are right-aligned with tabular figures (DataVu 04 §6). */
const isNumericColumn = (colIdx: number) => {
  const type = activeTab.value?.result?.columns[colIdx]?.type ?? ''
  return kindOf(type).kind === 'numeric'
}

const statusBadge = computed(() => {
  const tab = activeTab.value
  if (!tab) return null
  if (tab.running) return { type: 'running', label: 'Running...' }
  if (tab.cancelled) return { type: 'cancelled', label: 'Cancelled' }
  if (tab.error) return { type: 'error', label: 'Error' }
  if (tab.result) return { type: 'success', label: `${tab.result.rowCount} rows` }
  return { type: 'idle', label: 'Ready' }
})

/**
 * Pill colours resolve through tokens, so a theme switch needs no `dark:`
 * duplicates. The previous idle class was `bg-muted text-muted-foreground`,
 * which read as a near-white chip in dark theme - the token is a surface, not
 * a state colour. `bg-surface-3` / `text-fg-secondary` is a chrome chip in both
 * themes and keeps >= 4.5:1.
 */
const statusBadgeClass = computed(() => {
  switch (statusBadge.value?.type) {
    case 'running':
      return 'bg-primary text-primary-foreground'
    case 'success':
      return 'bg-success/12 text-success ring-1 ring-inset ring-success/25'
    case 'error':
      return 'bg-destructive/12 text-destructive ring-1 ring-inset ring-destructive/25'
    case 'cancelled':
      return 'bg-warning/12 text-warning ring-1 ring-inset ring-warning/25'
    default:
      return 'bg-surface-3 text-fg-secondary ring-1 ring-inset ring-border'
  }
})

const newTab = () => {
  store.createTab()
}

const closeTab = (id: string) => {
  store.closeTab(id)
}

const activateTab = (id: string) => {
  store.activateTab(id)
}

const loadExample = (mdx: string, name: string) => {
  const tab = store.createTab(mdx, name)
  toast.success(`Opened "${tab.title}" in a new tab`)
}

const runFromHistory = (mdx: string) => {
  if (!mdx || !mdx.trim()) {
    toast.error('History entry is empty')
    return
  }
  let tab = activeTab.value
  if (!tab) {
    tab = store.createTab(mdx)
  } else {
    if (tab.running) {
      toast.info('A query is already running in this tab')
      return
    }
    store.updateTabMdx(tab.id, mdx)
  }
  executeQuery()
}

const executeQuery = async () => {
  const tab = activeTab.value
  if (!tab) {
    toast.error('No active query tab — create one with +')
    return
  }
  if (!tab.mdx?.trim()) {
    toast.error('Query is empty')
    return
  }
  if (tab.running) return

  store.setTabRunning(tab.id, true)
  store.setTabResult(tab.id, null, null)

  try {
    // Backend shape: { columns: [{name, type}], rows, row_count, elapsed_ms }
    const res = await invoke<{
      columns: { name: string; type?: string | null }[]
      rows: any[][]
      row_count: number
      elapsed_ms: number
      sql?: string
    }>('execute_mdx', { mdx: tab.mdx })
    const result = {
      columns: res.columns.map(c => ({ name: c.name, type: c.type ?? null })),
      rows: res.rows,
      rowCount: res.row_count,
      executionTimeMs: res.elapsed_ms,
      // Kept on the tab so switching tabs does not lose it: the point of showing
      // the SQL is to compare it against the numbers next to it.
      sql: res.sql,
    }
    // Detached via Cancel while in flight ? discard the late response
    // instead of resurrecting a dead query.
    if (store.tabs.find(t => t.id === tab.id)?.cancelled) {
      return
    }
    store.setTabResult(tab.id, result, null)
    store.addHistory({
      mdx: tab.mdx,
      executedAt: Date.now(),
      rowCount: result.rowCount,
      executionTimeMs: result.executionTimeMs,
      success: true,
    })
    emitWorkspaceEvent(
      'query:executed',
      {
        tabId: tab.id,
        rowCount: result.rowCount,
        elapsedMs: result.executionTimeMs,
      },
      { source: 'query' },
    )
    toast.success(`Query executed — ${result.rowCount} rows in ${result.executionTimeMs}ms`)
  } catch (e: any) {
    // Tauri rejects with a plain string for Err(String) — preserve it verbatim
    const errorMsg = typeof e === 'string' && e ? e : (e?.message || 'Query failed')
    store.setTabResult(tab.id, null, errorMsg)
    store.addHistory({
      mdx: tab.mdx,
      executedAt: Date.now(),
      rowCount: 0,
      executionTimeMs: 0,
      success: false,
    })
    emitWorkspaceEvent(
      'query:failed',
      { tabId: tab.id, message: errorMsg },
      { source: 'query', skipClientDispatcher: true },
    )
    toast.error(errorMsg)
  } finally {
    store.setTabRunning(tab.id, false)
  }
}

const cancelQuery = () => {
  const tab = activeTab.value
  if (tab?.running) {
    store.cancelExecution(tab.id)
    emitWorkspaceEvent('query:cancelled', { tabId: tab.id }, { source: 'query' })
    toast.info('Query cancelled — late results will be discarded')
  }
}

/**
 * Whether the results pane shows the generated SQL instead of the grid.
 *
 * Reset when the active tab changes: left on, it would show one tab's SQL over
 * another tab's numbers, which is worse than either view on its own.
 */
const showSql = ref(false)

watch(
  () => activeTab.value?.id,
  () => {
    showSql.value = false
  },
)

/** Copy the generated SQL, for pasting into ClickHouse or a bug report. */
const copySql = async () => {
  const sql = activeTab.value?.result?.sql
  if (!sql) return
  try {
    await navigator.clipboard.writeText(sql)
    toast.success('SQL copied')
  } catch {
    toast.error('Could not copy the SQL')
  }
}

const copyError = () => {
  const tab = activeTab.value
  if (!tab?.error) return
  navigator.clipboard.writeText(tab.error)
  toast.success('Error copied')
}

/**
 * CSV export lives in `lib/csv.ts` so the header row (column *names*, not
 * stringified `{ name, type }` objects) is unit tested. It used to be two
 * inline joins in this file and exported "[object Object]" as the header.
 */
const copyCsv = () => {
  const tab = activeTab.value
  if (!tab?.result) return
  navigator.clipboard.writeText(buildCsv(tab.result.columns, tab.result.rows))
  toast.success('Copied as CSV')
}

const downloadCsv = () => {
  const tab = activeTab.value
  if (!tab?.result) return
  const blob = new Blob([buildCsv(tab.result.columns, tab.result.rows)], { type: 'text/csv' })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = `query-result-${Date.now()}.csv`
  a.click()
  URL.revokeObjectURL(url)
  toast.success('Downloaded CSV')
}

const clearHistory = () => {
  store.clearHistory()
  toast.success('History cleared')
}

const openSaveDialog = () => {
  const tab = activeTab.value
  if (!tab?.mdx.trim()) {
    toast.error('Nothing to save — the query is empty')
    return
  }
  saveName.value = tab.title.startsWith('Query ') ? '' : tab.title
  saveDialogOpen.value = true
}

const confirmSave = () => {
  const tab = activeTab.value
  if (!tab) return
  const saved = store.saveTabAs(tab.id, saveName.value)
  if (!saved) {
    toast.error('Enter a name to save')
    return
  }
  saveDialogOpen.value = false
  rightPane.value = 'saved'
  toast.success(`Saved as "${saved.name}"`)
}

const openSaved = (savedId: string) => {
  const tab = store.openSavedAsNewTab(savedId)
  if (tab) {
    toast.success(`Opened "${tab.title}" in a new tab`)
  }
}

const startRenameSaved = (sq: { id: string; name: string }) => {
  renamingSavedId.value = sq.id
  renameValue.value = sq.name
}

const commitRenameSaved = () => {
  if (renamingSavedId.value && renameValue.value.trim()) {
    store.renameSaved(renamingSavedId.value, renameValue.value)
  }
  renamingSavedId.value = null
}

const onEditorChange = (content: string) => {
  const tab = activeTab.value
  if (tab) store.updateTabMdx(tab.id, content)
}

const onCubesLoaded = (cubes: CubeMeta[]) => {
  semanticCubes.value = cubes
}

const insertFromExplorer = (payload: {
  snippet: string
  kind: 'measure' | 'level' | 'cube'
  label: string
  cubeName: string
}) => {
  const tab = activeTab.value
  if (!tab) {
    store.createTab(payload.snippet, payload.cubeName)
    toast.success(`Inserted "${payload.label}" into a new tab`)
    return
  }
  const inserted = editorRef.value?.insertSnippet(payload.snippet) ?? false
  if (!inserted) {
    const next = tab.mdx.trim() ? `${tab.mdx}\n${payload.snippet}` : payload.snippet
    store.updateTabMdx(tab.id, next)
  }
}

const openCubeQuery = (payload: { cubeName: string; mdx: string }) => {
  const tab = store.createTab(payload.mdx, payload.cubeName)
  consoleMode.value = 'console'
  toast.success(`Opened "${tab.title}" in a new tab`)
}

const openPivotMdx = (payload: { cubeName: string; mdx: string }) => {
  const tab = store.createTab(payload.mdx, payload.cubeName)
  consoleMode.value = 'console'
  toast.success(`Opened "${tab.title}" in a new tab`)
}

async function hydratePivotFromRoute() {
  const reportId = typeof route.query.report === 'string' ? route.query.report.trim() : ''
  const encodedPivot = typeof route.query.pivot === 'string' ? route.query.pivot.trim() : ''
  const requestedMode = typeof route.query.mode === 'string' ? route.query.mode.trim() : ''
  const requestedCube = typeof route.query.cube === 'string' ? route.query.cube.trim() : ''

  if (requestedCube) {
    initialPivotCube.value = requestedCube
  }

  if (reportId) {
    try {
      const rec = await invoke<{ config?: PivotZoneConfig }>('get_pivot_report', { id: reportId })
      if (rec?.config && rec.config.cube) {
        initialPivotConfig.value = rec.config
        consoleMode.value = 'pivot'
        return
      }
    } catch {
      // Fallback to encoded state parameter if server store is cold or offline.
    }
  }
  if (encodedPivot) {
    const decoded = decodePivotShareState(encodedPivot)
    if (decoded) {
      initialPivotConfig.value = decoded
      consoleMode.value = 'pivot'
      return
    }
  }
  if (requestedMode === 'pivot') {
    consoleMode.value = 'pivot'
  }
}

const onKeydown = (e: KeyboardEvent) => {
  // Capture-phase listener, so these run *before* the editor sees the key.
  //
  // Monaco binds keydown on its own hidden textarea in the bubble phase and
  // stops propagation for keys it handles, so a bubble-phase listener on window
  // fires after the editor and never receives Ctrl+Enter or Ctrl+S at all. The
  // stub binds nothing, which is why this tested green until the suite ran
  // against the real editor.
  if ((e.metaKey || e.ctrlKey) && e.key === 'Enter' && consoleMode.value === 'console') {
    e.preventDefault()
    // Stop here so the editor does not also act on a shortcut the console owns.
    e.stopPropagation()
    executeQuery()
  }
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's' && consoleMode.value === 'console') {
    e.preventDefault()
    e.stopPropagation()
    openSaveDialog()
  }
}

onMounted(() => {
  window.addEventListener('keydown', onKeydown, true)
  if (store.tabs.length === 0) {
    store.createTab(examples[0].mdx)
  } else if (!store.activeTabId && store.tabs.length > 0) {
    store.activateTab(store.tabs[0].id)
  }
  void hydratePivotFromRoute()
  syncBreadcrumbs()
})

onUnmounted(() => {
  window.removeEventListener('keydown', onKeydown, true)
})
</script>

<template>
  <div class="flex h-full min-w-0 overflow-x-auto">
    <!-- Pane 1: Query Tabs -->
    <div class="flex w-48 flex-shrink-0 flex-col border-r bg-sidebar">
      <div class="flex h-10 items-center justify-between border-b px-3">
        <span class="text-xs font-semibold uppercase tracking-wider text-muted-foreground">Queries</span>
        <button @click="newTab" class="rounded p-1 hover:bg-accent" title="New query tab">
          <Plus class="h-3.5 w-3.5" />
        </button>
      </div>
      <div class="flex-1 overflow-y-auto p-1.5 space-y-0.5">
        <div
          v-for="tab in store.tabs"
          :key="tab.id"
          @click="activateTab(tab.id)"
          class="group flex cursor-pointer items-center gap-1.5 rounded-md px-2 py-1.5 text-sm transition-colors hover:bg-accent"
          :class="tab.id === store.activeTabId ? 'bg-accent text-accent-foreground' : 'text-sidebar-foreground'"
        >
          <span
            class="h-1.5 w-1.5 flex-shrink-0 rounded-full"
            :class="store.isDirty(tab) ? 'bg-warning' : tab.result ? 'bg-success' : tab.error ? 'bg-destructive' : 'bg-fg-disabled'"
          />
          <span class="flex-1 truncate text-xs">{{ tab.title }}</span>
          <button
            @click.stop="closeTab(tab.id)"
            class="rounded p-0.5 opacity-0 hover:bg-accent group-hover:opacity-100"
            title="Close tab"
          >
            <X class="h-3 w-3" />
          </button>
        </div>
        <div v-if="store.tabs.length === 0" class="px-2 py-4 text-center text-xs text-muted-foreground">
          No queries yet
        </div>
      </div>
    </div>

    <!-- Pane 1b: Semantic Cube Explorer -->
    <CubeExplorer
      v-if="showExplorer"
      @insert="insertFromExplorer"
      @new-query="openCubeQuery"
      @cubes-loaded="onCubesLoaded"
    />

    <!-- Pane 2: Editor + Results OR Browser Pivot Builder -->
    <div class="flex flex-1 flex-col min-w-0 overflow-hidden">
      <!-- Toolbar -->
      <div class="flex min-h-10 flex-shrink-0 flex-wrap items-center justify-between gap-2 border-b px-3 py-1.5">
        <div class="flex flex-wrap items-center gap-1.5">
          <div class="inline-flex shrink-0 rounded-md border border-border bg-muted p-0.5">
            <button
              type="button"
              data-testid="mode-mdx"
              @click="consoleMode = 'console'"
              class="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded px-2 text-xs font-medium transition-colors"
              :class="consoleMode === 'console' ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
            >
              <Code2 class="h-3 w-3" />
              MDX Console
            </button>
            <button
              type="button"
              data-testid="mode-pivot"
              @click="consoleMode = 'pivot'"
              class="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded px-2 text-xs font-medium transition-colors"
              :class="consoleMode === 'pivot' ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
            >
              <Table2 class="h-3 w-3" />
              Pivot Builder
            </button>
          </div>
          <template v-if="consoleMode === 'console'">
            <button
              @click="executeQuery"
              :disabled="!activeTab?.mdx?.trim() || activeTab?.running"
              class="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md bg-primary px-2.5 text-xs font-medium text-primary-foreground transition-colors hover:bg-primary/90 disabled:opacity-50"
            >
              <Play class="h-3 w-3" />
              Run
            </button>
            <button
              v-if="activeTab?.running"
              @click="cancelQuery"
              class="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md border border-input px-2.5 text-xs font-medium transition-colors hover:bg-accent"
            >
              <Square class="h-3 w-3" />
              Cancel
            </button>
            <span class="hidden xl:inline text-xs text-muted-foreground">Ctrl+Enter</span>
            <button
              @click="openSaveDialog"
              :disabled="!activeTab?.mdx?.trim()"
              class="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md border border-input px-2.5 text-xs font-medium transition-colors hover:bg-accent disabled:opacity-50"
              title="Save query with a name (Ctrl+S)"
            >
              <Save class="h-3 w-3" />
              Save
            </button>
          </template>
          <button
            type="button"
            @click="showExplorer = !showExplorer"
            :aria-pressed="showExplorer"
            data-testid="toggle-cube-explorer"
            class="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md border border-input px-2.5 text-xs font-medium transition-colors hover:bg-accent"
            :class="showExplorer ? 'bg-accent text-accent-foreground' : 'text-muted-foreground'"
            title="Toggle Cube Explorer"
          >
            <PanelLeft class="h-3 w-3" />
            Explorer
          </button>
        </div>
        <div class="flex items-center gap-2">
          <span
            v-if="statusBadge && consoleMode === 'console'"
            class="inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-xs font-medium"
            :class="statusBadgeClass"
          >
            <Loader2 v-if="statusBadge.type === 'running'" class="h-3 w-3 animate-spin" />
            <CheckCircle2 v-else-if="statusBadge.type === 'success'" class="h-3 w-3" />
            <XCircle v-else-if="statusBadge.type === 'error'" class="h-3 w-3" />
            {{ statusBadge.label }}
          </span>
        </div>
      </div>

      <PivotMatrix
        v-if="consoleMode === 'pivot'"
        :cubes="semanticCubes"
        :initial-config="initialPivotConfig"
        :initial-cube="initialPivotCube"
        @open-mdx="openPivotMdx"
      />

      <template v-else>
      <!-- Examples: 3 quick-load buttons -->
      <div class="grid flex-shrink-0 grid-cols-3 gap-2 border-b px-3 py-2">
        <button
          v-for="(ex, i) in examples"
          :key="ex.name"
          @click="loadExample(ex.mdx, ex.name)"
          class="truncate rounded-md border border-input bg-background px-2 py-1.5 text-left text-xs font-medium transition-colors hover:bg-accent"
          :title="`Open in new tab: ${ex.name}`"
        >
          <span class="mr-1 text-muted-foreground">Ex{{ i + 1 }}</span>{{ ex.name }}
        </button>
      </div>

      <!-- Contextual starter queries generated from loaded schema cube (or CTA to create a cube) -->
      <div
        v-if="activeCubeStarters.length > 0"
        class="flex flex-shrink-0 flex-wrap items-center gap-1.5 border-b bg-surface-2/40 px-3 py-1.5 text-[11px]"
      >
        <span class="inline-flex items-center gap-1 font-medium text-fg-tertiary">
          <Sparkles class="h-3 w-3 text-primary" />
          Cube starters:
        </span>
        <button
          v-for="starter in activeCubeStarters"
          :key="starter.name"
          type="button"
          class="rounded border border-border bg-surface px-2 py-0.5 text-[11px] font-medium text-foreground transition-colors hover:bg-accent"
          :title="`Open starter query in a new tab: ${starter.name}`"
          @click="loadExample(starter.mdx, starter.name)"
        >
          {{ starter.name }}
        </button>
      </div>
      <div
        v-else-if="semanticCubes.length === 0"
        class="flex flex-shrink-0 items-center justify-between gap-2 border-b bg-surface-2/40 px-3 py-1.5 text-[11px] text-fg-tertiary"
      >
        <span>No semantic cubes loaded yet — create your first cube with the guided wizard.</span>
        <RouterLink to="/cubes/new" class="font-medium text-primary hover:underline whitespace-nowrap">
          Create Cube →
        </RouterLink>
      </div>

      <!-- Editor -->
      <div class="min-h-48 flex-1">
        <Editor
          v-if="activeTab"
          ref="editorRef"
          :model-key="activeTab.id"
          :content="activeTab.mdx"
          :cubes="semanticCubes"
          language="mdx"
          @update:content="onEditorChange"
        />
        <div v-else class="flex h-full items-center justify-center text-sm text-muted-foreground">
          Select or create a query tab
        </div>
      </div>

      <!-- Results -->
      <div class="flex min-h-64 flex-1 flex-col border-t">
        <div class="flex h-8 items-center justify-between border-b px-3">
          <span class="text-xs font-semibold uppercase tracking-wider text-muted-foreground">Results</span>
          <div class="flex items-center gap-1">
            <!--
              Grid/SQL switch. Only offered once there is a result, because there
              is no SQL to show before a query has run.
            -->
            <button
              v-if="activeTab?.result"
              @click="showSql = !showSql"
              :aria-pressed="showSql"
              data-testid="toggle-sql"
              class="rounded px-1.5 py-0.5 text-xs transition-colors hover:bg-accent"
              :class="showSql ? 'bg-accent font-medium' : 'text-muted-foreground'"
              title="Toggle the generated ClickHouse SQL"
            >
              {{ showSql ? 'Grid' : 'SQL' }}
            </button>
            <button
              @click="copyCsv"
              :disabled="!activeTab?.result"
              class="rounded p-1 text-muted-foreground transition-colors hover:bg-accent disabled:opacity-50"
              title="Copy CSV"
            >
              <Copy class="h-3.5 w-3.5" />
            </button>
            <button
              @click="downloadCsv"
              :disabled="!activeTab?.result"
              class="rounded p-1 text-muted-foreground transition-colors hover:bg-accent disabled:opacity-50"
              title="Download CSV"
            >
              <Download class="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
        <div class="flex-1 overflow-auto">
          <div v-if="activeTab?.running" class="flex h-full items-center justify-center text-sm text-muted-foreground">
            <Loader2 class="mr-2 h-4 w-4 animate-spin" />
            Executing query...
          </div>
          <div v-else-if="activeTab?.error" class="flex h-full flex-col items-center justify-center gap-2 p-4 text-sm">
            <XCircle class="h-8 w-8 flex-shrink-0 text-destructive" />
            <span class="font-medium text-destructive dark:text-destructive">Query failed</span>
            <pre class="max-h-32 w-full max-w-2xl overflow-auto whitespace-pre-wrap break-words rounded-md border border-destructive/30 bg-destructive/10 p-2 text-left text-xs text-destructive dark:border-destructive dark:bg-destructive/20 dark:text-destructive">{{ activeTab.error }}</pre>
            <div class="flex items-center gap-2">
              <button
                @click="copyError"
                class="inline-flex items-center gap-1 rounded-md border border-input px-2 py-1 text-xs transition-colors hover:bg-accent"
              >
                <Copy class="h-3 w-3" /> Copy error
              </button>
              <button
                @click="executeQuery"
                class="inline-flex items-center gap-1 rounded-md border border-input px-2 py-1 text-xs transition-colors hover:bg-accent"
              >
                <Play class="h-3 w-3" /> Retry
              </button>
            </div>
            <span class="text-xs text-muted-foreground">Tip: make sure rolap-server and ClickHouse are running</span>
          </div>
          <div v-else-if="activeTab?.cancelled" class="flex h-full flex-col items-center justify-center gap-2 text-sm text-muted-foreground">
            <span>Query cancelled — late results were discarded</span>
            <button
              @click="executeQuery"
              class="inline-flex items-center gap-1 rounded-md border border-input px-2 py-1 text-xs transition-colors hover:bg-accent"
            >
              <Play class="h-3 w-3" /> Run again
            </button>
          </div>
          <div v-else-if="!activeTab?.result" class="flex h-full items-center justify-center text-sm text-muted-foreground">
            Execute a query to see results
          </div>
          <!--
            The generated ClickHouse statement, when the server sent it.

            This is the missing half of "why did this return that": the MDX says
            what was asked for, the SQL says what was actually run against the
            warehouse, and only the SQL explains a wrong number. Shown read-only
            and copyable rather than editable - editing it here would not change
            the query that ran, which would be a trap.
          -->
          <div v-else-if="showSql" class="flex h-full flex-col">
            <div class="flex items-center justify-between border-b px-3 py-1.5">
              <span class="text-xs font-medium text-muted-foreground">
                Generated ClickHouse SQL
              </span>
              <button
                v-if="activeTab.result.sql"
                title="Copy SQL"
                class="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-xs text-muted-foreground transition-colors hover:bg-accent"
                @click="copySql"
              >
                <Copy class="h-3 w-3" /> Copy
              </button>
              <button
                @click="wrapSql = !wrapSql"
                class="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-xs text-muted-foreground transition-colors hover:bg-accent"
                :title="wrapSql ? 'Unwrap SQL' : 'Wrap SQL'"
              >
                <span class="mr-1 text-xs">{{
                  wrapSql ? '↩' : '↱'
                }}</span>
              </button>
            </div>
            <pre
              v-if="activeTab.result.sql"
              data-testid="generated-sql"
              :class="
                'flex-1 p-3 font-mono text-xs leading-relaxed' +
                (wrapSql ? ' whitespace-pre-wrap break-words' : ' whitespace-pre overflow-x-auto')
              "
            >{{ formattedSql }}</pre>
            <p v-else class="p-4 text-xs text-muted-foreground">
              This server did not report the generated SQL. It is returned in the
              <code>x-rolap-generated-sql</code> response header; update rolap-server to see it here.
            </p>
          </div>
          <div v-else ref="tableRef" class="h-full min-w-0 overflow-auto" role="table" aria-label="Query results">
            <!--
              ARIA roles, not `<table>`: the grid is div-based so rows can be
              virtualized with absolute positioning, which a real table cannot
              do. The roles are what make it a table to a screen reader *and* to
              the e2e suite, which resolves columns and cells by role because
              column headers can repeat cell text.
            -->
            <!-- Sticky header row -->
            <div class="sticky top-0 z-10 flex border-b bg-surface-2" role="row">
              <div
                v-for="column in gridColumns"
                :key="column.id!"
                role="columnheader"
                :aria-sort="
                  gridSort?.colIdx === Number(column.id!.replace('col-', ''))
                    ? gridSort.desc
                      ? 'descending'
                      : 'ascending'
                    : 'none'
                "
                class="flex h-8 shrink-0 cursor-pointer select-none items-center gap-1.5 border-r border-border/60 px-3 text-[11px] font-medium uppercase tracking-[0.04em] text-fg-tertiary last:border-r-0 hover:bg-surface-3"
                :style="{
                  width: columnWidths[column.id!] + 'px',
                  minWidth: columnWidths[column.id!] + 'px',
                  maxWidth: columnWidths[column.id!] + 'px',
                }"
                @click="gridSort = gridSort?.colIdx === Number(column.id!.replace('col-', '')) ? { colIdx: gridSort.colIdx, desc: !gridSort.desc } : { colIdx: Number(column.id!.replace('col-', '')), desc: false }"
              >
                <component
                  :is="kindIconFor(Number(column.id!.replace('col-', '')))"
                  class="h-3 w-3 shrink-0 text-fg-disabled"
                />
                <span class="truncate">{{ column.header }}</span>
                <span v-if="gridSort?.colIdx === Number(column.id!.replace('col-', ''))" class="ml-auto shrink-0 text-primary">
                  <ChevronUp v-if="!gridSort.desc" class="h-3 w-3" />
                  <ChevronDown v-else class="h-3 w-3" />
                </span>
              </div>
            </div>
            <!-- Virtualized body -->
            <div class="relative" role="rowgroup" :style="{ height: totalSize + 'px' }">
              <div
                v-for="rowVirtual in virtualItems"
                :key="`row-${String(rowVirtual.key)}`"
                role="row"
                :aria-rowindex="Number(rowVirtual.index) + 2"
                class="absolute left-0 top-0 flex w-full border-b border-border/50 hover:bg-accent/60"
                :style="{ height: '30px', transform: `translateY(${rowVirtual.start}px)` }"
              >
                <div
                  v-for="(cell, ci) in (sortedRows[Number(rowVirtual.index)] || [])"
                  :key="`c-${rowVirtual.index}-${ci}`"
                  role="cell"
                  class="flex h-[30px] shrink-0 items-center overflow-hidden border-r border-border/40 px-3 text-xs last:border-r-0"
                  :class="isNumericColumn(Number(ci)) ? 'justify-end' : 'justify-start'"
                  :style="{
                    width: columnWidths[`col-${Number(ci)}`] + 'px',
                    minWidth: columnWidths[`col-${Number(ci)}`] + 'px',
                    maxWidth: columnWidths[`col-${Number(ci)}`] + 'px',
                  }"
                  :title="formatCellFor(cell, Number(ci)).title"
                >
                  <span class="truncate" :class="formatCellFor(cell, Number(ci)).className">{{ formatCellFor(cell, Number(ci)).text }}</span>
                </div>
              </div>
            </div>
          </div>
          <div v-if="truncatedRowCount > 0" class="px-3 py-2 text-xs text-muted-foreground">
            Showing first {{ RESULT_RENDER_LIMIT }} of {{ activeTab?.result?.rows.length }} rows — download CSV for the full result.
          </div>
        </div>
        <div v-if="activeTab?.result" class="flex h-7 items-center justify-between border-t px-3 text-xs text-muted-foreground">
          <span>
            {{ activeTab.result.rowCount }} row{{ activeTab.result.rowCount !== 1 ? 's' : '' }}
            <span v-if="truncatedRowCount > 0" class="ml-1 opacity-70">
              (showing first {{ RESULT_RENDER_LIMIT }}, {{ truncatedRowCount }} more)
            </span>
          </span>
          <span>{{ activeTab.result.executionTimeMs }}ms</span>
        </div>
      </div>
      </template>
    </div>

    <!-- Pane 3: History / Saved -->
    <div class="flex w-72 flex-shrink-0 flex-col border-l bg-sidebar">
      <div class="flex h-10 items-center justify-between gap-1 border-b px-2">
        <div class="flex flex-1 rounded-md bg-muted p-0.5">
          <button
            @click="rightPane = 'history'"
            class="flex-1 rounded px-2 py-1 text-xs font-medium transition-colors"
            :class="rightPane === 'history' ? 'bg-background shadow-sm' : 'text-muted-foreground hover:text-foreground'"
          >
            History
          </button>
          <button
            @click="rightPane = 'saved'"
            class="flex-1 rounded px-2 py-1 text-xs font-medium transition-colors"
            :class="rightPane === 'saved' ? 'bg-background shadow-sm' : 'text-muted-foreground hover:text-foreground'"
          >
            Saved ({{ store.savedQueries.length }})
          </button>
        </div>
        <button
          v-if="rightPane === 'history'"
          @click="clearHistory"
          class="rounded p-1 text-muted-foreground transition-colors hover:bg-accent"
          title="Clear history"
        >
          <Trash2 class="h-3.5 w-3.5" />
        </button>
        <button
          v-else
          @click="openSaveDialog"
          :disabled="!activeTab?.mdx.trim()"
          class="rounded p-1 text-muted-foreground transition-colors hover:bg-accent disabled:opacity-50"
          title="Save current query"
        >
          <Plus class="h-3.5 w-3.5" />
        </button>
      </div>
      <div v-if="rightPane === 'history'" class="border-b p-2">
        <input
          v-model="historySearch"
          placeholder="Search history..."
          class="h-7 w-full rounded-md border border-input bg-background px-2 text-xs outline-none placeholder:text-muted-foreground focus:ring-1 focus:ring-ring"
        />
      </div>
      <div v-if="rightPane === 'history'" class="flex-1 overflow-y-auto p-1.5 space-y-0.5">
        <div
          v-for="(entry, i) in pagedHistory"
          :key="`${entry.executedAt}-${i}`"
          @click="runFromHistory(entry.mdx)"
          class="group cursor-pointer rounded-md px-2 py-1.5 transition-colors hover:bg-accent"
        >
          <div class="flex items-center gap-1.5">
            <CheckCircle2 v-if="entry.success" class="h-3 w-3 flex-shrink-0 text-success" />
            <XCircle v-else class="h-3 w-3 flex-shrink-0 text-destructive" />
            <span class="text-xs text-muted-foreground">{{ new Date(entry.executedAt).toLocaleTimeString() }}</span>
            <span v-if="entry.success" class="text-xs text-muted-foreground">{{ entry.rowCount }} rows</span>
            <span v-if="entry.success" class="text-xs text-muted-foreground">{{ entry.executionTimeMs }}ms</span>
          </div>
          <pre class="mt-0.5 truncate text-xs text-sidebar-foreground">{{ entry.mdx.split('\n')[0] }}</pre>
        </div>
        <div v-if="filteredHistory.length === 0" class="px-2 py-4 text-center text-xs text-muted-foreground">
          No history yet
        </div>
      </div>
      <div v-else class="flex-1 overflow-y-auto p-1.5 space-y-0.5">
        <div
          v-for="sq in store.sortedSavedQueries"
          :key="sq.id"
          @click="openSaved(sq.id)"
          class="group cursor-pointer rounded-md px-2 py-1.5 transition-colors hover:bg-accent"
          @dblclick="startRenameSaved(sq)"
        >
          <div class="flex items-center gap-1.5">
            <button
              @click.stop="store.togglePinSaved(sq.id)"
              class="rounded p-0.5 transition-colors hover:bg-accent"
              :class="sq.pinned ? 'text-primary' : 'text-muted-foreground opacity-0 group-hover:opacity-100'"
              :title="sq.pinned ? 'Unpin' : 'Pin'"
            >
              <Pin class="h-3 w-3" :class="sq.pinned ? 'fill-current' : ''" />
            </button>
            <input
              v-if="renamingSavedId === sq.id"
              v-model="renameValue"
              @click.stop
              @keydown.enter="commitRenameSaved"
              @keydown.escape="renamingSavedId = null"
              @blur="commitRenameSaved"
              class="h-6 min-w-0 flex-1 rounded border border-input bg-background px-1 text-xs outline-none focus:ring-1 focus:ring-ring"
              :ref="(el) => { if (el) (el as HTMLInputElement).focus() }"
            />
            <span v-else class="flex-1 truncate text-xs font-medium">{{ sq.name }}</span>
            <button
              @click.stop="store.deleteSaved(sq.id)"
              class="rounded p-0.5 text-muted-foreground opacity-0 transition-colors hover:bg-accent hover:text-destructive group-hover:opacity-100"
              title="Delete saved query"
            >
              <X class="h-3 w-3" />
            </button>
          </div>
          <pre class="mt-0.5 truncate text-xs text-muted-foreground">{{ sq.mdx.split('\n')[0] }}</pre>
        </div>
        <div v-if="store.savedQueries.length === 0" class="px-2 py-4 text-center text-xs text-muted-foreground">
          No saved queries yet. Use Save to keep one.
        </div>
      </div>
      <div v-if="rightPane === 'history' && totalHistoryPages > 1" class="flex h-8 items-center justify-between border-t px-2">
        <button
          @click="historyPage = Math.max(0, historyPage - 1)"
          :disabled="historyPage === 0"
          class="rounded px-2 py-0.5 text-xs text-muted-foreground transition-colors hover:bg-accent disabled:opacity-50"
        >
          Prev
        </button>
        <span class="text-xs text-muted-foreground">{{ historyPage + 1 }} / {{ totalHistoryPages }}</span>
        <button
          @click="historyPage = Math.min(totalHistoryPages - 1, historyPage + 1)"
          :disabled="historyPage >= totalHistoryPages - 1"
          class="rounded px-2 py-0.5 text-xs text-muted-foreground transition-colors hover:bg-accent disabled:opacity-50"
        >
          Next
        </button>
      </div>
    </div>

    <Dialog v-model:open="saveDialogOpen" title="Save query">
      <form @submit.prevent="confirmSave" class="space-y-3 p-4">
        <div class="space-y-1.5">
          <Label for="save-name">Name</Label>
          <Input id="save-name" v-model="saveName" placeholder="e.g. Monthly sales by region" />
        </div>
        <div class="flex justify-end gap-2">
          <Button type="button" variant="outline" size="sm" @click="saveDialogOpen = false">Cancel</Button>
          <Button type="submit" size="sm" :disabled="!saveName.trim()">
            <Save class="mr-1 h-3 w-3" /> Save
          </Button>
        </div>
      </form>
    </Dialog>
  </div>
</template>