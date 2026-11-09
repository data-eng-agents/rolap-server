<script setup lang="ts">
import { computed } from 'vue'
import {
  ChevronRight, ChevronDown, Hash, Database, GitBranch, FileText,
  SortAsc, SortDesc, PieChart, ArrowUp, ArrowDown,
} from '@lucide/vue'
import {
  computeTriState,
  nodeIcon,
  type ExplorerNode,
} from '@/lib/explorer'

const props = defineProps<{
  node: ExplorerNode
  depth: number
  /** Ids of branches the owner currently has open. */
  expandedIds: Set<string>
  /** True while a search is active: every kept branch opens so the match is visible. */
  forceExpand: boolean
}>()

const emit = defineEmits<{
  toggle: [node: ExplorerNode]
  sort: [node: ExplorerNode]
  pivot: [node: ExplorerNode]
  move: [id: string, delta: number]
  expand: [id: string]
}>()

/**
 * Expansion is owned by the tree, not by this row.
 *
 * A local `ref(false)` here was reset whenever the row unmounted - which is
 * every keystroke in the search box, because `filterBySearch` rebuilds the
 * list (and empties it for a term that matches nothing).
 */
const expanded = computed(
  () => props.forceExpand || props.expandedIds.has(props.node.id),
)

const isLeaf = () => props.node.children.length === 0

const triState = computed(() => computeTriState([props.node]))

const iconMap: Record<string, any> = {
  Hash, Database, GitBranch, FileText,
}

/**
 * Resolved component, never a bare lookup function.
 *
 * `nodeIcon()` returns a *kind*, and `iconMap` returns a component. Passing the
 * lookup itself to `:is` (as this used to) makes Vue treat it as a functional
 * component: it calls it with (props, slots), gets a component back instead of
 * VNodes, and renders that function's source as text. Live rows therefore
 * showed `(props, { slots }) => h(Icon, …)` before every label - a mock-only
 * suite cannot see it, because the fixture never renders real lucide icons.
 */
const nodeIconComp = computed(() => iconMap[nodeIcon(props.node.kind)] ?? Database)

const sortIconComp = computed(() => {
  if (props.node.sort === 'asc') return SortAsc
  if (props.node.sort === 'desc') return SortDesc
  return null
})

const checkboxState = computed(() => {
  if (isLeaf()) return props.node.checked ? 'checked' : 'unchecked'
  return triState.value.get(props.node.id) ?? 'unchecked'
})
</script>

<template>
  <div
    class="flex items-center gap-1.5 px-2 py-1 text-sm rounded-md hover:bg-accent cursor-pointer select-none"
    :style="{ paddingLeft: `${props.depth * 16 + 8}px` }"
    :title="props.node.column ? `${props.node.label} · ${props.node.column}` : props.node.label"
  >
    <!-- Expand toggle (branch nodes only) -->
    <button
      v-if="!isLeaf()"
      @click.stop="emit('expand', props.node.id)"
      class="p-0.5 rounded hover:bg-accent transition-colors"
      :aria-label="`Toggle ${props.node.label}`"
    >
      <component
        :is="expanded ? ChevronDown : ChevronRight"
        class="h-3 w-3 shrink-0 text-muted-foreground"
      />
    </button>
    <span v-else class="w-3" />

    <!-- Tri-state checkbox -->
    <button
      @click.stop="emit('toggle', props.node)"
      class="flex h-4 w-4 items-center justify-center rounded border border-input text-xs transition-colors hover:bg-accent"
      :aria-label="`${checkboxState === 'checked' ? 'Uncheck' : 'Check'} ${props.node.label}`"
      :aria-checked="checkboxState === 'indeterminate' ? 'mixed' : checkboxState === 'checked'"
    >
      <span
        v-if="checkboxState === 'indeterminate'"
        class="h-1 w-1 bg-foreground rounded"
      />
      <span
        v-else-if="checkboxState === 'checked'"
        class="h-2 w-2"
      >
        <svg class="h-full w-full fill-[white]" viewBox="0 0 24 24">
          <path d="M9 16.17l-3.91-3.91 1.41-1.41L9 13.34l6.59-6.59 1.41 1.41L9 16.17z" />
        </svg>
      </span>
      <span v-else class="h-2 w-2 rounded-full bg-background" />
    </button>

    <!-- Kind glyph -->
    <component :is="nodeIconComp" class="h-3.5 w-3.5 shrink-0 text-fg-tertiary" />

    <!-- Label -->
    <span class="flex-1 min-w-0 truncate font-medium">{{ props.node.label }}</span>

    <!-- Column (measure/level) -->
    <span
      v-if="props.node.column"
      class="text-[10px] text-fg-tertiary truncate max-w-[120px] font-normal"
    >
      {{ props.node.column }}
    </span>

    <!-- Sort badge -->
    <button
      @click.stop="emit('sort', props.node)"
      class="p-0.5 rounded hover:bg-accent text-fg-tertiary hover:text-foreground"
      :title="`Sort: ${props.node.sort || 'none'}`"
      aria-label="Toggle sort"
    >
      <component
        v-if="sortIconComp"
        :is="sortIconComp"
        class="h-3 w-3"
      />
      <span v-else class="h-3 w-3 rounded-full bg-fg-tertiary/20" />
    </button>

    <!-- Pivot marker -->
    <button
      @click.stop="emit('pivot', props.node)"
      class="p-0.5 rounded hover:bg-accent text-fg-tertiary hover:text-foreground"
      :title="props.node.pivot ? 'On pivot' : 'Add to pivot'"
      aria-label="Toggle pivot"
    >
      <PieChart
        v-if="props.node.pivot"
        class="h-3 w-3 text-success"
      />
      <span v-else class="h-3 w-3 rounded-full bg-fg-tertiary/10" />
    </button>

    <!-- Reorder (siblings only; handled by parent via move event) -->
    <button
      @click.stop="emit('move', props.node.id, -1)"
      :disabled="props.node.order === 0"
      class="p-0.5 rounded hover:bg-accent text-xs text-fg-tertiary disabled:opacity-30"
      aria-label="Move up"
    >
      <ArrowUp class="h-2.5 w-2.5" />
    </button>
    <button
      @click.stop="emit('move', props.node.id, 1)"
      class="p-0.5 rounded hover:bg-accent text-xs text-fg-tertiary"
      aria-label="Move down"
    >
      <ArrowDown class="h-2.5 w-2.5" />
    </button>
  </div>

  <!-- Children -->
  <div
    v-if="!isLeaf() && expanded"
    class="ml-6 border-l border-border/30 pl-2 space-y-0.5"
  >
    <ExplorerTreeNode
      v-for="child in props.node.children"
      :key="child.id"
      :node="child"
      :depth="props.depth + 1"
      :expanded-ids="props.expandedIds"
      :force-expand="props.forceExpand"
      @toggle="emit('toggle', $event)"
      @sort="emit('sort', $event)"
      @pivot="emit('pivot', $event)"
      @move="(id, delta) => emit('move', id, delta)"
      @expand="emit('expand', $event)"
    />
  </div>
</template>
