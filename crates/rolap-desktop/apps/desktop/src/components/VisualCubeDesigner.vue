<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { VueFlow, useVueFlow, type Edge, type Node, type NodeTypesObject } from '@vue-flow/core'
import { Background } from '@vue-flow/background'
import { Controls } from '@vue-flow/controls'
import '@vue-flow/core/dist/style.css'
import '@vue-flow/controls/dist/style.css'
import {
  AlertTriangle,
  Database,
  Layers,
  LayoutGrid,
  Loader2,
  Plus,
  RefreshCw,
  Trash2,
  Upload,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import DesignerNodeComponent from '@/components/DesignerNode.vue'
import type { CubeMeta } from '@/lib/mdxLanguage'
import {
  buildDesignerGraph,
  deleteAggregateTableInYaml,
  setCubeFinalRequiredInYaml,
  updateDimensionJoinInYaml,
  upsertAggregateTableInYaml,
  type DesignerNode,
} from '@/lib/visualDesigner'
import {
  updateCubeMetadataInYaml,
  upsertDimensionInYaml,
  type SemanticLineTarget,
} from '@/lib/semanticManager'
import { invoke } from '@/lib/tauri'
import { useToast } from '@/composables/useToast'

const props = defineProps<{
  yaml: string
  cubes: CubeMeta[]
  activePath?: string | null
}>()

const emit = defineEmits<{
  (e: 'update:yaml', yaml: string): void
  (e: 'reveal-node', target: SemanticLineTarget): void
}>()

const toast = useToast()

// Never wrap the VueFlow controller in reactive ref() — destructure fitView directly.
const { fitView } = useVueFlow()

const nodeTypes = {
  fact: DesignerNodeComponent,
  dimension: DesignerNodeComponent,
  snowflake: DesignerNodeComponent,
  aggregate: DesignerNodeComponent,
} as unknown as NodeTypesObject

const activeCube = computed<CubeMeta | null>(() => props.cubes[0] ?? null)
const graphModel = computed(() => buildDesignerGraph(props.cubes))

const selectedNodeId = ref<string | null>(null)
const syncingLive = ref(false)

// Keep node positions mutable locally when user drags nodes, while resetting on cube/topology change.
const nodePositions = ref<Map<string, { x: number; y: number }>>(new Map())

const flowNodes = computed(() => {
  return graphModel.value.nodes.map((n) => ({
    id: n.id,
    type: n.kind,
    position: nodePositions.value.get(n.id) ?? n.position,
    data: {
      ...n,
      selected: selectedNodeId.value === n.id,
    },
  })) as unknown as Node[]
})

const flowEdges = computed(() => {
  return graphModel.value.edges.map((e) => ({
    id: e.id,
    source: e.source,
    target: e.target,
    label: e.label,
    animated: e.kind === 'bridge' || e.kind === 'aggregate',
    style:
      e.kind === 'aggregate'
        ? { strokeDasharray: '4 4' }
        : e.kind === 'bridge'
          ? { strokeWidth: 2 }
          : undefined,
  })) as unknown as Edge[]
})

const selectedNode = computed<DesignerNode | null>(() => {
  const id = selectedNodeId.value
  if (!id) return graphModel.value.nodes[0] ?? null
  return graphModel.value.nodes.find((n) => n.id === id) ?? graphModel.value.nodes[0] ?? null
})

// Physical schema browser state
interface SourceEntry {
  name: string
  type?: string
}
interface TableEntry {
  schema: string
  name: string
  full_name: string
  row_count?: number | null
}
interface ColumnEntry {
  name: string
  data_type: string
  is_key?: boolean
}

const showCatalogBrowser = ref(false)
const sources = ref<SourceEntry[]>([])
const selectedSource = ref('')
const loadingTables = ref(false)
const sourceTables = ref<TableEntry[]>([])
const tableSearch = ref('')
const selectedTable = ref<TableEntry | null>(null)
const loadingColumns = ref(false)
const tableColumns = ref<ColumnEntry[]>([])
const introspectionError = ref<string | null>(null)

const filteredSourceTables = computed(() => {
  const q = tableSearch.value.trim().toLowerCase()
  if (!q) return sourceTables.value
  return sourceTables.value.filter(
    (t) => t.full_name.toLowerCase().includes(q) || t.name.toLowerCase().includes(q),
  )
})

// Editable Fact Inspector State
const factTableInput = ref('')
const factDatasourceInput = ref('')
const factGrainInput = ref('')
const factFinalRequired = ref(false)

// Editable Dimension Inspector State
const dimMode = ref<'star' | 'snowflake' | 'bridge' | 'degenerate'>('star')
const dimTableInput = ref('')
const dimParentInput = ref('')
const dimFactColInput = ref('')
const dimColInput = ref('')
const dimRelInput = ref('many_to_one')
const bridgeTableInput = ref('')
const bridgeFactColInput = ref('')
const bridgeDimColInput = ref('')
const bridgeTargetDimColInput = ref('')
const bridgeWeightColInput = ref('')

// Editable Aggregate Table State
const aggTableInput = ref('')
const aggGrainInput = ref('')
const aggMeasuresInput = ref('')
const editingOriginalAggTable = ref<string | undefined>(undefined)

watch(
  selectedNode,
  (node) => {
    if (!node) return
    if (node.kind === 'fact' && activeCube.value) {
      factTableInput.value = activeCube.value.fact_table ?? ''
      factDatasourceInput.value = activeCube.value.datasource ?? ''
      factGrainInput.value = activeCube.value.grain ?? ''
      factFinalRequired.value = Boolean(activeCube.value.final_required)
    } else if ((node.kind === 'dimension' || node.kind === 'snowflake') && node.dimension) {
      const d = node.dimension
      dimTableInput.value = d.table ?? ''
      dimParentInput.value = d.parent_dimension ?? ''
      dimFactColInput.value = d.join?.fact_column ?? ''
      dimColInput.value = d.join?.dim_column ?? ''
      dimRelInput.value = d.join?.relationship ?? 'many_to_one'
      bridgeTableInput.value = d.bridge?.bridge_table ?? ''
      bridgeFactColInput.value = d.bridge?.bridge_fact_column ?? ''
      bridgeDimColInput.value = d.bridge?.bridge_dim_column ?? ''
      bridgeTargetDimColInput.value = d.bridge?.dim_column ?? ''
      bridgeWeightColInput.value = d.bridge?.weight_column ?? ''
      if (d.bridge?.bridge_table) dimMode.value = 'bridge'
      else if (d.parent_dimension) dimMode.value = 'snowflake'
      else if (!d.table && !d.join?.fact_column) dimMode.value = 'degenerate'
      else dimMode.value = 'star'
    } else if (node.kind === 'aggregate' && node.aggregateTable) {
      aggTableInput.value = node.aggregateTable.table
      aggGrainInput.value = node.aggregateTable.grain_dimensions.join(', ')
      aggMeasuresInput.value = node.aggregateTable.measures.join(', ')
      editingOriginalAggTable.value = node.aggregateTable.table
    }
  },
  { immediate: true },
)

watch(
  () => activeCube.value?.name,
  () => {
    nodePositions.value = new Map()
    selectedNodeId.value = activeCube.value ? `fact::${activeCube.value.name}` : null
  },
)

function emitYamlChange(res: { yaml: string; error?: string }, okMsg: string) {
  if (res.error) {
    toast.error(res.error)
    return
  }
  emit('update:yaml', res.yaml)
  toast.success(okMsg)
}

function saveFactInspector() {
  if (!activeCube.value) return
  const res = updateCubeMetadataInYaml(props.yaml, {
    name: activeCube.value.name,
    description: activeCube.value.description,
    datasource: factDatasourceInput.value.trim() || null,
    fact_table: factTableInput.value.trim() || null,
    grain: factGrainInput.value.trim() || null,
    final_required: factFinalRequired.value,
  })
  emitYamlChange(res, `Updated cube '${activeCube.value.name}'`)
}

function toggleFinalFlag() {
  const next = !Boolean(activeCube.value?.final_required)
  factFinalRequired.value = next
  const res = setCubeFinalRequiredInYaml(props.yaml, next)
  emitYamlChange(res, next ? 'Enabled FINAL deduplication' : 'Disabled FINAL deduplication')
}

function saveDimensionInspector() {
  if (!selectedNode.value?.dimension) return
  const dimName = selectedNode.value.dimension.name
  const res = updateDimensionJoinInYaml(props.yaml, dimName, {
    table: dimMode.value === 'degenerate' ? null : dimTableInput.value.trim() || null,
    parent_dimension: dimMode.value === 'snowflake' ? dimParentInput.value.trim() || null : null,
    fact_column:
      dimMode.value === 'star' || dimMode.value === 'snowflake'
        ? dimFactColInput.value.trim() || null
        : null,
    dim_column:
      dimMode.value === 'star' || dimMode.value === 'snowflake'
        ? dimColInput.value.trim() || 'id'
        : null,
    relationship:
      dimMode.value === 'star' || dimMode.value === 'snowflake'
        ? dimRelInput.value.trim() || 'many_to_one'
        : null,
    bridge:
      dimMode.value === 'bridge'
        ? {
            bridge_table: bridgeTableInput.value.trim(),
            bridge_fact_column: bridgeFactColInput.value.trim(),
            bridge_dim_column: bridgeDimColInput.value.trim(),
            dim_column: bridgeTargetDimColInput.value.trim() || 'id',
            weight_column: bridgeWeightColInput.value.trim() || null,
          }
        : null,
  })
  emitYamlChange(res, `Updated join topology for '${dimName}'`)
}

function startNewAggregateTable() {
  const cube = activeCube.value
  const firstDim = cube?.dimensions[0]?.name
  const firstMeasure = cube?.measures[0]?.name
  editingOriginalAggTable.value = undefined
  aggTableInput.value = cube?.fact_table ? `${cube.fact_table}_agg` : 'agg_rollup'
  aggGrainInput.value = firstDim ? `${firstDim}.${cube?.dimensions[0]?.hierarchies[0]?.levels[0]?.name || 'Key'}` : ''
  aggMeasuresInput.value = firstMeasure || ''
  selectedNodeId.value = null
}

function saveAggregateTable() {
  const table = aggTableInput.value.trim()
  if (!table) {
    toast.error('Aggregate table name is required')
    return
  }
  const grains = aggGrainInput.value
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean)
  const measures = aggMeasuresInput.value
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean)
  const res = upsertAggregateTableInYaml(
    props.yaml,
    {
      table,
      grain_dimensions: grains,
      measures,
    },
    editingOriginalAggTable.value,
  )
  if (!res.error) {
    selectedNodeId.value = `agg::${table}`
    editingOriginalAggTable.value = table
  }
  emitYamlChange(res, `Saved aggregate rollup '${table}'`)
}

