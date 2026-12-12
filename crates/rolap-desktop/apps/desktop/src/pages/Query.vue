<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { useRoute, RouterLink } from 'vue-router'
import { Play, Square, Plus, X, Copy, Download, Trash2, CheckCircle2, XCircle, Loader2, Save, Pin, ChevronUp, ChevronDown, Hash, Type, Calendar, ToggleLeft, List, Binary, CircleHelp, PanelLeft, Table2, Code2, Sparkles, Wand2, AlertTriangle, Braces, Files, Search, SlidersHorizontal, Layers } from '@lucide/vue'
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
import { MDX_SNIPPETS, type CubeMeta, type MdxDiagnostic, type MdxSnippetTemplate } from '@/lib/mdxLanguage'
import { decodePivotShareState, type PivotZoneConfig } from '@/lib/pivotMatrix'
import { analyzeMdxOffline, type ExplainResult } from '@/lib/explainMdx'
import { opRequiresValue, type Filter } from '@/lib/filter'
import { buildStarterQueriesForCube } from '@/lib/wizardFlows'
import Editor from '@/components/QueryEditor.vue'
import CubeExplorer from '@/components/CubeExplorer.vue'
import PivotMatrix from '@/components/PivotMatrix.vue'
import FilterBuilder from '@/components/FilterBuilder.vue'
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
const renamingTabId = ref<string | null>(null)
const renameTabValue = ref('')
const historyPage = ref(0)
const historyPageSize = 20
const wrapSql = ref(true)
const snippetsOpen = ref(false)
const mdxDiagnostics = ref<MdxDiagnostic[]>([])
const diagnosticsOpen = ref(false)
const cursorState = ref({ line: 1, col: 1, hasSelection: false })
const resultFilter = ref('')
const showFilterBuilder = ref(false)
const appliedFilters = ref<Filter[]>([])
const showExplain = ref(false)
const explainLoading = ref(false)
const explainData = ref<ExplainResult | null>(null)

const mdxErrorCount = computed(
  () => mdxDiagnostics.value.filter((d) => d.severity === 'error').length,
)
const mdxWarningCount = computed(
  () => mdxDiagnostics.value.filter((d) => d.severity === 'warning').length,
)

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

const filterableColumns = computed(() => {
  const cols = activeTab.value?.result?.columns ?? []
  return cols.map((c) => {
    const k = kindOf(c.type ?? '').kind
    const kind: 'text' | 'numeric' | 'temporal' | 'boolean' =
      k === 'numeric' || k === 'temporal' || k === 'boolean' || k === 'text' ? k : 'text'
    return { name: c.name, kind }
  })
})

function matchesCellFilter(raw: unknown, f: Filter): boolean {
  const isNull = raw === null || raw === undefined
  if (f.op === 'isNull') return isNull
  if (f.op === 'isNotNull') return !isNull
  if (isNull) return false
  const s = String(raw)
  const target = f.value.trim()
  const numVal = Number(raw)
  const targetNum = Number(target)
  const numericReady = f.kind === 'numeric' && Number.isFinite(numVal) && Number.isFinite(targetNum)

  switch (f.op) {
    case 'eq':
      return numericReady ? numVal === targetNum : s.toLowerCase() === target.toLowerCase()
    case 'ne':
      return numericReady ? numVal !== targetNum : s.toLowerCase() !== target.toLowerCase()
    case 'gt':
      return numericReady ? numVal > targetNum : s > target
    case 'lt':
      return numericReady ? numVal < targetNum : s < target
    case 'gte':
      return numericReady ? numVal >= targetNum : s >= target
    case 'lte':
      return numericReady ? numVal <= targetNum : s <= target
    case 'between': {
      const [lo, hi] = target.split(',').map((p) => p.trim())
      if (!lo || !hi) return true
      if (f.kind === 'numeric' && Number.isFinite(numVal)) {
        return numVal >= Number(lo) && numVal <= Number(hi)
      }
      return s >= lo && s <= hi
    }
    case 'contains':
      return s.toLowerCase().includes(target.toLowerCase())
    case 'startsWith':
      return s.toLowerCase().startsWith(target.toLowerCase())
    case 'endsWith':
      return s.toLowerCase().endsWith(target.toLowerCase())
    case 'in': {
      const items = target.split(',').map((p) => p.trim().toLowerCase()).filter(Boolean)
      return items.includes(s.toLowerCase())
    }
    default:
      return !opRequiresValue(f.op)
  }
}

