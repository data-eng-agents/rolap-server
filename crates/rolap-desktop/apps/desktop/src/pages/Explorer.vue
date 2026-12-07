<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { Table2, Terminal, Wand2 } from '@lucide/vue'
import { useSchemaStore } from '@/stores/schema'
import { useQueryTabsStore } from '@/stores/queryTabs'
import { useToast } from '@/composables/useToast'
import DataExplorer from '@/components/DataExplorer.vue'
import Button from '@/components/ui/button.vue'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import type { ExplorerNode } from '@/lib/explorer'

const router = useRouter()
const store = useSchemaStore()
const queryTabs = useQueryTabsStore()
const toast = useToast()
const { setBreadcrumbs } = useBreadcrumbs()

const treeNodes = ref<ExplorerNode[]>([])

onMounted(async () => {
  setBreadcrumbs([{ label: 'Data Explorer', to: '/explorer' }])
  try {
    await store.loadFiles()
  } catch {
    return
  }
  if (!store.activePath && store.files.length > 0) {
    try {
      await store.selectFile(store.files[0].path)
    } catch {
      toast.error('Could not open the first schema file')
    }
  }
})

const onChange = (nodes: ExplorerNode[]) => {
  treeNodes.value = nodes
}

interface CheckedSummary {
  cubeName: string | null
  measures: string[]
  levels: Array<{ dimension: string; hierarchy: string; level: string }>
}

const checkedSummary = computed<CheckedSummary>(() => {
  let cubeName: string | null = null
  const measures: string[] = []
  const levels: Array<{ dimension: string; hierarchy: string; level: string }> = []

  const walk = (
    nodes: ExplorerNode[],
    ctx: { cube?: string; dimension?: string; hierarchy?: string },
  ) => {
    for (const node of nodes) {
      if (node.kind === 'cube') {
        if (!cubeName) cubeName = node.label
        walk(node.children ?? [], { cube: node.label })
      } else if (node.kind === 'dimension') {
        walk(node.children ?? [], { ...ctx, dimension: node.label })
      } else if (node.kind === 'hierarchy') {
        walk(node.children ?? [], { ...ctx, hierarchy: node.label })
      } else if (node.kind === 'measure' && node.checked) {
        measures.push(node.label)
      } else if (node.kind === 'level' && node.checked && ctx.dimension) {
        levels.push({
          dimension: ctx.dimension,
          hierarchy: ctx.hierarchy ?? ctx.dimension,
          level: node.label,
        })
      } else if (node.children?.length) {
        walk(node.children, ctx)
      }
    }
  }

  walk(treeNodes.value, {})
  return { cubeName, measures, levels }
})

const checkedCount = computed(
  () => checkedSummary.value.measures.length + checkedSummary.value.levels.length,
)

const openInPivot = () => {
  const cube = checkedSummary.value.cubeName
  void router.push({
    path: '/query',
    query: { mode: 'pivot', ...(cube ? { cube } : {}) },
  })
}

const openSelectionInQueryConsole = () => {
  const { cubeName, measures, levels } = checkedSummary.value
  const cube = cubeName || 'Sales'
  const colSet =
    measures.length > 0
      ? measures.map((m) => `[Measures].[${m}]`).join(', ')
      : '[Measures].[Sales]'
  const rowRefs = levels.map((l) =>
    l.hierarchy && l.hierarchy.toLowerCase() !== l.dimension.toLowerCase()
      ? `{[${l.dimension}].[${l.hierarchy}].[${l.level}].Members}`
      : `{[${l.dimension}].[${l.level}].Members}`,
  )
  const mdx =
    rowRefs.length === 0
      ? `SELECT\n  {${colSet}} ON COLUMNS\nFROM [${cube}]`
      : rowRefs.length === 1
        ? `SELECT\n  {${colSet}} ON COLUMNS,\n  ${rowRefs[0]} ON ROWS\nFROM [${cube}]`
        : `SELECT\n  {${colSet}} ON COLUMNS,\n  CROSSJOIN(${rowRefs.join(', ')}) ON ROWS\nFROM [${cube}]`

  queryTabs.createTab(mdx, `${cube} · Selection`)
  toast.success('Opened MDX query from checked fields')
  void router.push('/query')
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h1 class="text-lg font-semibold tracking-tight">Data Explorer</h1>
        <p class="text-sm text-muted-foreground">
          cubes · dimensions · hierarchies · levels · measures
        </p>
      </div>
      <div v-if="store.activePath" class="flex flex-wrap items-center gap-2">
        <Button
          variant="outline"
          size="sm"
          class="h-8 gap-1.5 whitespace-nowrap text-xs"
          @click="openInPivot"
        >
          <Table2 class="h-3.5 w-3.5" />
          Open in Pivot Builder
        </Button>
        <Button
          size="sm"
          class="h-8 gap-1.5 whitespace-nowrap text-xs"
          :disabled="checkedCount === 0"
          @click="openSelectionInQueryConsole"
        >
          <Terminal class="h-3.5 w-3.5" />
          Build MDX{{ checkedCount > 0 ? ` (${checkedCount})` : '' }}
        </Button>
      </div>
    </div>

    <DataExplorer
      v-if="store.activePath"
      @change="onChange"
    />
    <div v-else class="flex flex-col items-center justify-center gap-3 rounded-lg border bg-surface p-8 text-center">
      <p class="text-xs text-muted-foreground">
        No schema file loaded. Open one in Schema Studio.
      </p>
      <div class="flex flex-wrap items-center justify-center gap-2">
        <Button size="sm" class="gap-1.5 whitespace-nowrap text-xs" @click="router.push('/cubes/new')">
          <Wand2 class="h-3.5 w-3.5" />
          Create Cube Wizard
        </Button>
        <Button variant="outline" size="sm" class="whitespace-nowrap text-xs" @click="router.push('/schema')">
          Open Schema Studio
        </Button>
      </div>
    </div>
  </div>
</template>
