<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import SemanticLayerTree from '@/components/SemanticLayerTree.vue'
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
  'open-pivot': [payload: { cubeName: string }]
  'cubes-loaded': [cubes: CubeMeta[]]
}>()

const schemaStore = useSchemaStore()

const cubes = ref<CubeMeta[]>([])
const loading = ref(false)
const errorMsg = ref<string | null>(null)
const unavailableReason = ref<string | null>(null)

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
    class="flex h-full w-64 flex-shrink-0 flex-col border-r border-border bg-sidebar"
    aria-label="Cube Explorer"
  >
    <SemanticLayerTree
      mode="explorer"
      title="Cube Explorer"
      :cubes="cubes"
      :loading="loading"
      :error-msg="errorMsg"
      :unavailable-reason="unavailableReason"
      @insert="emit('insert', $event)"
      @new-query="emit('new-query', $event)"
      @open-pivot="emit('open-pivot', $event)"
      @open-wizard="router.push({ path: '/schema', query: { wizard: '1' } })"
      @refresh="loadCubes"
    />
  </section>
</template>
