<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import {
  ChevronLeft,
  ChevronRight,
  Code2,
  Database,
  Download,
  FileSpreadsheet,
  Filter,
  Link2,
  Loader2,
  Play,
  Plus,
  Search,
  Table2,
  X,
} from '@lucide/vue'
import type { CubeMeta } from '@/lib/mdxLanguage'
import {
  buildCompressedXlsxBytes,
  buildCrossTabMatrix,
  buildDrillthroughCsv,
  buildDrillthroughMdx,
  buildMemberLookupMdx,
  buildOdcDocument,
  buildPbidsDocument,
  buildPivotCsv,
  buildPivotMdx,
  buildPowerQueryMAuthNotes,
  buildPowerQueryMDocument,
  encodePivotShareState,
  formatFilterMemberLabel,
  hasAdditiveRowTotals,
  parseMemberLookupRows,
  sliceDrillthroughPage,
  type PivotCrossTabMatrix,
  type PivotFieldRef,
  type PivotFilterSpec,
  type PivotMemberOption,
  type PivotZoneConfig,
} from '@/lib/pivotMatrix'
import { emitWorkspaceEvent } from '@/lib/events'
import { invoke } from '@/lib/tauri'
import { useToast } from '@/composables/useToast'
import { useLogger } from '@/composables/useLogger'
import { useConnectionsStore } from '@/stores/connections'

const props = defineProps<{
  cubes: CubeMeta[]
  initialConfig?: PivotZoneConfig | null
  initialCube?: string | null
}>()

const emit = defineEmits<{
  (e: 'open-mdx', payload: { cubeName: string; mdx: string }): void
}>()

const toast = useToast()
const pivotLog = useLogger('PivotMatrix')
const connStore = useConnectionsStore()

const selectedCubeName = ref('')
const rowFields = ref<PivotFieldRef[]>([])
const colFields = ref<PivotFieldRef[]>([])
const selectedValues = ref<string[]>([])
const filters = ref<PivotFilterSpec[]>([])
const filterInput = ref('')
const filterLevelKey = ref('')
const filterMemberSearch = ref('')
const filterMemberOptions = ref<PivotMemberOption[]>([])
const loadingMembers = ref(false)
const memberLookupError = ref<string | null>(null)
const showHiddenMeasures = ref(false)
const reportTitle = ref('')
const serverUrl = ref('http://127.0.0.1:8081')

const running = ref(false)
const error = ref<string | null>(null)
const generatedMdx = ref('')
const generatedSql = ref<string | null>(null)
const executionTimeMs = ref<number | null>(null)
const matrix = ref<PivotCrossTabMatrix | null>(null)
const shareUrl = ref<string | null>(null)
const showMdxPreview = ref(false)
const pbidsProtocol = ref<'postgresql' | 'flightsql'>('postgresql')
const pqAuthMode = ref<'basic' | 'oauth' | 'anonymous'>('basic')
const showPqAuthHelp = ref(false)
const pqAuthNotes = buildPowerQueryMAuthNotes()
const drillPage = ref(1)
const drillPageSize = ref(25)

// Drillthrough drawer state
interface DrillthroughState {
  open: boolean
  loading: boolean
  error: string | null
  coordinates: string[]
  value: number | null
  mdx: string
  sql: string | null
  columns: string[]
  rows: unknown[][]
  rowCount: number
  truncated: boolean
}

const drillthrough = ref<DrillthroughState>({
  open: false,
  loading: false,
  error: null,
  coordinates: [],
  value: null,
  mdx: '',
  sql: null,
  columns: [],
  rows: [],
  rowCount: 0,
  truncated: false,
})

const currentCube = computed<CubeMeta | null>(() => {
  if (props.cubes.length === 0) return null
  return (
    props.cubes.find((c) => c.name === selectedCubeName.value) ?? props.cubes[0] ?? null
  )
})

const availableMeasures = computed(() => {
  const cube = currentCube.value
  if (!cube) return []
  return cube.measures.filter((m) => showHiddenMeasures.value || !m.hidden)
})

const hiddenMeasureCount = computed(() => {
  const cube = currentCube.value
  if (!cube) return 0
  return cube.measures.filter((m) => m.hidden).length
})

interface LevelCandidate {
  key: string
  label: string
  field: PivotFieldRef
}

const availableLevels = computed<LevelCandidate[]>(() => {
  const cube = currentCube.value
  if (!cube) return []
  const items: LevelCandidate[] = []
  for (const dim of cube.dimensions) {
    for (const hier of dim.hierarchies) {
      for (const lvl of hier.levels) {
        const useHier =
          hier.name && hier.name.trim().toLowerCase() !== dim.name.trim().toLowerCase()
            ? hier.name
            : null
        items.push({
          key: `${dim.name}::${useHier ?? ''}::${lvl.name}`,
          label: useHier ? `${dim.name}.${useHier}.${lvl.name}` : `${dim.name}.${lvl.name}`,
          field: { dimension: dim.name, ...(useHier ? { hierarchy: useHier } : {}), level: lvl.name },
        })
      }
    }
  }
  return items
})

const currentConfig = computed<PivotZoneConfig>(() => ({
  cube: currentCube.value?.name || selectedCubeName.value || 'Sales',
  rows: rowFields.value,
  columns: colFields.value,
  values: selectedValues.value,
  filters: filters.value,
}))

const selectedFilterLevel = computed<LevelCandidate | null>(() => {
  return (
    availableLevels.value.find((item) => item.key === filterLevelKey.value) ??
    availableLevels.value[0] ??
    null
  )
})

const filteredMemberOptions = computed<PivotMemberOption[]>(() => {
  const q = filterMemberSearch.value.trim().toLowerCase()
  if (!q) return filterMemberOptions.value
  return filterMemberOptions.value.filter(
    (opt) => opt.label.toLowerCase().includes(q) || opt.member.toLowerCase().includes(q),
  )
})

const pagedDrillthrough = computed(() =>
  sliceDrillthroughPage(drillthrough.value.rows, drillPage.value, drillPageSize.value),
)

watch(
  availableLevels,
  (levels) => {
    if (levels.length === 0) {
      filterLevelKey.value = ''
      filterMemberOptions.value = []
      return
    }
    if (!levels.some((l) => l.key === filterLevelKey.value)) {
      filterLevelKey.value = levels[0].key
      filterMemberOptions.value = []
      memberLookupError.value = null
    }
  },
  { immediate: true },
)