const filteredResultRows = computed(() => {
  const cols = activeTab.value?.result?.columns || []
  let rows = activeTab.value?.result?.rows || []
  if (appliedFilters.value.length > 0) {
    const colIndexMap = new Map(cols.map((c, idx) => [c.name, idx]))
    rows = rows.filter((row) =>
      appliedFilters.value.every((flt) => {
        const colIdx = colIndexMap.get(flt.column)
        if (colIdx === undefined) return true
        return matchesCellFilter(row[colIdx], flt)
      }),
    )
  }
  const q = resultFilter.value.trim().toLowerCase()
  if (!q) return rows
  return rows.filter((row) =>
    row.some((cell) => cell !== null && cell !== undefined && String(cell).toLowerCase().includes(q)),
  )
})

const table = useVueTable({
  // Getters, not snapshots: `useVueTable` re-reads these when the store
  // changes, so a new result set actually reaches the row model.
  get columns() {
    return gridColumns.value
  },
  get data() {
    return filteredResultRows.value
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

const statusBadgeTextClass = computed(() => {
  switch (statusBadge.value?.type) {
    case 'running':
      return 'text-primary'
    case 'success':
      return 'text-success'
    case 'error':
      return 'text-destructive'
    case 'cancelled':
      return 'text-warning'
    default:
      return 'text-fg-tertiary'
  }
})

const newTab = () => {
  store.createTab()
}

const closeTab = (id: string) => {
  store.closeTab(id)
}

const duplicateTab = (tab: QueryTab) => {
  const dup = store.createTab(tab.mdx, `${tab.title} (copy)`)
  toast.success(`Duplicated "${dup.title}"`)
}

const startRenameTab = (tab: QueryTab) => {
  renamingTabId.value = tab.id
  renameTabValue.value = tab.title
}

const commitRenameTab = () => {
  if (renamingTabId.value && renameTabValue.value.trim()) {
    store.renameTab(renamingTabId.value, renameTabValue.value.trim())
  }
  renamingTabId.value = null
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

const executeQuery = async (overrideMdx?: string) => {
  const tab = activeTab.value
  if (!tab) {
    toast.error('No active query tab — create one with +')
    return
  }
  const statement = (overrideMdx ?? tab.mdx ?? '').trim()
  if (!statement) {
    toast.error('Query is empty')
    return
  }
  if (tab.running) return

  resultFilter.value = ''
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
    }>('execute_mdx', { mdx: statement })
    const result = {
      columns: res.columns.map(c => ({ name: c.name, type: c.type ?? null })),
      rows: res.rows,
      rowCount: res.row_count,
      executionTimeMs: res.elapsed_ms,
      sql: res.sql,
    }
    if (store.tabs.find(t => t.id === tab.id)?.cancelled) {
      return
    }
    store.setTabResult(tab.id, result, null)
    store.addHistory({
      mdx: statement,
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
    const errorMsg = typeof e === 'string' && e ? e : (e?.message || 'Query failed')
    store.setTabResult(tab.id, null, errorMsg)
    store.addHistory({
      mdx: statement,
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

const executeSelection = () => {
  const selected = editorRef.value?.getSelectionText()?.trim()
  if (!selected) {
    toast.info('Select an MDX statement in the editor first')
    return
  }
  void executeQuery(selected)
}

const formatActiveMdx = () => {
  if (!activeTab.value?.mdx?.trim()) return
  const changed = editorRef.value?.formatMdxDocument() ?? false
  if (changed) {
    toast.success('Formatted MDX')
  }
}

const insertTemplateSnippet = (tpl: MdxSnippetTemplate) => {
  snippetsOpen.value = false
  const tab = activeTab.value
  if (!tab) {
    store.createTab(tpl.mdx, tpl.label)
    return
  }
  if (!tab.mdx.trim()) {
    store.updateTabMdx(tab.id, tpl.mdx)
    return
  }
  store.createTab(tpl.mdx, tpl.label)
  toast.success(`Opened snippet "${tpl.label}" in a new tab`)
}

const copyActiveMdx = async () => {
  const mdx = activeTab.value?.mdx
  if (!mdx?.trim()) return
  try {
    await navigator.clipboard.writeText(mdx)
    toast.success('MDX copied')
  } catch {
    toast.error('Could not copy MDX')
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

const showSql = ref(false)

async function toggleExplainMdx() {
  if (showExplain.value) {
    showExplain.value = false
    return
  }
  const mdx = activeTab.value?.mdx?.trim()
  if (!mdx) return
  showSql.value = false
  showExplain.value = true
  explainLoading.value = true
  try {
    const res = await invoke<{
      cube?: string
      backend?: string
      fact_table?: string
      effective_table?: string
      used_aggregate_table?: boolean
      has_rls?: boolean
      role?: string | null
      sql?: string
      stages?: Array<{ id: string; title: string; summary: string; detail: string }>
    }>('explain_mdx', { mdx })
    explainData.value = {
      ok: true,
      source: 'server',
      cube: res.cube || 'Cube',
      backend: res.backend || 'clickhouse',
      fact_table: res.fact_table || '',
      effective_table: res.effective_table || res.fact_table || '',
      used_aggregate_table: Boolean(res.used_aggregate_table),
      has_rls: Boolean(res.has_rls),
      role: res.role ?? null,
      sql: res.sql,
      stages: res.stages ?? [],
    }
  } catch {
    explainData.value = analyzeMdxOffline(
      mdx,
      semanticCubes.value,
      activeTab.value?.result?.sql ?? null,
    )
  } finally {
    explainLoading.value = false
  }
}

watch(
  () => activeTab.value?.id,
  () => {
    showSql.value = false
    showExplain.value = false
    explainData.value = null
    showFilterBuilder.value = false
    appliedFilters.value = []
    resultFilter.value = ''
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

const copyJson = async () => {
  const res = activeTab.value?.result
  if (!res) return
  const payload = filteredResultRows.value.map((row) =>
    Object.fromEntries(res.columns.map((c, idx) => [c.name, row[idx] ?? null])),
  )
  try {
    await navigator.clipboard.writeText(JSON.stringify(payload, null, 2))
    toast.success(`Copied ${payload.length} rows as JSON`)
  } catch {
    toast.error('Could not copy JSON')
  }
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

const openCubePivot = (payload: { cubeName: string }) => {
  initialPivotCube.value = payload.cubeName
  consoleMode.value = 'pivot'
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

const jumpToDiagnostic = (diag: MdxDiagnostic) => {
  editorRef.value?.revealLine(diag.startLine, diag.startCol)
}

const onKeydown = (e: KeyboardEvent) => {
  if ((e.metaKey || e.ctrlKey) && e.key === 'Enter' && consoleMode.value === 'console') {
    e.preventDefault()
    e.stopPropagation()
    void executeQuery()
  }
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's' && consoleMode.value === 'console') {
    e.preventDefault()
    e.stopPropagation()
    openSaveDialog()
  }
  if ((e.metaKey || e.ctrlKey) && e.shiftKey && e.key.toLowerCase() === 'f' && consoleMode.value === 'console') {
    e.preventDefault()
    e.stopPropagation()
    formatActiveMdx()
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
          <input
            v-if="renamingTabId === tab.id"
            v-model="renameTabValue"
            @click.stop
            @keydown.enter="commitRenameTab"
            @keydown.escape="renamingTabId = null"
            @blur="commitRenameTab"
            class="h-5 min-w-0 flex-1 rounded border border-input bg-background px-1 text-xs outline-none focus:ring-1 focus:ring-ring"
            :ref="(el) => { if (el) (el as HTMLInputElement).focus() }"
          />
          <span
            v-else
            @dblclick.stop="startRenameTab(tab)"
            class="flex-1 truncate text-xs"
            title="Double-click to rename tab"
          >
            {{ tab.title }}
          </span>
          <button
            @click.stop="duplicateTab(tab)"
            class="rounded p-0.5 opacity-0 hover:bg-accent group-hover:opacity-100"
            title="Duplicate tab"
          >
            <Files class="h-3 w-3" />
          </button>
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
      @open-pivot="openCubePivot"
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
              @click="executeQuery()"
              :disabled="!activeTab?.mdx?.trim() || activeTab?.running"
              class="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md bg-primary px-2.5 text-xs font-medium text-primary-foreground transition-colors hover:bg-primary/90 disabled:opacity-50"
            >
              <Play class="h-3 w-3" />
              Run
            </button>
            <button
              v-if="cursorState.hasSelection && !activeTab?.running"
              @click="executeSelection"
              data-testid="run-selection"
              class="inline-flex h-7 shrink-0 items-center gap-1 rounded-md border border-input bg-background px-2 text-xs font-medium text-foreground transition-colors hover:bg-accent"
              title="Run currently highlighted MDX selection"
            >
              <Play class="h-3 w-3 text-primary" />
              Run Selection
            </button>
            <button
              v-if="activeTab?.running"
              @click="cancelQuery"
              class="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md border border-input px-2.5 text-xs font-medium transition-colors hover:bg-accent"
            >
              <Square class="h-3 w-3" />
              Cancel
            </button>
            <button
              type="button"
              @click="formatActiveMdx"
              :disabled="!activeTab?.mdx?.trim()"
              data-testid="format-mdx"
              class="inline-flex h-7 shrink-0 items-center gap-1 rounded-md border border-input px-2 text-xs font-medium transition-colors hover:bg-accent disabled:opacity-50"
              title="Format MDX (Ctrl+Shift+F)"
            >
              <Wand2 class="h-3 w-3" />
              Format
            </button>
            <div class="relative">
              <button
                type="button"
                @click="snippetsOpen = !snippetsOpen"
                data-testid="mdx-snippets-trigger"
                class="inline-flex h-7 shrink-0 items-center gap-1 rounded-md border border-input px-2 text-xs font-medium transition-colors hover:bg-accent"
                title="Insert MDX pattern snippet"
              >
                <Code2 class="h-3 w-3" />
                Snippets
              </button>
              <div
                v-if="snippetsOpen"
                class="absolute left-0 top-8 z-30 w-72 rounded-md border border-border bg-surface p-1 shadow-lg"
                data-testid="mdx-snippets-menu"
              >
                <div class="flex items-center justify-between px-2 py-1 text-[10px] font-semibold uppercase tracking-wider text-fg-tertiary">
                  <span>MDX Templates</span>
                  <button type="button" @click="snippetsOpen = false" class="hover:text-foreground">
                    <X class="h-3 w-3" />
                  </button>
                </div>
                <button
                  v-for="tpl in MDX_SNIPPETS"
                  :key="tpl.id"
                  type="button"
                  @click="insertTemplateSnippet(tpl)"
                  class="flex w-full flex-col items-start rounded px-2 py-1.5 text-left transition-colors hover:bg-accent"
                >
                  <span class="text-xs font-medium text-foreground">{{ tpl.label }}</span>
                  <span class="text-[11px] text-fg-tertiary">{{ tpl.description }}</span>
                </button>
              </div>
            </div>
            <button
              @click="copyActiveMdx"
              :disabled="!activeTab?.mdx?.trim()"
              class="inline-flex h-7 shrink-0 items-center gap-1 rounded-md border border-input px-2 text-xs font-medium transition-colors hover:bg-accent disabled:opacity-50"
              title="Copy MDX statement"
            >
              <Copy class="h-3 w-3" />
            </button>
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
            class="inline-flex items-center gap-1.5 text-xs font-medium tabular-nums"
            :class="statusBadgeTextClass"
          >
            <Loader2 v-if="statusBadge.type === 'running'" class="h-3.5 w-3.5 animate-spin" />
            <CheckCircle2 v-else-if="statusBadge.type === 'success'" class="h-3.5 w-3.5" />
            <XCircle v-else-if="statusBadge.type === 'error'" class="h-3.5 w-3.5" />
            <span
              v-else-if="statusBadge.type === 'cancelled'"
              class="h-1.5 w-1.5 bg-warning"
            />
            <span v-else class="h-1.5 w-1.5 bg-fg-disabled" />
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

      <!-- Editor + Live Diagnostics Status Strip & Collapsible Problems Drawer -->
      <div class="flex min-h-48 flex-1 flex-col">
        <div class="min-h-0 flex-1">
          <Editor
            v-if="activeTab"
            ref="editorRef"
            :model-key="activeTab.id"
            :content="activeTab.mdx"
            :cubes="semanticCubes"
            :server-error="activeTab.error"
            language="mdx"
            @update:content="onEditorChange"
            @diagnostics="mdxDiagnostics = $event"
            @cursor-change="cursorState = $event"
          />
          <div v-else class="flex h-full items-center justify-center text-sm text-muted-foreground">
            Select or create a query tab
          </div>
        </div>
        <div
          v-if="activeTab && diagnosticsOpen && mdxDiagnostics.length > 0"
          class="max-h-32 shrink-0 overflow-y-auto border-t border-border bg-surface divide-y divide-border/60"
          data-testid="mdx-diagnostics-drawer"
        >
          <button
            v-for="(diag, di) in mdxDiagnostics"
            :key="`${diag.startLine}-${diag.startCol}-${di}`"
            type="button"
            @click="jumpToDiagnostic(diag)"
            class="flex w-full items-center justify-between gap-3 px-3 py-1 text-left text-[11px] transition-colors hover:bg-accent"
          >
            <span class="flex min-w-0 items-center gap-2">
              <XCircle
                v-if="diag.severity === 'error'"
                class="h-3 w-3 shrink-0 text-destructive"
              />
              <AlertTriangle
                v-else
                class="h-3 w-3 shrink-0 text-warning"
              />
              <span
                class="shrink-0 font-mono text-[10px] uppercase tracking-wider"
                :class="diag.severity === 'error' ? 'text-destructive' : 'text-warning'"
              >
                {{ diag.source === 'server' ? 'Server' : diag.severity }}
              </span>
              <span class="truncate text-foreground">{{ diag.message }}</span>
            </span>
            <span class="shrink-0 font-mono text-[10px] tabular-nums text-fg-tertiary">
              Ln {{ diag.startLine }}:{{ diag.startCol }}
            </span>
          </button>
        </div>
        <div
          v-if="activeTab"
          class="flex h-6 shrink-0 items-center justify-between gap-2 border-t border-border bg-surface-2/40 px-3 text-[11px]"
          data-testid="mdx-editor-statusbar"
        >
          <div class="flex min-w-0 items-center gap-2">
            <template v-if="mdxDiagnostics.length > 0">
              <button
                type="button"
                @click="diagnosticsOpen = !diagnosticsOpen"
                :aria-expanded="diagnosticsOpen"
                data-testid="mdx-diagnostics-toggle"
                class="inline-flex shrink-0 items-center gap-1.5 font-medium tabular-nums transition-colors hover:underline"
                :class="mdxErrorCount > 0 ? 'text-destructive' : 'text-warning'"
                title="Toggle MDX diagnostics list"
              >
                <XCircle v-if="mdxErrorCount > 0" class="h-3 w-3 shrink-0" />
                <AlertTriangle v-else class="h-3 w-3 shrink-0" />
                <span>
                  <template v-if="mdxErrorCount > 0">{{ mdxErrorCount }} error{{ mdxErrorCount === 1 ? '' : 's' }}</template>
                  <template v-if="mdxErrorCount > 0 && mdxWarningCount > 0"> · </template>
                  <template v-if="mdxWarningCount > 0">{{ mdxWarningCount }} warning{{ mdxWarningCount === 1 ? '' : 's' }}</template>
                </span>
                <ChevronUp v-if="diagnosticsOpen" class="h-3 w-3 shrink-0" />
                <ChevronDown v-else class="h-3 w-3 shrink-0" />
              </button>
              <button
                type="button"
                @click="jumpToDiagnostic(mdxDiagnostics[0])"
                class="min-w-0 truncate text-left text-fg-secondary transition-colors hover:text-foreground hover:underline"
                :title="`Click to jump to line ${mdxDiagnostics[0].startLine}:${mdxDiagnostics[0].startCol}`"
              >
                L{{ mdxDiagnostics[0].startLine }}:{{ mdxDiagnostics[0].startCol }} · {{ mdxDiagnostics[0].message }}
              </button>
            </template>
            <span v-else class="inline-flex items-center gap-1.5 text-fg-tertiary">
              <CheckCircle2 class="h-3 w-3 text-success" />
              MDX syntax valid · Ctrl+Enter Run · Ctrl+Shift+F Format
            </span>
          </div>
          <span class="shrink-0 font-mono text-[11px] tabular-nums text-fg-tertiary">
            Ln {{ cursorState.line }}, Col {{ cursorState.col }}
          </span>
        </div>
      </div>

      <!-- Results -->
      <div class="flex min-h-64 flex-1 flex-col border-t">
        <div class="flex h-8 items-center justify-between gap-2 border-b px-3">
          <span class="text-xs font-semibold uppercase tracking-wider text-muted-foreground">Results</span>
          <div class="flex items-center gap-1">
            <div v-if="activeTab?.result && !showSql" class="relative mr-1 hidden sm:flex items-center">
              <Search class="pointer-events-none absolute left-1.5 h-3 w-3 text-muted-foreground" />
              <input
                v-model="resultFilter"
                type="text"
                placeholder="Filter rows..."
                aria-label="Filter result rows"
                class="h-6 w-36 rounded border border-input bg-background pl-6 pr-5 text-[11px] outline-none placeholder:text-muted-foreground focus:ring-1 focus:ring-ring"
              />
              <button
                v-if="resultFilter"
                type="button"
                @click="resultFilter = ''"
                class="absolute right-1 text-muted-foreground hover:text-foreground"
                aria-label="Clear result filter"
              >
                <X class="h-3 w-3" />
              </button>
            </div>
            <button
              v-if="activeTab?.result"
              type="button"
              @click="showFilterBuilder = !showFilterBuilder"
              :aria-pressed="showFilterBuilder"
              data-testid="toggle-filter-builder"
              class="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-xs transition-colors hover:bg-accent"
              :class="showFilterBuilder || appliedFilters.length > 0 ? 'bg-accent font-medium text-primary' : 'text-muted-foreground'"
              title="Toggle structured column Filter Builder"
            >
              <SlidersHorizontal class="h-3 w-3" />
              Filter{{ appliedFilters.length > 0 ? ` (${appliedFilters.length})` : '' }}
            </button>
            <button
              v-if="activeTab?.mdx?.trim()"
              type="button"
              @click="toggleExplainMdx"
              :aria-pressed="showExplain"
              data-testid="toggle-explain"
              class="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-xs transition-colors hover:bg-accent"
              :class="showExplain ? 'bg-accent font-medium text-primary' : 'text-muted-foreground'"
              title="Inspect MDX AST -> OLAP IR (+RLS) -> Aggregate Routing -> Dialect SQL"
            >
              <Layers class="h-3 w-3" />
              Explain
            </button>
            <button
              v-if="activeTab?.result"
              @click="showExplain = false; showSql = !showSql"
              :aria-pressed="showSql"
              data-testid="toggle-sql"
              class="rounded px-1.5 py-0.5 text-xs transition-colors hover:bg-accent"
              :class="showSql ? 'bg-accent font-medium' : 'text-muted-foreground'"
              title="Toggle the generated ClickHouse SQL"
            >
              {{ showSql ? 'Grid' : 'SQL' }}
            </button>
            <button
              @click="copyJson"
              :disabled="!activeTab?.result"
              class="rounded p-1 text-muted-foreground transition-colors hover:bg-accent disabled:opacity-50"
              title="Copy JSON"
            >
              <Braces class="h-3.5 w-3.5" />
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
                @click="executeQuery()"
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
              @click="executeQuery()"
              class="inline-flex items-center gap-1 rounded-md border border-input px-2 py-1 text-xs transition-colors hover:bg-accent"
            >
              <Play class="h-3 w-3" /> Run again
            </button>
          </div>
          <div v-else-if="showExplain" class="p-3 space-y-3" data-testid="mdx-explain-panel">
            <div v-if="explainLoading" class="flex items-center gap-2 text-xs text-muted-foreground">
              <Loader2 class="h-3.5 w-3.5 animate-spin" />
              Compiling MDX through AST, OLAP IR, and dialect lowering...
            </div>
            <template v-else-if="explainData">
              <div class="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border bg-muted/40 px-3 py-2 text-xs">
                <div class="flex flex-wrap items-center gap-2">
                  <span class="font-semibold text-foreground">{{ explainData.cube }}</span>
                  <span class="text-muted-foreground">· {{ explainData.backend }}</span>
                  <span class="font-mono text-muted-foreground">· table: {{ explainData.effective_table }}</span>
                  <span v-if="explainData.used_aggregate_table" class="font-medium text-success">· MV Rollup Hit</span>
                  <span v-if="explainData.has_rls" class="font-medium text-primary">· ADR-0001 RLS Active</span>
                </div>
                <span class="text-[11px] text-muted-foreground">
                  {{ explainData.source === 'server' ? 'Server Compiler' : 'Offline Preview' }}
                </span>
              </div>
              <div class="grid gap-2 md:grid-cols-2">
                <div
                  v-for="stage in explainData.stages"
                  :key="stage.id"
                  class="rounded-md border border-border bg-card p-2.5 space-y-1 text-xs"
                >
                  <div class="font-semibold text-foreground">{{ stage.title }}</div>
                  <div class="text-muted-foreground">{{ stage.summary }}</div>
                  <pre class="overflow-x-auto whitespace-pre-wrap break-words rounded border border-border/60 bg-muted/40 p-2 font-mono text-[11px] text-foreground">{{ stage.detail }}</pre>
                </div>
              </div>
            </template>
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
          <div v-else class="flex h-full flex-col min-w-0">
            <div v-if="showFilterBuilder" class="border-b p-2 bg-surface-2/40" data-testid="query-filter-builder">
              <FilterBuilder
                :columns="filterableColumns"
                :applied="appliedFilters"
                @change="appliedFilters = $event"
              />
            </div>
            <div ref="tableRef" class="flex-1 min-w-0 overflow-auto" role="table" aria-label="Query results">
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