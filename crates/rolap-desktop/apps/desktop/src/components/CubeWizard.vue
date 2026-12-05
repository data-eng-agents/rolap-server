<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import {
  AlertCircle,
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  Box,
  Check,
  CheckCircle,
  Code2,
  Columns3,
  Copy,
  Database,
  Eye,
  GitBranch,
  Layers,
  Plus,
  RefreshCw,
  Search,
  Sparkles,
  Table2,
  Trash2,
  Upload,
  Wand2,
  X,
} from '@lucide/vue'
import {
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogOverlay,
  DialogPortal,
  DialogRoot,
  DialogTitle,
} from 'reka-ui'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import { useToast } from '@/composables/useToast'
import {
  classifyRawColumn,
  generateCubeYaml,
  humanizeIdentifier,
  inferTimePart,
  parseManualColumns,
  parseSqlSelectToDraft,
  suggestCubeName,
  suggestJoinColumns,
  suggestLevelsFromColumns,
  suggestMeasureFromColumn,
  suggestSchemaFilePath,
  validateWizardDraft,
  type PreviewTableResult,
  type RawColumnInfo,
  type RawTableInfo,
  type SourceSummary,
  type WizardCubeDraft,
  type WizardDimensionDraft,
} from '@/lib/cubeWizard'
import { dispatchClientEvent } from '@/lib/eventDispatcher'
import { invoke, isTauriRuntime } from '@/lib/tauri'
import { useLogger } from '@/composables/useLogger'
import { useSchemaStore, type ValidationCheck } from '@/stores/schema'

const props = defineProps<{
  open: boolean
  initialDatasource?: string
}>()

const emit = defineEmits<{
  'update:open': [open: boolean]
  created: [payload: { path: string; cubeName: string; deployed: boolean; content: string }]
}>()

const toast = useToast()
const schemaStore = useSchemaStore()
const wizardLog = useLogger('CubeWizard')

// --- Left Pane: Sources, Tables, Columns, Sample Preview -------------------
const sources = ref<SourceSummary[]>([])
const selectedSource = ref('')
const sourcesLoading = ref(false)
const sourcesError = ref<string | null>(null)
const runtimeNotice = ref<string | null>(null)

const schemasList = ref<string[]>([])
const schemaFilter = ref('')
const tableSearch = ref('')
const tables = ref<RawTableInfo[]>([])
const manualTables = ref<RawTableInfo[]>([])
const tablesLoading = ref(false)
const tablesError = ref<string | null>(null)

const selectedTable = ref<RawTableInfo | null>(null)
const inspectorTab = ref<'columns' | 'preview'>('columns')

const columnsCache = ref<Record<string, RawColumnInfo[]>>({})
const columnsLoading = ref(false)
const columnsError = ref<string | null>(null)

const previewCache = ref<Record<string, PreviewTableResult>>({})
const previewLoading = ref(false)
const previewError = ref<string | null>(null)

const showManualForm = ref(false)
const manualTableName = ref('')
const manualColumnsInput = ref(
  'order_id:BIGINT\ncustomer_id:BIGINT\nproduct_id:BIGINT\norder_ts:TIMESTAMP\nline_total:DECIMAL(12,2)',
)

const showSqlImport = ref(false)
const sqlImportText = ref(
  'SELECT\n  p.category,\n  f.sales_channel,\n  SUM(f.net_amount) AS revenue,\n  COUNT(DISTINCT f.order_id) AS orders\nFROM sales.orders f\nLEFT JOIN sales.dim_product p ON f.product_id = p.id\nGROUP BY p.category, f.sales_channel',
)
const sqlImportWarnings = ref<string[]>([])

// --- Right Pane: 4-Step Cube Designer -------------------------------------
type WizardStep = 1 | 2 | 3 | 4
const currentStep = ref<WizardStep>(1)
const filePathEdited = ref(false)
const creating = ref(false)
const preflightLoading = ref(false)
const preflightChecks = ref<ValidationCheck[] | null>(null)
const preflightDegraded = ref(false)
const preflightError = ref<string | null>(null)

const draft = reactive<WizardCubeDraft>({
  name: 'NewCube',
  description: '',
  datasource: '',
  factTable: '',
  grain: 'one row per event',
  defaultMeasure: '',
  filePath: 'schemas/new_cube.yaml',
  measures: [],
  dimensions: [],
})

const importSqlSelect = () => {
  try {
    const res = parseSqlSelectToDraft(sqlImportText.value, {
      datasource: selectedSource.value || draft.datasource || 'default',
    })
    draft.name = res.draft.name
    draft.description = res.draft.description
    draft.datasource = res.draft.datasource
    draft.factTable = res.draft.factTable
    draft.grain = res.draft.grain
    draft.defaultMeasure = res.draft.defaultMeasure
    if (!filePathEdited.value) {
      draft.filePath = res.draft.filePath
    }
    draft.measures = res.draft.measures
    draft.dimensions = res.draft.dimensions
    sqlImportWarnings.value = res.warnings
    showSqlImport.value = false
    currentStep.value = 2
    dispatchClientEvent({
      eventType: 'sql_view_imported',
      category: 'wizard',
      target: draft.name,
      detail: `Imported SQL SELECT over ${draft.factTable}: ${draft.measures.length} measures, ${draft.dimensions.length} dimensions`,
    })
    toast.success(`Imported '${draft.name}' from SQL SELECT`)
  } catch (e: any) {
    const msg = typeof e === 'string' ? e : e?.message || 'Failed to parse SQL SELECT'
    dispatchClientEvent({
      eventType: 'sql_view_imported',
      status: 'error',
      category: 'wizard',
      target: 'sql_import',
      detail: msg,
    })
    toast.error(msg)
  }
}

const uid = (prefix: string) =>
  `${prefix}_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 6)}`

const tableKey = (source: string, fullName: string) => `${source}::${fullName}`

const allTables = computed<RawTableInfo[]>(() => {
  const byName = new Map<string, RawTableInfo>()
  for (const t of tables.value) byName.set(t.full_name, t)
  for (const t of manualTables.value) byName.set(t.full_name, t)
  return Array.from(byName.values())
})

const filteredTables = computed(() => {
  const q = tableSearch.value.trim().toLowerCase()
  return allTables.value.filter((t) => {
    if (schemaFilter.value && t.schema !== schemaFilter.value) return false
    if (q && !t.full_name.toLowerCase().includes(q) && !t.table_type.toLowerCase().includes(q)) {
      return false
    }
    return true
  })
})

const selectedTableColumns = computed<RawColumnInfo[]>(() => {
  if (!selectedTable.value) return []
  return columnsCache.value[tableKey(selectedSource.value || 'manual', selectedTable.value.full_name)] ?? []
})

const selectedTablePreview = computed<PreviewTableResult | null>(() => {
  if (!selectedTable.value) return null
  return previewCache.value[tableKey(selectedSource.value, selectedTable.value.full_name)] ?? null
})

const factTableColumns = computed<RawColumnInfo[]>(() => {
  if (!draft.factTable.trim()) return []
  const bySelected = columnsCache.value[tableKey(selectedSource.value || 'manual', draft.factTable)]
  if (bySelected?.length) return bySelected
  const suffix = `::${draft.factTable}`
  for (const [k, cols] of Object.entries(columnsCache.value)) {
    if (k.endsWith(suffix) && cols.length) return cols
  }
  return []
})

const quickAddFactColumns = computed(() => {
  const usedCols = new Set(
    draft.measures.filter((m) => !m.calculated).map((m) => m.column.toLowerCase()),
  )
  return factTableColumns.value.filter((col) => {
    if (usedCols.has(col.name.toLowerCase())) return false
    const role = classifyRawColumn(col)
    return role === 'numeric' || role === 'id'
  })
})

const validation = computed(() => validateWizardDraft(draft))
const generatedYaml = computed(() => generateCubeYaml(draft))

const assignedRoleForTable = (fullName: string): 'fact' | 'dimension' | null => {
  if (draft.factTable && draft.factTable === fullName) return 'fact'
  if (draft.dimensions.some((d) => !d.degenerate && d.table === fullName)) return 'dimension'
  return null
}

// Keep output file path synced to cube name until the user edits it manually.
watch(
  () => draft.name,
  (nextName) => {
    if (!filePathEdited.value) {
      draft.filePath = suggestSchemaFilePath(nextName)
    }
  },
)

