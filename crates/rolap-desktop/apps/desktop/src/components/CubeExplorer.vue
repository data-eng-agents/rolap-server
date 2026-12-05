<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import {
  AlertCircle,
  Box,
  ChevronDown,
  ChevronRight,
  CircleDot,
  Eye,
  EyeOff,
  FolderTree,
  GitBranch,
  Hash,
  Layers,
  Play,
  Plus,
  RefreshCw,
  Search,
  Wand2,
  X,
} from '@lucide/vue'
import {
  buildCubeExplorerTree,
  defaultExpandedCubeIds,
  filterCubeTree,
  type CubeTreeNode,
} from '@/lib/cubeExplorer'
import type { CubeMeta } from '@/lib/mdxLanguage'
import { invoke, isTauriRuntime } from '@/lib/tauri'
import { useSchemaStore } from '@/stores/schema'

const router = useRouter()

const props = defineProps<{
  activeSchemaPath?: string | null
}>()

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
  'cubes-loaded': [cubes: CubeMeta[]]
}>()

const schemaStore = useSchemaStore()

const cubes = ref<CubeMeta[]>([])
const loading = ref(false)
const errorMsg = ref<string | null>(null)
const unavailableReason = ref<string | null>(null)
const searchQuery = ref('')
const expandedIds = ref<Set<string>>(new Set())
const showHidden = ref(false)

const treeNodes = computed(() =>
  buildCubeExplorerTree(cubes.value, { includeHidden: showHidden.value }),
)
const isSearching = computed(() => searchQuery.value.trim().length > 0)
const filteredTree = computed(() => filterCubeTree(treeNodes.value, searchQuery.value))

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

const totalMeasures = computed(() =>
  cubes.value.reduce((acc, cube) => acc + (cube.measures?.length ?? 0), 0),
)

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

const emitNewQuery = (node: CubeTreeNode) => {
  if (!node.starterMdx) return
  emit('new-query', {
    cubeName: node.cubeName,
    mdx: node.starterMdx,
  })
}

const onRowClick = (row: VisibleRow) => {
  if (row.node.kind === 'measure' || row.node.kind === 'level') {
    emitInsert(row.node)
    return
  }
  if (row.hasChildren) {
    toggleExpand(row.node.id)
  }
}

const iconForKind = (kind: CubeTreeNode['kind']) => {
  switch (kind) {
    case 'cube':
      return Box
    case 'section':
      return FolderTree
    case 'measure':
      return Hash
    case 'dimension':
      return Layers
    case 'hierarchy':
      return GitBranch
    case 'level':
      return CircleDot
  }
}

const loadCubes = async () => {
  errorMsg.value = null
  unavailableReason.value = null

  if (!isTauriRuntime()) {
    cubes.value = []
    unavailableReason.value = 'Connect to the desktop runtime to inspect semantic cubes.'
    emit('cubes-loaded', [])
    return
  }

  loading.value = true
  try {
    const listed = await invoke<{ files: Array<{ path: string; name: string; kind: string }> }>(
      'list_schema_files',
    )
    const yamlPaths = listed.files
      .filter((f) => f.kind === 'yaml' || f.path.endsWith('.yaml') || f.path.endsWith('.yml'))
      .map((f) => f.path)

    const preferred = props.activeSchemaPath ?? schemaStore.activePath
    const orderedPaths = preferred
      ? [preferred, ...yamlPaths.filter((p) => p !== preferred)]
      : yamlPaths

    if (orderedPaths.length === 0) {
      cubes.value = []
      emit('cubes-loaded', [])
      return
    }

    const settled = await Promise.allSettled(
      orderedPaths.map((path) => invoke<{ cubes: CubeMeta[] }>('get_cube_graph', { path })),
    )

    const collected: CubeMeta[] = []
    const seen = new Set<string>()
    let firstError: string | null = null
    let anySucceeded = false

    for (const result of settled) {
      if (result.status === 'fulfilled') {
        anySucceeded = true
        for (const cube of result.value.cubes ?? []) {
          const dedupeKey = `${cube.name}::${cube.source_file ?? ''}`
          if (seen.has(dedupeKey)) continue
          seen.add(dedupeKey)
          collected.push(cube)
        }
      } else if (!firstError) {
        const reason = result.reason as any
        firstError =
          typeof reason === 'string' && reason
            ? reason
            : reason?.message || 'Failed to load semantic cubes'
      }
    }

    if (!anySucceeded && firstError) {
      errorMsg.value = firstError
      cubes.value = []
      emit('cubes-loaded', [])
      return
    }

    cubes.value = collected
    emit('cubes-loaded', collected)

    const nextTree = buildCubeExplorerTree(collected)
    if (expandedIds.value.size === 0) {
      expandedIds.value = defaultExpandedCubeIds(nextTree)
    }
  } catch (e: any) {
    errorMsg.value = typeof e === 'string' && e ? e : e?.message || 'Failed to load semantic cubes'
    cubes.value = []
    emit('cubes-loaded', [])
  } finally {
    loading.value = false
  }
}

watch(
  () => props.activeSchemaPath ?? schemaStore.activePath,
  () => {
    void loadCubes()
  },
)

onMounted(() => {
  void loadCubes()
})

defineExpose({ refresh: loadCubes })
</script>

