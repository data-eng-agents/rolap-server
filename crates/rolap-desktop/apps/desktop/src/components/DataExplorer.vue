<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import { Search } from '@lucide/vue'
import { useSchemaStore } from '@/stores/schema'
import { invoke } from '@/lib/tauri'
import { useToast } from '@/composables/useToast'
import {
  filterBySearch,
  setNodeChecked,
  cycleSort,
  togglePivot,
  reorderSiblings,
  type ExplorerNode,
} from '@/lib/explorer'
import ExplorerTreeNode from '@/components/ExplorerTreeNode.vue'

const store = useSchemaStore()
const toast = useToast()

const props = defineProps<{
  /** Initial nodes (defaults to loading the active schema's cube graph). */
  nodes?: ExplorerNode[]
}>()

const emit = defineEmits<{
  /** Fired when the checked/pivot/sort state of any node changes. */
  change: [nodes: ExplorerNode[]]
}>()

const search = ref('')

/**
 * The rendered tree.
 *
 * Declared before the loader below because the loader assigns it: it used to
 * only `emit('change', tree)`, and the Explorer page ignores that event, so
 * the built tree was thrown away and the page rendered "No matches." even
 * though the model had loaded. Emitting is still done for parents that supply
 * `nodes`; the component owns its own copy otherwise.
 */
const localNodes = ref<ExplorerNode[]>([])

/**
 * Which branches are open, by node id.
 *
 * This used to live in each ExplorerTreeNode's own `ref`, which lost it in two
 * user-visible ways: `filterBySearch` returns clones (and an empty list for a
 * term that matches nothing), so searching then clearing collapsed the whole
 * tree; and a match inside a collapsed branch could never be revealed, because
 * the clone carried no expansion state of its own.
 */
const expandedIds = ref<Set<string>>(new Set())

const searching = computed(() => search.value.trim() !== '')