function removeAggregateTable(table: string) {
  const res = deleteAggregateTableInYaml(props.yaml, table)
  if (!res.error) {
    selectedNodeId.value = activeCube.value ? `fact::${activeCube.value.name}` : null
  }
  emitYamlChange(res, `Removed aggregate rollup '${table}'`)
}

function onNodeClick(evt: unknown) {
  const node = (evt as { node?: { id?: string } })?.node
  if (node?.id) {
    selectedNodeId.value = node.id
  }
}

function onNodeDragStop(evt: unknown) {
  const node = (evt as { node?: { id?: string; position?: { x: number; y: number } } })?.node
  if (node?.id && node.position) {
    const next = new Map(nodePositions.value)
    next.set(node.id, { x: node.position.x, y: node.position.y })
    nodePositions.value = next
  }
}

function resetLayout() {
  nodePositions.value = new Map()
  setTimeout(() => {
    fitView({ padding: 0.2 })
  }, 40)
}

async function syncLiveCatalog() {
  if (!props.yaml.trim()) return
  syncingLive.value = true
  try {
    await invoke('sync_live_catalog', {
      name: activeCube.value?.name || null,
      yaml: props.yaml,
      schema_path: props.activePath || null,
    })
    toast.success(`Synced '${activeCube.value?.name || 'catalog'}' live to rolap-server`)
  } catch (e: unknown) {
    const msg = typeof e === 'string' && e ? e : (e as { message?: string })?.message || 'Live catalog sync failed'
    toast.error(msg)
  } finally {
    syncingLive.value = false
  }
}