<template>
  <section
    data-testid="cube-explorer"
    class="flex h-full w-64 flex-shrink-0 flex-col border-r border-border bg-sidebar select-none"
    aria-label="Cube Explorer"
  >
    <!-- Header -->
    <div class="flex h-10 shrink-0 items-center justify-between border-b border-border px-3">
      <div class="flex min-w-0 items-center gap-2">
        <span class="truncate text-xs font-semibold uppercase tracking-wider text-muted-foreground">
          Cube Explorer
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
          @click="router.push({ path: '/schema', query: { wizard: '1' } })"
          class="rounded p-1 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
          title="Open Cube Creation Wizard"
          aria-label="Open Cube Creation Wizard"
        >
          <Wand2 class="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          @click="loadCubes"
          :disabled="loading"
          class="rounded p-1 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground disabled:opacity-50"
          title="Refresh semantic cubes"
          aria-label="Refresh semantic cubes"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="loading ? 'animate-spin' : ''" />
        </button>
      </div>
    </div>

    <!-- Search -->
    <div class="shrink-0 border-b border-border p-2">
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
    </div>

    <!-- Body -->
    <div class="min-h-0 flex-1 overflow-y-auto p-1.5">
      <!-- Loading -->
      <div v-if="loading && cubes.length === 0" class="space-y-1.5 p-1.5">
        <div class="h-5 w-4/5 animate-pulse rounded bg-muted" />
        <div class="ml-3 h-4 w-3/5 animate-pulse rounded bg-muted" />
        <div class="ml-6 h-4 w-2/3 animate-pulse rounded bg-muted" />
        <div class="ml-6 h-4 w-1/2 animate-pulse rounded bg-muted" />
        <div class="ml-3 h-4 w-3/5 animate-pulse rounded bg-muted" />
      </div>

      <!-- Error -->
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
          @click="loadCubes"
          class="inline-flex items-center gap-1 rounded border border-input bg-background px-2 py-1 text-[11px] font-medium text-foreground transition-colors hover:bg-accent"
        >
          <RefreshCw class="h-3 w-3" /> Retry
        </button>
      </div>

      <!-- Non-desktop preview state -->
      <div
        v-else-if="unavailableReason"
        class="flex flex-col items-center gap-2 px-3 py-6 text-center text-xs text-muted-foreground"
      >
        <Box class="h-5 w-5 text-fg-disabled" />
        <p class="leading-relaxed">{{ unavailableReason }}</p>
        <button
          type="button"
          @click="loadCubes"
          class="inline-flex items-center gap-1 rounded border border-input bg-background px-2 py-1 text-[11px] font-medium text-foreground transition-colors hover:bg-accent"
        >
          <RefreshCw class="h-3 w-3" /> Retry
        </button>
      </div>

      <!-- Empty semantic layer -->
      <div
        v-else-if="cubes.length === 0"
        class="flex flex-col items-center gap-2 px-3 py-6 text-center text-xs text-muted-foreground"
      >
        <p>No cubes defined in schema files</p>
        <button
          type="button"
          @click="router.push({ path: '/schema', query: { wizard: '1' } })"
          class="inline-flex items-center gap-1 rounded border border-input bg-background px-2 py-1 text-[11px] font-medium text-foreground transition-colors hover:bg-accent"
        >
          <Wand2 class="h-3 w-3 text-primary" /> Open Cube Wizard
        </button>
      </div>

      <!-- Empty search match -->
      <div
        v-else-if="visibleRows.length === 0"
        class="px-3 py-6 text-center text-xs text-muted-foreground"
      >
        No matching cubes or fields
      </div>

      <!-- Hierarchical Cube Tree -->
      <div v-else role="tree" aria-label="Semantic cubes, measures, and dimensions" class="space-y-0.5">
        <div
          v-for="row in visibleRows"
          :key="row.node.id"
          role="treeitem"
          :aria-level="row.depth + 1"
          :aria-expanded="row.hasChildren ? row.expanded : undefined"
          @click="onRowClick(row)"
          class="group flex cursor-pointer items-center gap-1 rounded-md py-1 pr-1.5 text-xs transition-colors hover:bg-accent"
          :class="
            row.node.kind === 'cube'
              ? 'font-medium text-foreground'
              : row.node.kind === 'section'
                ? 'font-medium text-muted-foreground'
                : 'text-sidebar-foreground'
          "
          :style="{ paddingLeft: `${row.depth * 12 + 6}px` }"
          :title="
            row.node.mdxSnippet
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
            :is="iconForKind(row.node.kind)"
            class="h-3.5 w-3.5 shrink-0"
            :class="
              row.node.kind === 'cube' || row.node.kind === 'measure'
                ? 'text-primary'
                : row.node.kind === 'level'
                  ? 'h-2.5 w-2.5 text-fg-tertiary'
                  : 'text-fg-tertiary'
            "
          />

          <span class="min-w-0 flex-1 truncate">{{ row.node.label }}</span>

          <span
            v-if="row.node.subtitle"
            class="shrink-0 truncate text-[11px] font-normal text-fg-tertiary"
            :class="row.node.kind === 'section' ? 'tabular-nums' : 'max-w-[88px]'"
          >
            {{ row.node.subtitle }}
          </span>

          <!-- Actions for Cube rows -->
          <template v-if="row.node.kind === 'cube'">
            <button
              type="button"
              @click.stop="emitNewQuery(row.node)"
              class="inline-flex shrink-0 items-center gap-0.5 rounded px-1 py-0.5 text-[10px] font-medium text-primary opacity-0 transition-opacity hover:bg-primary/10 group-hover:opacity-100 focus:opacity-100"
              :title="`Open starter MDX query for ${row.node.label}`"
              :aria-label="`New MDX query for ${row.node.label}`"
            >
              <Play class="h-2.5 w-2.5" />
              New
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

          <!-- Action for Measure / Level leaf rows -->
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
        </div>
      </div>
    </div>
  </section>
</template>
