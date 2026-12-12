<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { RouterLink, useRouter } from 'vue-router'
import {
  AlertCircle,
  Box,
  Calendar,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronsDownUp,
  ChevronsUpDown,
  CircleDot,
  Copy,
  Database,
  Eye,
  EyeOff,
  Folder,
  FolderTree,
  GitBranch,
  Hash,
  Layers,
  Play,
  RefreshCw,
  Search,
  Sigma,
  Table2,
  X,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import type { CubeMeta } from '@/lib/mdxLanguage'
import {
  buildXmlaCatalogsFromCubes,
  buildXmlaCatalogsFromRowsets,
  buildXmlaNodeMdxPreview,
  buildXmlaTreeNodes,
  collectExpandableXmlaIds,
  defaultExpandedXmlaIds,
  filterXmlaTreeNodes,
  type XmlaCatalogMetadata,
  type XmlaTreeFilterKind,
  type XmlaTreeNode,
} from '@/lib/xmlaExplorer'
import { invoke, isTauriRuntime } from '@/lib/tauri'
import { useSchemaStore } from '@/stores/schema'
import { useQueryTabsStore } from '@/stores/queryTabs'
import { useToast } from '@/composables/useToast'

type SourceMode = 'auto' | 'live' | 'schema'

const props = defineProps<{
  activeSchemaPath?: string | null
}>()

const router = useRouter()
const schemaStore = useSchemaStore()
const queryTabs = useQueryTabsStore()
const toast = useToast()

const sourceMode = ref<SourceMode>('auto')
const resolvedSource = ref<'live' | 'schema' | null>(null)
const catalogs = ref<XmlaCatalogMetadata[]>([])
const loading = ref(false)
const errorMsg = ref<string | null>(null)
const fallbackNotice = ref<string | null>(null)

const searchQuery = ref('')
const kindFilter = ref<XmlaTreeFilterKind>('all')
const showHidden = ref(false)
const expandedIds = ref<Set<string>>(new Set())
const selectedNodeId = ref<string | null>(null)
const copiedKey = ref<string | null>(null)

const treeNodes = computed(() =>
  buildXmlaTreeNodes(catalogs.value, { includeHidden: showHidden.value }),
)
const isSearching = computed(
  () => searchQuery.value.trim().length > 0 || kindFilter.value !== 'all',
)
const filteredTree = computed(() =>
  filterXmlaTreeNodes(treeNodes.value, searchQuery.value, kindFilter.value),
)

interface VisibleRow {
  node: XmlaTreeNode
  depth: number
  hasChildren: boolean
  expanded: boolean
}

const visibleRows = computed<VisibleRow[]>(() => {
  const rows: VisibleRow[] = []
  const walk = (nodes: XmlaTreeNode[], depth: number) => {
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

const nodeById = computed(() => {
  const map = new Map<string, XmlaTreeNode>()
  const walk = (nodes: XmlaTreeNode[]) => {
    for (const n of nodes) {
      map.set(n.id, n)
      if (n.children.length > 0) walk(n.children)
    }
  }
  walk(treeNodes.value)
  return map
})

const selectedNode = computed<XmlaTreeNode | null>(() => {
  if (!selectedNodeId.value) return null
  return nodeById.value.get(selectedNodeId.value) ?? null
})

const selectedMdxPreview = computed(() =>
  selectedNode.value ? buildXmlaNodeMdxPreview(selectedNode.value) : null,
)

const totalStats = computed(() => {
  let cubes = 0
  let measures = 0
  let dimensions = 0
  for (const cat of catalogs.value) {
    cubes += cat.cubes.length
    for (const c of cat.cubes) {
      measures += c.measures.length
      dimensions += c.dimensions.length
    }
  }
  return { cubes, measures, dimensions }
})

const allExpanded = computed(() => {
  const expandable = collectExpandableXmlaIds(treeNodes.value)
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
    expandedIds.value = collectExpandableXmlaIds(treeNodes.value)
  }
}

const toggleExpand = (id: string) => {
  const next = new Set(expandedIds.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  expandedIds.value = next
}

const selectNodeById = (id: string) => {
  selectedNodeId.value = id
  const next = new Set(expandedIds.value)
  next.add(id)
  expandedIds.value = next
}

const onRowClick = (row: VisibleRow) => {
  selectedNodeId.value = row.node.id
  if (row.hasChildren && (row.node.kind === 'catalog' || row.node.kind === 'section' || row.node.kind === 'folder')) {
    toggleExpand(row.node.id)
  }
}

async function fetchLiveXmlaCatalogs(): Promise<XmlaCatalogMetadata[]> {
  const [cubesXml, measuresXml, dimensionsXml, hierarchiesXml, levelsXml] = await Promise.all([
    invoke<string>('xmla_discover', { requestType: 'MDSCHEMA_CUBES', restrictions: [], properties: [] }),
    invoke<string>('xmla_discover', { requestType: 'MDSCHEMA_MEASURES', restrictions: [], properties: [] }),
    invoke<string>('xmla_discover', { requestType: 'MDSCHEMA_DIMENSIONS', restrictions: [], properties: [] }),
    invoke<string>('xmla_discover', { requestType: 'MDSCHEMA_HIERARCHIES', restrictions: [], properties: [] }),
    invoke<string>('xmla_discover', { requestType: 'MDSCHEMA_LEVELS', restrictions: [], properties: [] }),
  ])
  return buildXmlaCatalogsFromRowsets({
    cubesXml,
    measuresXml,
    dimensionsXml,
    hierarchiesXml,
    levelsXml,
  })
}

async function fetchWorkspaceSchemaCatalogs(): Promise<XmlaCatalogMetadata[]> {
  const listed = await invoke<{ files: Array<{ path: string; name: string; kind: string }> }>(
    'list_schema_files',
  )
  const yamlPaths = (listed.files ?? [])
    .filter((f) => f.kind === 'yaml' || f.path.endsWith('.yaml') || f.path.endsWith('.yml'))
    .map((f) => f.path)

  const preferred = props.activeSchemaPath ?? schemaStore.activePath
  const orderedPaths = preferred
    ? [preferred, ...yamlPaths.filter((p) => p !== preferred)]
    : yamlPaths

  if (orderedPaths.length === 0) return []

  const settled = await Promise.allSettled(
    orderedPaths.map((path) => invoke<{ cubes: CubeMeta[] }>('get_cube_graph', { path })),
  )

  const collected: CubeMeta[] = []
  const seen = new Set<string>()
  for (const res of settled) {
    if (res.status !== 'fulfilled') continue
    for (const cube of res.value.cubes ?? []) {
      const dedupeKey = `${cube.name}::${cube.source_file ?? ''}`
      if (seen.has(dedupeKey)) continue
      seen.add(dedupeKey)
      collected.push(cube)
    }
  }

  return buildXmlaCatalogsFromCubes(collected, 'Workspace')
}

function hydrateSelectionAndExpansion(nextCatalogs: XmlaCatalogMetadata[]) {
  const nodes = buildXmlaTreeNodes(nextCatalogs, { includeHidden: showHidden.value })
  expandedIds.value = defaultExpandedXmlaIds(nodes)
  const firstCubeNode = nodes[0]?.children[0]
  if (firstCubeNode && (!selectedNodeId.value || !nodeById.value.has(selectedNodeId.value))) {
    selectedNodeId.value = firstCubeNode.id
  }
}

async function loadExplorer() {
  errorMsg.value = null
  fallbackNotice.value = null

  if (!isTauriRuntime()) {
    catalogs.value = []
    resolvedSource.value = null
    errorMsg.value = 'Connect to the desktop runtime to inspect live XMLA endpoints or workspace schemas.'
    return
  }

  loading.value = true
  try {
    if (sourceMode.value === 'live') {
      const live = await fetchLiveXmlaCatalogs()
      catalogs.value = live
      resolvedSource.value = 'live'
      hydrateSelectionAndExpansion(live)
      return
    }

    if (sourceMode.value === 'schema') {
      const local = await fetchWorkspaceSchemaCatalogs()
      catalogs.value = local
      resolvedSource.value = 'schema'
      hydrateSelectionAndExpansion(local)
      return
    }

    // Auto mode: attempt live XMLA Discover first; fall back smoothly to workspace schemas
    try {
      const live = await fetchLiveXmlaCatalogs()
      if (live.some((cat) => cat.cubes.length > 0)) {
        catalogs.value = live
        resolvedSource.value = 'live'
        hydrateSelectionAndExpansion(live)
        return
      }
    } catch (liveErr: any) {
      fallbackNotice.value =
        'Live XMLA endpoint unreachable — showing workspace semantic schemas.'
      void liveErr
    }

    const local = await fetchWorkspaceSchemaCatalogs()
    catalogs.value = local
    resolvedSource.value = 'schema'
    hydrateSelectionAndExpansion(local)
  } catch (e: any) {
    errorMsg.value = typeof e === 'string' && e ? e : e?.message || 'Failed to inspect XMLA catalog'
    catalogs.value = []
    resolvedSource.value = null
  } finally {
    loading.value = false
  }
}

const iconForNode = (node: XmlaTreeNode) => {
  switch (node.kind) {
    case 'catalog':
      return Database
    case 'cube':
      return Box
    case 'section':
      return FolderTree
    case 'folder':
      return Folder
    case 'measure':
      return node.measure?.aggregator === 'calculated' ? Sigma : Hash
    case 'dimension':
      return node.dimension?.dimensionType === 'time' || node.dimension?.isCalendar
        ? Calendar
        : Layers
    case 'hierarchy':
      return GitBranch
    case 'level':
      return CircleDot
  }
}

async function copyText(key: string, value: string, label = 'Copied') {
  try {
    await navigator.clipboard.writeText(value)
    copiedKey.value = key
    toast.success(label)
    window.setTimeout(() => {
      if (copiedKey.value === key) copiedKey.value = null
    }, 1500)
  } catch {
    toast.error('Clipboard unavailable')
  }
}

function openInQueryConsole() {
  const mdx = selectedMdxPreview.value
  const node = selectedNode.value
  if (!mdx || !node) return
  const tabTitle = node.cubeName ? `${node.cubeName} · ${node.label}` : node.label
  queryTabs.createTab(mdx, tabTitle)
  toast.success(`Opened "${tabTitle}" in MDX Query Console`)
  void router.push('/query')
}

function openCubeInPivot(cubeName: string) {
  void router.push({
    path: '/query',
    query: { mode: 'pivot', cube: cubeName },
  })
}

watch(
  () => [props.activeSchemaPath ?? schemaStore.activePath, sourceMode.value],
  () => {
    void loadExplorer()
  },
)

onMounted(() => {
  void loadExplorer()
})
</script>

<template>
  <div class="space-y-3" data-testid="xmla-explorer">
    <!-- Top Control Strip -->
    <div class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-surface px-3 py-2">
      <div class="flex flex-wrap items-center gap-2">
        <div class="inline-flex rounded-md border border-border bg-muted p-0.5 text-xs">
          <button
            v-for="modeOpt in ([['auto', 'Auto'], ['live', 'Live XMLA'], ['schema', 'Workspace Schema']] as const)"
            :key="modeOpt[0]"
            type="button"
            @click="sourceMode = modeOpt[0]"
            class="rounded px-2.5 py-1 font-medium transition-colors whitespace-nowrap"
            :class="sourceMode === modeOpt[0] ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
            :data-testid="`xmla-source-${modeOpt[0]}`"
          >
            {{ modeOpt[1] }}
          </button>
        </div>

        <span v-if="resolvedSource" class="text-xs text-fg-tertiary tabular-nums">
          {{ resolvedSource === 'live' ? 'Endpoint MDSCHEMA_*' : 'Local Schema YAML' }} ·
          {{ totalStats.cubes }} cube{{ totalStats.cubes === 1 ? '' : 's' }} ·
          {{ totalStats.measures }} measure{{ totalStats.measures === 1 ? '' : 's' }} ·
          {{ totalStats.dimensions }} dim{{ totalStats.dimensions === 1 ? '' : 's' }}
        </span>
      </div>

      <div class="flex items-center gap-1.5">
        <Button
          variant="outline"
          size="sm"
          class="h-7 gap-1 px-2 text-xs"
          @click="showHidden = !showHidden"
          :aria-pressed="showHidden"
          title="Toggle hidden helper measures"
        >
          <Eye v-if="showHidden" class="h-3.5 w-3.5" />
          <EyeOff v-else class="h-3.5 w-3.5" />
          {{ showHidden ? 'Showing Hidden' : 'Hidden Off' }}
        </Button>
        <Button
          variant="outline"
          size="sm"
          class="h-7 gap-1 px-2.5 text-xs"
          :disabled="loading"
          data-testid="xmla-explorer-refresh"
          @click="loadExplorer"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="loading ? 'animate-spin' : ''" />
          Refresh
        </Button>
      </div>
    </div>

    <div
      v-if="fallbackNotice"
      class="flex items-center justify-between gap-2 rounded-md border border-border bg-surface-2/60 px-3 py-1.5 text-xs text-fg-secondary"
    >
      <span>{{ fallbackNotice }}</span>
      <RouterLink to="/connections" class="font-medium text-primary hover:underline whitespace-nowrap">
        Check Server →
      </RouterLink>
    </div>

    <!-- Split Master-Detail Workspace -->
    <div class="grid min-h-[540px] grid-cols-1 gap-4 lg:grid-cols-12">
      <!-- Left Master Catalog Tree -->
      <section
        class="flex flex-col overflow-hidden rounded-lg border border-border bg-surface lg:col-span-5"
        aria-label="XMLA Metadata Hierarchy"
      >
        <div class="space-y-2 border-b border-border bg-surface-2/40 p-2.5">
          <div class="flex items-center gap-1.5">
            <div class="relative flex-1">
              <Search class="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" />
              <input
                v-model="searchQuery"
                type="text"
                placeholder="Search cubes, measures, dims, levels..."
                aria-label="Search XMLA catalog"
                data-testid="xmla-explorer-search"
                class="h-7 w-full rounded-md border border-input bg-background pl-7 pr-7 text-xs text-foreground outline-none placeholder:text-muted-foreground focus:ring-1 focus:ring-ring"
              />
              <button
                v-if="searchQuery"
                type="button"
                @click="searchQuery = ''"
                class="absolute right-1.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-muted-foreground hover:text-foreground"
                aria-label="Clear XMLA search"
              >
                <X class="h-3 w-3" />
              </button>
            </div>
            <button
              v-if="treeNodes.length > 0"
              type="button"
              @click="toggleExpandAll"
              class="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md border border-input bg-background text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
              :title="allExpanded ? 'Collapse all nodes' : 'Expand all nodes'"
            >
              <ChevronsDownUp v-if="allExpanded" class="h-3.5 w-3.5" />
              <ChevronsUpDown v-else class="h-3.5 w-3.5" />
            </button>
          </div>

          <div class="grid grid-cols-3 rounded-md border border-border bg-muted p-0.5 text-[11px]">
            <button
              v-for="tabOpt in ([['all', 'All'], ['measures', 'Measures'], ['dimensions', 'Dimensions']] as const)"
              :key="tabOpt[0]"
              type="button"
              @click="kindFilter = tabOpt[0]"
              class="rounded py-0.5 font-medium transition-colors"
              :class="kindFilter === tabOpt[0] ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
            >
              {{ tabOpt[1] }}
            </button>
          </div>
        </div>

        <div class="min-h-0 flex-1 overflow-y-auto p-1.5">
          <div v-if="loading && catalogs.length === 0" class="space-y-1.5 p-2">
            <div class="h-5 w-3/4 animate-pulse rounded bg-muted" />
            <div class="ml-4 h-4 w-2/3 animate-pulse rounded bg-muted" />
            <div class="ml-8 h-4 w-1/2 animate-pulse rounded bg-muted" />
            <div class="ml-8 h-4 w-3/5 animate-pulse rounded bg-muted" />
          </div>

          <div
            v-else-if="errorMsg"
            class="m-2 space-y-2 rounded-md border border-destructive/30 bg-destructive/10 p-3 text-xs"
          >
            <div class="flex items-start gap-2 text-destructive">
              <AlertCircle class="mt-0.5 h-4 w-4 shrink-0" />
              <span class="break-words leading-relaxed">{{ errorMsg }}</span>
            </div>
            <Button variant="outline" size="sm" class="h-7 gap-1 px-2 text-xs" @click="loadExplorer">
              <RefreshCw class="h-3 w-3" /> Retry
            </Button>
          </div>

          <div
            v-else-if="catalogs.length === 0"
            class="flex flex-col items-center justify-center gap-2 px-4 py-12 text-center text-xs text-muted-foreground"
          >
            <Database class="h-7 w-7 text-fg-disabled" />
            <p class="font-medium text-foreground">No XMLA cubes discovered yet</p>
            <p class="max-w-xs leading-relaxed">
              Start rolap-server or open a semantic schema YAML file in Schema Studio to inspect cubes, dimensions, and measures.
            </p>
          </div>

          <div
            v-else-if="visibleRows.length === 0"
            class="px-4 py-10 text-center text-xs text-muted-foreground"
          >
            No matching cubes, dimensions, or measures for "{{ searchQuery }}"
          </div>

          <div v-else role="tree" aria-label="XMLA Explorer Tree" class="space-y-0.5">
            <div
              v-for="row in visibleRows"
              :key="row.node.id"
              role="treeitem"
              :aria-level="row.depth + 1"
              :aria-expanded="row.hasChildren ? row.expanded : undefined"
              :aria-selected="selectedNodeId === row.node.id"
              :data-testid="`xmla-tree-node-${row.node.kind}`"
              @click="onRowClick(row)"
              class="group flex cursor-pointer items-center gap-1.5 rounded-md py-1 pr-2 text-xs transition-colors hover:bg-accent"
              :class="[
                selectedNodeId === row.node.id ? 'bg-selection font-medium text-foreground ring-1 ring-inset ring-border' : '',
                row.node.kind === 'catalog' || row.node.kind === 'cube'
                  ? 'font-medium text-foreground'
                  : row.node.kind === 'section' || row.node.kind === 'folder'
                    ? 'font-medium text-muted-foreground'
                    : 'text-fg-secondary',
              ]"
              :style="{ paddingLeft: `${row.depth * 14 + 6}px` }"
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
                      ? 'h-3 w-3 text-fg-tertiary'
                      : 'text-fg-tertiary'
                "
              />

              <span class="min-w-0 flex-1 truncate" :class="row.node.hidden ? 'opacity-65' : ''">
                {{ row.node.label }}
              </span>

              <span
                v-if="row.node.subtitle"
                class="shrink-0 font-mono text-[11px] tabular-nums text-fg-tertiary"
              >
                {{ row.node.subtitle }}
              </span>
            </div>
          </div>
        </div>
      </section>

      <!-- Right Detail Inspector -->
      <section
        class="flex flex-col overflow-hidden rounded-lg border border-border bg-surface lg:col-span-7"
        aria-label="XMLA Metadata Inspector"
        data-testid="xmla-inspector-panel"
      >
        <template v-if="selectedNode">
          <!-- Inspector Header -->
          <div class="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-surface-2/40 px-4 py-3">
            <div class="min-w-0 space-y-0.5">
              <div class="flex items-center gap-2">
                <span class="text-[10px] font-semibold uppercase tracking-wider text-fg-tertiary">
                  {{ selectedNode.kind }}
                </span>
                <span v-if="selectedNode.hidden" class="text-[10px] font-medium uppercase tracking-wider text-warning">
                  Hidden Helper
                </span>
              </div>
              <h2 class="truncate text-sm font-semibold text-foreground">
                {{ selectedNode.label }}
              </h2>
              <p
                v-if="selectedNode.mdxRef"
                class="truncate font-mono text-xs text-fg-secondary select-all"
              >
                {{ selectedNode.mdxRef }}
              </p>
            </div>

            <div class="flex items-center gap-1.5">
              <Button
                v-if="selectedNode.mdxRef"
                variant="outline"
                size="sm"
                class="h-7 gap-1 px-2 text-xs"
                @click="copyText('unique-name', selectedNode.mdxRef, 'MDX reference copied')"
              >
                <Check v-if="copiedKey === 'unique-name'" class="h-3 w-3 text-primary" />
                <Copy v-else class="h-3 w-3" />
                Copy Ref
              </Button>
              <Button
                v-if="selectedNode.kind === 'cube' && selectedNode.cube"
                variant="outline"
                size="sm"
                class="h-7 gap-1 px-2 text-xs"
                @click="openCubeInPivot(selectedNode.cube.name)"
              >
                <Table2 class="h-3 w-3" />
                Pivot Builder
              </Button>
              <Button
                v-if="selectedMdxPreview"
                size="sm"
                class="h-7 gap-1 px-2.5 text-xs"
                data-testid="xmla-open-in-query"
                @click="openInQueryConsole"
              >
                <Play class="h-3 w-3" />
                Query in MDX Console
              </Button>
            </div>
          </div>

          <!-- Inspector Body -->
          <div class="flex-1 space-y-4 overflow-y-auto p-4 text-xs">
            <!-- Cube Inspector -->
            <template v-if="selectedNode.kind === 'cube' && selectedNode.cube">
              <div class="divide-y divide-border rounded-md border border-border">
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Catalog / Schema</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.cube.catalog }}</span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Cube Type</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.cube.cubeType }}</span>
                </div>
                <div v-if="selectedNode.cube.factTable" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Physical Fact Table</span>
                  <span class="col-span-2 font-mono text-foreground break-all">{{ selectedNode.cube.factTable }}</span>
                </div>
                <div v-if="selectedNode.cube.datasource" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Datasource</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.cube.datasource }}</span>
                </div>
                <div v-if="selectedNode.cube.grain" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Fact Grain</span>
                  <span class="col-span-2 text-foreground">{{ selectedNode.cube.grain }}</span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Drillthrough</span>
                  <span class="col-span-2 font-mono text-foreground">
                    {{ selectedNode.cube.drillthroughEnabled ? 'Enabled' : 'Disabled' }}
                  </span>
                </div>
                <div v-if="selectedNode.cube.description" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Description</span>
                  <span class="col-span-2 text-foreground">{{ selectedNode.cube.description }}</span>
                </div>
              </div>

              <!-- Quick Measures Summary Grid -->
              <div class="space-y-1.5">
                <h3 class="text-[11px] font-semibold uppercase tracking-wider text-fg-tertiary">
                  Measures ({{ selectedNode.cube.measures.length }})
                </h3>
                <div class="overflow-hidden rounded-md border border-border">
                  <table class="w-full text-left text-xs">
                    <thead class="border-b border-border bg-surface-2/60 text-[11px] text-fg-tertiary">
                      <tr>
                        <th class="px-3 py-1.5 font-medium">Measure</th>
                        <th class="px-3 py-1.5 font-medium">Aggregator</th>
                        <th class="px-3 py-1.5 font-medium">Folder / Format</th>
                      </tr>
                    </thead>
                    <tbody class="divide-y divide-border/60">
                      <tr
                        v-for="m in selectedNode.cube.measures"
                        :key="m.uniqueName"
                        @click="selectNodeById(`xmla:${selectedNode.catalogName}:${selectedNode.cube.name}:m:${m.name}`)"
                        class="cursor-pointer transition-colors hover:bg-accent/60"
                      >
                        <td class="px-3 py-1.5 font-medium text-foreground">{{ m.name }}</td>
                        <td class="px-3 py-1.5 font-mono text-fg-secondary">{{ m.aggregator }}</td>
                        <td class="px-3 py-1.5 font-mono text-fg-tertiary">
                          {{ m.displayFolder || m.formatString || '—' }}
                        </td>
                      </tr>
                    </tbody>
                  </table>
                </div>
              </div>

              <!-- Quick Dimensions Summary Grid -->
              <div class="space-y-1.5">
                <h3 class="text-[11px] font-semibold uppercase tracking-wider text-fg-tertiary">
                  Dimensions ({{ selectedNode.cube.dimensions.length }})
                </h3>
                <div class="overflow-hidden rounded-md border border-border">
                  <table class="w-full text-left text-xs">
                    <thead class="border-b border-border bg-surface-2/60 text-[11px] text-fg-tertiary">
                      <tr>
                        <th class="px-3 py-1.5 font-medium">Dimension</th>
                        <th class="px-3 py-1.5 font-medium">Hierarchies</th>
                        <th class="px-3 py-1.5 text-right font-medium">Cardinality</th>
                      </tr>
                    </thead>
                    <tbody class="divide-y divide-border/60">
                      <tr
                        v-for="d in selectedNode.cube.dimensions"
                        :key="d.uniqueName"
                        @click="selectNodeById(`xmla:${selectedNode.catalogName}:${selectedNode.cube.name}:d:${d.name}`)"
                        class="cursor-pointer transition-colors hover:bg-accent/60"
                      >
                        <td class="px-3 py-1.5 font-medium text-foreground">{{ d.name }}</td>
                        <td class="px-3 py-1.5 font-mono text-fg-secondary">
                          {{ d.hierarchies.map((h) => h.name).join(', ') || 'Default' }}
                        </td>
                        <td class="px-3 py-1.5 text-right font-mono tabular-nums text-fg-tertiary">
                          {{ d.cardinality }}
                        </td>
                      </tr>
                    </tbody>
                  </table>
                </div>
              </div>
            </template>

            <!-- Measure Inspector -->
            <template v-else-if="selectedNode.kind === 'measure' && selectedNode.measure">
              <div class="divide-y divide-border rounded-md border border-border">
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Unique Name</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.measure.uniqueName }}</span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Measure Group</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.measure.measureGroup }}</span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Aggregator</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.measure.aggregator }}</span>
                </div>
                <div v-if="selectedNode.measure.column" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Fact Column</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.measure.column }}</span>
                </div>
                <div v-if="selectedNode.measure.expression" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">MDX Expression</span>
                  <pre class="col-span-2 whitespace-pre-wrap font-mono text-foreground">{{ selectedNode.measure.expression }}</pre>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Display Folder</span>
                  <span class="col-span-2 text-foreground">{{ selectedNode.measure.displayFolder || '—' }}</span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Format String</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.measure.formatString || '—' }}</span>
                </div>
                <div v-if="selectedNode.measure.offset" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Time Offset</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.measure.offset }}</span>
                </div>
                <div v-if="selectedNode.measure.semiAdditive" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Semi-Additive</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.measure.semiAdditive }}</span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Visibility</span>
                  <span class="col-span-2 text-foreground">{{ selectedNode.measure.visible ? 'Visible' : 'Hidden helper' }}</span>
                </div>
              </div>
            </template>

            <!-- Dimension Inspector -->
            <template v-else-if="selectedNode.kind === 'dimension' && selectedNode.dimension">
              <div class="divide-y divide-border rounded-md border border-border">
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Unique Name</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.dimension.uniqueName }}</span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Type / Ordinal</span>
                  <span class="col-span-2 font-mono tabular-nums text-foreground">
                    {{ selectedNode.dimension.dimensionType }} · #{{ selectedNode.dimension.ordinal }}
                  </span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Physical Table</span>
                  <span class="col-span-2 font-mono text-foreground">
                    {{ selectedNode.dimension.table || 'Degenerate (on fact table)' }}
                  </span>
                </div>
                <div v-if="selectedNode.dimension.join?.fact_column" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Join Contract</span>
                  <span class="col-span-2 font-mono text-foreground">
                    {{ selectedNode.dimension.join.fact_column }} = {{ selectedNode.dimension.join.dim_column }}
                    ({{ selectedNode.dimension.join.relationship || 'many_to_one' }})
                  </span>
                </div>
                <div v-if="selectedNode.dimension.bridge" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Many-to-Many Bridge</span>
                  <span class="col-span-2 font-mono text-foreground">
                    {{ selectedNode.dimension.bridge.bridge_table }}
                  </span>
                </div>
              </div>

              <div
                v-for="hier in selectedNode.dimension.hierarchies"
                :key="hier.uniqueName"
                class="space-y-1.5"
              >
                <div class="flex items-center justify-between text-[11px]">
                  <span class="font-semibold uppercase tracking-wider text-fg-tertiary">
                    Hierarchy: {{ hier.name }}
                  </span>
                  <span class="font-mono text-fg-tertiary">{{ hier.uniqueName }}</span>
                </div>
                <div class="overflow-hidden rounded-md border border-border">
                  <table class="w-full text-left text-xs">
                    <thead class="border-b border-border bg-surface-2/60 text-[11px] text-fg-tertiary">
                      <tr>
                        <th class="px-3 py-1.5 font-medium">#</th>
                        <th class="px-3 py-1.5 font-medium">Level</th>
                        <th class="px-3 py-1.5 font-medium">MDX Reference</th>
                        <th class="px-3 py-1.5 font-medium">Column / Time</th>
                      </tr>
                    </thead>
                    <tbody class="divide-y divide-border/60">
                      <tr v-for="lvl in hier.levels" :key="lvl.uniqueName" class="hover:bg-accent/40">
                        <td class="px-3 py-1.5 font-mono tabular-nums text-fg-tertiary">{{ lvl.levelNumber }}</td>
                        <td class="px-3 py-1.5 font-medium text-foreground">{{ lvl.name }}</td>
                        <td class="px-3 py-1.5 font-mono text-fg-secondary">{{ lvl.mdxMembersRef }}</td>
                        <td class="px-3 py-1.5 font-mono text-fg-tertiary">
                          {{ lvl.column || '—' }}<span v-if="lvl.timePart"> ({{ lvl.timePart }})</span>
                        </td>
                      </tr>
                    </tbody>
                  </table>
                </div>
              </div>
            </template>

            <!-- Hierarchy Inspector -->
            <template v-else-if="selectedNode.kind === 'hierarchy' && selectedNode.hierarchy">
              <div class="divide-y divide-border rounded-md border border-border">
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Unique Name</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.hierarchy.uniqueName }}</span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">All / Default Member</span>
                  <span class="col-span-2 font-mono text-foreground">
                    {{ selectedNode.hierarchy.allMember || selectedNode.hierarchy.defaultMember || '—' }}
                  </span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Cardinality</span>
                  <span class="col-span-2 font-mono tabular-nums text-foreground">{{ selectedNode.hierarchy.cardinality }}</span>
                </div>
              </div>
            </template>

            <!-- Level Inspector -->
            <template v-else-if="selectedNode.kind === 'level' && selectedNode.level">
              <div class="divide-y divide-border rounded-md border border-border">
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Level Unique Name</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.level.uniqueName }}</span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">MDX Set Expression</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.level.mdxMembersRef }}</span>
                </div>
                <div class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Depth (LEVEL_NUMBER)</span>
                  <span class="col-span-2 font-mono tabular-nums text-foreground">{{ selectedNode.level.levelNumber }}</span>
                </div>
                <div v-if="selectedNode.level.column" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Physical Column</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.level.column }}</span>
                </div>
                <div v-if="selectedNode.level.timePart" class="grid grid-cols-3 gap-2 px-3 py-1.5">
                  <span class="text-fg-tertiary">Calendar Time Part</span>
                  <span class="col-span-2 font-mono text-foreground">{{ selectedNode.level.timePart }}</span>
                </div>
              </div>
            </template>

            <!-- Catalog / Section / Folder generic summary -->
            <template v-else>
              <div class="rounded-md border border-border bg-surface-2/40 p-3 text-fg-secondary">
                <span class="font-medium text-foreground">{{ selectedNode.label }}</span>
                <span v-if="selectedNode.children.length > 0" class="ml-2 font-mono tabular-nums text-fg-tertiary">
                  ({{ selectedNode.children.length }} item{{ selectedNode.children.length === 1 ? '' : 's' }})
                </span>
              </div>
            </template>

            <!-- Runnable Starter MDX Preview -->
            <div v-if="selectedMdxPreview" class="space-y-1.5 pt-1">
              <div class="flex items-center justify-between">
                <span class="text-[11px] font-semibold uppercase tracking-wider text-fg-tertiary">
                  MDX Query Preview
                </span>
                <button
                  type="button"
                  @click="copyText('mdx-preview', selectedMdxPreview, 'Starter MDX copied')"
                  class="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] font-medium text-fg-secondary hover:bg-accent hover:text-foreground"
                >
                  <Check v-if="copiedKey === 'mdx-preview'" class="h-3 w-3 text-primary" />
                  <Copy v-else class="h-3 w-3" />
                  Copy MDX
                </button>
              </div>
              <pre class="overflow-x-auto rounded-md border border-border bg-muted/40 p-3 font-mono text-xs leading-relaxed text-foreground">{{ selectedMdxPreview }}</pre>
            </div>
          </div>
        </template>

        <div
          v-else
          class="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center text-xs text-muted-foreground"
        >
          <FolderTree class="h-8 w-8 text-fg-disabled" />
          <p class="font-medium text-foreground">Select a cube, measure, dimension, or level</p>
          <p class="max-w-xs leading-relaxed">
            Inspect XMLA unique identifiers, physical table mappings, aggregator rules, and launch starter MDX queries directly.
          </p>
        </div>
      </section>
    </div>
  </div>
</template>