function applyConfig(cfg: PivotZoneConfig) {
  selectedCubeName.value = cfg.cube
  rowFields.value = cfg.rows.map((r) => ({ ...r }))
  colFields.value = cfg.columns.map((c) => ({ ...c }))
  selectedValues.value = [...cfg.values]
  filters.value = cfg.filters.map((f) => ({ ...f }))
}

function seedDefaultsForCube(cube: CubeMeta) {
  selectedCubeName.value = cube.name
  const visibleMeasures = cube.measures.filter((m) => !m.hidden)
  const firstMeasure = visibleMeasures[0] ?? cube.measures[0]
  selectedValues.value = firstMeasure ? [firstMeasure.name] : []

  const firstDim = cube.dimensions[0]
  const firstHier = firstDim?.hierarchies[0]
  const firstLevel = firstHier?.levels[0]
  if (firstDim && firstLevel) {
    const hier =
      firstHier.name && firstHier.name.toLowerCase() !== firstDim.name.toLowerCase()
        ? firstHier.name
        : undefined
    rowFields.value = [
      { dimension: firstDim.name, ...(hier ? { hierarchy: hier } : {}), level: firstLevel.name },
    ]
  } else {
    rowFields.value = []
  }
  colFields.value = []
  filters.value = []
}

watch(
  () => props.initialConfig,
  (cfg) => {
    if (cfg && cfg.cube) {
      applyConfig(cfg)
    }
  },
  { immediate: true },
)

watch(
  () => props.cubes,
  (cubes) => {
    if (cubes.length === 0) return
    if (props.initialConfig && props.initialConfig.cube) {
      if (!selectedCubeName.value) applyConfig(props.initialConfig)
      return
    }
    if (props.initialCube) {
      const requested = cubes.find(
        (c) => c.name.toLowerCase() === props.initialCube!.trim().toLowerCase(),
      )
      if (requested) {
        if (selectedCubeName.value !== requested.name) {
          seedDefaultsForCube(requested)
        }
        return
      }
    }
    if (!selectedCubeName.value || !cubes.some((c) => c.name === selectedCubeName.value)) {
      seedDefaultsForCube(cubes[0])
    }
  },
  { immediate: true },
)

watch(
  () => props.initialCube,
  (cubeName) => {
    if (!cubeName || props.cubes.length === 0) return
    const requested = props.cubes.find(
      (c) => c.name.toLowerCase() === cubeName.trim().toLowerCase(),
    )
    if (requested) {
      seedDefaultsForCube(requested)
    }
  },
)

onMounted(async () => {
  void connStore.ensureLoaded()
  try {
    const settings = await invoke<{ url?: string }>('get_server_settings')
    if (settings?.url) serverUrl.value = settings.url
  } catch {
    // Keep loopback default when offline or mocked.
  }
})

function onSelectCube(name: string) {
  const cube = props.cubes.find((c) => c.name === name)
  if (cube) {
    matrix.value = null
    error.value = null
    seedDefaultsForCube(cube)
  }
}

function sameField(a: PivotFieldRef, b: PivotFieldRef): boolean {
  return (
    a.dimension === b.dimension &&
    a.level === b.level &&
    (a.hierarchy ?? '') === (b.hierarchy ?? '')
  )
}

function toggleZoneField(zone: 'rows' | 'columns', field: PivotFieldRef) {
  const target = zone === 'rows' ? rowFields : colFields
  const other = zone === 'rows' ? colFields : rowFields
  const existsIdx = target.value.findIndex((f) => sameField(f, field))
  if (existsIdx >= 0) {
    target.value.splice(existsIdx, 1)
    return
  }
  // Remove from opposite axis to prevent duplicate axis membership
  const otherIdx = other.value.findIndex((f) => sameField(f, field))
  if (otherIdx >= 0) other.value.splice(otherIdx, 1)
  target.value.push({ ...field })
}

function toggleMeasure(name: string) {
  const idx = selectedValues.value.indexOf(name)
  if (idx >= 0) {
    selectedValues.value.splice(idx, 1)
  } else {
    selectedValues.value.push(name)
  }
}

function addFilterMember() {
  const raw = filterInput.value.trim()
  if (!raw) return
  if (!filters.value.some((f) => f.member === raw)) {
    filters.value.push({ member: raw })
  }
  filterInput.value = ''
}

function toggleFilterMember(member: string) {
  const existingIdx = filters.value.findIndex((f) => f.member === member)
  if (existingIdx >= 0) {
    filters.value.splice(existingIdx, 1)
  } else {
    filters.value.push({ member })
  }
}

async function fetchFilterMembers() {
  const level = selectedFilterLevel.value
  const cubeName = currentCube.value?.name || selectedCubeName.value
  if (!level || !cubeName) return
  loadingMembers.value = true
  memberLookupError.value = null
  try {
    const measureName = selectedValues.value[0] ?? availableMeasures.value[0]?.name
    const mdx = buildMemberLookupMdx(cubeName, level.field, measureName)
    const res = await invoke<{
      columns: { name: string; type?: string | null }[]
      rows: unknown[][]
    }>('execute_mdx', { mdx })
    filterMemberOptions.value = parseMemberLookupRows(res.columns, res.rows, level.field)
  } catch (e: unknown) {
    const msg =
      typeof e === 'string' && e
        ? e
        : (e as { message?: string })?.message || 'Could not load members'
    memberLookupError.value = msg
  } finally {
    loadingMembers.value = false
  }
}

function removeFilter(idx: number) {
  filters.value.splice(idx, 1)
}

async function runPivot() {
  if (selectedValues.value.length === 0) {
    toast.error('Select at least one measure in Values')
    return
  }
  const mdx = buildPivotMdx(currentConfig.value)
  generatedMdx.value = mdx
  running.value = true
  error.value = null
  try {
    const res = await invoke<{
      columns: { name: string; type?: string | null }[]
      rows: unknown[][]
      row_count: number
      elapsed_ms: number
      sql?: string
    }>('execute_mdx', { mdx })

    generatedSql.value = res.sql ?? null
    executionTimeMs.value = res.elapsed_ms
    matrix.value = buildCrossTabMatrix(
      res.columns,
      res.rows,
      currentConfig.value,
      currentCube.value?.measures ?? [],
    )
    pivotLog.trackInteraction('run-pivot', {
      target: currentConfig.value.cube,
      metadata: { rowCount: res.row_count, elapsedMs: res.elapsed_ms },
    })
    toast.success(`Pivot refreshed — ${res.row_count} source tuples in ${res.elapsed_ms}ms`)
  } catch (e: unknown) {
    const msg = typeof e === 'string' && e ? e : (e as { message?: string })?.message || 'Pivot execution failed'
    error.value = msg
    pivotLog.trackError('run-pivot', e, { fields: { cube: currentConfig.value.cube }, skipHostSink: true })
    toast.error(msg)
  } finally {
    running.value = false
  }
}