// --- Source & Catalog Introspection ---------------------------------------
const loadSources = async () => {
  sourcesError.value = null
  runtimeNotice.value = null

  if (!isTauriRuntime()) {
    sources.value = []
    runtimeNotice.value =
      'Desktop runtime unavailable in browser preview. Connect via the desktop app to browse live tables, or add a table manually.'
    return
  }

  sourcesLoading.value = true
  try {
    const collected: SourceSummary[] = []
    const seen = new Set<string>()
    let activeDbName = ''

    try {
      const active = await invoke<{ name?: string }>('get_active_database')
      activeDbName = active?.name ?? ''
    } catch {
      // Optional
    }

    const dbRes = await invoke<{
      databases?: Array<{
        name: string
        type: string
        host?: string
        port?: number
        database?: string
      }>
    }>('list_databases')

    for (const db of dbRes.databases ?? []) {
      if (!db.name || seen.has(db.name)) continue
      seen.add(db.name)
      const detail = db.database
        ? `${db.type} · ${db.database}`
        : `${db.type}${db.host ? ` · ${db.host}` : ''}`
      collected.push({
        name: db.name,
        engine: db.type || 'clickhouse',
        detail,
        origin: 'configured',
      })
    }

    try {
      const dsRes = await invoke<{
        datasources?: Array<{
          name: string
          dialect?: string
          database?: string
          is_lakehouse?: boolean
        }>
      }>('list_datasources')
      for (const ds of dsRes.datasources ?? []) {
        if (!ds.name || seen.has(ds.name)) continue
        seen.add(ds.name)
        collected.push({
          name: ds.name,
          engine: ds.dialect || 'server',
          detail: `${ds.dialect || 'datasource'}${ds.database ? ` · ${ds.database}` : ''} (server)`,
          origin: 'server',
          isLakehouse: ds.is_lakehouse,
        })
      }
    } catch {
      // Server offline; configured databases in OlapAssist.yaml still work directly.
    }

    sources.value = collected

    if (!selectedSource.value) {
      const preferred =
        (props.initialDatasource &&
          collected.find((s) => s.name === props.initialDatasource)?.name) ||
        (activeDbName && collected.find((s) => s.name === activeDbName)?.name) ||
        collected[0]?.name ||
        ''
      selectedSource.value = preferred
      if (!draft.datasource && preferred) {
        draft.datasource = preferred
      }
    }

    if (selectedSource.value) {
      await loadTables(selectedSource.value)
    }
  } catch (e: any) {
    sourcesError.value = typeof e === 'string' ? e : e?.message || 'Failed to load data sources'
  } finally {
    sourcesLoading.value = false
  }
}

const loadTables = async (sourceName: string) => {
  if (!sourceName || !isTauriRuntime()) return
  tablesError.value = null
  tablesLoading.value = true
  selectedTable.value = null
  schemasList.value = []
  const startedAt = Date.now()
  wizardLog.emit('metadata:load-started', {
    source: sourceName,
    target: 'tables',
    schema: schemaFilter.value || undefined,
  })
  try {
    const res = await invoke<{
      source?: string
      engine?: string
      schemas?: string[]
      tables?: RawTableInfo[]
    }>('introspect_source_tables', {
      source_name: sourceName,
      schema: schemaFilter.value || null,
    })
    schemasList.value = res.schemas ?? []
    tables.value = res.tables ?? []
    wizardLog.emit('metadata:loaded', {
      source: sourceName,
      target: 'tables',
      itemCount: tables.value.length,
      elapsedMs: Date.now() - startedAt,
    })
    if (tables.value.length > 0) {
      await inspectTable(tables.value[0])
    }
  } catch (e: any) {
    tables.value = []
    const errMsg = typeof e === 'string' && e ? e : e?.message || 'Could not list source tables'
    tablesError.value = errMsg
    wizardLog.emit(
      'metadata:load-failed',
      { source: sourceName, target: 'tables', message: errMsg },
      { skipClientDispatcher: true },
    )
  } finally {
    tablesLoading.value = false
  }
}

const inspectTable = async (table: RawTableInfo) => {
  selectedTable.value = table
  columnsError.value = null
  previewError.value = null

  const key = tableKey(selectedSource.value || 'manual', table.full_name)
  if (!columnsCache.value[key] && isTauriRuntime() && selectedSource.value) {
    columnsLoading.value = true
    try {
      const res = await invoke<{ columns?: RawColumnInfo[] }>('introspect_table_columns', {
        source_name: selectedSource.value,
        schema: table.schema,
        table: table.name,
      })
      columnsCache.value = {
        ...columnsCache.value,
        [key]: res.columns ?? [],
      }
    } catch (e: any) {
      columnsError.value = typeof e === 'string' ? e : e?.message || 'Failed to load columns'
    } finally {
      columnsLoading.value = false
    }
  }

  if (inspectorTab.value === 'preview') {
    await loadPreview(table)
  }
}

const loadPreview = async (table: RawTableInfo, force = false) => {
  if (!isTauriRuntime() || !selectedSource.value) return
  const key = tableKey(selectedSource.value, table.full_name)
  if (!force && previewCache.value[key]) return

  previewError.value = null
  previewLoading.value = true
  try {
    const res = await invoke<PreviewTableResult>('preview_source_table', {
      source_name: selectedSource.value,
      schema: table.schema,
      table: table.name,
      limit: 5,
    })
    previewCache.value = {
      ...previewCache.value,
      [key]: res,
    }
  } catch (e: any) {
    previewError.value = typeof e === 'string' ? e : e?.message || 'Sample preview unavailable'
  } finally {
    previewLoading.value = false
  }
}

const switchInspectorTab = async (tab: 'columns' | 'preview') => {
  inspectorTab.value = tab
  if (tab === 'preview' && selectedTable.value) {
    await loadPreview(selectedTable.value)
  }
}

const onSourceChange = async () => {
  schemaFilter.value = ''
  if (!draft.factTable && selectedSource.value) {
    draft.datasource = selectedSource.value
  }
  await loadTables(selectedSource.value)
}

const addManualTable = () => {
  const full = manualTableName.value.trim()
  if (!full) {
    toast.error('Enter a table name (e.g. sales.orders)')
    return
  }
  const cols = parseManualColumns(manualColumnsInput.value)
  if (cols.length === 0) {
    toast.error('Enter at least one column (e.g. amount:DECIMAL(12,2))')
    return
  }
  const parts = full.split('.')
  const schema = parts.length > 1 ? parts.slice(0, -1).join('.') : 'default'
  const name = parts[parts.length - 1]
  const fullName = parts.length > 1 ? full : `${schema}.${name}`
  const entry: RawTableInfo = {
    schema,
    name,
    full_name: fullName,
    table_type: 'Manual',
    row_count: null,
  }
  manualTables.value = [
    ...manualTables.value.filter((t) => t.full_name !== fullName),
    entry,
  ]
  const key = tableKey(selectedSource.value || 'manual', fullName)
  columnsCache.value = {
    ...columnsCache.value,
    [key]: cols,
  }
  selectedTable.value = entry
  inspectorTab.value = 'columns'
  showManualForm.value = false
  manualTableName.value = ''
  toast.success(`Added ${fullName} (${cols.length} columns)`)
}

// --- Mapping Raw Tables & Columns into Cube Draft -------------------------
const setAsFactTable = (table: RawTableInfo) => {
  const wasDefault = draft.name === 'NewCube' || !draft.factTable
  draft.factTable = table.full_name
  if (selectedSource.value) {
    draft.datasource = selectedSource.value
  }
  if (wasDefault) {
    draft.name = suggestCubeName(table.name)
    draft.grain = `one row per ${humanizeIdentifier(table.name).toLowerCase()} record`
  }

  const cols = columnsCache.value[tableKey(selectedSource.value || 'manual', table.full_name)] ?? []
  if (draft.measures.length === 0 && cols.length > 0) {
    const numericCols = cols.filter((c) => classifyRawColumn(c) === 'numeric').slice(0, 3)
    const fallbackCols = numericCols.length
      ? numericCols
      : cols.filter((c) => classifyRawColumn(c) === 'id').slice(0, 1)
    draft.measures = fallbackCols.map((c) => suggestMeasureFromColumn(c))
    if (draft.measures.length > 0) {
      draft.defaultMeasure = draft.measures[0].name
    }
  }
  toast.success(`Fact table set to ${table.full_name}`)
}

const addMeasureFromColumn = (col: RawColumnInfo) => {
  const suggested = suggestMeasureFromColumn(col)
  const existingNames = new Set(draft.measures.map((m) => m.name.toLowerCase()))
  let uniqueName = suggested.name
  let counter = 2
  while (existingNames.has(uniqueName.toLowerCase())) {
    uniqueName = `${suggested.name} ${counter}`
    counter += 1
  }
  suggested.name = uniqueName
  draft.measures.push(suggested)
  if (!draft.defaultMeasure) {
    draft.defaultMeasure = suggested.name
  }
  currentStep.value = 2
  toast.success(`Added measure '${suggested.name}'`)
}