async function loadDatasources() {
  introspectionError.value = null
  const found: SourceEntry[] = []
  try {
    const res = await invoke<{ databases?: Array<{ name: string; type?: string }> }>('list_databases')
    for (const d of res.databases ?? []) {
      found.push({ name: d.name, type: d.type })
    }
  } catch {
    // Fallback to server list_datasources when config list unavailable
  }
  if (found.length === 0) {
    try {
      const res = await invoke<{ datasources?: Array<{ name: string; type?: string }> }>('list_datasources')
      for (const d of res.datasources ?? []) {
        if (!found.some((x) => x.name === d.name)) found.push({ name: d.name, type: d.type })
      }
    } catch {
      // Offline mode
    }
  }
  sources.value = found
  if (!selectedSource.value && found.length > 0) {
    selectedSource.value = found[0].name
    void introspectTables()
  }
}

async function introspectTables() {
  if (!selectedSource.value) return
  loadingTables.value = true
  introspectionError.value = null
  sourceTables.value = []
  selectedTable.value = null
  tableColumns.value = []
  try {
    const res = await invoke<{ tables?: TableEntry[] }>('introspect_source_tables', {
      source_name: selectedSource.value,
      schema: null,
    })
    sourceTables.value = res.tables ?? []
  } catch (e: unknown) {
    introspectionError.value =
      typeof e === 'string' && e ? e : (e as { message?: string })?.message || 'Could not inspect source tables'
  } finally {
    loadingTables.value = false
  }
}

