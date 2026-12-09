<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
  AlertCircle,
  Box,
  Calendar,
  ChevronDown,
  ChevronRight,
  CircleDot,
  Copy,
  FileCode2,
  FolderTree,
  GitBranch,
  Hash,
  Layers,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  Search,
  Sigma,
  Table2,
  Trash2,
  ChevronsDownUp,
  ChevronsUpDown,
  Wand2,
  X,
  Eye,
  EyeOff,
} from '@lucide/vue'
import Dialog from '@/components/ui/dialog.vue'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import {
  buildCubeExplorerTree,
  collectExpandableCubeIds,
  defaultExpandedCubeIds,
  filterCubeTree,
  type CubeTreeKindFilter,
  type CubeTreeNode,
} from '@/lib/cubeExplorer'
import type { CubeMeta } from '@/lib/mdxLanguage'
import type {
  SemanticCubeInput,
  SemanticDimensionInput,
  SemanticLevelInput,
  SemanticLineTarget,
  SemanticMeasureInput,
} from '@/lib/semanticManager'

const props = withDefaults(
  defineProps<{
    cubes: CubeMeta[]
    loading?: boolean
    errorMsg?: string | null
    unavailableReason?: string | null
    mode?: 'explorer' | 'manage'
    title?: string
    showRefresh?: boolean
  }>(),
  {
    loading: false,
    errorMsg: null,
    unavailableReason: null,
    mode: 'explorer',
    title: 'Semantic Layer',
    showRefresh: true,
  },
)

const emit = defineEmits<{
  insert: [
    payload: {
      snippet: string
      kind: 'measure' | 'level' | 'cube'
      label: string
      cubeName: string
    },
  ]
  'new-query': [payload: { cubeName: string; mdx: string }]
  'open-pivot': [payload: { cubeName: string }]
  refresh: []
  'open-wizard': []
  'reveal-node': [target: SemanticLineTarget]
  'save-cube': [payload: { input: SemanticCubeInput }]
  'save-measure': [payload: { cubeName: string; originalName?: string; input: SemanticMeasureInput }]
  'delete-measure': [payload: { cubeName: string; name: string }]
  'save-dimension': [payload: { cubeName: string; originalName?: string; input: SemanticDimensionInput }]
  'delete-dimension': [payload: { cubeName: string; name: string }]
  'save-level': [
    payload: {
      cubeName: string
      dimensionName: string
      hierarchyName?: string
      originalName?: string
      input: SemanticLevelInput
    },
  ]
  'delete-level': [
    payload: { cubeName: string; dimensionName: string; hierarchyName?: string; name: string },
  ]
}>()

const searchQuery = ref('')
const kindFilter = ref<CubeTreeKindFilter>('all')
const showHidden = ref(false)
const expandedIds = ref<Set<string>>(new Set())
const selectedNodeId = ref<string | null>(null)
const copiedSnippet = ref(false)

const treeNodes = computed(() =>
  buildCubeExplorerTree(props.cubes, { includeHidden: showHidden.value || props.mode === 'manage' }),
)
const isSearching = computed(() => searchQuery.value.trim().length > 0 || kindFilter.value !== 'all')
const filteredTree = computed(() =>
  filterCubeTree(treeNodes.value, searchQuery.value, kindFilter.value),
)

watch(
  () => props.cubes,
  (nextCubes) => {
    if (nextCubes.length > 0 && expandedIds.value.size === 0) {
      expandedIds.value = defaultExpandedCubeIds(buildCubeExplorerTree(nextCubes))
    }
  },
  { immediate: true },
)

interface VisibleRow {
  node: CubeTreeNode
  depth: number
  hasChildren: boolean
  expanded: boolean
}

const visibleRows = computed<VisibleRow[]>(() => {
  const rows: VisibleRow[] = []
  const walk = (nodes: CubeTreeNode[], depth: number) => {
    for (const node of nodes) {
      const hasChildren = node.children.length > 0
      const expanded = isSearching.value || expandedIds.value.has(node.id)
      rows.push({ node, depth, hasChildren, expanded })
      if (hasChildren && expanded) {
        walk(node.children, depth + 1)
      }
    }
  }
  walk(filteredTree.value, 0)
  return rows
})

const selectedNode = computed<CubeTreeNode | null>(() => {
  if (!selectedNodeId.value) return null
  return visibleRows.value.find((r) => r.node.id === selectedNodeId.value)?.node ?? null
})

const allExpanded = computed(() => {
  const expandable = collectExpandableCubeIds(treeNodes.value)
  if (expandable.size === 0) return false
  for (const id of expandable) {
    if (!expandedIds.value.has(id)) return false
  }
  return true
})

const toggleExpandAll = () => {
  if (allExpanded.value) {
    expandedIds.value = new Set()
  } else {
    expandedIds.value = collectExpandableCubeIds(treeNodes.value)
  }
}

