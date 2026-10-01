<script setup lang="ts">
import { ref, computed, watch, onMounted } from 'vue'
import { VueFlow, useVueFlow, type Node, type Edge, type NodeTypesObject } from '@vue-flow/core'
import { Background } from '@vue-flow/background'
import { Controls } from '@vue-flow/controls'
import { MiniMap } from '@vue-flow/minimap'
import '@vue-flow/core/dist/style.css'
import '@vue-flow/controls/dist/style.css'
import '@vue-flow/minimap/dist/style.css'
import { Search, Eye, EyeOff, LayoutGrid, Info, Network } from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Input from '@/components/ui/input.vue'
import { invoke } from '@tauri-apps/api/core'
import { toFlowGraph, starLayout, type FlowNode, type FlowEdge } from '@/lib/xmla/cube-graph-adapter'
import CubeNode from './CubeNode.vue'

const props = defineProps<{ path: string | null }>()

const { fitView } = useVueFlow()

const loading = ref(false)
const note = ref<string | null>(null)
const search = ref('')
const showMeasures = ref(true)
const selected = ref<FlowNode | null>(null)

const nodes = ref<FlowNode[]>([])
const edges = ref<FlowEdge[]>([])

// Vue Flow's `Node` type is recursive (it carries `children`), which makes
// the type-checker blow up on array methods. Keep our own flat node type
// internally and cast exactly once, at the component boundary.
const flowNodes = computed(() => displayNodes.value as unknown as Node[])
const flowEdges = computed(() => displayEdges.value as unknown as Edge[])

// Vue Flow's `NodeTypesObject` expects loosely-typed components; our custom
// node is strictly typed, so cast once here rather than weakening the node.
const nodeTypes = {
  fact: CubeNode,
  dimension: CubeNode,
} as unknown as NodeTypesObject

const RADIUS = 300

const load = async () => {
  if (!props.path) return
  loading.value = true
  note.value = null
  selected.value = null
  try {
    const graph = await invoke<{ cubes: unknown[]; notes?: Array<{ message: string }> }>(
      'get_cube_graph',
      { path: props.path },
    )
    if (graph.notes?.length) note.value = graph.notes[0].message
    const flow = toFlowGraph(graph as never)
    const positions = starLayout(flow.nodes, { radius: RADIUS, center: { x: 0, y: 0 } })
    nodes.value = flow.nodes.map((n) => ({ ...n, position: positions.get(n.id) ?? { x: 0, y: 0 } }))
    edges.value = flow.edges
    await new Promise((r) => setTimeout(r, 60))
    fitView({ padding: 0.25 })
  } catch (e: any) {
    note.value = String(e?.message ?? e)
    nodes.value = []
    edges.value = []
  } finally {
    loading.value = false
  }
}

// Filter is presentation-only: hide non-matching dimensions rather than
// re-laying out, so the star shape stays stable while typing.
const visibleIds = computed(() => {
  const q = search.value.trim().toLowerCase()
  if (!q) return null
  return new Set(
    nodes.value
      .filter((n) => {
        const d = n.data as Record<string, unknown>
        const hay = [d.label, d.factTable, d.table, d.grain]
          .filter(Boolean)
          .join(' ')
          .toLowerCase()
        return hay.includes(q)
      })
      .map((n) => n.id),
  )
})

const displayNodes = computed<FlowNode[]>(() => {
  const ids = visibleIds.value
  return nodes.value
    .filter((n) => {
      if (!ids) return true
      if (ids.has(n.id)) return true
      // Keep the fact node so the star structure stays readable.
      return n.type === 'fact'
    })
    .map((n) => ({
      ...n,
      data: { ...n.data, showMeasures: showMeasures.value },
    }))
})

const displayEdges = computed<FlowEdge[]>(() => {
  const ids = new Set(displayNodes.value.map((n) => n.id))
  return edges.value.filter((e) => ids.has(e.source) && ids.has(e.target))
})

const relayout = async () => {
  const rebuilt = nodes.value as unknown as FlowNode[]
  const positions = starLayout(rebuilt, { radius: RADIUS, center: { x: 0, y: 0 } })
  nodes.value = nodes.value.map((n) => ({ ...n, position: positions.get(n.id) ?? n.position }))
  await new Promise((r) => setTimeout(r, 60))
  fitView({ padding: 0.25 })
}

const onNodeClick = (event: unknown) => {
  const node = (event as { node?: unknown })?.node
  if (node) selected.value = node as FlowNode
}

watch(() => props.path, load)
onMounted(load)
</script>