const toggleExpanded = (id: string) => {
  const next = new Set(expandedIds.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  expandedIds.value = next
}

// Props-driven mode: a caller that supplies nodes owns the tree.
watch(
  () => props.nodes,
  (supplied) => {
    if (supplied) localNodes.value = supplied
  },
  { immediate: true },
)

// Load the active schema's cube graph when no nodes are supplied.
watch(
  () => store.activePath,
  async (path) => {
    if (props.nodes) return // caller supplies data
    if (!path) return
    try {
      const graph = await invoke<{
        cubes: Array<{
          name: string
          measures: Array<{ name: string; column?: string; aggregation?: string }>
          dimensions: Array<{
            name: string
            hierarchies: Array<{
              name: string
              levels: Array<{ name: string; column?: string }>
            }>
          }>
        }>
      }>('get_cube_graph', { path })
      const cube = graph.cubes?.[0]
      if (!cube) return
      const measureNodes: ExplorerNode[] = (cube.measures ?? []).map((m, i) => ({
        id: `m-${i}`,
        label: m.name,
        kind: 'measure',
        column: m.column,
        checked: false,
        children: [],
        pivot: false,
        sort: null,
        order: i,
      }))
      const dimensionNodes: ExplorerNode[] = (cube.dimensions ?? []).map((d, di) => ({
        id: `d-${di}`,
        label: d.name,
        kind: 'dimension',
        checked: false,
        children: (d.hierarchies ?? []).map((h, hi) => ({
          id: `h-${di}-${hi}`,
          label: h.name,
          kind: 'hierarchy',
          checked: false,
          children: (h.levels ?? []).map((l, li) => ({
            id: `l-${di}-${hi}-${li}`,
            label: l.name,
            kind: 'level',
            column: l.column,
            checked: false,
            children: [],
            pivot: false,
            sort: null,
            order: li,
          })),
          pivot: false,
          sort: null,
          order: hi,
        })),
        pivot: false,
        sort: null,
        order: di,
      }))
      const tree: ExplorerNode[] = [
        {
          id: 'cube-0',
          label: cube.name,
          kind: 'cube',
          checked: false,
          children: [...dimensionNodes, ...measureNodes],
          pivot: false,
          sort: null,
          order: 0,
        },
      ]
      localNodes.value = tree
      emit('change', tree)
    } catch (e: any) {
      toast.error(`Could not load model: ${String(e?.message ?? e)}`)
    }
  },
  { immediate: true },
)

const filtered = computed(() => filterBySearch(localNodes.value, search.value))

const toggleNode = (n: ExplorerNode) => {
  const next = setNodeChecked([...localNodes.value], n.id, !n.checked)[0]
  localNodes.value = [next]
  emit('change', localNodes.value)
}

const toggleSort = (n: ExplorerNode) => {
  const next = [...localNodes.value]
  const found = findNode(next, n.id)
  if (found) found.sort = cycleSort(found.sort)
  localNodes.value = next
  emit('change', localNodes.value)
}

const togglePivotNode = (n: ExplorerNode) => {
  const next = [...localNodes.value]
  const found = findNode(next, n.id)
  if (found) found.pivot = togglePivot(found.pivot)
  localNodes.value = next
  emit('change', localNodes.value)
}

const findNode = (nodes: ExplorerNode[], id: string): ExplorerNode | null => {
  for (const n of nodes) {
    if (n.id === id) return n
    const found = findNode(n.children, id)
    if (found) return found
  }
  return null
}

const moveNode = (id: string, delta: number) => {
  let found = false
  let idx = -1
  let parent: ExplorerNode[] = localNodes.value
  const scan = (list: ExplorerNode[]): boolean => {
    for (let i = 0; i < list.length; i++) {
      if (list[i].id === id) { parent = list; idx = i; found = true; return true }
      if (scan(list[i].children)) return true
    }
    return false
  }
  scan(localNodes.value)
  if (!found) return
  const toIndex = Math.min(Math.max(idx + delta, 0), parent.length - 1)
  if (toIndex === idx) return
  const parentId = findParentId(localNodes.value, id)
  localNodes.value = reorderSiblings([...localNodes.value], parentId, idx, toIndex)
  emit('change', localNodes.value)
}

const findParentId = (nodes: ExplorerNode[], id: string): string | null => {
  for (const n of nodes) {
    for (const c of n.children) {
      if (c.id === id) return n.id
      const found = findParentId(c.children, id)
      if (found) return found
    }
  }
  return null
}

const sortedCount = computed(() =>
  localNodes.value.reduce((acc, n) => acc + (n.sort ? 1 : 0), 0),
)
</script>

<template>
  <div class="flex flex-1 min-w-0 overflow-hidden flex-col">
    <div class="flex shrink-0 border-b bg-background px-2 py-1.5 items-center gap-2">
      <input
        v-model="search"
        placeholder="Search model…"
        class="h-7 w-full rounded-md border border-input bg-background px-2 text-xs outline-none placeholder:text-muted-foreground focus:ring-1 focus:ring-ring"
      />
      <button
        v-if="search"
        @click="search = ''"
        class="rounded p-1 text-muted-foreground hover:bg-accent"
        aria-label="Clear search"
      >
        <Search class="h-3.5 w-3.5" />
      </button>
    </div>

    <div class="flex-1 min-h-0 overflow-y-auto p-1">
      <div
        v-for="node in filtered"
        :key="node.id"
        class="overflow-hidden border border-transparent rounded-md focus-within:border-ring focus-within:ring-1 transition-colors"
      >
        <ExplorerTreeNode
          :node="node"
          :depth="0"
          :expanded-ids="expandedIds"
          :force-expand="searching"
          @toggle="toggleNode"
          @sort="toggleSort"
          @pivot="togglePivotNode"
          @move="moveNode"
          @expand="toggleExpanded"
        />
      </div>
      <div v-if="filtered.length === 0" class="p-3 text-xs text-muted-foreground text-center">
        No matches.
      </div>
    </div>

    <!-- Sorting summary footer -->
    <div
      v-if="sortedCount > 0"
      class="flex shrink-0 border-t bg-background px-2 py-1.5 text-xs text-muted-foreground justify-between items-center"
    >
      <span>Sorted:</span>
      <span class="flex items-center gap-1">{{ sortedCount }} column{{ sortedCount !== 1 ? 's' : '' }}</span>
    </div>
  </div>
</template>