async function openDrillthroughCell(rowIdx: number, colIdx: number) {
  if (!matrix.value) return
  const rh = matrix.value.rowHeaders[rowIdx]
  const ch = matrix.value.colHeaders[colIdx]
  if (!rh || !ch) return
  const cellVal = matrix.value.cells[rowIdx]?.[colIdx] ?? null
  const coords = Array.from(new Set([...rh.coordinates, ...ch.coordinates]))
  const mdx = buildDrillthroughMdx(currentConfig.value, coords, 1000)

  drillPage.value = 1
  drillthrough.value = {
    open: true,
    loading: true,
    error: null,
    coordinates: coords,
    value: cellVal,
    mdx,
    sql: null,
    columns: [],
    rows: [],
    rowCount: 0,
    truncated: false,
  }

  try {
    const res = await invoke<{
      request_id?: string
      mdx?: string
      sql?: string | null
      columns: string[]
      rows: unknown[][]
      row_count: number
      truncated?: boolean
    }>('semantic_drillthrough', {
      payload: {
        cube: currentConfig.value.cube,
        measures: [ch.measure],
        filters: currentConfig.value.filters,
        coordinates: coords,
        max_rows: 1000,
        mdx,
      },
    })

    drillthrough.value.mdx = res.mdx ?? mdx
    drillthrough.value.sql = res.sql ?? null
    drillthrough.value.columns = res.columns ?? []
    drillthrough.value.rows = res.rows ?? []
    drillthrough.value.rowCount = res.row_count ?? res.rows?.length ?? 0
    drillthrough.value.truncated = Boolean(res.truncated)

    emitWorkspaceEvent(
      'pivot:drillthrough',
      {
        cube: currentConfig.value.cube,
        rowCount: drillthrough.value.rowCount,
        coordinates: coords,
        requestId: res.request_id ?? null,
      },
      { source: 'pivot', requestId: res.request_id ?? null },
    )
  } catch (e: unknown) {
    const msg = typeof e === 'string' && e ? e : (e as { message?: string })?.message || 'Drillthrough failed'
    drillthrough.value.error = msg
    emitWorkspaceEvent(
      'pivot:drillthrough',
      {
        cube: currentConfig.value.cube,
        rowCount: 0,
        coordinates: coords,
        error: msg,
      },
      { source: 'pivot' },
    )
  } finally {
    drillthrough.value.loading = false
  }
}

function triggerDownload(data: BlobPart, mime: string, filename: string) {
  const blob = new Blob([data], { type: mime })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = filename
  a.click()
  URL.revokeObjectURL(url)
}

async function exportXlsx() {
  if (!matrix.value) return
  const bytes = await buildCompressedXlsxBytes({
    sheetName: currentConfig.value.cube,
    matrix: matrix.value,
  })
  const buf = new ArrayBuffer(bytes.byteLength)
  new Uint8Array(buf).set(bytes)
  triggerDownload(
    buf,
    'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
    `${currentConfig.value.cube.toLowerCase()}-pivot.xlsx`,
  )
  emitWorkspaceEvent(
    'pivot:exported',
    {
      cube: currentConfig.value.cube,
      format: 'xlsx',
      rowCount: matrix.value.rowHeaders.length,
    },
    { source: 'pivot' },
  )
  toast.success('Exported compressed .xlsx workbook')
}

function resolveActiveCatalog(): string {
  return (
    currentConfig.value.catalog?.trim() ||
    connStore.activeConnection?.options?.catalog?.trim() ||
    connStore.activeConnection?.database?.trim() ||
    'FoodMart'
  )
}

function resolveServerHost(): string {
  try {
    return new URL(serverUrl.value).hostname || '127.0.0.1'
  } catch {
    return '127.0.0.1'
  }
}

function exportOdc() {
  const activeCatalog = resolveActiveCatalog()
  const odc = buildOdcDocument({
    serverUrl: serverUrl.value,
    catalog: activeCatalog,
    cube: currentConfig.value.cube,
    title: `${activeCatalog} - ${currentConfig.value.cube}`,
  })
  triggerDownload(odc, 'text/x-ms-odc', `${currentConfig.value.cube.toLowerCase()}.odc`)
  emitWorkspaceEvent(
    'pivot:exported',
    {
      cube: currentConfig.value.cube,
      format: 'odc',
    },
    { source: 'pivot' },
  )
  toast.success('Downloaded Excel .odc connection')
}

function exportPbids() {
  const activeCatalog = resolveActiveCatalog()
  const protocol = pbidsProtocol.value
  const pbids = buildPbidsDocument({
    host: resolveServerHost(),
    port: protocol === 'flightsql' ? 8815 : 5433,
    catalog: activeCatalog,
    mode: 'DirectQuery',
    protocol,
  })
  const suffix = protocol === 'flightsql' ? 'flightsql' : 'pgwire'
  triggerDownload(
    pbids,
    'application/json;charset=utf-8',
    `${activeCatalog.toLowerCase()}-${suffix}.pbids`,
  )
  emitWorkspaceEvent(
    'pivot:exported',
    {
      cube: currentConfig.value.cube,
      format: 'pbids',
    },
    { source: 'pivot' },
  )
  toast.success(
    protocol === 'flightsql'
      ? 'Downloaded Power BI Flight SQL .pbids DirectQuery bundle (:8815)'
      : 'Downloaded Power BI PG-Wire .pbids DirectQuery bundle (:5433)',
  )
}