<template>
  <div class="flex flex-col gap-3">
    <div class="flex items-center gap-2 flex-wrap">
      <div class="relative w-56">
        <Search class="absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" />
        <Input v-model="search" class="pl-8 h-8 text-xs" placeholder="Filter tables" />
      </div>
      <Button variant="outline" size="sm" class="h-8 px-2 text-xs" @click="relayout">
        <LayoutGrid class="mr-1 h-3.5 w-3.5" /> Auto-layout
      </Button>
      <Button
        variant="ghost"
        size="sm"
        class="h-8 px-2 text-xs"
        @click="showMeasures = !showMeasures"
      >
        <component :is="showMeasures ? Eye : EyeOff" class="mr-1 h-3.5 w-3.5" />
        {{ showMeasures ? 'Hide measures' : 'Show measures' }}
      </Button>
      <span class="text-xs text-muted-foreground">
        {{ nodes.filter((n) => n.type === 'fact').length }} cube(s) ·
        {{ nodes.filter((n) => n.type === 'dimension').length }} dimension(s) ·
        {{ edges.length }} join(s)
      </span>
    </div>

    <div class="grid grid-cols-1 lg:grid-cols-4 gap-3">
      <Card class="lg:col-span-3 relative overflow-hidden" style="height: 560px">
        <div v-if="loading" class="absolute inset-0 z-10 flex items-center justify-center bg-background/70 text-sm text-muted-foreground">
          Loading cube graph…
        </div>
        <div v-else-if="!path" class="absolute inset-0 z-10 flex flex-col items-center justify-center gap-2 text-sm text-muted-foreground">
          <Network class="h-8 w-8" />
          <span>Select a schema file to see its star schema.</span>
        </div>
        <div v-else-if="nodes.length === 0" class="absolute inset-0 z-10 flex flex-col items-center justify-center gap-2 p-6 text-center text-sm text-muted-foreground">
          <Info class="h-6 w-6" />
          <span>{{ note || 'No cubes found in this schema.' }}</span>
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
        >
          <Background :gap="18" :size="1" />
          <Controls />
          <MiniMap pannable zoomable />
        </VueFlow>
      </Card>

      <Card class="lg:col-span-1">
        <div class="p-3 border-b">
          <h3 class="text-sm font-medium">Inspector</h3>
        </div>
        <div class="p-3 text-xs space-y-3 overflow-y-auto" style="max-height: 520px">
          <template v-if="selected">
            <div>
              <div class="font-medium">{{ selected.data.label }}</div>
              <div class="text-muted-foreground">
                {{ selected.type === 'fact' ? 'Fact table (cube)' : 'Dimension' }}
              </div>
            </div>

            <div v-if="selected.type === 'fact'">
              <div class="text-muted-foreground">Table</div>
              <div class="font-mono break-all">{{ selected.data.factTable }}</div>
            </div>
            <div v-if="selected.data.grain">
              <div class="text-muted-foreground">Grain</div>
              <div>{{ selected.data.grain }}</div>
            </div>
            <div v-if="selected.data.description">
              <div class="text-muted-foreground">Description</div>
              <div>{{ selected.data.description }}</div>
            </div>

            <div v-if="selected.data.measures?.length">
              <div class="text-muted-foreground mb-1">
                Measures ({{ selected.data.measures.length }})
              </div>
              <ul class="space-y-1">
                <li v-for="m in selected.data.measures" :key="m.name" class="flex items-start justify-between gap-2">
                  <span :class="{ 'italic text-muted-foreground': m.calculated }">{{ m.name }}</span>
                  <span class="text-muted-foreground shrink-0">{{ m.aggregation }}</span>
                </li>
              </ul>
            </div>

            <div v-if="selected.data.table || selected.data.ref">
              <div class="text-muted-foreground">Table</div>
              <div class="font-mono break-all">{{ selected.data.table || selected.data.ref }}</div>
              <div v-if="selected.data.ref" class="text-muted-foreground mt-1">
                Conformed dimension (shared)
              </div>
            </div>

            <div v-if="selected.data.join">
              <div class="text-muted-foreground">Join</div>
              <div class="font-mono break-all">
                {{ selected.data.join.factColumn }} → {{ selected.data.join.dimColumn }}
              </div>
              <div class="text-muted-foreground">{{ selected.data.join.relationship }}</div>
            </div>

            <div v-if="selected.data.levels?.length">
              <div class="text-muted-foreground mb-1">Levels</div>
              <ul class="space-y-1">
                <li v-for="l in selected.data.levels" :key="l.name" class="flex justify-between gap-2">
                  <span>{{ l.name }}</span>
                  <span class="text-muted-foreground font-mono">{{ l.column }}</span>
                </li>
              </ul>
            </div>
          </template>
          <p v-else class="text-muted-foreground">
            Click a table on the canvas to inspect its measures, levels and joins.
          </p>
        </div>
      </Card>
    </div>
  </div>
</template>