const toggleExpand = (id: string) => {
  const next = new Set(expandedIds.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  expandedIds.value = next
}

const emitInsert = (node: CubeTreeNode) => {
  if (!node.mdxSnippet) return
  if (node.kind !== 'measure' && node.kind !== 'level' && node.kind !== 'cube') return
  emit('insert', {
    snippet: node.mdxSnippet,
    kind: node.kind,
    label: node.label,
    cubeName: node.cubeName,
  })
}

const revealNodeInYaml = (node: CubeTreeNode) => {
  if (node.kind === 'cube') {
    emit('reveal-node', { kind: 'cube', name: node.label, cubeName: node.cubeName })
  } else if (node.kind === 'measure') {
    emit('reveal-node', { kind: 'measure', name: node.label, cubeName: node.cubeName })
  } else if (node.kind === 'dimension') {
    emit('reveal-node', { kind: 'dimension', name: node.label, cubeName: node.cubeName })
  } else if (node.kind === 'level') {
    emit('reveal-node', {
      kind: 'level',
      name: node.label,
      cubeName: node.cubeName,
      parentDimension: node.meta?.parentDimension,
    })
  }
}

const onRowClick = (row: VisibleRow) => {
  selectedNodeId.value = row.node.id
  if (props.mode === 'explorer') {
    if (row.node.kind === 'measure' || row.node.kind === 'level') {
      emitInsert(row.node)
      return
    }
    if (row.hasChildren) toggleExpand(row.node.id)
    return
  }

  // Manage mode: jump to YAML line for semantic elements or toggle folder containers
  if (row.hasChildren) toggleExpand(row.node.id)
  if (row.node.kind !== 'section' && row.node.kind !== 'hierarchy') {
    revealNodeInYaml(row.node)
  }
}

const iconForNode = (node: CubeTreeNode) => {
  switch (node.kind) {
    case 'cube':
      return Box
    case 'section':
      return FolderTree
    case 'measure':
      return node.meta?.calculated ? Sigma : Hash
    case 'dimension':
      return node.meta?.isCalendar ? Calendar : Layers
    case 'hierarchy':
      return GitBranch
    case 'level':
      return CircleDot
  }
}

const copyMdxRef = async (text: string) => {
  try {
    await navigator.clipboard.writeText(text)
    copiedSnippet.value = true
    setTimeout(() => {
      copiedSnippet.value = false
    }, 1200)
  } catch {
    // Clipboard unavailable
  }
}

const totalMeasures = computed(() =>
  props.cubes.reduce((acc, cube) => acc + (cube.measures?.length ?? 0), 0),
)

// ── Semantic Modeling CRUD Dialog State (Manage mode) ─────────────────────

const measureDialogOpen = ref(false)
const editingMeasureOriginal = ref<string | undefined>(undefined)
const targetCubeName = ref('')
const measureForm = ref<SemanticMeasureInput>({
  name: '',
  column: '',
  aggregation: 'sum',
  calculated: false,
  expression: '',
  format_string: '',
  folder: '',
  hidden: false,
  offset: '',
  semi_additive: '',
})

const dimDialogOpen = ref(false)
const editingDimOriginal = ref<string | undefined>(undefined)
const dimForm = ref<SemanticDimensionInput>({
  name: '',
  table: '',
  degenerate: false,
  fact_column: '',
  dim_column: 'id',
  relationship: 'many_to_one',
  is_calendar: false,
  hierarchy_name: '',
})

const levelDialogOpen = ref(false)
const editingLevelOriginal = ref<string | undefined>(undefined)
const targetDimName = ref('')
const targetHierName = ref<string | undefined>(undefined)
const levelForm = ref<SemanticLevelInput>({
  name: '',
  column: '',
  time_part: '',
})

const cubeDialogOpen = ref(false)
const cubeForm = ref<SemanticCubeInput>({
  name: '',
  description: '',
  datasource: '',
  fact_table: '',
  grain: '',
  default_measure: '',
})

const openAddMeasure = (cubeName: string, folder?: string) => {
  targetCubeName.value = cubeName
  editingMeasureOriginal.value = undefined
  measureForm.value = {
    name: '',
    column: '',
    aggregation: 'sum',
    calculated: false,
    expression: '',
    format_string: '#,##0.00',
    folder: folder ?? '',
    hidden: false,
    offset: '',
    semi_additive: '',
  }
  measureDialogOpen.value = true
}

const openEditMeasure = (node: CubeTreeNode) => {
  const m = node.meta?.measureSpec
  targetCubeName.value = node.cubeName
  editingMeasureOriginal.value = node.label
  const isCalc = m?.aggregation === 'calculated' || Boolean(m?.expression && !m?.column)
  measureForm.value = {
    name: m?.name ?? node.label,
    column: m?.column ?? '',
    aggregation: isCalc ? 'calculated' : m?.aggregation || 'sum',
    calculated: isCalc,
    expression: m?.expression ?? '',
    format_string: m?.format_string ?? '',
    folder: m?.folder ?? '',
    hidden: m?.hidden === true,
    offset: m?.offset ?? '',
    semi_additive: m?.semi_additive ?? '',
  }
  measureDialogOpen.value = true
}

const submitMeasureForm = () => {
  if (!measureForm.value.name.trim()) return
  emit('save-measure', {
    cubeName: targetCubeName.value,
    originalName: editingMeasureOriginal.value,
    input: { ...measureForm.value },
  })
  measureDialogOpen.value = false
}

const openAddDimension = (cubeName: string) => {
  targetCubeName.value = cubeName
  editingDimOriginal.value = undefined
  dimForm.value = {
    name: '',
    table: '',
    degenerate: false,
    fact_column: '',
    dim_column: 'id',
    relationship: 'many_to_one',
    is_calendar: false,
    hierarchy_name: '',
  }
  dimDialogOpen.value = true
}

const openEditDimension = (node: CubeTreeNode) => {
  const d = node.meta?.dimensionSpec
  targetCubeName.value = node.cubeName
  editingDimOriginal.value = node.label
  const isDegenerate = !d?.table && !d?.join
  dimForm.value = {
    name: d?.name ?? node.label,
    table: d?.table ?? '',
    degenerate: isDegenerate,
    fact_column: d?.join?.fact_column ?? '',
    dim_column: d?.join?.dim_column ?? 'id',
    relationship: d?.join?.relationship ?? 'many_to_one',
    is_calendar: d?.is_calendar === true,
    hierarchy_name: d?.hierarchies?.[0]?.name ?? d?.name ?? node.label,
  }
  dimDialogOpen.value = true
}

const submitDimensionForm = () => {
  if (!dimForm.value.name.trim()) return
  emit('save-dimension', {
    cubeName: targetCubeName.value,
    originalName: editingDimOriginal.value,
    input: { ...dimForm.value },
  })
  dimDialogOpen.value = false
}

const openAddLevel = (cubeName: string, dimensionName: string, hierarchyName?: string) => {
  targetCubeName.value = cubeName
  targetDimName.value = dimensionName
  targetHierName.value = hierarchyName
  editingLevelOriginal.value = undefined
  levelForm.value = { name: '', column: '', time_part: '' }
  levelDialogOpen.value = true
}

const openEditLevel = (node: CubeTreeNode) => {
  targetCubeName.value = node.cubeName
  targetDimName.value = node.meta?.parentDimension ?? ''
  targetHierName.value = node.meta?.hierarchyName
  editingLevelOriginal.value = node.label
  levelForm.value = {
    name: node.label,
    column: node.meta?.column ?? '',
    time_part: node.meta?.timePart ?? '',
  }
  levelDialogOpen.value = true
}

const submitLevelForm = () => {
  if (!levelForm.value.name.trim() || !levelForm.value.column.trim()) return
  emit('save-level', {
    cubeName: targetCubeName.value,
    dimensionName: targetDimName.value,
    hierarchyName: targetHierName.value,
    originalName: editingLevelOriginal.value,
    input: { ...levelForm.value },
  })
  levelDialogOpen.value = false
}

const openEditCube = (node: CubeTreeNode) => {
  const c = node.meta?.cubeSpec
  cubeForm.value = {
    name: c?.name ?? node.label,
    description: c?.description ?? '',
    datasource: c?.datasource ?? '',
    fact_table: c?.fact_table ?? '',
    grain: c?.grain ?? '',
    default_measure: '',
  }
  cubeDialogOpen.value = true
}

const submitCubeForm = () => {
  if (!cubeForm.value.name.trim()) return
  emit('save-cube', { input: { ...cubeForm.value } })
  cubeDialogOpen.value = false
}
</script>

<template>
  <div class="flex h-full min-h-0 flex-col select-none" data-testid="semantic-layer-tree">
    <!-- Header -->
    <div class="flex h-10 shrink-0 items-center justify-between border-b border-border px-3">
      <div class="flex min-w-0 items-center gap-2">
        <span class="truncate text-xs font-semibold uppercase tracking-wider text-muted-foreground">
          {{ title }}
        </span>
        <span
          v-if="cubes.length > 0"
          class="text-[11px] tabular-nums text-fg-tertiary"
          :title="`${cubes.length} cube${cubes.length === 1 ? '' : 's'} · ${totalMeasures} measure${totalMeasures === 1 ? '' : 's'}`"
        >
          {{ cubes.length }}
        </span>
      </div>
      <div class="flex items-center gap-0.5">
        <button
          v-if="cubes.length > 0"
          type="button"
          @click="toggleExpandAll"
          class="rounded p-1 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
          :title="allExpanded ? 'Collapse all semantic nodes' : 'Expand all semantic nodes'"
          :aria-label="allExpanded ? 'Collapse all semantic nodes' : 'Expand all semantic nodes'"
        >
          <ChevronsDownUp v-if="allExpanded" class="h-3.5 w-3.5" />
          <ChevronsUpDown v-else class="h-3.5 w-3.5" />
        </button>
        <button
          v-if="mode === 'explorer'"
          type="button"
          @click="showHidden = !showHidden"
          :aria-pressed="showHidden"
          data-testid="toggle-hidden-measures"
          class="rounded p-1 transition-colors hover:bg-accent"
          :class="showHidden ? 'bg-accent text-foreground' : 'text-muted-foreground hover:text-foreground'"
          :title="showHidden ? 'Hide helper measures' : 'Show hidden measures'"
          :aria-label="showHidden ? 'Hide helper measures' : 'Show hidden measures'"
        >
          <Eye v-if="showHidden" class="h-3.5 w-3.5" />
          <EyeOff v-else class="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          @click="emit('open-wizard')"
          class="rounded p-1 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
          title="Open Cube Creation Wizard"
          aria-label="Open Cube Creation Wizard"
        >
          <Wand2 class="h-3.5 w-3.5" />
        </button>
        <button
          v-if="showRefresh"
          type="button"
          @click="emit('refresh')"
          :disabled="loading"
          class="rounded p-1 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground disabled:opacity-50"
          title="Refresh semantic cubes"
          aria-label="Refresh semantic cubes"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="loading ? 'animate-spin' : ''" />
        </button>
      </div>
    </div>

    <!-- Search + Section Kind Filter -->
    <div class="shrink-0 space-y-1.5 border-b border-border p-2">
      <div class="relative flex items-center">
        <Search class="pointer-events-none absolute left-2 h-3 w-3 text-muted-foreground" />
        <input
          v-model="searchQuery"
          type="text"
          placeholder="Filter cubes, measures, dims..."
          aria-label="Filter semantic cubes"
          class="h-7 w-full rounded-md border border-input bg-background pl-7 pr-6 text-xs text-foreground outline-none placeholder:text-muted-foreground focus:ring-1 focus:ring-ring"
        />
        <button
          v-if="searchQuery"
          type="button"
          @click="searchQuery = ''"
          class="absolute right-1.5 rounded p-0.5 text-muted-foreground hover:bg-accent hover:text-foreground"
          title="Clear filter"
          aria-label="Clear filter"
        >
          <X class="h-3 w-3" />
        </button>
      </div>
      <div class="grid grid-cols-3 rounded-md border border-border bg-muted p-0.5 text-[11px]">
        <button
          v-for="tab in ([['all', 'All'], ['measures', 'Measures'], ['dimensions', 'Dims']] as const)"
          :key="tab[0]"
          type="button"
          @click="kindFilter = tab[0]"
          class="rounded py-0.5 font-medium transition-colors"
          :class="
            kindFilter === tab[0]
              ? 'bg-background text-foreground shadow-sm'
              : 'text-muted-foreground hover:text-foreground'
          "
        >
          {{ tab[1] }}
        </button>
      </div>
    </div>

    <!-- Quick Management Strip in Manage Mode -->
    <div
      v-if="mode === 'manage' && cubes.length > 0"
      class="flex shrink-0 items-center justify-between gap-1 border-b border-border bg-surface-2/50 px-2.5 py-1 text-[11px]"
    >
      <span class="truncate text-fg-tertiary">Manage {{ cubes[0].name }}</span>
      <div class="flex items-center gap-1">
        <button
          type="button"
          data-testid="add-semantic-measure"
          @click="openAddMeasure(cubes[0].name)"
          class="inline-flex items-center gap-0.5 rounded border border-border bg-background px-1.5 py-0.5 font-medium text-foreground hover:bg-accent"
        >
          <Plus class="h-3 w-3 text-primary" /> Measure
        </button>
        <button
          type="button"
          data-testid="add-semantic-dimension"
          @click="openAddDimension(cubes[0].name)"
          class="inline-flex items-center gap-0.5 rounded border border-border bg-background px-1.5 py-0.5 font-medium text-foreground hover:bg-accent"
        >
          <Plus class="h-3 w-3 text-primary" /> Dim
        </button>
      </div>
    </div>

    <!-- Tree Body -->
    <div class="min-h-0 flex-1 overflow-y-auto p-1.5">
      <div v-if="loading && cubes.length === 0" class="space-y-1.5 p-1.5">
        <div class="h-5 w-4/5 animate-pulse rounded bg-muted" />
        <div class="ml-3 h-4 w-3/5 animate-pulse rounded bg-muted" />
        <div class="ml-6 h-4 w-2/3 animate-pulse rounded bg-muted" />
        <div class="ml-6 h-4 w-1/2 animate-pulse rounded bg-muted" />
      </div>

      <div
        v-else-if="errorMsg"
        class="m-1 space-y-2 rounded-md border border-destructive/30 bg-destructive/10 p-2.5 text-xs"
      >
        <div class="flex items-start gap-1.5 text-destructive">
          <AlertCircle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span class="break-words leading-snug">{{ errorMsg }}</span>
        </div>
        <button
          type="button"
          @click="emit('refresh')"
          class="inline-flex items-center gap-1 rounded border border-input bg-background px-2 py-1 text-[11px] font-medium text-foreground transition-colors hover:bg-accent"
        >
          <RefreshCw class="h-3 w-3" /> Retry
        </button>
      </div>

      <div
        v-else-if="unavailableReason"
        class="flex flex-col items-center gap-2 px-3 py-6 text-center text-xs text-muted-foreground"
      >
        <Box class="h-5 w-5 text-fg-disabled" />
        <p class="leading-relaxed">{{ unavailableReason }}</p>
        <button
          type="button"
          @click="emit('refresh')"
          class="inline-flex items-center gap-1 rounded border border-input bg-background px-2 py-1 text-[11px] font-medium text-foreground transition-colors hover:bg-accent"
        >
          <RefreshCw class="h-3 w-3" /> Retry
        </button>
      </div>

      <div
        v-else-if="cubes.length === 0"
        class="flex flex-col items-center gap-2 px-3 py-6 text-center text-xs text-muted-foreground"
      >
        <p>No cubes defined in schema files</p>
        <button
          type="button"
          @click="emit('open-wizard')"
          class="inline-flex items-center gap-1 rounded border border-input bg-background px-2 py-1 text-[11px] font-medium text-foreground transition-colors hover:bg-accent"
        >
          <Wand2 class="h-3 w-3 text-primary" /> Open Cube Wizard
        </button>
      </div>

      <div
        v-else-if="visibleRows.length === 0"
        class="px-3 py-6 text-center text-xs text-muted-foreground"
      >
        No matching cubes or fields
      </div>

      <div v-else role="tree" aria-label="Semantic cubes, measures, and dimensions" class="space-y-0.5">
        <div
          v-for="row in visibleRows"
          :key="row.node.id"
          role="treeitem"
          :aria-level="row.depth + 1"
          :aria-expanded="row.hasChildren ? row.expanded : undefined"
          :aria-selected="selectedNodeId === row.node.id"
          @click="onRowClick(row)"
          class="group flex cursor-pointer items-center gap-1 rounded-md py-1 pr-1.5 text-xs transition-colors hover:bg-accent"
          :class="[
            selectedNodeId === row.node.id ? 'bg-accent/80 ring-1 ring-inset ring-border' : '',
            row.node.kind === 'cube'
              ? 'font-medium text-foreground'
              : row.node.kind === 'section'
                ? 'font-medium text-muted-foreground'
                : 'text-sidebar-foreground',
          ]"
          :style="{ paddingLeft: `${row.depth * 12 + 6}px` }"
          :title="
            mode === 'explorer' && row.node.mdxSnippet
              ? `${row.node.label} — click to insert ${row.node.mdxSnippet}`
              : row.node.subtitle
                ? `${row.node.label} · ${row.node.subtitle}`
                : row.node.label
          "
        >
          <button
            v-if="row.hasChildren"
            type="button"
            @click.stop="toggleExpand(row.node.id)"
            class="flex h-4 w-4 shrink-0 items-center justify-center rounded text-muted-foreground hover:text-foreground"
            :aria-label="`${row.expanded ? 'Collapse' : 'Expand'} ${row.node.label}`"
          >
            <ChevronDown v-if="row.expanded" class="h-3 w-3" />
            <ChevronRight v-else class="h-3 w-3" />
          </button>
          <span v-else class="w-4 shrink-0" />

          <component
            :is="iconForNode(row.node)"
            class="h-3.5 w-3.5 shrink-0"
            :class="
              row.node.kind === 'cube' || row.node.kind === 'measure'
                ? 'text-primary'
                : row.node.kind === 'level'
                  ? 'h-2.5 w-2.5 text-fg-tertiary'
                  : 'text-fg-tertiary'
            "
          />

          <span class="min-w-0 flex-1 truncate" :class="row.node.meta?.hidden ? 'opacity-65' : ''">
            {{ row.node.label }}
          </span>

          <span
            v-if="row.node.subtitle"
            class="shrink-0 truncate text-[11px] font-normal text-fg-tertiary"
            :class="row.node.kind === 'section' ? 'tabular-nums' : 'max-w-[82px]'"
          >
            {{ row.node.subtitle }}
          </span>

          <!-- Explorer Mode Row Actions -->
          <template v-if="mode === 'explorer'">
            <template v-if="row.node.kind === 'cube'">
              <button
                type="button"
                @click.stop="emit('new-query', { cubeName: row.node.cubeName, mdx: row.node.starterMdx! })"
                class="inline-flex shrink-0 items-center gap-0.5 rounded px-1 py-0.5 text-[10px] font-medium text-primary opacity-0 transition-opacity hover:bg-primary/10 group-hover:opacity-100 focus:opacity-100"
                :title="`Open starter MDX query for ${row.node.label}`"
                :aria-label="`New MDX query for ${row.node.label}`"
              >
                <Play class="h-2.5 w-2.5" />
                New
              </button>
              <button
                type="button"
                @click.stop="emit('open-pivot', { cubeName: row.node.cubeName })"
                class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
                :title="`Explore ${row.node.label} in Pivot Builder`"
                :aria-label="`Pivot ${row.node.label}`"
              >
                <Table2 class="h-3 w-3" />
              </button>
              <button
                type="button"
                @click.stop="emitInsert(row.node)"
                class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
                :title="`Insert ${row.node.mdxSnippet}`"
                :aria-label="`Insert ${row.node.label}`"
              >
                <Plus class="h-3 w-3" />
              </button>
            </template>

            <button
              v-else-if="row.node.kind === 'measure' || row.node.kind === 'level'"
              type="button"
              @click.stop="emitInsert(row.node)"
              class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
              :title="`Insert ${row.node.mdxSnippet}`"
              :aria-label="`Insert ${row.node.label}`"
            >
              <Plus class="h-3 w-3" />
            </button>
          </template>

          <!-- Manage Mode Row Actions -->
          <template v-else>
            <button
              v-if="row.node.kind === 'section' && row.node.label === 'Measures'"
              type="button"
              @click.stop="openAddMeasure(row.node.cubeName)"
              class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
              title="Add Measure"
              aria-label="Add Measure"
            >
              <Plus class="h-3 w-3" />
            </button>
            <button
              v-else-if="row.node.kind === 'section' && row.node.label === 'Dimensions'"
              type="button"
              @click.stop="openAddDimension(row.node.cubeName)"
              class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
              title="Add Dimension"
              aria-label="Add Dimension"
            >
              <Plus class="h-3 w-3" />
            </button>
            <button
              v-else-if="row.node.kind === 'section' && row.node.meta?.folder"
              type="button"
              @click.stop="openAddMeasure(row.node.cubeName, row.node.label)"
              class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
              :title="`Add measure into ${row.node.label}`"
            >
              <Plus class="h-3 w-3" />
            </button>

            <template v-if="row.node.kind === 'cube'">
              <button
                type="button"
                @click.stop="openEditCube(row.node)"
                class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
                title="Edit cube properties"
                :aria-label="`Edit ${row.node.label}`"
              >
                <Pencil class="h-3 w-3" />
              </button>
            </template>

            <template v-if="row.node.kind === 'measure'">
              <button
                type="button"
                @click.stop="openEditMeasure(row.node)"
                class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
                :title="`Edit measure ${row.node.label}`"
                :aria-label="`Edit measure ${row.node.label}`"
              >
                <Pencil class="h-3 w-3" />
              </button>
              <button
                type="button"
                @click.stop="emit('delete-measure', { cubeName: row.node.cubeName, name: row.node.label })"
                class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-destructive group-hover:opacity-100 focus:opacity-100"
                :title="`Delete measure ${row.node.label}`"
                :aria-label="`Delete measure ${row.node.label}`"
              >
                <Trash2 class="h-3 w-3" />
              </button>
            </template>

            <template v-if="row.node.kind === 'dimension'">
              <button
                type="button"
                @click.stop="openAddLevel(row.node.cubeName, row.node.label)"
                class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
                :title="`Add level to ${row.node.label}`"
                :aria-label="`Add level to ${row.node.label}`"
              >
                <Plus class="h-3 w-3" />
              </button>
              <button
                type="button"
                @click.stop="openEditDimension(row.node)"
                class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
                :title="`Edit dimension ${row.node.label}`"
                :aria-label="`Edit dimension ${row.node.label}`"
              >
                <Pencil class="h-3 w-3" />
              </button>
              <button
                type="button"
                @click.stop="emit('delete-dimension', { cubeName: row.node.cubeName, name: row.node.label })"
                class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-destructive group-hover:opacity-100 focus:opacity-100"
                :title="`Delete dimension ${row.node.label}`"
                :aria-label="`Delete dimension ${row.node.label}`"
              >
                <Trash2 class="h-3 w-3" />
              </button>
            </template>

            <template v-if="row.node.kind === 'hierarchy'">
              <button
                type="button"
                @click.stop="openAddLevel(row.node.cubeName, row.node.meta?.parentDimension || '', row.node.label)"
                class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
                :title="`Add level to ${row.node.label}`"
              >
                <Plus class="h-3 w-3" />
              </button>
            </template>

            <template v-if="row.node.kind === 'level'">
              <button
                type="button"
                @click.stop="openEditLevel(row.node)"
                class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-foreground group-hover:opacity-100 focus:opacity-100"
                :title="`Edit level ${row.node.label}`"
                :aria-label="`Edit level ${row.node.label}`"
              >
                <Pencil class="h-3 w-3" />
              </button>
              <button
                type="button"
                @click.stop="
                  emit('delete-level', {
                    cubeName: row.node.cubeName,
                    dimensionName: row.node.meta?.parentDimension || '',
                    hierarchyName: row.node.meta?.hierarchyName,
                    name: row.node.label,
                  })
                "
                class="rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:bg-background hover:text-destructive group-hover:opacity-100 focus:opacity-100"
                :title="`Delete level ${row.node.label}`"
                :aria-label="`Delete level ${row.node.label}`"
              >
                <Trash2 class="h-3 w-3" />
              </button>
            </template>
          </template>
        </div>
      </div>
    </div>

    <!-- Inspector Panel (Selected Semantic Node Details) -->
    <div
      v-if="selectedNode"
      class="shrink-0 space-y-1.5 border-t border-border bg-surface-2/60 p-2.5 text-[11px]"
      data-testid="semantic-inspector"
    >
      <div class="flex items-center justify-between gap-1">
        <span class="truncate font-semibold text-foreground">{{ selectedNode.label }}</span>
        <span class="text-[10px] uppercase tracking-wider text-fg-tertiary">{{ selectedNode.kind }}</span>
      </div>

      <div v-if="selectedNode.kind === 'cube'" class="space-y-0.5 text-fg-secondary">
        <div v-if="selectedNode.meta?.factTable" class="truncate font-mono text-[11px]">
          {{ selectedNode.meta.factTable }}
        </div>
        <div v-if="selectedNode.meta?.grain" class="truncate text-fg-tertiary">
          Grain: {{ selectedNode.meta.grain }}
        </div>
        <div class="tabular-nums text-fg-tertiary">
          {{ selectedNode.meta?.measureCount ?? 0 }} measures · {{ selectedNode.meta?.dimensionCount ?? 0 }} dims
        </div>
      </div>

      <div v-else-if="selectedNode.kind === 'measure'" class="space-y-0.5 text-fg-secondary">
        <div v-if="selectedNode.meta?.expression" class="truncate font-mono text-[11px]" :title="selectedNode.meta.expression">
          = {{ selectedNode.meta.expression }}
        </div>
        <div v-else class="font-mono text-[11px]">
          {{ (selectedNode.meta?.aggregation || 'sum').toUpperCase() }}({{ selectedNode.meta?.column || '?' }})
        </div>
        <div v-if="selectedNode.meta?.formatString || selectedNode.meta?.folder" class="truncate text-fg-tertiary">
          <span v-if="selectedNode.meta?.formatString">{{ selectedNode.meta.formatString }}</span>
          <span v-if="selectedNode.meta?.formatString && selectedNode.meta?.folder"> · </span>
          <span v-if="selectedNode.meta?.folder">{{ selectedNode.meta.folder }}</span>
        </div>
      </div>

      <div v-else-if="selectedNode.kind === 'dimension'" class="space-y-0.5 text-fg-secondary">
        <div class="truncate font-mono text-[11px]">
          {{ selectedNode.meta?.table || 'Degenerate on fact' }}
        </div>
        <div v-if="selectedNode.meta?.join?.fact_column" class="truncate font-mono text-fg-tertiary">
          {{ selectedNode.meta.join.fact_column }} = {{ selectedNode.meta.join.dim_column }} ({{ selectedNode.meta.join.relationship || 'many_to_one' }})
        </div>
      </div>

      <div v-else-if="selectedNode.kind === 'level'" class="space-y-0.5 text-fg-secondary">
        <div class="truncate font-mono text-[11px]">
          col: {{ selectedNode.meta?.column || '?' }}
          <span v-if="selectedNode.meta?.timePart"> · {{ selectedNode.meta.timePart }}</span>
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-1 pt-0.5">
        <button
          v-if="selectedNode.mdxSnippet"
          type="button"
          @click="copyMdxRef(selectedNode.mdxSnippet)"
          class="inline-flex items-center gap-1 rounded border border-border bg-background px-1.5 py-0.5 text-[10px] font-medium text-foreground hover:bg-accent"
        >
          <Copy class="h-2.5 w-2.5" />
          {{ copiedSnippet ? 'Copied' : 'Copy MDX' }}
        </button>
        <button
          v-if="mode === 'explorer' && selectedNode.mdxSnippet"
          type="button"
          @click="emitInsert(selectedNode)"
          class="inline-flex items-center gap-1 rounded border border-border bg-background px-1.5 py-0.5 text-[10px] font-medium text-primary hover:bg-accent"
        >
          <Plus class="h-2.5 w-2.5" /> Insert
        </button>
        <button
          v-if="mode === 'manage' && selectedNode.kind !== 'section' && selectedNode.kind !== 'hierarchy'"
          type="button"
          @click="revealNodeInYaml(selectedNode)"
          class="inline-flex items-center gap-1 rounded border border-border bg-background px-1.5 py-0.5 text-[10px] font-medium text-foreground hover:bg-accent"
        >
          <FileCode2 class="h-2.5 w-2.5" /> Jump to YAML
        </button>
      </div>
    </div>

    <!-- Measure Create / Edit Dialog -->
    <Dialog v-model:open="measureDialogOpen" :title="editingMeasureOriginal ? 'Edit Measure' : 'Add Measure'">
      <form @submit.prevent="submitMeasureForm" class="space-y-3 p-4">
        <div class="space-y-1">
          <Label for="m-name">Measure name</Label>
          <Input id="m-name" v-model="measureForm.name" placeholder="e.g. Gross Margin" required />
        </div>

        <div class="flex items-center gap-2 text-xs">
          <button
            type="button"
            @click="measureForm.calculated = false; measureForm.aggregation = 'sum'"
            class="rounded border px-2.5 py-1 font-medium transition-colors"
            :class="!measureForm.calculated ? 'border-primary bg-primary/10 text-primary' : 'border-border text-muted-foreground'"
          >
            Base Column
          </button>
          <button
            type="button"
            @click="measureForm.calculated = true; measureForm.aggregation = 'calculated'"
            class="rounded border px-2.5 py-1 font-medium transition-colors"
            :class="measureForm.calculated ? 'border-primary bg-primary/10 text-primary' : 'border-border text-muted-foreground'"
          >
            Calculated MDX
          </button>
        </div>

        <template v-if="!measureForm.calculated">
          <div class="grid grid-cols-2 gap-3">
            <div class="space-y-1">
              <Label for="m-col">Fact column</Label>
              <Input id="m-col" v-model="measureForm.column" placeholder="net_amount" required />
            </div>
            <div class="space-y-1">
              <Label for="m-agg">Aggregation</Label>
              <select
                id="m-agg"
                v-model="measureForm.aggregation"
                class="h-9 w-full rounded-md border border-input bg-background px-2.5 text-xs text-foreground"
              >
                <option value="sum">sum</option>
                <option value="count_distinct">count_distinct</option>
                <option value="count">count</option>
                <option value="avg">avg</option>
                <option value="min">min</option>
                <option value="max">max</option>
              </select>
            </div>
          </div>
        </template>
        <div v-else class="space-y-1">
          <Label for="m-expr">MDX expression</Label>
          <textarea
            id="m-expr"
            v-model="measureForm.expression"
            rows="3"
            placeholder="[Measures].[Sales Amount] / [Measures].[Order Count]"
            class="w-full rounded-md border border-input bg-background p-2 font-mono text-xs text-foreground outline-none focus:ring-1 focus:ring-ring"
            required
          />
        </div>

        <div class="grid grid-cols-2 gap-3">
          <div class="space-y-1">
            <Label for="m-fmt">Format string</Label>
            <Input id="m-fmt" v-model="measureForm.format_string" placeholder="#,##0.00" />
          </div>
          <div class="space-y-1">
            <Label for="m-folder">Display folder</Label>
            <Input id="m-folder" v-model="measureForm.folder" placeholder="Revenue" />
          </div>
        </div>

        <label class="flex items-center gap-2 text-xs text-muted-foreground">
          <input type="checkbox" v-model="measureForm.hidden" />
          Hidden helper measure (omit from default client list)
        </label>

        <div class="flex justify-end gap-2 pt-2">
          <Button type="button" variant="outline" size="sm" @click="measureDialogOpen = false">Cancel</Button>
          <Button type="submit" size="sm">{{ editingMeasureOriginal ? 'Update Measure' : 'Add Measure' }}</Button>
        </div>
      </form>
    </Dialog>

    <!-- Dimension Create / Edit Dialog -->
    <Dialog v-model:open="dimDialogOpen" :title="editingDimOriginal ? 'Edit Dimension' : 'Add Dimension'">
      <form @submit.prevent="submitDimensionForm" class="space-y-3 p-4">
        <div class="space-y-1">
          <Label for="d-name">Dimension name</Label>
          <Input id="d-name" v-model="dimForm.name" placeholder="e.g. Customer" required />
        </div>

        <div class="flex flex-wrap items-center gap-4 text-xs">
          <label class="flex items-center gap-2">
            <input type="checkbox" v-model="dimForm.degenerate" />
            Degenerate (columns on fact table)
          </label>
          <label class="flex items-center gap-2">
            <input type="checkbox" v-model="dimForm.is_calendar" />
            Calendar dimension
          </label>
        </div>

        <template v-if="!dimForm.degenerate">
          <div class="space-y-1">
            <Label for="d-table">Dimension table</Label>
            <Input id="d-table" v-model="dimForm.table" placeholder="sales.dim_customer" required />
          </div>
          <div class="grid grid-cols-3 gap-2">
            <div class="space-y-1">
              <Label for="d-fk">Fact column</Label>
              <Input id="d-fk" v-model="dimForm.fact_column" placeholder="customer_id" required />
            </div>
            <div class="space-y-1">
              <Label for="d-pk">Dim column</Label>
              <Input id="d-pk" v-model="dimForm.dim_column" placeholder="id" required />
            </div>
            <div class="space-y-1">
              <Label for="d-rel">Cardinality</Label>
              <select
                id="d-rel"
                v-model="dimForm.relationship"
                class="h-9 w-full rounded-md border border-input bg-background px-2 text-xs text-foreground"
              >
                <option value="many_to_one">many_to_one</option>
                <option value="one_to_one">one_to_one</option>
              </select>
            </div>
          </div>
        </template>

        <div v-if="!editingDimOriginal" class="space-y-1">
          <Label for="d-hier">Initial hierarchy name</Label>
          <Input id="d-hier" v-model="dimForm.hierarchy_name" placeholder="Defaults to dimension name" />
        </div>

        <div class="flex justify-end gap-2 pt-2">
          <Button type="button" variant="outline" size="sm" @click="dimDialogOpen = false">Cancel</Button>
          <Button type="submit" size="sm">{{ editingDimOriginal ? 'Update Dimension' : 'Add Dimension' }}</Button>
        </div>
      </form>
    </Dialog>

    <!-- Level Create / Edit Dialog -->
    <Dialog v-model:open="levelDialogOpen" :title="editingLevelOriginal ? 'Edit Level' : `Add Level to ${targetDimName}`">
      <form @submit.prevent="submitLevelForm" class="space-y-3 p-4">
        <div class="space-y-1">
          <Label for="l-name">Level name</Label>
          <Input id="l-name" v-model="levelForm.name" placeholder="e.g. Region" required />
        </div>
        <div class="grid grid-cols-2 gap-3">
          <div class="space-y-1">
            <Label for="l-col">Column name</Label>
            <Input id="l-col" v-model="levelForm.column" placeholder="region_name" required />
          </div>
          <div class="space-y-1">
            <Label for="l-part">Time part (optional)</Label>
            <select
              id="l-part"
              v-model="levelForm.time_part"
              class="h-9 w-full rounded-md border border-input bg-background px-2 text-xs text-foreground"
            >
              <option value="">None (regular column)</option>
              <option value="year">year</option>
              <option value="quarter">quarter</option>
              <option value="month">month</option>
              <option value="day">day</option>
            </select>
          </div>
        </div>
        <div class="flex justify-end gap-2 pt-2">
          <Button type="button" variant="outline" size="sm" @click="levelDialogOpen = false">Cancel</Button>
          <Button type="submit" size="sm">{{ editingLevelOriginal ? 'Update Level' : 'Add Level' }}</Button>
        </div>
      </form>
    </Dialog>

    <!-- Cube Metadata Edit Dialog -->
    <Dialog v-model:open="cubeDialogOpen" title="Edit Cube Properties">
      <form @submit.prevent="submitCubeForm" class="space-y-3 p-4">
        <div class="grid grid-cols-2 gap-3">
          <div class="space-y-1">
            <Label for="c-name">Cube name</Label>
            <Input id="c-name" v-model="cubeForm.name" required />
          </div>
          <div class="space-y-1">
            <Label for="c-ds">Datasource</Label>
            <Input id="c-ds" v-model="cubeForm.datasource" placeholder="clickhouse_prod" />
          </div>
        </div>
        <div class="space-y-1">
          <Label for="c-fact">Fact table</Label>
          <Input id="c-fact" v-model="cubeForm.fact_table" placeholder="sales.fact_order_lines" />
        </div>
        <div class="space-y-1">
          <Label for="c-grain">Grain contract</Label>
          <Input id="c-grain" v-model="cubeForm.grain" placeholder="one row per order line" />
        </div>
        <div class="space-y-1">
          <Label for="c-desc">Description</Label>
          <Input id="c-desc" v-model="cubeForm.description" />
        </div>
        <div class="flex justify-end gap-2 pt-2">
          <Button type="button" variant="outline" size="sm" @click="cubeDialogOpen = false">Cancel</Button>
          <Button type="submit" size="sm">Update Cube</Button>
        </div>
      </form>
    </Dialog>
  </div>
</template>