async function pickPhysicalTable(tbl: TableEntry) {
  selectedTable.value = tbl
  loadingColumns.value = true
  tableColumns.value = []
  try {
    const res = await invoke<{ columns?: ColumnEntry[] }>('introspect_table_columns', {
      source_name: selectedSource.value,
      schema: tbl.schema,
      table: tbl.name,
    })
    tableColumns.value = res.columns ?? []
  } catch (e: unknown) {
    introspectionError.value =
      typeof e === 'string' && e ? e : (e as { message?: string })?.message || 'Could not inspect table columns'
  } finally {
    loadingColumns.value = false
  }
}

function addDimensionFromTable(tbl: TableEntry) {
  const keyCol = tableColumns.value.find((c) => c.is_key)?.name || tableColumns.value[0]?.name || 'id'
  const firstLabelCol =
    tableColumns.value.find((c) => !c.is_key)?.name || keyCol
  const cleanDim = tbl.name.replace(/^dim_/i, '').replace(/^[a-z]/, (c) => c.toUpperCase()) || tbl.name
  const res = upsertDimensionInYaml(props.yaml, {
    name: cleanDim,
    table: tbl.full_name,
    fact_column: `${tbl.name.replace(/^dim_/i, '')}_id`,
    dim_column: keyCol,
    relationship: 'many_to_one',
    levels: [{ name: firstLabelCol, column: firstLabelCol }],
  })
  if (!res.error) {
    selectedNodeId.value = `dim::${cleanDim}`
  }
  emitYamlChange(res, `Added dimension '${cleanDim}' from ${tbl.full_name}`)
}