const addCalculatedMeasure = () => {
  const firstMeasure = draft.measures[0]?.name || 'Sales Amount'
  draft.measures.push({
    id: uid('calc'),
    name: 'Calculated Metric',
    column: '',
    aggregation: 'sum',
    formatString: '#,###.00',
    calculated: true,
    expression: `[Measures].[${firstMeasure}] * 1`,
  })
  currentStep.value = 2
}

const removeMeasure = (id: string) => {
  const removed = draft.measures.find((m) => m.id === id)
  draft.measures = draft.measures.filter((m) => m.id !== id)
  if (removed && draft.defaultMeasure === removed.name) {
    draft.defaultMeasure = draft.measures[0]?.name ?? ''
  }
}

const addDimensionFromTable = (table: RawTableInfo) => {
  if (draft.factTable && table.full_name === draft.factTable) {
    // Inspecting the fact table -> create a degenerate dimension.
    addDegenerateDimension()
    return
  }

  const existing = draft.dimensions.find((d) => !d.degenerate && d.table === table.full_name)
  if (existing) {
    currentStep.value = 3
    toast.info(`Dimension '${existing.name}' already linked`)
    return
  }

  const dimCols = columnsCache.value[tableKey(selectedSource.value || 'manual', table.full_name)] ?? []
  const join = suggestJoinColumns(factTableColumns.value, dimCols, table.full_name)
  const levels = suggestLevelsFromColumns(dimCols, join.dimColumn)

  const baseName = humanizeIdentifier(table.name)
  const existingNames = new Set(draft.dimensions.map((d) => d.name.toLowerCase()))
  let dimName = baseName
  let idx = 2
  while (existingNames.has(dimName.toLowerCase())) {
    dimName = `${baseName} ${idx}`
    idx += 1
  }

  const dim: WizardDimensionDraft = {
    id: uid('dim'),
    name: dimName,
    table: table.full_name,
    degenerate: false,
    factColumn: join.factColumn,
    dimColumn: join.dimColumn,
    relationship: 'many_to_one',
    hierarchyName: dimName,
    levels:
      levels.length > 0
        ? levels
        : [{ id: uid('lvl'), name: 'Name', column: dimCols[0]?.name || 'name', timePart: '' }],
  }
  draft.dimensions.push(dim)
  currentStep.value = 3
  toast.success(`Added dimension '${dimName}'`)
}

const addDegenerateDimension = (initialCol?: RawColumnInfo) => {
  const colName = initialCol?.name || factTableColumns.value.find((c) => classifyRawColumn(c) === 'text')?.name || ''
  const label = initialCol ? humanizeIdentifier(initialCol.name) : 'Attributes'
  const dim: WizardDimensionDraft = {
    id: uid('deg'),
    name: label,
    table: '',
    degenerate: true,
    factColumn: '',
    dimColumn: '',
    relationship: 'many_to_one',
    hierarchyName: label,
    levels: colName
      ? [
          {
            id: uid('lvl'),
            name: humanizeIdentifier(colName),
            column: colName,
            timePart: initialCol ? inferTimePart(colName, initialCol.data_type) : '',
          },
        ]
      : [],
  }
  draft.dimensions.push(dim)
  currentStep.value = 3
}

const addColumnAsLevel = (table: RawTableInfo, col: RawColumnInfo) => {
  const isFact = !draft.factTable || table.full_name === draft.factTable
  if (isFact && !draft.dimensions.some((d) => d.degenerate)) {
    addDegenerateDimension(col)
    toast.success(`Created degenerate dimension from '${col.name}'`)
    return
  }

  let targetDim = isFact
    ? draft.dimensions.find((d) => d.degenerate)
    : draft.dimensions.find((d) => !d.degenerate && d.table === table.full_name)

  if (!targetDim && !isFact) {
    addDimensionFromTable(table)
    targetDim = draft.dimensions.find((d) => !d.degenerate && d.table === table.full_name)
  }

  if (!targetDim) return

  if (targetDim.levels.some((l) => l.column === col.name)) {
    toast.info(`'${col.name}' is already in ${targetDim.name}`)
    return
  }

  targetDim.levels.push({
    id: uid('lvl'),
    name: humanizeIdentifier(col.name),
    column: col.name,
    timePart: inferTimePart(col.name, col.data_type),
  })
  currentStep.value = 3
  toast.success(`Added level '${col.name}' to ${targetDim.name}`)
}

const columnsForDimension = (dim: WizardDimensionDraft): RawColumnInfo[] => {
  if (dim.degenerate) return factTableColumns.value
  const exact = columnsCache.value[tableKey(selectedSource.value || 'manual', dim.table)]
  if (exact?.length) return exact
  const suffix = `::${dim.table}`
  for (const [k, cols] of Object.entries(columnsCache.value)) {
    if (k.endsWith(suffix) && cols.length) return cols
  }
  return []
}

const moveLevel = (dim: WizardDimensionDraft, idx: number, dir: -1 | 1) => {
  const nextIdx = idx + dir
  if (nextIdx < 0 || nextIdx >= dim.levels.length) return
  const copy = [...dim.levels]
  const [item] = copy.splice(idx, 1)
  copy.splice(nextIdx, 0, item)
  dim.levels = copy
}

const removeDimension = (id: string) => {
  draft.dimensions = draft.dimensions.filter((d) => d.id !== id)
}

const addBlankLevel = (dim: WizardDimensionDraft) => {
  const available = columnsForDimension(dim).find(
    (c) => !dim.levels.some((l) => l.column === c.name),
  )
  dim.levels.push({
    id: uid('lvl'),
    name: available ? humanizeIdentifier(available.name) : 'New Level',
    column: available?.name ?? '',
    timePart: available ? inferTimePart(available.name, available.data_type) : '',
  })
}

const copyYaml = async () => {
  await navigator.clipboard.writeText(generatedYaml.value)
  toast.success('YAML copied to clipboard')
}

const runPreflightValidation = async () => {
  preflightError.value = null
  preflightChecks.value = null
  if (!isTauriRuntime()) {
    preflightError.value = 'Server pre-flight check requires the desktop runtime.'
    return
  }
  preflightLoading.value = true
  try {
    const local = await invoke<{ checks?: ValidationCheck[] }>('validate_local', {
      path: draft.filePath,
      content: generatedYaml.value,
    })
    let remoteChecks: ValidationCheck[] = []
    let degraded = false
    try {
      const remote = await invoke<{ degraded?: boolean; checks?: ValidationCheck[] }>(
        'validate_schema_remote',
        { path: draft.filePath, content: generatedYaml.value },
      )
      remoteChecks = remote.checks ?? []
      degraded = remote.degraded === true
    } catch {
      degraded = true
    }
    preflightChecks.value = [...(local.checks ?? []), ...remoteChecks]
    preflightDegraded.value = degraded
  } catch (e: any) {
    preflightError.value = typeof e === 'string' ? e : e?.message || 'Pre-flight check failed'
  } finally {
    preflightLoading.value = false
  }
}

const submitCube = async (deployAfter: boolean) => {
  if (!validation.value.valid) {
    toast.error(validation.value.errors[0] || 'Fix validation errors before creating the cube')
    return
  }
  if (!isTauriRuntime()) {
    toast.error('Saving schema files requires the desktop runtime (you can Copy YAML in preview).')
    return
  }

  creating.value = true
  try {
    const path = draft.filePath.trim()
    const yaml = generatedYaml.value
    await schemaStore.createFile(path, yaml)

    let deployed = false
    if (deployAfter) {
      const res = await invoke<{ reloaded?: boolean; error?: string }>('reload_schema')
      if (res?.reloaded === false) {
        toast.error(res.error || 'Schema saved, but server reload was rejected')
        emit('created', { path, cubeName: draft.name, deployed: false, content: yaml })
        emit('update:open', false)
        return
      }
      deployed = true
    }

    emit('created', { path, cubeName: draft.name, deployed, content: yaml })
    emit('update:open', false)
  } catch (e: any) {
    toast.error(typeof e === 'string' ? e : e?.message || 'Failed to create cube schema')
  } finally {
    creating.value = false
  }
}

const formatRowCount = (n: number | null) => {
  if (n === null || n === undefined) return '—'
  return n.toLocaleString()
}

const formatCell = (v: unknown) => {
  if (v === null || v === undefined) return 'null'
  if (typeof v === 'object') return JSON.stringify(v)
  return String(v)
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      preflightChecks.value = null
      preflightError.value = null
      if (sources.value.length === 0 && !sourcesLoading.value) {
        void loadSources()
      }
    }
  },
  { immediate: true },
)
</script>

