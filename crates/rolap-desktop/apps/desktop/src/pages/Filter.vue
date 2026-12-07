<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { Terminal } from '@lucide/vue'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import { useSchemaStore } from '@/stores/schema'
import { useQueryTabsStore } from '@/stores/queryTabs'
import { useToast } from '@/composables/useToast'
import { invoke } from '@/lib/tauri'
import { opLabel, opRequiresValue, type Filter, type FilterKind } from '@/lib/filter'
import FilterBuilder from '@/components/FilterBuilder.vue'
import Button from '@/components/ui/button.vue'

const router = useRouter()
const schemaStore = useSchemaStore()
const queryTabs = useQueryTabsStore()
const toast = useToast()
const { setBreadcrumbs } = useBreadcrumbs()

setBreadcrumbs([{ label: 'Filters', to: '/filter' }])

const DEFAULT_COLUMNS: Array<{ name: string; kind: FilterKind }> = [
  { name: 'Brand', kind: 'text' },
  { name: 'Category', kind: 'text' },
  { name: 'Unit Sales', kind: 'numeric' },
  { name: 'Store Sales', kind: 'numeric' },
  { name: 'Date', kind: 'temporal' },
  { name: 'Is Active', kind: 'boolean' },
]

const loadedCube = ref<{
  name: string
  measures: string[]
  firstDimRef?: string
} | null>(null)
const schemaColumns = ref<Array<{ name: string; kind: FilterKind }>>([])
const appliedFilters = ref<Filter[]>([])

const columns = computed(() =>
  schemaColumns.value.length > 0 ? schemaColumns.value : DEFAULT_COLUMNS,
)

onMounted(async () => {
  try {
    if (schemaStore.files.length === 0) {
      await schemaStore.loadFiles()
    }
    if (!schemaStore.activePath && schemaStore.files.length > 0) {
      await schemaStore.selectFile(schemaStore.files[0].path)
    }
    if (!schemaStore.activePath) return
    const graph = await invoke<{
      cubes?: Array<{
        name: string
        measures?: Array<{ name: string }>
        dimensions?: Array<{
          name: string
          is_calendar?: boolean
          hierarchies?: Array<{ name: string; levels?: Array<{ name: string }> }>
        }>
      }>
    }>('get_cube_graph', { path: schemaStore.activePath })
    const cube = graph.cubes?.[0]
    if (!cube) return

    const cols: Array<{ name: string; kind: FilterKind }> = []
    let firstDimRef: string | undefined
    for (const dim of cube.dimensions ?? []) {
      const kind: FilterKind = dim.is_calendar || /date|time|year|month|day/i.test(dim.name)
        ? 'temporal'
        : 'text'
      for (const hier of dim.hierarchies ?? []) {
        for (const lvl of hier.levels ?? []) {
          const refLabel = `${dim.name}.${lvl.name}`
          if (!firstDimRef) {
            firstDimRef =
              hier.name && hier.name.toLowerCase() !== dim.name.toLowerCase()
                ? `[${dim.name}].[${hier.name}].[${lvl.name}]`
                : `[${dim.name}].[${lvl.name}]`
          }
          cols.push({ name: refLabel, kind })
        }
      }
    }
    const measureNames: string[] = []
    for (const m of cube.measures ?? []) {
      measureNames.push(m.name)
      cols.push({ name: `Measures.${m.name}`, kind: 'numeric' })
    }
    if (cols.length > 0) {
      schemaColumns.value = cols
      loadedCube.value = { name: cube.name, measures: measureNames, firstDimRef }
    }
  } catch {
    // Offline or no active schema: keep default sample columns cleanly.
  }
})

const onChange = (filters: Filter[]) => {
  appliedFilters.value = filters
}

const openFilteredQueryInConsole = () => {
  const cube = loadedCube.value?.name || 'Sales'
  const measure = loadedCube.value?.measures[0] || 'Unit Sales'
  const dimAxis = loadedCube.value?.firstDimRef
    ? `,\n  {${loadedCube.value.firstDimRef}.Members} ON ROWS`
    : ''
  const comments = appliedFilters.value
    .map((f) => `-- Filter: ${f.column} ${opLabel(f.op)}${opRequiresValue(f.op) ? ` ${f.value}` : ''}`)
    .join('\n')

  const mdx = `${comments}\nSELECT\n  {[Measures].[${measure}]} ON COLUMNS${dimAxis}\nFROM [${cube}]`
  queryTabs.createTab(mdx, `${cube} · Filtered`)
  toast.success('Opened filtered MDX starter in Query Console')
  void router.push('/query')
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h1 class="text-lg font-semibold tracking-tight">Filter Builder</h1>
        <p class="text-sm text-muted-foreground">
          {{ loadedCube ? `Active cube: ${loadedCube.name}` : 'Draft vs applied — Apply emits exactly one request; Cancel restores.' }}
        </p>
      </div>
      <Button
        v-if="appliedFilters.length > 0"
        size="sm"
        class="h-8 gap-1.5 whitespace-nowrap text-xs"
        @click="openFilteredQueryInConsole"
      >
        <Terminal class="h-3.5 w-3.5" />
        Open in Query Console ({{ appliedFilters.length }})
      </Button>
    </div>

    <FilterBuilder :columns="columns" @change="onChange" />
  </div>
</template>