function setFactFromTable(tbl: TableEntry) {
  if (!activeCube.value) return
  const res = updateCubeMetadataInYaml(props.yaml, {
    name: activeCube.value.name,
    description: activeCube.value.description,
    datasource: selectedSource.value || activeCube.value.datasource,
    fact_table: tbl.full_name,
    grain: activeCube.value.grain,
    final_required: activeCube.value.final_required,
  })
  emitYamlChange(res, `Set fact_table to ${tbl.full_name}`)
}

onMounted(() => {
  void loadDatasources()
})
</script>

<template>
  <div class="flex h-full min-h-[480px] flex-col" data-testid="visual-cube-designer">
    <!-- Top Visual Toolbar -->
    <div class="flex flex-wrap items-center justify-between gap-2 border-b bg-muted/30 px-3 py-2 text-xs">
      <div class="flex flex-wrap items-center gap-1.5">
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="h-7 px-2 text-xs"
          data-testid="designer-toggle-browser"
          @click="showCatalogBrowser = !showCatalogBrowser; showCatalogBrowser && loadDatasources()"
        >
          <Database class="mr-1 h-3.5 w-3.5 text-primary" />
          {{ showCatalogBrowser ? 'Hide Physical Browser' : 'Physical Tables' }}
        </Button>
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="h-7 px-2 text-xs"
          data-testid="designer-add-agg"
          :disabled="!activeCube"
          @click="startNewAggregateTable"
        >
          <Plus class="mr-1 h-3.5 w-3.5 text-success" />
          Add MV Rollup
        </Button>
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="h-7 px-2 text-xs"
          data-testid="designer-toggle-final"
          :disabled="!activeCube"
          @click="toggleFinalFlag"
        >
          {{ activeCube?.final_required ? 'FINAL: On' : 'FINAL: Off' }}
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          class="h-7 px-2 text-xs"
          @click="resetLayout"
        >
          <LayoutGrid class="mr-1 h-3.5 w-3.5" />
          Fit View
        </Button>
      </div>

      <div class="flex items-center gap-2">
        <Button
          type="button"
          size="sm"
          class="h-7 px-2.5 text-xs"
          data-testid="designer-sync-live"
          :disabled="!yaml.trim() || syncingLive"
          @click="syncLiveCatalog"
        >
          <Loader2 v-if="syncingLive" class="mr-1 h-3.5 w-3.5 animate-spin" />
          <Upload v-else class="mr-1 h-3.5 w-3.5" />
          Sync Live
        </Button>
      </div>
    </div>

    <!-- Topology validation diagnostics -->
    <div
      v-if="graphModel.issues.length > 0"
      class="border-b border-warning/30 bg-warning/10 px-3 py-1.5 text-xs space-y-0.5"
      data-testid="designer-topology-issues"
    >
      <div
        v-for="(issue, idx) in graphModel.issues"
        :key="idx"
        class="flex items-center gap-1.5"
        :class="issue.severity === 'error' ? 'text-destructive' : 'text-warning'"
      >
        <AlertTriangle class="h-3.5 w-3.5 shrink-0" />
        <span>{{ issue.message }}</span>
      </div>
    </div>

    <!-- Main 3-way layout: Optional Physical Browser + VueFlow ER Canvas + Inspector -->
    <div class="grid flex-1 min-h-0 grid-cols-1 lg:grid-cols-12">
      <!-- Physical Table Browser -->
      <div
        v-if="showCatalogBrowser"
        class="lg:col-span-3 flex flex-col border-b lg:border-b-0 lg:border-r bg-muted/20 p-2.5 space-y-2 overflow-y-auto max-h-[520px]"
        data-testid="designer-physical-browser"
      >
        <div class="flex items-center justify-between gap-1">
          <span class="text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
            Datasource Catalog
          </span>
          <button
            type="button"
            class="rounded p-1 text-muted-foreground hover:bg-accent"
            title="Refresh tables"
            @click="introspectTables"
          >
            <RefreshCw class="h-3 w-3" :class="{ 'animate-spin': loadingTables }" />
          </button>
        </div>

        <select
          v-model="selectedSource"
          class="h-7 w-full rounded border border-input bg-background px-2 text-xs outline-none focus:ring-1 focus:ring-ring"
          @change="introspectTables"
        >
          <option v-if="sources.length === 0" value="">No datasources configured</option>
          <option v-for="s in sources" :key="s.name" :value="s.name">
            {{ s.name }}{{ s.type ? ` (${s.type})` : '' }}
          </option>
        </select>

        <Input v-model="tableSearch" class="h-7 text-xs" placeholder="Filter tables..." />

        <div v-if="introspectionError" class="rounded border border-destructive/30 bg-destructive/10 p-2 text-[11px] text-destructive">
          {{ introspectionError }}
        </div>

        <div class="space-y-1 max-h-48 overflow-y-auto">
          <button
            v-for="tbl in filteredSourceTables"
            :key="tbl.full_name"
            type="button"
            class="flex w-full items-center justify-between gap-1 rounded border px-2 py-1 text-left text-[11px] transition-colors"
            :class="selectedTable?.full_name === tbl.full_name
              ? 'border-primary bg-primary/10 text-primary'
              : 'border-border/70 bg-background text-foreground hover:bg-accent'"
            @click="pickPhysicalTable(tbl)"
          >
            <span class="truncate font-mono">{{ tbl.full_name }}</span>
            <span v-if="tbl.row_count !== null && tbl.row_count !== undefined" class="shrink-0 text-[10px] text-muted-foreground tabular-nums">
              {{ tbl.row_count.toLocaleString() }}
            </span>
          </button>
          <div v-if="!loadingTables && filteredSourceTables.length === 0" class="py-2 text-center text-[11px] text-muted-foreground">
            No tables found.
          </div>
        </div>

        <div v-if="selectedTable" class="border-t pt-2 space-y-2">
          <div class="text-[11px] font-mono font-medium truncate">{{ selectedTable.full_name }}</div>
          <div class="flex flex-wrap gap-1.5">
            <Button type="button" size="sm" variant="outline" class="h-6 px-2 text-[11px]" @click="setFactFromTable(selectedTable)">
              Set Fact Table
            </Button>
            <Button type="button" size="sm" class="h-6 px-2 text-[11px]" @click="addDimensionFromTable(selectedTable)">
              + Dimension
            </Button>
          </div>
          <div v-if="loadingColumns" class="text-[11px] text-muted-foreground">Loading columns…</div>
          <div v-else-if="tableColumns.length > 0" class="max-h-32 overflow-y-auto space-y-0.5 text-[10px]">
            <div v-for="col in tableColumns" :key="col.name" class="flex justify-between gap-2 font-mono">
              <span class="truncate text-foreground">{{ col.is_key ? '🔑 ' : '' }}{{ col.name }}</span>
              <span class="shrink-0 text-muted-foreground">{{ col.data_type }}</span>
            </div>
          </div>
        </div>
      </div>

      <!-- VueFlow Star / Snowflake / Bridge / Aggregate ER Canvas -->
      <div
        :class="showCatalogBrowser ? 'lg:col-span-5' : 'lg:col-span-8'"
        class="relative min-h-[440px] border-b lg:border-b-0 lg:border-r bg-background"
      >
        <div
          v-if="!activeCube"
          class="flex h-full items-center justify-center p-6 text-center text-xs text-muted-foreground"
        >
          Open or author a valid YAML cube definition to inspect and edit its Star / Snowflake ER model visually.
        </div>
        <VueFlow
          v-else
          :nodes="flowNodes"
          :edges="flowEdges"
          :node-types="nodeTypes"
          :min-zoom="0.2"
          :max-zoom="2"
          fit-view-on-init
          @node-click="onNodeClick"
          @node-drag-stop="onNodeDragStop"
        >
          <Background :gap="18" :size="1" />
          <Controls />
        </VueFlow>
      </div>

      <!-- Right Topology & Join Inspector -->
      <div class="lg:col-span-4 flex flex-col bg-muted/10 p-3 space-y-3 overflow-y-auto max-h-[520px]" data-testid="designer-inspector">
        <template v-if="selectedNode?.kind === 'fact' && activeCube">
          <div class="flex items-center justify-between border-b pb-2">
            <div>
              <div class="text-xs font-semibold">Fact Table · {{ activeCube.name }}</div>
              <div class="text-[11px] text-muted-foreground">Physical mapping &amp; FINAL policy</div>
            </div>
            <button
              type="button"
              class="text-[11px] text-primary hover:underline"
              @click="emit('reveal-node', { kind: 'cube', name: activeCube.name })"
            >
              Locate YAML
            </button>
          </div>
          <div class="space-y-2 text-xs">
            <div class="space-y-1">
              <Label class="text-[11px]">Datasource</Label>
              <Input v-model="factDatasourceInput" class="h-7 text-xs font-mono" placeholder="clickhouse_prod" />
            </div>
            <div class="space-y-1">
              <Label class="text-[11px]">Fact Table</Label>
              <Input v-model="factTableInput" class="h-7 text-xs font-mono" placeholder="sales.fact_order_lines" />
            </div>
            <div class="space-y-1">
              <Label class="text-[11px]">Grain</Label>
              <Input v-model="factGrainInput" class="h-7 text-xs" placeholder="one row per line item" />
            </div>
            <label class="flex items-center gap-2 pt-1 text-xs">
              <input v-model="factFinalRequired" type="checkbox" class="rounded border-input" />
              <span>Require FINAL modifier (ReplacingMergeTree deduplication)</span>
            </label>
            <Button type="button" size="sm" class="h-7 w-full text-xs" @click="saveFactInspector">
              Apply Cube Changes
            </Button>
          </div>
        </template>

        <template v-else-if="(selectedNode?.kind === 'dimension' || selectedNode?.kind === 'snowflake') && selectedNode.dimension">
          <div class="flex items-center justify-between border-b pb-2">
            <div>
              <div class="text-xs font-semibold">Dimension · {{ selectedNode.dimension.name }}</div>
              <div class="text-[11px] text-muted-foreground">Star, Snowflake &amp; M:M Bridge routing</div>
            </div>
            <button
              type="button"
              class="text-[11px] text-primary hover:underline"
              @click="emit('reveal-node', { kind: 'dimension', name: selectedNode.dimension.name })"
            >
              Locate YAML
            </button>
          </div>

          <div class="grid grid-cols-2 gap-1 rounded border border-border bg-muted p-0.5 text-[11px]">
            <button
              v-for="m in ([
                { id: 'star', label: 'Star (1:N)' },
                { id: 'snowflake', label: 'Snowflake' },
                { id: 'bridge', label: 'M:M Bridge' },
                { id: 'degenerate', label: 'Degenerate' },
              ] as const)"
              :key="m.id"
              type="button"
              class="rounded px-2 py-1 font-medium transition-colors"
              :class="dimMode === m.id ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
              @click="dimMode = m.id"
            >
              {{ m.label }}
            </button>
          </div>

          <div class="space-y-2 text-xs">
            <div v-if="dimMode !== 'degenerate'" class="space-y-1">
              <Label class="text-[11px]">Dimension Table</Label>
              <Input v-model="dimTableInput" class="h-7 text-xs font-mono" placeholder="sales.dim_product" />
            </div>

            <div v-if="dimMode === 'snowflake'" class="space-y-1">
              <Label class="text-[11px]">Parent Dimension (Snowflake)</Label>
              <Input v-model="dimParentInput" class="h-7 text-xs" placeholder="Product" />
            </div>

            <template v-if="dimMode === 'star' || dimMode === 'snowflake'">
              <div class="grid grid-cols-2 gap-2">
                <div class="space-y-1">
                  <Label class="text-[11px]">{{ dimMode === 'snowflake' ? 'Parent Key' : 'Fact FK' }}</Label>
                  <Input v-model="dimFactColInput" class="h-7 text-xs font-mono" placeholder="product_id" />
                </div>
                <div class="space-y-1">
                  <Label class="text-[11px]">Dim Key</Label>
                  <Input v-model="dimColInput" class="h-7 text-xs font-mono" placeholder="id" />
                </div>
              </div>
              <div class="space-y-1">
                <Label class="text-[11px]">Relationship</Label>
                <select
                  v-model="dimRelInput"
                  class="h-7 w-full rounded border border-input bg-background px-2 text-xs outline-none focus:ring-1 focus:ring-ring"
                >
                  <option value="many_to_one">many_to_one</option>
                  <option value="one_to_one">one_to_one</option>
                </select>
              </div>
            </template>

            <template v-if="dimMode === 'bridge'">
              <div class="space-y-1">
                <Label class="text-[11px]">Bridge Table</Label>
                <Input v-model="bridgeTableInput" class="h-7 text-xs font-mono" placeholder="sales.bridge_order_tags" />
              </div>
              <div class="grid grid-cols-2 gap-2">
                <div class="space-y-1">
                  <Label class="text-[11px]">Bridge Fact Col</Label>
                  <Input v-model="bridgeFactColInput" class="h-7 text-xs font-mono" placeholder="order_id" />
                </div>
                <div class="space-y-1">
                  <Label class="text-[11px]">Bridge Dim Col</Label>
                  <Input v-model="bridgeDimColInput" class="h-7 text-xs font-mono" placeholder="tag_id" />
                </div>
              </div>
              <div class="grid grid-cols-2 gap-2">
                <div class="space-y-1">
                  <Label class="text-[11px]">Target Dim Col</Label>
                  <Input v-model="bridgeTargetDimColInput" class="h-7 text-xs font-mono" placeholder="id" />
                </div>
                <div class="space-y-1">
                  <Label class="text-[11px]">Weight Column (opt)</Label>
                  <Input v-model="bridgeWeightColInput" class="h-7 text-xs font-mono" placeholder="allocation_weight" />
                </div>
              </div>
            </template>

            <Button type="button" size="sm" class="h-7 w-full text-xs" @click="saveDimensionInspector">
              Apply Join Changes
            </Button>
          </div>
        </template>

        <template v-else>
          <div class="flex items-center justify-between border-b pb-2">
            <div>
              <div class="text-xs font-semibold flex items-center gap-1.5">
                <Layers class="h-3.5 w-3.5 text-success" />
                Aggregate Rollup Table (MV)
              </div>
              <div class="text-[11px] text-muted-foreground">Path A pre-aggregated rollup routing</div>
            </div>
          </div>

          <div class="space-y-2 text-xs">
            <div class="space-y-1">
              <Label class="text-[11px]">Aggregate / MV Table</Label>
              <Input v-model="aggTableInput" class="h-7 text-xs font-mono" placeholder="sales.agg_daily_brand" />
            </div>
            <div class="space-y-1">
              <Label class="text-[11px]">Grain Dimensions (comma-separated)</Label>
              <Input v-model="aggGrainInput" class="h-7 text-xs font-mono" placeholder="Product.Brand, Time.Year" />
            </div>
            <div class="space-y-1">
              <Label class="text-[11px]">Covered Measures (comma-separated)</Label>
              <Input v-model="aggMeasuresInput" class="h-7 text-xs font-mono" placeholder="Unit Sales, Store Sales" />
            </div>
            <div class="flex gap-2">
              <Button type="button" size="sm" class="h-7 flex-1 text-xs" @click="saveAggregateTable">
                Save Rollup
              </Button>
              <Button
                v-if="editingOriginalAggTable"
                type="button"
                size="sm"
                variant="outline"
                class="h-7 px-2 text-xs text-destructive"
                @click="removeAggregateTable(editingOriginalAggTable)"
              >
                <Trash2 class="h-3.5 w-3.5" />
              </Button>
            </div>
          </div>
        </template>
      </div>
    </div>
  </div>
</template>