<template>
  <DialogRoot :open="props.open" @update:open="emit('update:open', $event)">
    <DialogPortal>
      <DialogOverlay
        class="fixed inset-0 z-50 bg-black/70 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0"
      />
      <DialogContent
        data-testid="cube-wizard"
        class="fixed left-1/2 top-1/2 z-50 flex h-[88vh] w-[95vw] max-w-6xl -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-lg border border-border bg-background shadow-lg outline-none"
      >
        <!-- Modal Header -->
        <header class="flex shrink-0 items-center justify-between gap-4 border-b border-border bg-surface px-5 py-3.5">
          <div class="min-w-0">
            <DialogTitle class="flex items-center gap-2 text-base font-semibold tracking-tight text-foreground">
              <Wand2 class="h-4 w-4 text-primary shrink-0" />
              <span>Cube Creation Wizard</span>
              <span class="text-xs font-normal text-muted-foreground">
                · Inspect raw tables and design semantic cubes
              </span>
            </DialogTitle>
            <DialogDescription class="sr-only">
              Browse live database tables, columns, and sample rows while defining measures, dimensions, and joins for a new semantic cube.
            </DialogDescription>
          </div>
          <div class="flex items-center gap-2">
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="toggle-sql-import"
              class="h-7 px-2.5 text-xs whitespace-nowrap shrink-0"
              @click="showSqlImport = !showSqlImport"
            >
              <Code2 class="mr-1 h-3.5 w-3.5" />
              Import SQL SELECT
            </Button>
            <DialogClose as-child>
              <button
                type="button"
                class="rounded p-1.5 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
                aria-label="Close Cube Wizard"
              >
                <X class="h-4 w-4" />
              </button>
            </DialogClose>
          </div>
        </header>

        <!-- Optional SQL SELECT Importer Banner -->
        <div
          v-if="showSqlImport"
          data-testid="sql-import-panel"
          class="shrink-0 space-y-2 border-b border-border bg-surface px-5 py-3"
        >
          <div class="flex items-center justify-between gap-2">
            <span class="text-xs font-semibold text-foreground">
              Import Cube from SQL SELECT (fact + JOIN + SUM/COUNT/AVG/MIN/MAX)
            </span>
            <button
              type="button"
              class="text-xs text-muted-foreground hover:text-foreground"
              @click="showSqlImport = false"
            >
              Close
            </button>
          </div>
          <textarea
            v-model="sqlImportText"
            rows="4"
            data-testid="sql-import-textarea"
            aria-label="SQL SELECT definition"
            class="w-full rounded-md border border-input bg-background p-2 font-mono text-xs text-foreground outline-none focus:ring-1 focus:ring-ring"
          />
          <div class="flex items-center justify-between gap-2">
            <span class="text-[11px] text-muted-foreground">
              Extracts fact table, dimension joins, levels, and aggregated measures cleanly into Steps 1–4.
            </span>
            <Button
              type="button"
              size="sm"
              data-testid="run-sql-import"
              class="h-7 text-xs whitespace-nowrap shrink-0"
              @click="importSqlSelect"
            >
              Parse SQL into Cube Draft
            </Button>
          </div>
        </div>
        <div
          v-else-if="sqlImportWarnings.length > 0"
          class="shrink-0 flex items-center justify-between gap-2 border-b border-warning/30 bg-warning/10 px-5 py-1.5 text-xs text-warning"
        >
          <span>{{ sqlImportWarnings.join(' · ') }}</span>
          <button type="button" class="underline" @click="sqlImportWarnings = []">Dismiss</button>
        </div>

        <!-- Split Workspace -->
        <div class="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-12">
          <!-- LEFT PANE: Live Source & Raw Table Inspector -->
          <section
            aria-label="Source Tables Inspector"
            class="flex min-h-0 flex-col border-b border-border bg-sidebar lg:col-span-5 lg:border-b-0 lg:border-r"
          >
            <!-- Source & Filter Toolbar -->
            <div class="shrink-0 space-y-2 border-b border-border p-3">
              <div class="flex items-center gap-2">
                <Database class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                <select
                  v-model="selectedSource"
                  @change="onSourceChange"
                  aria-label="Source connection"
                  class="h-8 min-w-0 flex-1 rounded-md border border-input bg-background px-2 text-xs text-foreground outline-none focus:ring-1 focus:ring-ring"
                >
                  <option value="" disabled>Select source connection…</option>
                  <option v-for="src in sources" :key="src.name" :value="src.name">
                    {{ src.name }} ({{ src.detail }})
                  </option>
                </select>
                <Button
                  type="button"
                  size="icon"
                  variant="outline"
                  class="h-8 w-8 shrink-0"
                  :disabled="sourcesLoading || tablesLoading"
                  @click="selectedSource ? loadTables(selectedSource) : loadSources()"
                  title="Refresh source tables"
                  aria-label="Refresh source tables"
                >
                  <RefreshCw
                    class="h-3.5 w-3.5"
                    :class="sourcesLoading || tablesLoading ? 'animate-spin' : ''"
                  />
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  class="h-8 whitespace-nowrap shrink-0 text-xs"
                  @click="showManualForm = !showManualForm"
                >
                  <Plus class="mr-1 h-3 w-3" />
                  Manual table
                </Button>
              </div>

              <div class="flex items-center gap-2">
                <select
                  v-model="schemaFilter"
                  @change="selectedSource && loadTables(selectedSource)"
                  aria-label="Schema filter"
                  class="h-7 w-36 shrink-0 rounded-md border border-input bg-background px-2 text-xs text-foreground outline-none focus:ring-1 focus:ring-ring"
                >
                  <option value="">All schemas</option>
                  <option v-for="sch in schemasList" :key="sch" :value="sch">{{ sch }}</option>
                </select>
                <div class="relative min-w-0 flex-1">
                  <Search class="pointer-events-none absolute left-2 top-1/2 h-3 w-3 -translate-y-1/2 text-muted-foreground" />
                  <input
                    v-model="tableSearch"
                    type="text"
                    placeholder="Filter raw tables…"
                    aria-label="Filter raw tables"
                    class="h-7 w-full rounded-md border border-input bg-background pl-6 pr-2 text-xs text-foreground outline-none placeholder:text-muted-foreground focus:ring-1 focus:ring-ring"
                  />
                </div>
              </div>

              <!-- Optional Manual Table Drawer -->
              <div v-if="showManualForm" class="space-y-2 rounded-md border border-border bg-background p-2.5">
                <div class="flex items-center justify-between">
                  <span class="text-xs font-medium text-foreground">Define raw table manually</span>
                  <button
                    type="button"
                    class="text-xs text-muted-foreground hover:text-foreground"
                    @click="showManualForm = false"
                  >
                    Close
                  </button>
                </div>
                <Input
                  v-model="manualTableName"
                  placeholder="schema.table_name (e.g. sales.orders)"
                  class="h-7 text-xs font-mono"
                />
                <textarea
                  v-model="manualColumnsInput"
                  rows="3"
                  placeholder="order_id:BIGINT, customer_id:BIGINT, line_total:DECIMAL(12,2)"
                  class="w-full rounded-md border border-input bg-background p-2 font-mono text-[11px] text-foreground outline-none focus:ring-1 focus:ring-ring"
                />
                <div class="flex justify-end">
                  <Button type="button" size="sm" class="h-7 text-xs whitespace-nowrap" @click="addManualTable">
                    Add to Inspector
                  </Button>
                </div>
              </div>
            </div>

            <!-- Notices / Errors -->
            <div v-if="runtimeNotice" class="shrink-0 border-b border-border bg-surface px-3 py-2 text-xs text-muted-foreground">
              <div class="flex items-start justify-between gap-2">
                <span>{{ runtimeNotice }}</span>
                <button
                  type="button"
                  class="shrink-0 font-medium text-primary hover:underline"
                  @click="loadSources"
                >
                  Retry
                </button>
              </div>
            </div>
            <div v-else-if="sourcesError || tablesError" class="shrink-0 border-b border-destructive/30 bg-destructive/10 px-3 py-2 text-xs text-destructive">
              <div class="flex items-start justify-between gap-2">
                <span class="break-words">{{ sourcesError || tablesError }}</span>
                <button
                  type="button"
                  class="shrink-0 font-medium underline"
                  @click="selectedSource ? loadTables(selectedSource) : loadSources()"
                >
                  Retry
                </button>
              </div>
            </div>

            <!-- Tables List (upper half) -->
            <div class="min-h-[140px] max-h-[38%] shrink-0 overflow-y-auto border-b border-border">
              <div v-if="tablesLoading && filteredTables.length === 0" class="space-y-2 p-3">
                <div class="h-6 w-full animate-pulse rounded bg-muted" />
                <div class="h-6 w-5/6 animate-pulse rounded bg-muted" />
                <div class="h-6 w-4/5 animate-pulse rounded bg-muted" />
              </div>
              <div
                v-else-if="filteredTables.length === 0"
                class="flex flex-col items-center justify-center gap-1.5 px-4 py-6 text-center text-xs text-muted-foreground"
              >
                <Table2 class="h-4 w-4 text-fg-tertiary" />
                <p>No tables loaded for this source yet.</p>
                <button
                  type="button"
                  class="font-medium text-primary hover:underline"
                  @click="showManualForm = true"
                >
                  Enter table columns manually
                </button>
              </div>
              <ul v-else class="divide-y divide-border/60">
                <li v-for="tbl in filteredTables" :key="tbl.full_name">
                  <button
                    type="button"
                    @click="inspectTable(tbl)"
                    class="flex w-full items-center justify-between gap-2 px-3 py-2 text-left text-xs transition-colors hover:bg-accent"
                    :class="selectedTable?.full_name === tbl.full_name ? 'bg-accent text-accent-foreground' : ''"
                  >
                    <div class="flex min-w-0 items-center gap-2">
                      <Table2 class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                      <span class="truncate font-mono text-xs font-medium">{{ tbl.full_name }}</span>
                    </div>
                    <div class="flex shrink-0 items-center gap-2 text-[11px] text-fg-tertiary tabular-nums">
                      <span
                        v-if="assignedRoleForTable(tbl.full_name) === 'fact'"
                        class="font-semibold text-primary"
                      >
                        Fact
                      </span>
                      <span
                        v-else-if="assignedRoleForTable(tbl.full_name) === 'dimension'"
                        class="font-semibold text-success"
                      >
                        Dim
                      </span>
                      <span>{{ tbl.table_type }}</span>
                      <span v-if="tbl.row_count !== null">· {{ formatRowCount(tbl.row_count) }} rows</span>
                    </div>
                  </button>
                </li>
              </ul>
            </div>

            <!-- Selected Table Detail: Columns & Sample Rows -->
            <div class="flex min-h-0 flex-1 flex-col bg-background">
              <template v-if="selectedTable">
                <div class="shrink-0 space-y-2 border-b border-border bg-surface px-3 py-2.5">
                  <div class="flex items-center justify-between gap-2">
                    <div class="min-w-0">
                      <div class="truncate font-mono text-xs font-semibold text-foreground">
                        {{ selectedTable.full_name }}
                      </div>
                      <div class="text-[11px] text-muted-foreground tabular-nums">
                        {{ selectedTable.table_type }}
                        <span v-if="selectedTable.row_count !== null">
                          · {{ formatRowCount(selectedTable.row_count) }} rows
                        </span>
                      </div>
                    </div>
                    <div class="flex shrink-0 items-center gap-1.5">
                      <Button
                        type="button"
                        size="sm"
                        class="h-7 px-2.5 text-xs whitespace-nowrap shrink-0"
                        :variant="draft.factTable === selectedTable.full_name ? 'secondary' : 'default'"
                        @click="setAsFactTable(selectedTable)"
                      >
                        <Check v-if="draft.factTable === selectedTable.full_name" class="mr-1 h-3 w-3" />
                        Set as Fact Table
                      </Button>
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        class="h-7 px-2.5 text-xs whitespace-nowrap shrink-0"
                        @click="addDimensionFromTable(selectedTable)"
                      >
                        <GitBranch class="mr-1 h-3 w-3" />
                        + Add Dimension
                      </Button>
                    </div>
                  </div>

                  <!-- Inspector Mode Switch -->
                  <div class="flex items-center justify-between">
                    <div class="flex items-center gap-3 text-xs">
                      <button
                        type="button"
                        @click="switchInspectorTab('columns')"
                        class="inline-flex items-center gap-1.5 border-b-2 pb-1 font-medium transition-colors"
                        :class="
                          inspectorTab === 'columns'
                            ? 'border-primary text-foreground'
                            : 'border-transparent text-muted-foreground hover:text-foreground'
                        "
                      >
                        <Columns3 class="h-3.5 w-3.5" />
                        <span>Columns</span>
                        <span class="tabular-nums text-fg-tertiary">({{ selectedTableColumns.length }})</span>
                      </button>
                      <button
                        type="button"
                        @click="switchInspectorTab('preview')"
                        class="inline-flex items-center gap-1.5 border-b-2 pb-1 font-medium transition-colors"
                        :class="
                          inspectorTab === 'preview'
                            ? 'border-primary text-foreground'
                            : 'border-transparent text-muted-foreground hover:text-foreground'
                        "
                      >
                        <Eye class="h-3.5 w-3.5" />
                        <span>Sample Rows</span>
                      </button>
                    </div>
                    <button
                      v-if="inspectorTab === 'preview' && selectedTable"
                      type="button"
                      class="text-[11px] text-muted-foreground hover:text-foreground"
                      @click="loadPreview(selectedTable, true)"
                    >
                      Reload sample
                    </button>
                  </div>
                </div>

                <!-- Columns View -->
                <div v-if="inspectorTab === 'columns'" class="min-h-0 flex-1 overflow-y-auto">
                  <div v-if="columnsLoading" class="space-y-1.5 p-3">
                    <div class="h-6 animate-pulse rounded bg-muted" />
                    <div class="h-6 animate-pulse rounded bg-muted" />
                    <div class="h-6 animate-pulse rounded bg-muted" />
                  </div>
                  <div v-else-if="columnsError" class="p-3 text-xs text-destructive">
                    {{ columnsError }}
                  </div>
                  <div v-else-if="selectedTableColumns.length === 0" class="p-4 text-center text-xs text-muted-foreground">
                    No columns returned for this table.
                  </div>
                  <ul v-else class="divide-y divide-border/50">
                    <li
                      v-for="col in selectedTableColumns"
                      :key="col.name"
                      class="flex items-center justify-between gap-2 px-3 py-1.5 text-xs hover:bg-surface"
                    >
                      <div class="min-w-0 flex-1">
                        <div class="flex items-center gap-1.5">
                          <span class="truncate font-mono font-medium text-foreground">{{ col.name }}</span>
                          <span v-if="col.is_key" class="text-[10px] font-semibold uppercase text-primary">
                            key
                          </span>
                        </div>
                        <div class="truncate text-[11px] text-fg-tertiary">
                          {{ col.data_type }} · {{ classifyRawColumn(col) }}
                        </div>
                      </div>
                      <div class="flex shrink-0 items-center gap-1">
                        <button
                          type="button"
                          @click="addMeasureFromColumn(col)"
                          class="rounded border border-border bg-background px-1.5 py-0.5 text-[11px] font-medium text-foreground transition-colors hover:bg-accent whitespace-nowrap shrink-0"
                          title="Add as cube measure"
                        >
                          + Measure
                        </button>
                        <button
                          type="button"
                          @click="addColumnAsLevel(selectedTable, col)"
                          class="rounded border border-border bg-background px-1.5 py-0.5 text-[11px] font-medium text-foreground transition-colors hover:bg-accent whitespace-nowrap shrink-0"
                          title="Add as hierarchy level"
                        >
                          + Level
                        </button>
                      </div>
                    </li>
                  </ul>
                </div>

                <!-- Sample Rows Preview View -->
                <div v-else class="min-h-0 flex-1 overflow-auto">
                  <div v-if="previewLoading" class="space-y-1.5 p-3">
                    <div class="h-6 animate-pulse rounded bg-muted" />
                    <div class="h-6 animate-pulse rounded bg-muted" />
                  </div>
                  <div v-else-if="previewError" class="p-3 text-xs text-muted-foreground">
                    {{ previewError }}
                  </div>
                  <div
                    v-else-if="!selectedTablePreview || selectedTablePreview.rows.length === 0"
                    class="p-4 text-center text-xs text-muted-foreground"
                  >
                    No sample rows returned.
                  </div>
                  <table v-else class="w-full border-collapse text-left font-mono text-[11px] tabular-nums">
                    <thead class="sticky top-0 bg-surface">
                      <tr class="border-b border-border">
                        <th
                          v-for="col in selectedTablePreview.columns"
                          :key="col.name"
                          class="whitespace-nowrap px-2.5 py-1.5 font-semibold text-foreground"
                        >
                          {{ col.name }}
                        </th>
                      </tr>
                    </thead>
                    <tbody class="divide-y divide-border/50">
                      <tr v-for="(row, rIdx) in selectedTablePreview.rows" :key="rIdx" class="hover:bg-surface/60">
                        <td
                          v-for="(cell, cIdx) in row"
                          :key="cIdx"
                          class="max-w-[180px] truncate whitespace-nowrap px-2.5 py-1.5"
                          :class="cell === null || cell === undefined ? 'italic text-fg-tertiary' : 'text-foreground'"
                        >
                          {{ formatCell(cell) }}
                        </td>
                      </tr>
                    </tbody>
                  </table>
                </div>
              </template>
              <div v-else class="flex flex-1 flex-col items-center justify-center gap-1.5 p-6 text-center text-xs text-muted-foreground">
                <Table2 class="h-5 w-5 text-fg-tertiary" />
                <p>Select a raw table above to inspect its columns and sample rows.</p>
              </div>
            </div>
          </section>

          <!-- RIGHT PANE: 4-Step Semantic Cube Designer -->
          <section
            aria-label="Cube Designer"
            class="flex min-h-0 flex-col bg-background lg:col-span-7"
          >
            <!-- Stepper Navigation -->
            <nav
              aria-label="Wizard steps"
              class="grid shrink-0 grid-cols-4 border-b border-border bg-surface text-xs"
            >
              <button
                type="button"
                @click="currentStep = 1"
                class="flex items-center justify-center gap-1.5 border-b-2 px-2 py-2.5 font-medium transition-colors"
                :class="
                  currentStep === 1
                    ? 'border-primary text-foreground bg-background'
                    : 'border-transparent text-muted-foreground hover:text-foreground'
                "
              >
                <Box class="h-3.5 w-3.5 shrink-0" />
                <span class="truncate">1. Fact</span>
              </button>
              <button
                type="button"
                @click="currentStep = 2"
                class="flex items-center justify-center gap-1.5 border-b-2 px-2 py-2.5 font-medium transition-colors"
                :class="
                  currentStep === 2
                    ? 'border-primary text-foreground bg-background'
                    : 'border-transparent text-muted-foreground hover:text-foreground'
                "
              >
                <Sparkles class="h-3.5 w-3.5 shrink-0" />
                <span class="truncate">2. Measures</span>
                <span class="tabular-nums text-fg-tertiary">({{ draft.measures.length }})</span>
              </button>
              <button
                type="button"
                @click="currentStep = 3"
                class="flex items-center justify-center gap-1.5 border-b-2 px-2 py-2.5 font-medium transition-colors"
                :class="
                  currentStep === 3
                    ? 'border-primary text-foreground bg-background'
                    : 'border-transparent text-muted-foreground hover:text-foreground'
                "
              >
                <Layers class="h-3.5 w-3.5 shrink-0" />
                <span class="truncate">3. Dimensions</span>
                <span class="tabular-nums text-fg-tertiary">({{ draft.dimensions.length }})</span>
              </button>
              <button
                type="button"
                @click="currentStep = 4"
                class="flex items-center justify-center gap-1.5 border-b-2 px-2 py-2.5 font-medium transition-colors"
                :class="
                  currentStep === 4
                    ? 'border-primary text-foreground bg-background'
                    : 'border-transparent text-muted-foreground hover:text-foreground'
                "
              >
                <CheckCircle class="h-3.5 w-3.5 shrink-0" />
                <span class="truncate">4. Review</span>
              </button>
            </nav>

            <!-- Step Body -->
            <div class="min-h-0 flex-1 overflow-y-auto p-5">
              <!-- STEP 1: Fact & Identity -->
              <div v-if="currentStep === 1" class="space-y-4">
                <div>
                  <h3 class="text-sm font-semibold text-foreground">Cube Identity & Fact Grain</h3>
                  <p class="mt-0.5 text-xs text-muted-foreground">
                    Choose a table in the left inspector and click <span class="font-medium text-foreground">Set as Fact Table</span>, or fill in the model identity below.
                  </p>
                </div>

                <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <label class="space-y-1">
                    <span class="text-xs font-medium text-foreground">Cube Name</span>
                    <Input v-model="draft.name" placeholder="Sales" class="h-8 text-xs" />
                  </label>
                  <label class="space-y-1">
                    <span class="text-xs font-medium text-foreground">Datasource Alias</span>
                    <Input v-model="draft.datasource" placeholder="clickhouse_prod" class="h-8 font-mono text-xs" />
                  </label>
                </div>

                <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <label class="space-y-1">
                    <span class="text-xs font-medium text-foreground">Fact Table</span>
                    <Input
                      v-model="draft.factTable"
                      placeholder="schema.fact_table"
                      class="h-8 font-mono text-xs"
                    />
                  </label>
                  <label class="space-y-1">
                    <span class="text-xs font-medium text-foreground">Output Schema Path</span>
                    <Input
                      v-model="draft.filePath"
                      @input="filePathEdited = true"
                      placeholder="schemas/sales_cube.yaml"
                      class="h-8 font-mono text-xs"
                    />
                  </label>
                </div>

                <label class="block space-y-1">
                  <span class="text-xs font-medium text-foreground">Grain (what one fact row represents)</span>
                  <Input
                    v-model="draft.grain"
                    placeholder="one row per order line"
                    class="h-8 text-xs"
                  />
                </label>

                <label class="block space-y-1">
                  <span class="text-xs font-medium text-foreground">Description (optional)</span>
                  <Input
                    v-model="draft.description"
                    placeholder="Sales facts exposed to Excel PivotTables and Power BI."
                    class="h-8 text-xs"
                  />
                </label>

                <div
                  v-if="factTableColumns.length > 0"
                  class="rounded-md border border-border bg-surface p-3 text-xs"
                >
                  <div class="flex items-center justify-between">
                    <span class="font-medium text-foreground">
                      Fact Table Columns ({{ factTableColumns.length }})
                    </span>
                    <span class="text-muted-foreground">
                      Click any column in the left inspector to add measures or degenerate levels
                    </span>
                  </div>
                  <div class="mt-2 flex flex-wrap gap-1.5 font-mono text-[11px] text-muted-foreground">
                    <span v-for="col in factTableColumns" :key="col.name">
                      {{ col.name }}<span class="text-fg-tertiary">:{{ col.data_type }}</span>
                    </span>
                  </div>
                </div>
              </div>

              <!-- STEP 2: Measures -->
              <div v-else-if="currentStep === 2" class="space-y-4">
                <div class="flex items-start justify-between gap-3">
                  <div>
                    <h3 class="text-sm font-semibold text-foreground">Cube Measures</h3>
                    <p class="mt-0.5 text-xs text-muted-foreground">
                      Define aggregated numeric metrics or calculated MDX expressions. Excel PivotTables evaluate the default measure when none is placed on Values.
                    </p>
                  </div>
                  <div class="flex shrink-0 items-center gap-1.5">
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      class="h-7 text-xs whitespace-nowrap shrink-0"
                      @click="
                        draft.measures.push({
                          id: uid('m'),
                          name: 'New Measure',
                          column: factTableColumns[0]?.name || '',
                          aggregation: 'sum',
                          formatString: '#,###.00',
                          calculated: false,
                          expression: '',
                        })
                      "
                    >
                      <Plus class="mr-1 h-3 w-3" /> Column Measure
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      class="h-7 text-xs whitespace-nowrap shrink-0"
                      @click="addCalculatedMeasure"
                    >
                      <Plus class="mr-1 h-3 w-3" /> Calculated
                    </Button>
                  </div>
                </div>

                <!-- Quick-add strip from fact columns -->
                <div
                  v-if="quickAddFactColumns.length > 0"
                  class="rounded-md border border-border bg-surface px-3 py-2 text-xs"
                >
                  <div class="mb-1.5 font-medium text-muted-foreground">
                    Quick add from <span class="font-mono text-foreground">{{ draft.factTable }}</span>
                  </div>
                  <div class="flex flex-wrap gap-1.5">
                    <button
                      v-for="col in quickAddFactColumns"
                      :key="col.name"
                      type="button"
                      @click="addMeasureFromColumn(col)"
                      class="rounded border border-border bg-background px-2 py-0.5 font-mono text-[11px] text-foreground transition-colors hover:bg-accent"
                    >
                      + {{ col.name }}
                    </button>
                  </div>
                </div>

                <div
                  v-if="draft.measures.length === 0"
                  class="rounded-md border border-dashed border-border p-6 text-center text-xs text-muted-foreground"
                >
                  No measures added yet. Click <span class="font-medium text-foreground">+ Measure</span> next to a column on the left or add one above.
                </div>

                <div v-else class="divide-y divide-border rounded-md border border-border">
                  <div v-for="m in draft.measures" :key="m.id" class="space-y-2 p-3 text-xs">
                    <div class="flex flex-wrap items-center gap-2">
                      <label class="inline-flex shrink-0 items-center gap-1.5 text-[11px] text-muted-foreground" title="Default measure for pivot-cache refreshes">
                        <input
                          type="radio"
                          name="default-measure"
                          :value="m.name"
                          v-model="draft.defaultMeasure"
                          class="accent-primary"
                        />
                        Default
                      </label>
                      <Input
                        v-model="m.name"
                        placeholder="Measure display name"
                        class="h-7 min-w-[140px] flex-1 text-xs font-medium"
                      />
                      <template v-if="!m.calculated">
                        <select
                          v-if="factTableColumns.length > 0"
                          v-model="m.column"
                          class="h-7 w-40 rounded-md border border-input bg-background px-2 font-mono text-xs text-foreground outline-none focus:ring-1 focus:ring-ring"
                        >
                          <option v-if="!factTableColumns.some((c) => c.name === m.column)" :value="m.column">
                            {{ m.column || 'Select column…' }}
                          </option>
                          <option v-for="col in factTableColumns" :key="col.name" :value="col.name">
                            {{ col.name }}
                          </option>
                        </select>
                        <Input
                          v-else
                          v-model="m.column"
                          placeholder="source_column"
                          class="h-7 w-36 font-mono text-xs"
                        />

                        <select
                          v-model="m.aggregation"
                          class="h-7 w-32 rounded-md border border-input bg-background px-2 text-xs text-foreground outline-none focus:ring-1 focus:ring-ring"
                        >
                          <option value="sum">sum</option>
                          <option value="count">count</option>
                          <option value="count_distinct">count_distinct</option>
                          <option value="avg">avg</option>
                          <option value="min">min</option>
                          <option value="max">max</option>
                        </select>
                      </template>
                      <span v-else class="text-[11px] font-medium text-primary">Calculated MDX</span>

                      <Input
                        v-model="m.formatString"
                        placeholder="#,###.00"
                        class="h-7 w-24 font-mono text-xs"
                        title="MDX Format String"
                      />
                      <button
                        type="button"
                        @click="removeMeasure(m.id)"
                        class="rounded p-1 text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
                        aria-label="Remove measure"
                      >
                        <Trash2 class="h-3.5 w-3.5" />
                      </button>
                    </div>

                    <div v-if="m.calculated">
                      <Input
                        v-model="m.expression"
                        placeholder="[Measures].[Store Sales] - [Measures].[Store Cost]"
                        class="h-7 font-mono text-xs"
                      />
                    </div>

                    <!-- OLAP Shorthand Controls -->
                    <div class="grid grid-cols-2 gap-2 rounded bg-surface p-2 sm:grid-cols-6">
                      <label class="space-y-0.5">
                        <span class="text-[10px] text-muted-foreground">Folder</span>
                        <Input
                          v-model="m.folder"
                          placeholder="e.g. Revenue"
                          class="h-6 text-[11px]"
                        />
                      </label>
                      <label class="space-y-0.5">
                        <span class="text-[10px] text-muted-foreground">Offset</span>
                        <Input
                          v-model="m.offset"
                          placeholder="-1 year"
                          class="h-6 font-mono text-[11px]"
                        />
                      </label>
                      <label class="space-y-0.5">
                        <span class="text-[10px] text-muted-foreground">Offset Key</span>
                        <Input
                          v-model="m.offsetKey"
                          placeholder="py_date_id"
                          class="h-6 font-mono text-[11px]"
                        />
                      </label>
                      <label class="space-y-0.5">
                        <span class="text-[10px] text-muted-foreground">Semi-Additive</span>
                        <select
                          v-model="m.semiAdditive"
                          class="h-6 w-full rounded-md border border-input bg-background px-1.5 text-[11px] text-foreground outline-none"
                        >
                          <option value="">None</option>
                          <option value="last_non_empty">last_non_empty</option>
                          <option value="last_period_day">last_period_day</option>
                          <option value="first_non_empty">first_non_empty</option>
                        </select>
                      </label>
                      <label class="space-y-0.5">
                        <span class="text-[10px] text-muted-foreground">Exclude Dims</span>
                        <Input
                          :model-value="(m.excludeDimensions ?? []).join(', ')"
                          @update:model-value="(v) => { m.excludeDimensions = String(v).split(',').map((s) => s.trim()).filter(Boolean) }"
                          placeholder="Dim, Dim.Lvl"
                          class="h-6 font-mono text-[11px]"
                        />
                      </label>
                      <label class="flex items-end pb-1 gap-1.5 text-[11px] text-muted-foreground">
                        <input type="checkbox" v-model="m.hidden" class="accent-primary" />
                        Hidden helper
                      </label>
                    </div>
                  </div>
                </div>
              </div>

              <!-- STEP 3: Dimensions & Joins -->
              <div v-else-if="currentStep === 3" class="space-y-4">
                <div class="flex items-start justify-between gap-3">
                  <div>
                    <h3 class="text-sm font-semibold text-foreground">Dimensions, Joins & Hierarchies</h3>
                    <p class="mt-0.5 text-xs text-muted-foreground">
                      Pick a lookup table on the left and click <span class="font-medium text-foreground">+ Add Dimension</span> to auto-detect join keys and hierarchy levels, or define degenerate dimensions on the fact table.
                    </p>
                  </div>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    class="h-7 text-xs whitespace-nowrap shrink-0"
                    @click="addDegenerateDimension()"
                  >
                    <Plus class="mr-1 h-3 w-3" /> Degenerate Dim
                  </Button>
                </div>

                <div
                  v-if="draft.dimensions.length === 0"
                  class="rounded-md border border-dashed border-border p-6 text-center text-xs text-muted-foreground"
                >
                  No dimensions attached yet. Select any dimension table on the left and click <span class="font-medium text-foreground">+ Add Dimension</span>, or add a degenerate dimension above.
                </div>

                <div v-else class="divide-y divide-border rounded-md border border-border">
                  <div v-for="dim in draft.dimensions" :key="dim.id" class="space-y-3 p-3.5 text-xs">
                    <div class="flex flex-wrap items-center gap-2">
                      <Input
                        v-model="dim.name"
                        placeholder="Dimension Name (e.g. Product)"
                        class="h-7 w-40 font-medium text-xs"
                      />
                      <Input
                        v-model="dim.hierarchyName"
                        placeholder="Hierarchy Name"
                        class="h-7 w-36 text-xs"
                      />
                      <label class="inline-flex items-center gap-1.5 text-[11px] text-muted-foreground">
                        <input type="checkbox" v-model="dim.degenerate" class="accent-primary" />
                        Degenerate (no join)
                      </label>
                      <label class="inline-flex items-center gap-1.5 text-[11px] text-muted-foreground">
                        <input type="checkbox" v-model="dim.isCalendar" class="accent-primary" />
                        Calendar
                      </label>
                      <Input
                        v-if="dim.isCalendar"
                        v-model="dim.pyDayColumn"
                        placeholder="py_day_column"
                        class="h-7 w-28 font-mono text-[11px]"
                        title="Optional prior-year 1:1 calendar key column"
                      />
                      <button
                        type="button"
                        @click="removeDimension(dim.id)"
                        class="ml-auto rounded p-1 text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
                        aria-label="Remove dimension"
                      >
                        <Trash2 class="h-3.5 w-3.5" />
                      </button>
                    </div>

                    <!-- Join Configuration -->
                    <div
                      v-if="!dim.degenerate"
                      class="grid grid-cols-1 gap-2 rounded bg-surface p-2.5 sm:grid-cols-4"
                    >
                      <label class="space-y-1">
                        <span class="text-[11px] text-muted-foreground">Dimension Table</span>
                        <Input v-model="dim.table" class="h-7 font-mono text-[11px]" />
                      </label>
                      <label class="space-y-1">
                        <span class="text-[11px] text-muted-foreground">Fact Column</span>
                        <select
                          v-if="factTableColumns.length > 0"
                          v-model="dim.factColumn"
                          class="h-7 w-full rounded-md border border-input bg-background px-1.5 font-mono text-[11px] text-foreground outline-none"
                        >
                          <option v-if="!factTableColumns.some((c) => c.name === dim.factColumn)" :value="dim.factColumn">
                            {{ dim.factColumn || 'Select…' }}
                          </option>
                          <option v-for="col in factTableColumns" :key="col.name" :value="col.name">
                            {{ col.name }}
                          </option>
                        </select>
                        <Input v-else v-model="dim.factColumn" class="h-7 font-mono text-[11px]" />
                      </label>
                      <label class="space-y-1">
                        <span class="text-[11px] text-muted-foreground">Dim Key Column</span>
                        <select
                          v-if="columnsForDimension(dim).length > 0"
                          v-model="dim.dimColumn"
                          class="h-7 w-full rounded-md border border-input bg-background px-1.5 font-mono text-[11px] text-foreground outline-none"
                        >
                          <option
                            v-if="!columnsForDimension(dim).some((c) => c.name === dim.dimColumn)"
                            :value="dim.dimColumn"
                          >
                            {{ dim.dimColumn || 'Select…' }}
                          </option>
                          <option v-for="col in columnsForDimension(dim)" :key="col.name" :value="col.name">
                            {{ col.name }}
                          </option>
                        </select>
                        <Input v-else v-model="dim.dimColumn" class="h-7 font-mono text-[11px]" />
                      </label>
                      <label class="space-y-1">
                        <span class="text-[11px] text-muted-foreground">Cardinality</span>
                        <select
                          v-model="dim.relationship"
                          class="h-7 w-full rounded-md border border-input bg-background px-1.5 text-[11px] text-foreground outline-none"
                        >
                          <option value="many_to_one">many_to_one</option>
                          <option value="one_to_one">one_to_one</option>
                        </select>
                      </label>
                    </div>

                    <!-- Levels -->
                    <div class="space-y-1.5">
                      <div class="flex items-center justify-between">
                        <span class="text-[11px] font-medium text-muted-foreground">
                          Hierarchy Levels (drill-down order)
                        </span>
                        <button
                          type="button"
                          class="text-[11px] font-medium text-primary hover:underline"
                          @click="addBlankLevel(dim)"
                        >
                          + Add Level
                        </button>
                      </div>
                      <div
                        v-for="(lvl, idx) in dim.levels"
                        :key="lvl.id"
                        class="flex items-center gap-1.5"
                      >
                        <span class="w-4 text-center text-[11px] tabular-nums text-fg-tertiary">
                          {{ idx + 1 }}
                        </span>
                        <Input v-model="lvl.name" placeholder="Level Name" class="h-7 flex-1 text-xs" />
                        <select
                          v-if="columnsForDimension(dim).length > 0"
                          v-model="lvl.column"
                          class="h-7 w-36 rounded-md border border-input bg-background px-1.5 font-mono text-[11px] text-foreground outline-none"
                        >
                          <option
                            v-if="!columnsForDimension(dim).some((c) => c.name === lvl.column)"
                            :value="lvl.column"
                          >
                            {{ lvl.column || 'Column…' }}
                          </option>
                          <option v-for="col in columnsForDimension(dim)" :key="col.name" :value="col.name">
                            {{ col.name }}
                          </option>
                        </select>
                        <Input v-else v-model="lvl.column" placeholder="column" class="h-7 w-36 font-mono text-xs" />

                        <select
                          v-model="lvl.timePart"
                          class="h-7 w-24 rounded-md border border-input bg-background px-1.5 text-[11px] text-foreground outline-none"
                          title="Optional time_part extraction"
                        >
                          <option value="">No time part</option>
                          <option value="year">year</option>
                          <option value="quarter">quarter</option>
                          <option value="month">month</option>
                          <option value="day">day</option>
                        </select>

                        <button
                          type="button"
                          :disabled="idx === 0"
                          @click="moveLevel(dim, idx, -1)"
                          class="rounded p-1 text-muted-foreground hover:bg-accent disabled:opacity-30"
                          aria-label="Move level up"
                        >
                          <ArrowUp class="h-3 w-3" />
                        </button>
                        <button
                          type="button"
                          :disabled="idx === dim.levels.length - 1"
                          @click="moveLevel(dim, idx, 1)"
                          class="rounded p-1 text-muted-foreground hover:bg-accent disabled:opacity-30"
                          aria-label="Move level down"
                        >
                          <ArrowDown class="h-3 w-3" />
                        </button>
                        <button
                          type="button"
                          @click="dim.levels = dim.levels.filter((l) => l.id !== lvl.id)"
                          class="rounded p-1 text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
                          aria-label="Remove level"
                        >
                          <Trash2 class="h-3 w-3" />
                        </button>
                      </div>
                    </div>
                  </div>
                </div>
              </div>

              <!-- STEP 4: Review & Create -->
              <div v-else class="space-y-4">
                <div class="flex items-center justify-between gap-3">
                  <div>
                    <h3 class="text-sm font-semibold text-foreground">Review & Generate Cube YAML</h3>
                    <p class="mt-0.5 text-xs text-muted-foreground">
                      Target file: <span class="font-mono text-foreground">{{ draft.filePath }}</span>
                    </p>
                  </div>
                  <div class="flex items-center gap-2">
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      class="h-7 text-xs whitespace-nowrap shrink-0"
                      :disabled="preflightLoading"
                      @click="runPreflightValidation"
                    >
                      <CheckCircle class="mr-1 h-3 w-3" />
                      {{ preflightLoading ? 'Checking…' : 'Pre-flight L1–L4' }}
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      class="h-7 text-xs whitespace-nowrap shrink-0"
                      @click="copyYaml"
                    >
                      <Copy class="mr-1 h-3 w-3" /> Copy YAML
                    </Button>
                  </div>
                </div>

                <!-- Draft validation messages -->
                <div v-if="validation.errors.length > 0" class="rounded-md border border-destructive/30 bg-destructive/10 p-3 text-xs text-destructive">
                  <div class="font-medium">Fix before creating:</div>
                  <ul class="mt-1 list-disc space-y-0.5 pl-4">
                    <li v-for="err in validation.errors" :key="err">{{ err }}</li>
                  </ul>
                </div>

                <div v-if="validation.warnings.length > 0" class="rounded-md border border-warning/30 bg-warning/10 p-3 text-xs text-warning">
                  <ul class="list-disc space-y-0.5 pl-4">
                    <li v-for="w in validation.warnings" :key="w">{{ w }}</li>
                  </ul>
                </div>

                <!-- Server L1-L4 preflight checks -->
                <div v-if="preflightError" class="rounded-md border border-border bg-surface p-2.5 text-xs text-muted-foreground">
                  {{ preflightError }}
                </div>
                <div v-else-if="preflightChecks" class="space-y-1.5 rounded-md border border-border bg-surface p-3 text-xs">
                  <div v-for="chk in preflightChecks" :key="chk.level + chk.name" class="flex items-start gap-2">
                    <CheckCircle v-if="chk.passed" class="mt-0.5 h-3.5 w-3.5 shrink-0 text-success" />
                    <AlertCircle v-else class="mt-0.5 h-3.5 w-3.5 shrink-0 text-destructive" />
                    <div class="min-w-0">
                      <span class="font-medium">{{ chk.level }} · {{ chk.name }}</span>
                      <div v-for="(err, i) in chk.errors" :key="i" class="text-muted-foreground">
                        {{ err.message }}
                      </div>
                    </div>
                  </div>
                  <div v-if="preflightDegraded" class="text-[11px] text-warning">
                    Server validation unreachable — local L1/L2 checks only.
                  </div>
                </div>

                <pre class="max-h-[340px] overflow-auto rounded-md border border-border bg-surface p-3 font-mono text-xs leading-relaxed text-foreground">{{ generatedYaml }}</pre>
              </div>
            </div>

            <!-- Wizard Footer -->
            <footer class="flex shrink-0 items-center justify-between gap-3 border-t border-border bg-surface px-5 py-3">
              <div class="flex min-w-0 items-center gap-2 text-xs">
                <template v-if="validation.valid">
                  <CheckCircle class="h-3.5 w-3.5 shrink-0 text-success" />
                  <span class="truncate text-muted-foreground">
                    {{ draft.measures.length }} measure(s) · {{ draft.dimensions.length }} dimension(s) ready
                  </span>
                </template>
                <template v-else>
                  <AlertTriangle class="h-3.5 w-3.5 shrink-0 text-warning" />
                  <span class="truncate text-muted-foreground">
                    {{ validation.errors[0] }}
                  </span>
                </template>
              </div>

              <div class="flex shrink-0 items-center gap-2">
                <Button
                  v-if="currentStep > 1"
                  type="button"
                  size="sm"
                  variant="outline"
                  class="whitespace-nowrap shrink-0"
                  @click="currentStep = (currentStep - 1) as WizardStep"
                >
                  Back
                </Button>
                <Button
                  v-if="currentStep < 4"
                  type="button"
                  size="sm"
                  class="whitespace-nowrap shrink-0"
                  @click="currentStep = (currentStep + 1) as WizardStep"
                >
                  Next
                </Button>
                <template v-else>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    class="whitespace-nowrap shrink-0"
                    :disabled="!validation.valid || creating"
                    @click="submitCube(false)"
                  >
                    Create Cube File
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    class="whitespace-nowrap shrink-0"
                    :disabled="!validation.valid || creating"
                    @click="submitCube(true)"
                  >
                    <Upload class="mr-1 h-3.5 w-3.5" />
                    {{ creating ? 'Creating…' : 'Create & Deploy' }}
                  </Button>
                </template>
              </div>
            </footer>
          </section>
        </div>
      </DialogContent>
    </DialogPortal>
  </DialogRoot>
</template>