function exportPq() {
  const activeCatalog = resolveActiveCatalog()
  const pq = buildPowerQueryMDocument({
    serverUrl: serverUrl.value,
    catalog: activeCatalog,
    cube: currentConfig.value.cube,
    rows: currentConfig.value.rows,
    columns: currentConfig.value.columns,
    values: currentConfig.value.values,
    filters: currentConfig.value.filters,
    authMode: pqAuthMode.value,
  })
  triggerDownload(
    pq,
    'text/plain;charset=utf-8',
    `${currentConfig.value.cube.toLowerCase()}-query.pq`,
  )
  emitWorkspaceEvent(
    'pivot:exported',
    {
      cube: currentConfig.value.cube,
      format: 'pq',
    },
    { source: 'pivot' },
  )
  toast.success('Downloaded Power Query M (.pq) script')
}

function exportCsv() {
  if (!matrix.value) return
  const csv = buildPivotCsv(matrix.value)
  triggerDownload(csv, 'text/csv;charset=utf-8', `${currentConfig.value.cube.toLowerCase()}-pivot.csv`)
  emitWorkspaceEvent(
    'pivot:exported',
    {
      cube: currentConfig.value.cube,
      format: 'csv',
      rowCount: matrix.value.rowHeaders.length,
    },
    { source: 'pivot' },
  )
  toast.success('Exported CSV')
}

function exportDrillthroughCsv() {
  if (drillthrough.value.columns.length === 0) return
  const csv = buildDrillthroughCsv(drillthrough.value.columns, drillthrough.value.rows)
  triggerDownload(
    csv,
    'text/csv;charset=utf-8',
    `${currentConfig.value.cube.toLowerCase()}-drillthrough.csv`,
  )
  toast.success(`Exported ${drillthrough.value.rows.length} drillthrough rows to CSV`)
}

async function createShareLink() {
  const encoded = encodePivotShareState(currentConfig.value)
  const title = reportTitle.value.trim() || `${currentConfig.value.cube} Pivot`
  let reportId: string | null = null

  try {
    const res = await invoke<{ id?: string }>('create_pivot_report', {
      payload: {
        name: title,
        ...currentConfig.value,
      },
    })
    if (res?.id) reportId = res.id
  } catch {
    // Graceful fallback: share link still encodes layout definition without cached rows.
  }

  const base = window.location.href.split('#')[0]
  const qs = reportId ? `report=${encodeURIComponent(reportId)}&pivot=${encoded}` : `pivot=${encoded}`
  const link = `${base}#/query?${qs}`
  shareUrl.value = link

  try {
    await navigator.clipboard.writeText(link)
  } catch {
    // URL banner remains copyable even if clipboard permission is restricted.
  }

  emitWorkspaceEvent(
    'pivot:shared',
    {
      cube: currentConfig.value.cube,
      reportId: reportId ?? 'state-only',
      url: link,
    },
    { source: 'pivot' },
  )
  toast.success('Share link generated (query layout only — RLS enforced on open)')
}

function formatNumber(n: number | null): string {
  if (n === null || n === undefined) return '—'
  return Number.isInteger(n) ? n.toLocaleString() : n.toLocaleString(undefined, { maximumFractionDigits: 2 })
}

function openGeneratedMdx() {
  const mdx = generatedMdx.value || buildPivotMdx(currentConfig.value)
  emit('open-mdx', { cubeName: `${currentConfig.value.cube} (Pivot MDX)`, mdx })
}
</script>

<template>
  <div class="flex flex-1 flex-col min-w-0 min-h-0 bg-background" data-testid="pivot-matrix-builder">
    <!-- Pivot Toolbar -->
    <div class="flex flex-wrap items-center justify-between gap-2 border-b px-3 py-2 bg-surface-1">
      <div class="flex items-center gap-2">
        <label class="text-xs font-medium text-muted-foreground" for="pivot-cube-select">Cube</label>
        <select
          id="pivot-cube-select"
          :value="currentCube?.name ?? ''"
          @change="onSelectCube(($event.target as HTMLSelectElement).value)"
          class="h-7 rounded-md border border-input bg-background px-2 text-xs font-medium outline-none focus:ring-1 focus:ring-ring"
        >
          <option v-if="cubes.length === 0" value="">No cubes loaded</option>
          <option v-for="cube in cubes" :key="cube.name" :value="cube.name">
            {{ cube.name }}
          </option>
        </select>

        <button
          type="button"
          data-testid="run-pivot"
          @click="runPivot"
          :disabled="running || selectedValues.length === 0"
          class="inline-flex h-7 items-center gap-1.5 whitespace-nowrap shrink-0 rounded-md bg-primary px-3 text-xs font-medium text-primary-foreground transition-colors hover:bg-primary/90 disabled:opacity-50"
        >
          <Loader2 v-if="running" class="h-3.5 w-3.5 animate-spin" />
          <Play v-else class="h-3 w-3" />
          Run Pivot
        </button>

        <button
          type="button"
          data-testid="pivot-open-mdx"
          @click="openGeneratedMdx"
          class="inline-flex h-7 items-center gap-1 whitespace-nowrap shrink-0 rounded-md border border-input px-2.5 text-xs font-medium transition-colors hover:bg-accent"
        >
          <Code2 class="h-3 w-3" />
          Open MDX
        </button>

        <button
          type="button"
          @click="showMdxPreview = !showMdxPreview"
          class="inline-flex h-7 items-center whitespace-nowrap shrink-0 rounded-md border border-input px-2 text-xs text-muted-foreground transition-colors hover:bg-accent"
        >
          {{ showMdxPreview ? 'Hide MDX' : 'Preview MDX' }}
        </button>
      </div>

      <div class="flex items-center gap-1.5">
        <button
          type="button"
          data-testid="export-pivot-xlsx"
          @click="exportXlsx"
          :disabled="!matrix"
          class="inline-flex h-7 items-center gap-1 whitespace-nowrap shrink-0 rounded-md border border-input px-2.5 text-xs font-medium transition-colors hover:bg-accent disabled:opacity-50"
          title="Export clean OOXML .xlsx workbook"
        >
          <FileSpreadsheet class="h-3.5 w-3.5 text-success" />
          .xlsx
        </button>
        <button
          type="button"
          data-testid="export-pivot-odc"
          @click="exportOdc"
          class="inline-flex h-7 items-center gap-1 whitespace-nowrap shrink-0 rounded-md border border-input px-2.5 text-xs font-medium transition-colors hover:bg-accent"
          title="Download live Microsoft Excel .odc connection"
        >
          <Table2 class="h-3.5 w-3.5 text-primary" />
          .odc
        </button>
        <div class="inline-flex items-center rounded-md border border-input bg-background">
          <select
            v-model="pbidsProtocol"
            aria-label="Power BI .pbids protocol"
            data-testid="pivot-pbids-protocol"
            class="h-7 rounded-l-md bg-transparent px-1.5 text-[11px] font-medium text-muted-foreground outline-none"
          >
            <option value="postgresql">PG :5433</option>
            <option value="flightsql">Flight :8815</option>
          </select>
          <button
            type="button"
            data-testid="export-pivot-pbids"
            @click="exportPbids"
            class="inline-flex h-7 items-center gap-1 whitespace-nowrap shrink-0 border-l border-input px-2.5 text-xs font-medium transition-colors hover:bg-accent rounded-r-md"
            title="Download Power BI DirectQuery .pbids connection bundle"
          >
            <Database class="h-3.5 w-3.5 text-primary" />
            .pbids
          </button>
        </div>
        <button
          type="button"
          data-testid="export-pivot-pq"
          @click="exportPq"
          class="inline-flex h-7 items-center gap-1 whitespace-nowrap shrink-0 rounded-md border border-input px-2.5 text-xs font-medium transition-colors hover:bg-accent"
          title="Download Excel / Power BI Power Query M (.pq) script"
        >
          <Code2 class="h-3.5 w-3.5 text-primary" />
          .pq
        </button>
        <button
          type="button"
          data-testid="toggle-pq-auth-help"
          @click="showPqAuthHelp = !showPqAuthHelp"
          class="inline-flex h-7 items-center whitespace-nowrap shrink-0 rounded-md border border-input px-2 text-[11px] text-muted-foreground transition-colors hover:bg-accent"
          title="Power Query M &amp; .mez authentication setup notes"
        >
          BI Auth
        </button>
        <button
          type="button"
          data-testid="export-pivot-csv"
          @click="exportCsv"
          :disabled="!matrix"
          class="inline-flex h-7 items-center gap-1 whitespace-nowrap shrink-0 rounded-md border border-input px-2.5 text-xs font-medium transition-colors hover:bg-accent disabled:opacity-50"
          title="Download CSV"
        >
          <Download class="h-3.5 w-3.5" />
          CSV
        </button>
        <button
          type="button"
          data-testid="share-pivot-link"
          @click="createShareLink"
          :disabled="selectedValues.length === 0"
          class="inline-flex h-7 items-center gap-1 whitespace-nowrap shrink-0 rounded-md border border-input bg-surface-2 px-2.5 text-xs font-medium transition-colors hover:bg-accent disabled:opacity-50"
          title="Generate RLS-governed share link (layout only, no cached rows)"
        >
          <Link2 class="h-3.5 w-3.5 text-primary" />
          Share Link
        </button>
      </div>
    </div>

    <!-- MDX Preview & Power Query Auth Notes & Share Banner -->
    <div v-if="showMdxPreview" class="border-b bg-surface-2 px-3 py-2">
      <pre class="overflow-x-auto font-mono text-xs text-foreground">{{ buildPivotMdx(currentConfig) }}</pre>
    </div>

    <div
      v-if="showPqAuthHelp"
      data-testid="pivot-pq-auth-help"
      class="border-b bg-surface-2 px-3 py-2 text-xs space-y-2"
    >
      <div class="flex flex-wrap items-center justify-between gap-2">
        <span class="font-medium text-foreground">Power Query M &amp; Power BI (.mez) Authentication Prompt Guide</span>
        <label class="inline-flex items-center gap-1.5 text-[11px] text-muted-foreground">
          <span>.pq template auth mode</span>
          <select
            v-model="pqAuthMode"
            class="h-6 rounded border border-input bg-background px-1.5 text-[11px] text-foreground outline-none"
          >
            <option value="basic">Basic</option>
            <option value="oauth">OIDC / Bearer SSO</option>
            <option value="anonymous">Anonymous (Dev)</option>
          </select>
        </label>
      </div>
      <div class="grid gap-2 md:grid-cols-3">
        <div
          v-for="note in pqAuthNotes"
          :key="note.mode"
          class="rounded border border-border bg-background p-2 space-y-1"
        >
          <div class="font-medium text-foreground">{{ note.label }}</div>
          <p class="text-[11px] text-muted-foreground">{{ note.powerBiPrompt }}</p>
          <p class="font-mono text-[10px] text-muted-foreground">{{ note.serverRequirement }}</p>
        </div>
      </div>
    </div>

    <div
      v-if="shareUrl"
      data-testid="pivot-share-url"
      class="flex items-center justify-between gap-2 border-b bg-surface-2 px-3 py-1.5 text-xs"
    >
      <div class="flex items-center gap-2 min-w-0">
        <span class="shrink-0 font-medium text-primary">Governed Share Link:</span>
        <input
          :value="shareUrl"
          readonly
          class="h-6 min-w-0 flex-1 rounded border border-input bg-background px-2 font-mono text-[11px]"
        />
      </div>
      <span class="shrink-0 text-[11px] text-muted-foreground">Re-evaluates under viewer RLS</span>
    </div>

    <!-- Field Catalog + 4-Zone Shelf -->
    <div class="grid grid-cols-1 lg:grid-cols-12 border-b bg-surface-1">
      <!-- Field Catalog -->
      <div class="lg:col-span-4 border-b lg:border-b-0 lg:border-r p-3 space-y-2.5 max-h-64 overflow-y-auto">
        <div class="flex items-center justify-between">
          <span class="text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">Measures</span>
          <button
            v-if="hiddenMeasureCount > 0"
            type="button"
            @click="showHiddenMeasures = !showHiddenMeasures"
            class="text-[11px] text-muted-foreground hover:text-foreground"
          >
            {{ showHiddenMeasures ? 'Hide helpers' : `Show ${hiddenMeasureCount} hidden` }}
          </button>
        </div>
        <div class="flex flex-wrap gap-1.5">
          <button
            v-for="m in availableMeasures"
            :key="m.name"
            type="button"
            @click="toggleMeasure(m.name)"
            class="inline-flex items-center gap-1 rounded border px-2 py-0.5 text-xs transition-colors"
            :class="selectedValues.includes(m.name)
              ? 'border-primary bg-primary/10 text-primary font-medium'
              : 'border-border bg-background text-foreground hover:bg-accent'"
          >
            <span>{{ m.name }}</span>
            <span v-if="m.folder" class="text-[10px] text-muted-foreground">({{ m.folder }})</span>
          </button>
        </div>

        <div class="pt-1">
          <span class="text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">Dimensions &amp; Levels</span>
          <div class="mt-1.5 space-y-1">
            <div
              v-for="item in availableLevels"
              :key="item.key"
              class="flex items-center justify-between gap-2 rounded border border-border/70 bg-background px-2 py-1 text-xs"
            >
              <span class="truncate font-medium">{{ item.label }}</span>
              <div class="flex items-center gap-1 shrink-0">
                <button
                  type="button"
                  @click="toggleZoneField('rows', item.field)"
                  class="rounded border border-border px-1.5 py-0.5 text-[10px] font-medium hover:bg-accent"
                  :class="rowFields.some((f) => sameField(f, item.field)) ? 'bg-primary text-primary-foreground border-primary' : 'text-muted-foreground'"
                >
                  +Row
                </button>
                <button
                  type="button"
                  @click="toggleZoneField('columns', item.field)"
                  class="rounded border border-border px-1.5 py-0.5 text-[10px] font-medium hover:bg-accent"
                  :class="colFields.some((f) => sameField(f, item.field)) ? 'bg-primary text-primary-foreground border-primary' : 'text-muted-foreground'"
                >
                  +Col
                </button>
              </div>
            </div>
          </div>
        </div>
      </div>

      <!-- 4 Zones: Filters, Columns, Rows, Values -->
      <div class="lg:col-span-8 grid grid-cols-1 sm:grid-cols-2 gap-2.5 p-3">
        <!-- Zone 1: Filters -->
        <div class="rounded-md border border-border bg-background p-2 space-y-1.5" data-testid="pivot-zone-filters">
          <div class="flex items-center justify-between text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
            <span class="inline-flex items-center gap-1"><Filter class="h-3 w-3" /> Filters</span>
            <span>{{ filters.length }}</span>
          </div>
          <div class="flex flex-wrap gap-1 min-h-6">
            <span
              v-for="(flt, idx) in filters"
              :key="flt.member"
              :title="flt.member"
              class="inline-flex items-center gap-1 rounded border border-border bg-surface-2 px-1.5 py-0.5 text-[11px]"
            >
              {{ formatFilterMemberLabel(flt.member) }}
              <button type="button" @click="removeFilter(idx)" class="text-muted-foreground hover:text-destructive">
                <X class="h-3 w-3" />
              </button>
            </span>
          </div>

          <!-- Metadata Member Picker -->
          <div v-if="availableLevels.length > 0" class="flex items-center gap-1 pt-0.5">
            <select
              v-model="filterLevelKey"
              data-testid="pivot-filter-level-select"
              @change="filterMemberOptions = []; memberLookupError = null"
              class="h-6 max-w-36 rounded border border-input bg-background px-1.5 text-[11px] outline-none focus:ring-1 focus:ring-ring"
            >
              <option v-for="lvl in availableLevels" :key="lvl.key" :value="lvl.key">
                {{ lvl.label }}
              </option>
            </select>
            <input
              v-model="filterMemberSearch"
              data-testid="pivot-filter-member-search"
              placeholder="Search members..."
              class="h-6 min-w-0 flex-1 rounded border border-input bg-background px-2 text-[11px] outline-none focus:ring-1 focus:ring-ring"
            />
            <button
              type="button"
              data-testid="pivot-fetch-members"
              @click="fetchFilterMembers"
              :disabled="loadingMembers"
              class="inline-flex h-6 items-center gap-1 whitespace-nowrap shrink-0 rounded border border-input bg-surface-2 px-2 text-[11px] font-medium hover:bg-accent disabled:opacity-50"
            >
              <Loader2 v-if="loadingMembers" class="h-3 w-3 animate-spin" />
              <Search v-else class="h-3 w-3" />
              Members
            </button>
          </div>
          <div v-if="memberLookupError" class="text-[10px] text-destructive">
            {{ memberLookupError }}
          </div>
          <div
            v-if="filterMemberOptions.length > 0"
            data-testid="pivot-member-picker-list"
            class="flex max-h-24 flex-wrap gap-1 overflow-y-auto rounded border border-border/70 bg-surface-1 p-1.5"
          >
            <button
              v-for="opt in filteredMemberOptions"
              :key="opt.member"
              type="button"
              @click="toggleFilterMember(opt.member)"
              class="rounded border px-1.5 py-0.5 text-[11px] transition-colors"
              :class="filters.some((f) => f.member === opt.member)
                ? 'border-primary bg-primary/10 text-primary font-medium'
                : 'border-border bg-background text-foreground hover:bg-accent'"
            >
              {{ opt.label }}
            </button>
            <span v-if="filteredMemberOptions.length === 0" class="text-[10px] text-muted-foreground">
              No members match "{{ filterMemberSearch }}"
            </span>
          </div>

          <form @submit.prevent="addFilterMember" class="flex gap-1">
            <input
              v-model="filterInput"
              placeholder="Manual MDX: [Store].[Country].[USA]"
              class="h-6 min-w-0 flex-1 rounded border border-input bg-background px-2 font-mono text-[11px] outline-none focus:ring-1 focus:ring-ring"
            />
            <button
              type="submit"
              class="inline-flex h-6 items-center rounded border border-input px-2 text-[11px] hover:bg-accent"
            >
              <Plus class="h-3 w-3" />
            </button>
          </form>
        </div>

        <!-- Zone 2: Columns -->
        <div class="rounded-md border border-border bg-background p-2 space-y-1.5" data-testid="pivot-zone-columns">
          <div class="flex items-center justify-between text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
            <span>Columns</span>
            <span>{{ colFields.length }}</span>
          </div>
          <div class="flex flex-wrap gap-1 min-h-8">
            <span
              v-for="(cf, idx) in colFields"
              :key="`${cf.dimension}-${cf.level}`"
              class="inline-flex items-center gap-1 rounded border border-border bg-surface-2 px-2 py-0.5 text-xs"
            >
              {{ cf.dimension }}.{{ cf.level }}
              <button type="button" @click="colFields.splice(idx, 1)" class="text-muted-foreground hover:text-destructive">
                <X class="h-3 w-3" />
              </button>
            </span>
            <span v-if="colFields.length === 0" class="text-[11px] text-muted-foreground">Measures across columns</span>
          </div>
        </div>

        <!-- Zone 3: Rows -->
        <div class="rounded-md border border-border bg-background p-2 space-y-1.5" data-testid="pivot-zone-rows">
          <div class="flex items-center justify-between text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
            <span>Rows</span>
            <span>{{ rowFields.length }}</span>
          </div>
          <div class="flex flex-wrap gap-1 min-h-8">
            <span
              v-for="(rf, idx) in rowFields"
              :key="`${rf.dimension}-${rf.level}`"
              class="inline-flex items-center gap-1 rounded border border-border bg-surface-2 px-2 py-0.5 text-xs"
            >
              {{ rf.dimension }}.{{ rf.level }}
              <button type="button" @click="rowFields.splice(idx, 1)" class="text-muted-foreground hover:text-destructive">
                <X class="h-3 w-3" />
              </button>
            </span>
            <span v-if="rowFields.length === 0" class="text-[11px] text-muted-foreground">Add row dimensions from left</span>
          </div>
        </div>

        <!-- Zone 4: Values -->
        <div class="rounded-md border border-border bg-background p-2 space-y-1.5" data-testid="pivot-zone-values">
          <div class="flex items-center justify-between text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
            <span>Values (Measures)</span>
            <span>{{ selectedValues.length }}</span>
          </div>
          <div class="flex flex-wrap gap-1 min-h-8">
            <span
              v-for="mName in selectedValues"
              :key="mName"
              class="inline-flex items-center gap-1 rounded border border-primary/40 bg-primary/10 px-2 py-0.5 text-xs font-medium text-primary"
            >
              {{ mName }}
              <button type="button" @click="toggleMeasure(mName)" class="hover:text-destructive">
                <X class="h-3 w-3" />
              </button>
            </span>
            <span v-if="selectedValues.length === 0" class="text-[11px] text-warning">Select at least one measure</span>
          </div>
        </div>
      </div>
    </div>

    <!-- Cross-Tab Matrix Viewport + Drillthrough Drawer -->
    <div class="flex flex-1 min-h-0 relative overflow-hidden">
      <div class="flex-1 overflow-auto p-3">
        <div v-if="error" class="rounded-md border border-destructive/30 bg-destructive/10 p-3 text-xs text-destructive">
          {{ error }}
        </div>
        <div
          v-else-if="!matrix"
          class="flex h-full min-h-48 flex-col items-center justify-center gap-2 text-sm text-muted-foreground"
        >
          <Table2 class="h-7 w-7 opacity-40" />
          <p>Arrange Rows, Columns, Filters, and Values, then click <strong>Run Pivot</strong>.</p>
          <p class="text-xs">Click any numeric cell in the cross-tab to inspect raw rows via governed DRILLTHROUGH.</p>
        </div>
        <div v-else class="space-y-2">
          <div class="flex items-center justify-between text-xs text-muted-foreground">
            <span>
              {{ matrix.rowHeaders.length }} row groups × {{ matrix.colHeaders.length }} columns
              <span v-if="executionTimeMs !== null" class="ml-2">· {{ executionTimeMs }}ms</span>
            </span>
            <span class="text-[11px]">Click any cell for raw row DRILLTHROUGH</span>
          </div>

          <div class="overflow-x-auto rounded-md border border-border">
            <table class="w-full border-collapse text-xs" data-testid="pivot-crosstab-table">
              <thead class="bg-surface-2">
                <tr class="border-b border-border">
                  <th
                    v-for="label in matrix.rowFieldLabels"
                    :key="label"
                    class="border-r border-border px-3 py-2 text-left text-[11px] font-semibold uppercase tracking-wider text-muted-foreground"
                  >
                    {{ label }}
                  </th>
                  <th
                    v-for="ch in matrix.colHeaders"
                    :key="ch.key"
                    class="border-r border-border px-3 py-2 text-right text-[11px] font-semibold uppercase tracking-wider text-muted-foreground last:border-r-0"
                  >
                    {{ ch.displayLabel }}
                  </th>
                  <th
                    v-if="hasAdditiveRowTotals(matrix)"
                    class="px-3 py-2 text-right text-[11px] font-semibold uppercase tracking-wider text-foreground"
                  >
                    Total
                  </th>
                </tr>
              </thead>
              <tbody>
                <tr
                  v-for="(rh, rIdx) in matrix.rowHeaders"
                  :key="rh.key"
                  class="border-b border-border/60 hover:bg-accent/30"
                >
                  <td
                    v-for="(lbl, lIdx) in rh.labels"
                    :key="lIdx"
                    class="border-r border-border/60 px-3 py-1.5 font-medium text-foreground"
                  >
                    {{ lbl }}
                  </td>
                  <td
                    v-for="(ch, cIdx) in matrix.colHeaders"
                    :key="ch.key"
                    class="border-r border-border/60 px-2 py-1 text-right tabular-nums last:border-r-0"
                  >
                    <button
                      type="button"
                      data-testid="pivot-cell"
                      @click="openDrillthroughCell(rIdx, cIdx)"
                      class="w-full rounded px-1.5 py-0.5 text-right tabular-nums transition-colors hover:bg-primary/15 hover:text-primary"
                      :title="`Drillthrough: ${[...rh.coordinates, ...ch.coordinates].join(', ') || 'cell'}`"
                    >
                      {{ formatNumber(matrix.cells[rIdx]?.[cIdx] ?? null) }}
                    </button>
                  </td>
                  <td
                    v-if="hasAdditiveRowTotals(matrix)"
                    class="bg-surface-1 px-3 py-1.5 text-right font-semibold tabular-nums text-foreground"
                  >
                    {{ formatNumber(matrix.rowTotals[rIdx] ?? null) }}
                  </td>
                </tr>
              </tbody>
              <tfoot v-if="matrix.rowHeaders.length > 1" class="bg-surface-2 font-semibold">
                <tr class="border-t border-border">
                  <td
                    :colspan="matrix.rowFieldLabels.length"
                    class="border-r border-border px-3 py-2 text-left text-foreground"
                  >
                    Grand Total
                  </td>
                  <td
                    v-for="(tot, cIdx) in matrix.colTotals"
                    :key="cIdx"
                    class="border-r border-border px-3 py-2 text-right tabular-nums text-foreground last:border-r-0"
                    :title="tot === null ? 'Total omitted for non-additive or ratio metric' : undefined"
                  >
                    {{ formatNumber(tot) }}
                  </td>
                  <td
                    v-if="hasAdditiveRowTotals(matrix)"
                    class="px-3 py-2 text-right tabular-nums text-primary"
                  >
                    {{ formatNumber(matrix.grandTotal) }}
                  </td>
                </tr>
              </tfoot>
            </table>
          </div>
          <p
            v-if="matrix.hasNonAdditiveMeasures"
            class="mt-2 text-[11px] text-muted-foreground"
          >
            Totals are omitted for non-additive metrics (AVG, COUNT DISTINCT, MIN/MAX, semi-additive balances, and calculated ratios) to avoid summing values that cannot re-aggregate client-side.
          </p>
        </div>
      </div>

      <!-- Cell Drillthrough Drawer -->
      <div
        v-if="drillthrough.open"
        data-testid="drillthrough-drawer"
        class="w-96 flex-shrink-0 border-l bg-surface-1 flex flex-col min-h-0"
      >
        <div class="flex items-center justify-between border-b px-3 py-2">
          <div>
            <h3 class="text-xs font-semibold flex items-center gap-1.5">
              <Search class="h-3.5 w-3.5 text-primary" />
              Cell Drillthrough
            </h3>
            <p class="text-[11px] text-muted-foreground tabular-nums">
              Cell value: {{ formatNumber(drillthrough.value) }} · {{ drillthrough.rowCount }} source rows
            </p>
          </div>
          <button
            type="button"
            data-testid="close-drillthrough"
            @click="drillthrough.open = false"
            class="rounded p-1 text-muted-foreground hover:bg-accent"
          >
            <X class="h-4 w-4" />
          </button>
        </div>

        <div class="border-b bg-surface-2 px-3 py-2 space-y-1">
          <div class="text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">Coordinates</div>
          <div class="flex flex-wrap gap-1">
            <span
              v-for="coord in drillthrough.coordinates"
              :key="coord"
              class="rounded border border-border bg-background px-1.5 py-0.5 font-mono text-[10px]"
            >
              {{ coord }}
            </span>
          </div>
        </div>

        <div class="flex-1 overflow-auto p-3 space-y-3">
          <div v-if="drillthrough.loading" class="flex items-center gap-2 text-xs text-muted-foreground">
            <Loader2 class="h-3.5 w-3.5 animate-spin" /> Running governed DRILLTHROUGH...
          </div>
          <div
            v-else-if="drillthrough.error"
            class="rounded border border-destructive/30 bg-destructive/10 p-2 text-xs text-destructive"
          >
            {{ drillthrough.error }}
          </div>
          <template v-else>
            <div v-if="drillthrough.truncated" class="rounded border border-warning/40 bg-warning/10 px-2 py-1 text-[11px] text-warning">
              Result truncated at MAXROWS limit.
            </div>
            <div class="flex flex-wrap items-center justify-between gap-2 text-[11px] text-muted-foreground">
              <span class="tabular-nums">
                Showing {{ pagedDrillthrough.startRow }}–{{ pagedDrillthrough.endRow }} of {{ pagedDrillthrough.total }}
              </span>
              <div class="flex items-center gap-1">
                <select
                  v-model.number="drillPageSize"
                  data-testid="drillthrough-page-size"
                  @change="drillPage = 1"
                  class="h-6 rounded border border-input bg-background px-1.5 text-[11px] outline-none"
                >
                  <option :value="25">25 / page</option>
                  <option :value="50">50 / page</option>
                  <option :value="100">100 / page</option>
                </select>
                <button
                  type="button"
                  data-testid="drillthrough-prev-page"
                  :disabled="pagedDrillthrough.page <= 1"
                  @click="drillPage = pagedDrillthrough.page - 1"
                  class="inline-flex h-6 w-6 items-center justify-center rounded border border-input hover:bg-accent disabled:opacity-40"
                >
                  <ChevronLeft class="h-3.5 w-3.5" />
                </button>
                <span class="px-1 tabular-nums">
                  {{ pagedDrillthrough.page }}/{{ pagedDrillthrough.pageCount }}
                </span>
                <button
                  type="button"
                  data-testid="drillthrough-next-page"
                  :disabled="pagedDrillthrough.page >= pagedDrillthrough.pageCount"
                  @click="drillPage = pagedDrillthrough.page + 1"
                  class="inline-flex h-6 w-6 items-center justify-center rounded border border-input hover:bg-accent disabled:opacity-40"
                >
                  <ChevronRight class="h-3.5 w-3.5" />
                </button>
                <button
                  type="button"
                  data-testid="export-drillthrough-csv"
                  :disabled="drillthrough.rows.length === 0"
                  @click="exportDrillthroughCsv"
                  class="inline-flex h-6 items-center gap-1 rounded border border-input px-2 text-[11px] font-medium text-foreground hover:bg-accent disabled:opacity-40"
                >
                  <Download class="h-3 w-3" />
                  CSV
                </button>
              </div>
            </div>
            <div class="overflow-x-auto rounded border border-border">
              <table class="w-full border-collapse text-[11px]">
                <thead class="bg-surface-2">
                  <tr>
                    <th
                      v-for="col in drillthrough.columns"
                      :key="col"
                      class="border-b border-r border-border px-2 py-1 text-left font-medium text-muted-foreground last:border-r-0"
                    >
                      {{ col }}
                    </th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-for="(r, idx) in pagedDrillthrough.items" :key="idx" class="border-b border-border/50">
                    <td
                      v-for="(cell, ci) in r"
                      :key="ci"
                      class="border-r border-border/40 px-2 py-1 tabular-nums last:border-r-0"
                    >
                      {{ cell === null || cell === undefined ? '—' : String(cell) }}
                    </td>
                  </tr>
                  <tr v-if="pagedDrillthrough.items.length === 0">
                    <td :colspan="Math.max(1, drillthrough.columns.length)" class="px-2 py-3 text-center text-muted-foreground">
                      No matching rows returned.
                    </td>
                  </tr>
                </tbody>
              </table>
            </div>
            <div v-if="drillthrough.sql" class="space-y-1">
              <div class="text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">Executed SQL</div>
              <pre class="overflow-x-auto rounded border border-border bg-background p-2 font-mono text-[10px]">{{ drillthrough.sql }}</pre>
            </div>
          </template>
        </div>
      </div>
    </div>
  </div>
</template>
