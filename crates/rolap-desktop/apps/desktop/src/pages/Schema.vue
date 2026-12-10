<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import {
  FileText, Save, RefreshCw, CheckCircle, History, Plus, Search,
  AlertTriangle, XCircle, Upload, Copy, Box, SquareDimensions, GitBranch, Database, Wand2, FolderTree, Network, Loader2,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import Dialog from '@/components/ui/dialog.vue'
import ScrollArea from '@/components/ui/scroll-area.vue'
import { useToast } from '@/composables/useToast'
import { invoke } from '@/lib/tauri'
import Editor from '@/components/QueryEditor.vue'
import SchemaPicker from '@/components/SchemaPicker.vue'
import SchemaPanel from '@/components/SchemaPanel.vue'
import CubeWizard from '@/components/CubeWizard.vue'
import SemanticLayerTree from '@/components/SemanticLayerTree.vue'
import VisualCubeDesigner from '@/components/VisualCubeDesigner.vue'
import type { CubeMeta } from '@/lib/mdxLanguage'
import {
  deleteDimensionFromYaml,
  deleteLevelFromYaml,
  deleteMeasureFromYaml,
  findSemanticNodeLine,
  parseCubeYamlToMeta,
  updateCubeMetadataInYaml,
  upsertDimensionInYaml,
  upsertLevelInYaml,
  upsertMeasureInYaml,
  type SemanticCubeInput,
  type SemanticDimensionInput,
  type SemanticLevelInput,
  type SemanticLineTarget,
  type SemanticMeasureInput,
} from '@/lib/semanticManager'
import { useSchemaStore, type ValidationCheck } from '@/stores/schema'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'

const route = useRoute()
const router = useRouter()
const store = useSchemaStore()
const toast = useToast()
const { setBreadcrumbs } = useBreadcrumbs()

const leftTab = ref<'files' | 'tree'>('files')
const workspaceMode = ref<'yaml' | 'split' | 'visual'>('yaml')
const syncingLive = ref(false)
const wizardOpen = ref(false)
const newFileDialogOpen = ref(false)
const newFilePath = ref('schemas/examples/new_cube.yaml')
const newCubeName = ref('NewCube')
const creatingFile = ref(false)

const search = ref('')
const searchInput = ref<InstanceType<typeof Input> | null>(null)
const editorRef = ref<InstanceType<typeof Editor> | null>(null)
const editorContent = ref('')
const showArchive = ref(false)
const confirmDiscard = ref(false)
const pendingPath = ref<string | null>(null)

/**
 * "Current schema" summary. Reuses get_cube_graph (the same command the XMLA
 * Cube Graph tab uses) so this panel and the graph can never disagree about
 * what is loaded. Notes come back for things that could not be resolved
 * (e.g. a ref dimension whose owning schema is not loaded), which we surface
 * rather than silently dropping.
 */
/**
 * The wire shape `get_cube_graph` actually returns: snake_case keys, with each
 * cube's dimensions nested inside it and joins hanging off the dimension.
 *
 * This used to be declared camelCase (`factTable`) with top-level
 * `dimensions`/`edges`, which the command never sends - so the summary showed
 * no fact table and "0 dimension(s) / 0 join(s)" against a healthy server,
 * while the e2e suite passed against a mock that matched the wrong interface.
 */
interface ModelCube {
  name?: string
  description?: string | null
  datasource?: string
  fact_table?: string
  grain?: string
  source_file?: string
  measures?: Array<{ name?: string }>
  dimensions?: ModelDim[]
}
interface ModelDim {
  name?: string
  table?: string | null
  ref?: string | null
  join?: { fact_column?: string; dim_column?: string; relationship?: string } | null
}

const modelLoading = ref(false)
const modelNote = ref<string | null>(null)
const modelCubes = ref<ModelCube[]>([])
const modelDims = ref<ModelDim[]>([])
const modelJoins = ref<number>(0)

const loadModel = async (path: string | null | undefined) => {
  if (!path) {
    modelCubes.value = []
    modelDims.value = []
    modelJoins.value = 0
    modelNote.value = null
    return
  }
  modelLoading.value = true
  try {
    const graph = await invoke<{
      cubes?: ModelCube[]
      dimensions?: ModelDim[]
      edges?: unknown[]
      notes?: Array<{ message: string }>
    }>('get_cube_graph', { path })
    const cubes = graph.cubes ?? []
    modelCubes.value = cubes
    // Dimensions and joins live inside each cube. The old top-level
    // `dimensions`/`edges` were never sent, so these counters read 0 no matter
    // what was loaded.
    const cubeDims = cubes.flatMap((cube) => cube.dimensions ?? [])
    modelDims.value = [...cubeDims, ...(graph.dimensions ?? [])]
    modelJoins.value =
      cubeDims.filter((dim) => dim.join).length + (graph.edges ?? []).length
    const notes = (graph.notes ?? []).map((n) => n.message).filter(Boolean)
    modelNote.value = notes.length ? notes.join(' · ') : null
  } catch (e: any) {
    modelCubes.value = []
    modelDims.value = []
    modelJoins.value = 0
    modelNote.value = String(e?.message ?? e)
  } finally {
    modelLoading.value = false
  }
}

watch(() => store.activePath, loadModel, { immediate: true })

const filteredFiles = computed(() =>
  store.files.filter((f) => f.name.toLowerCase().includes(search.value.toLowerCase())),
)

const activeFile = computed(() => store.activeFile())

/**
 * Live semantic cubes driving the `Semantic Tree` view: parses active YAML
 * buffer directly so unsaved tree edits reflect instantaneously, falling back
 * to server `get_cube_graph` metadata for XML or multi-cube definitions.
 */
const treeCubes = computed<CubeMeta[]>(() => {
  if (activeFile.value?.kind === 'yaml' && editorContent.value.trim()) {
    const parsed = parseCubeYamlToMeta(editorContent.value, activeFile.value.path)
    if (parsed.length > 0) return parsed
  }
  return modelCubes.value.map((c) => ({
    name: c.name || 'Cube',
    description: c.description ?? null,
    datasource: c.datasource ?? null,
    fact_table: c.fact_table ?? null,
    grain: c.grain ?? null,
    source_file: c.source_file ?? null,
    measures: (c.measures as CubeMeta['measures']) ?? [],
    dimensions: (c.dimensions as CubeMeta['dimensions']) ?? [],
  }))
})

const validationIcon = (check: ValidationCheck) => {
  if (check.passed && check.errors.length === 0) return CheckCircle
  if (check.errors.some((e) => e.severity === 'error')) return XCircle
  return AlertTriangle
}

const validationColor = (check: ValidationCheck) => {
  if (check.passed && check.errors.length === 0) return 'text-success'
  if (check.errors.some((e) => e.severity === 'error')) return 'text-destructive'
  return 'text-warning'
}

const onEditorChange = (value: string) => {
  editorContent.value = value
  store.updateContent(value)
}

const selectFile = async (path: string) => {
  if (activeFile.value?.dirty && path !== store.activePath) {
    pendingPath.value = path
    confirmDiscard.value = true
    return
  }
  await store.selectFile(path)
  editorContent.value = activeFile.value?.content ?? ''
}

const confirmDiscardAndSwitch = async () => {
  confirmDiscard.value = false
  if (pendingPath.value) {
    await store.selectFile(pendingPath.value)
    editorContent.value = activeFile.value?.content ?? ''
    pendingPath.value = null
  }
}

const cancelDiscard = () => {
  confirmDiscard.value = false
  pendingPath.value = null
}

const doSave = async () => {
  if (!activeFile.value) return
  try {
    const result = await store.save()
    if (result?.noop) {
      toast.info('No changes to save')
    } else {
      toast.success('Saved and archived')
    }
  } catch (e: any) {
    const msg = String(e?.message ?? e)
    if (msg.includes('409')) {
      toast.error('File changed on disk — reload, diff, or overwrite')
    } else {
      toast.error(msg)
    }
  }
}

const doValidate = async () => {
    if (!activeFile.value) return
    try {
      await store.validate()
    } catch (e: any) {
      // `store.validate` has no catch of its own, so a failed command - an
      // unreadable file, a rejected command - propagated out of here and the
      // click did nothing at all. The log had the reason; the screen did not.
      toast.error(`Validation could not run: ${String(e?.message ?? e)}`)
      return
    }
    if (store.validation?.ok) {
      toast.success('Validation passed')
    } else {
      toast.error('Validation failed - see panel')
    }
  }

const doReload = async () => {
  if (!activeFile.value) return
  if (activeFile.value.dirty) {
    pendingPath.value = store.activePath
    confirmDiscard.value = true
    return
  }
  await store.selectFile(store.activePath!)
  editorContent.value = activeFile.value?.content ?? ''
  toast.info('Reloaded from disk')
}

const doDeploy = async () => {
  if (!activeFile.value) return
  try {
    if (activeFile.value.dirty) {
      await doSave()
    }
    const res = await invoke<{ reloaded?: boolean; error?: string }>('reload_schema')
    // `reloaded: false` means the server could not parse the new model and kept
    // the previous one. The request succeeded, so nothing was thrown - and this
    // button used to report "Deployed to server" regardless, which is the one
    // message a data engineer would most believe and most be wrong about.
    if (res?.reloaded === false) {
      toast.error(res.error || 'Reload rejected; the server kept the previous schema')
      return
    }
    toast.success('Deployed to server')
  } catch (e: any) {
    toast.error(String(e?.message ?? e))
  }
}

const doSyncLive = async () => {
  if (!activeFile.value || activeFile.value.kind !== 'yaml' || !editorContent.value.trim()) return
  syncingLive.value = true
  try {
    await invoke('sync_live_catalog', {
      name: treeCubes.value[0]?.name || null,
      yaml: editorContent.value,
      schema_path: activeFile.value.path,
    })
    toast.success(`Synced '${treeCubes.value[0]?.name || activeFile.value.name}' live to server`)
  } catch (e: any) {
    toast.error(String(e?.message ?? e))
  } finally {
    syncingLive.value = false
  }
}

const doNewFile = () => {
  newFilePath.value = 'schemas/examples/new_cube.yaml'
  newCubeName.value = 'NewCube'
  newFileDialogOpen.value = true
}

const confirmCreateNewFile = async () => {
  const name = newFilePath.value.trim()
  const cube = newCubeName.value.trim() || 'NewCube'
  if (!name) {
    toast.error('Schema file path is required')
    return
  }
  const content = `cube:\n  name: ${cube}\n  datasource: clickhouse_prod\n  fact_table: schema.fact_table\n  grain: "one row per ..."\n  measures: []\n  dimensions: []\n  roles: []\n`
  creatingFile.value = true
  try {
    await store.createFile(name, content)
    editorContent.value = content
    newFileDialogOpen.value = false
    toast.success('Created')
  } catch (e: any) {
    toast.error(String(e?.message ?? e))
  } finally {
    creatingFile.value = false
  }
}

const onWizardCreated = async (payload: {
  path: string
  cubeName: string
  deployed: boolean
  content: string
}) => {
  editorContent.value = activeFile.value?.content || payload.content
  await loadModel(store.activePath ?? payload.path)
  toast.success(
    payload.deployed
      ? `Cube '${payload.cubeName}' created and deployed`
      : `Cube '${payload.cubeName}' created at ${payload.path}`,
  )
}

const doRestore = async (archivePath: string) => {
  try {
    await store.restore(archivePath)
    editorContent.value = activeFile.value?.content ?? ''
    toast.success('Restored')
  } catch (e: any) {
    toast.error(String(e?.message ?? e))
  }
}

const copyContent = async () => {
  if (!editorContent.value) return
  await navigator.clipboard.writeText(editorContent.value)
  toast.success('Copied')
}

const goToError = (line: number, col: number) => {
  editorRef.value?.revealLine(line, col)
}

const applyYamlMutation = (
  result: { yaml: string; error?: string },
  successMessage: string,
) => {
  if (result.error) {
    toast.error(result.error)
    return
  }
  if (!activeFile.value || activeFile.value.kind !== 'yaml') {
    toast.error('Semantic tree editing requires an active YAML schema file')
    return
  }
  onEditorChange(result.yaml)
  toast.success(successMessage)
}

const onRevealSemanticNode = (target: SemanticLineTarget) => {
  if (!editorContent.value) return
  if (workspaceMode.value === 'visual') workspaceMode.value = 'split'
  const line = findSemanticNodeLine(editorContent.value, target)
  editorRef.value?.revealLine(line, 1)
}

const onSaveSemanticCube = (payload: { input: SemanticCubeInput }) => {
  applyYamlMutation(
    updateCubeMetadataInYaml(editorContent.value, payload.input),
    `Updated cube '${payload.input.name}'`,
  )
}

const onSaveSemanticMeasure = (payload: {
  cubeName: string
  originalName?: string
  input: SemanticMeasureInput
}) => {
  applyYamlMutation(
    upsertMeasureInYaml(editorContent.value, payload.input, payload.originalName),
    payload.originalName
      ? `Updated measure '${payload.input.name}'`
      : `Added measure '${payload.input.name}'`,
  )
}

const onDeleteSemanticMeasure = (payload: { cubeName: string; name: string }) => {
  applyYamlMutation(
    deleteMeasureFromYaml(editorContent.value, payload.name),
    `Removed measure '${payload.name}'`,
  )
}

const onSaveSemanticDimension = (payload: {
  cubeName: string
  originalName?: string
  input: SemanticDimensionInput
}) => {
  applyYamlMutation(
    upsertDimensionInYaml(editorContent.value, payload.input, payload.originalName),
    payload.originalName
      ? `Updated dimension '${payload.input.name}'`
      : `Added dimension '${payload.input.name}'`,
  )
}

const onDeleteSemanticDimension = (payload: { cubeName: string; name: string }) => {
  applyYamlMutation(
    deleteDimensionFromYaml(editorContent.value, payload.name),
    `Removed dimension '${payload.name}'`,
  )
}

const onSaveSemanticLevel = (payload: {
  cubeName: string
  dimensionName: string
  hierarchyName?: string
  originalName?: string
  input: SemanticLevelInput
}) => {
  applyYamlMutation(
    upsertLevelInYaml(
      editorContent.value,
      payload.dimensionName,
      payload.input,
      payload.originalName,
      payload.hierarchyName,
    ),
    payload.originalName
      ? `Updated level '${payload.input.name}'`
      : `Added level '${payload.input.name}'`,
  )
}

const onDeleteSemanticLevel = (payload: {
  cubeName: string
  dimensionName: string
  hierarchyName?: string
  name: string
}) => {
  applyYamlMutation(
    deleteLevelFromYaml(
      editorContent.value,
      payload.dimensionName,
      payload.name,
      payload.hierarchyName,
    ),
    `Removed level '${payload.name}'`,
  )
}

const onKeydown = (e: KeyboardEvent) => {
  if ((e.ctrlKey || e.metaKey) && e.key === 's') {
    e.preventDefault()
    doSave()
  } else if ((e.ctrlKey || e.metaKey) && e.key === 'p') {
    e.preventDefault()
    searchInput.value?.$el?.querySelector('input')?.focus()
  } else if (e.key === 'F5') {
    e.preventDefault()
    doValidate()
  }
}

onMounted(async () => {
  window.addEventListener('keydown', onKeydown)
  try {
    await store.loadFiles()
  } catch {
    // Missing desktop IPC or unreadable schemas dir leaves the file list empty.
  }

  // Preload the current schema instead of making the user pick one. Without
  // this the page opens empty ("Select a schema file on the left") and the
  // Current schema strip has nothing to show, which reads as a broken page
  // rather than an empty one. Keeps whatever was already active (the store
  // survives navigation), so this only fires on a cold visit.
  if (!store.activePath && store.files.length > 0) {
    try {
      await store.selectFile(store.files[0].path)
    } catch {
      // An unreadable first file should not block the rest of the list.
      toast.error('Could not open the first schema file')
    }
  }

  editorContent.value = activeFile.value?.content ?? ''

  // Name the open schema in the trail. Without this, arriving via the sidebar
  // gave no indication of which registered schema was active - the page just
  // showed a file in a list.
  syncBreadcrumbs()

  if (route.query.wizard === '1') {
    wizardOpen.value = true
  }
})

/**
 * Publish the trail for this page.
 *
 * The file name is the last crumb and is rendered as a picker (see the `crumb`
 * slot below), so the trail answers "which schema am I in" and offers the switch
 * in the same place. `activeFile()` is read through the store so the trail
 * follows the file rather than duplicating the lookup.
 */
function syncBreadcrumbs() {
  setBreadcrumbs([
    { label: 'Schema Studio', to: '/schema' },
    {
      label: activeFile.value?.name ?? 'No schema selected',
      title: store.activePath ?? undefined,
      // The active schema is both the last crumb and the control for changing
      // it, so the trail answers "which schema am I in" and offers the switch in
      // the same place.
      as: SchemaPicker,
      props: {
        files: store.files,
        activePath: store.activePath,
        dirty: activeFile.value?.dirty ?? false,
        onSelect: selectFile,
      },
    },
  ])
}

watch(
  () => [store.activePath, activeFile.value?.dirty] as const,
  () => syncBreadcrumbs(),
)

onUnmounted(() => {
  window.removeEventListener('keydown', onKeydown)
})
</script>

<template>
  <div class="space-y-4">
    <!--
      What the running server actually loaded, next to the controls for the file on
      disk. Editing a schema does not reload it, so without this the page can show
      a cube the server has never heard of and you find out from a query instead.
    -->
    <SchemaPanel />
    <div class="flex items-center justify-between">
      <div>
        <h1 class="text-lg font-semibold tracking-tight">Schema Studio</h1>
        <p class="text-sm text-muted-foreground">Model · Validate · Archive · Deploy</p>
      </div>
      <div class="flex items-center gap-2">
        <Button
          @click="wizardOpen = true"
          data-testid="open-cube-wizard"
          variant="outline"
          size="sm"
          class="whitespace-nowrap shrink-0"
        >
          <Wand2 class="mr-1 h-3.5 w-3.5" /> Cube Wizard
        </Button>
        <Button @click="doNewFile" size="sm">
          <Plus class="mr-1 h-3.5 w-3.5" /> New
        </Button>
        <Button @click="doSave" :disabled="!activeFile?.dirty || store.saving" size="sm">
          <Save class="mr-1 h-3.5 w-3.5" /> Save
        </Button>
        <Button @click="doValidate" :disabled="store.validating" variant="outline" size="sm">
          <CheckCircle class="mr-1 h-3.5 w-3.5" /> Validate
        </Button>
        <Button @click="doReload" variant="outline" size="sm">
          <RefreshCw class="mr-1 h-3.5 w-3.5" /> Reload
        </Button>
        <Button @click="doDeploy" variant="outline" size="sm">
          <Upload class="mr-1 h-3.5 w-3.5" /> Deploy
        </Button>
        <Button
          v-if="activeFile?.kind === 'yaml'"
          @click="doSyncLive"
          :disabled="syncingLive"
          variant="outline"
          size="sm"
          data-testid="schema-sync-live"
        >
          <Loader2 v-if="syncingLive" class="mr-1 h-3.5 w-3.5 animate-spin" />
          <Network v-else class="mr-1 h-3.5 w-3.5 text-primary" />
          Sync Live
        </Button>
        <Button @click="showArchive = !showArchive; showArchive && store.loadArchive()" variant="ghost" size="sm">
          <History class="mr-1 h-3.5 w-3.5" /> History
        </Button>
      </div>
    </div>

    <Card v-if="activeFile" class="p-3" data-testid="current-schema">
      <div class="flex items-start gap-4 flex-wrap">
        <div class="min-w-0">
          <div class="text-xs text-muted-foreground">Current schema</div>
          <div class="text-sm font-medium truncate flex items-center gap-2">
            <FileText class="h-3.5 w-3.5 flex-shrink-0" />
            {{ activeFile.name }}
            <span v-if="activeFile.dirty" class="text-xs text-warning">(unsaved)</span>
          </div>
          <div class="text-xs text-muted-foreground font-mono truncate">{{ activeFile.path }}</div>
        </div>

        <div class="flex items-center gap-4 flex-wrap text-xs ml-auto">
          <span class="flex items-center gap-1.5">
            <Box class="h-3.5 w-3.5 text-muted-foreground" />
            <span class="font-medium">{{ modelCubes.length }}</span> cube(s)
          </span>
          <span class="flex items-center gap-1.5">
            <SquareDimensions class="h-3.5 w-3.5 text-muted-foreground" />
            <span class="font-medium">{{ modelDims.length }}</span> dimension(s)
          </span>
          <span class="flex items-center gap-1.5">
            <GitBranch class="h-3.5 w-3.5 text-muted-foreground" />
            <span class="font-medium">{{ modelJoins }}</span> join(s)
          </span>
          <span v-if="modelLoading" class="text-muted-foreground">loading…</span>
          <button
            type="button"
            data-testid="toggle-schema-semantic-tree"
            @click="leftTab = leftTab === 'tree' ? 'files' : 'tree'"
            class="inline-flex items-center gap-1 rounded border border-border bg-background px-2 py-1 text-xs font-medium text-foreground hover:bg-accent"
          >
            <FolderTree class="h-3.5 w-3.5 text-primary" />
            {{ leftTab === 'tree' ? 'Show Files' : 'Semantic Tree' }}
          </button>
        </div>
      </div>

      <div v-if="modelCubes.length || modelNote" class="mt-3 pt-3 border-t space-y-1.5">
        <div v-for="c in modelCubes" :key="c.name" class="flex items-start gap-2 text-xs">
          <Box class="h-3.5 w-3.5 mt-0.5 text-muted-foreground flex-shrink-0" />
          <div class="min-w-0">
            <span class="font-medium">{{ c.name }}</span>
            <span class="text-muted-foreground font-mono ml-1.5">{{ c.fact_table }}</span>
            <span v-if="c.grain" class="text-muted-foreground ml-1.5">grain: {{ c.grain }}</span>
            <span v-if="c.measures?.length" class="text-muted-foreground ml-1.5">
              {{ c.measures.length }} measure(s)
            </span>
          </div>
        </div>
        <p v-if="modelNote" class="text-xs text-warning flex items-start gap-1.5">
          <AlertTriangle class="h-3.5 w-3.5 mt-0.5 flex-shrink-0" />
          <span>{{ modelNote }}</span>
        </p>
      </div>

      <div v-else-if="!modelLoading" class="mt-3 pt-3 border-t text-xs text-muted-foreground flex flex-wrap items-center justify-between gap-2">
        <span class="flex items-center gap-1.5">
          <Database class="h-3.5 w-3.5" />
          No cubes declared in this file yet.
        </span>
        <div class="flex items-center gap-3">
          <button
            type="button"
            class="font-medium text-primary hover:underline whitespace-nowrap shrink-0"
            @click="router.push('/cubes/new')"
          >
            Open Full Cube Wizard
          </button>
          <button
            type="button"
            class="font-medium text-foreground hover:underline whitespace-nowrap shrink-0"
            @click="wizardOpen = true"
          >
            Quick Modal Wizard
          </button>
        </div>
      </div>
    </Card>

    <div class="grid grid-cols-1 lg:grid-cols-4 gap-4">
      <Card class="lg:col-span-1 flex flex-col overflow-hidden">
        <div class="grid grid-cols-2 border-b bg-muted/60 p-1 text-xs">
          <button
            type="button"
            data-testid="schema-left-tab-files"
            @click="leftTab = 'files'"
            class="rounded py-1 font-medium transition-colors"
            :class="leftTab === 'files' ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
          >
            Files ({{ store.files.length }})
          </button>
          <button
            type="button"
            data-testid="schema-left-tab-tree"
            @click="leftTab = 'tree'"
            class="rounded py-1 font-medium transition-colors"
            :class="leftTab === 'tree' ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
          >
            Semantic Tree
          </button>
        </div>

        <template v-if="leftTab === 'files'">
          <div class="p-3 border-b">
            <div class="relative">
              <Search class="absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" />
              <Input ref="searchInput" v-model="search" type="text" class="pl-8 h-8 text-xs" placeholder="Search files" />
            </div>
          </div>
          <ScrollArea class="h-[calc(100vh-320px)]">
            <ul class="space-y-0.5 p-2">
              <li v-for="file in filteredFiles" :key="file.path">
                <button
                  @click="selectFile(file.path)"
                  class="w-full flex items-center gap-2 rounded px-2 py-1.5 text-xs transition-colors hover:bg-accent"
                  :class="{ 'bg-accent text-accent-foreground': store.activePath === file.path }"
                >
                  <FileText class="h-3.5 w-3.5 flex-shrink-0" />
                  <span class="truncate flex-1 text-left">{{ file.name }}</span>
                  <span v-if="file.dirty" class="h-1.5 w-1.5 rounded-full bg-warning flex-shrink-0" />
                </button>
              </li>
            </ul>
            <div v-if="filteredFiles.length === 0" class="p-4 text-center text-xs text-muted-foreground">
              No schema files found.
            </div>
          </ScrollArea>
        </template>

        <div v-else class="h-[calc(100vh-280px)] min-h-[380px] flex flex-col">
          <SemanticLayerTree
            mode="manage"
            title="Model Structure"
            :cubes="treeCubes"
            :loading="modelLoading"
            :show-refresh="false"
            @open-wizard="wizardOpen = true"
            @reveal-node="onRevealSemanticNode"
            @save-cube="onSaveSemanticCube"
            @save-measure="onSaveSemanticMeasure"
            @delete-measure="onDeleteSemanticMeasure"
            @save-dimension="onSaveSemanticDimension"
            @delete-dimension="onDeleteSemanticDimension"
            @save-level="onSaveSemanticLevel"
            @delete-level="onDeleteSemanticLevel"
          />
        </div>
      </Card>

      <Card class="lg:col-span-2 flex flex-col overflow-hidden">
        <div class="p-3 border-b flex flex-wrap items-center justify-between gap-2">
          <div class="flex items-center gap-2 min-w-0">
            <span class="text-sm font-medium truncate">{{ activeFile?.name || 'Select a file' }}</span>
            <span v-if="activeFile?.dirty" class="text-xs text-warning">●</span>
            <span class="text-xs text-muted-foreground">{{ activeFile?.kind }}</span>
          </div>
          <div class="flex items-center gap-2">
            <div
              v-if="activeFile?.kind === 'yaml'"
              class="inline-flex rounded-md border border-border bg-muted p-0.5 text-xs"
            >
              <button
                type="button"
                data-testid="schema-mode-yaml"
                class="rounded px-2 py-0.5 font-medium transition-colors"
                :class="workspaceMode === 'yaml' ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
                @click="workspaceMode = 'yaml'"
              >
                YAML
              </button>
              <button
                type="button"
                data-testid="schema-mode-split"
                class="rounded px-2 py-0.5 font-medium transition-colors"
                :class="workspaceMode === 'split' ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
                @click="workspaceMode = 'split'"
              >
                Split
              </button>
              <button
                type="button"
                data-testid="schema-mode-visual"
                class="rounded px-2 py-0.5 font-medium transition-colors"
                :class="workspaceMode === 'visual' ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
                @click="workspaceMode = 'visual'"
              >
                Visual ER
              </button>
            </div>
            <Button @click="copyContent" variant="ghost" size="icon" class="h-7 w-7" aria-label="Copy schema content">
              <Copy class="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>
        <div class="flex flex-1 flex-col min-h-[460px]">
          <template v-if="activeFile">
            <div
              v-if="activeFile.kind === 'yaml' && (workspaceMode === 'visual' || workspaceMode === 'split')"
              :class="workspaceMode === 'split' ? 'h-[480px] border-b' : 'flex-1 min-h-[520px]'"
            >
              <VisualCubeDesigner
                :yaml="editorContent"
                :cubes="treeCubes"
                :active-path="activeFile.path"
                @update:yaml="onEditorChange"
                @reveal-node="onRevealSemanticNode"
              />
            </div>
            <div
              v-if="activeFile.kind !== 'yaml' || workspaceMode === 'yaml' || workspaceMode === 'split'"
              :class="workspaceMode === 'split' && activeFile.kind === 'yaml' ? 'h-[320px]' : 'flex-1 min-h-[460px]'"
            >
              <Editor
                ref="editorRef"
                :content="editorContent"
                :language="activeFile.kind === 'xml' ? 'xml' : 'yaml'"
                @update:content="onEditorChange"
              />
            </div>
          </template>
          <div v-else class="flex items-center justify-center h-full text-sm text-muted-foreground">
            Select a schema file on the left.
          </div>
        </div>
      </Card>

      <Card class="lg:col-span-1 flex flex-col">
        <div class="p-3 border-b flex items-center justify-between">
          <h3 class="text-sm font-medium">Validation</h3>
          <span v-if="store.validation" class="text-xs" :class="store.validation.ok ? 'text-success' : 'text-destructive'">
            {{ store.validation.ok ? 'Passed' : 'Failed' }}
          </span>
        </div>
        <ScrollArea class="flex-1 max-h-[calc(100vh-280px)]">
          <div v-if="store.validation" class="p-3 space-y-2">
            <div v-for="check in store.validation.checks" :key="check.level" class="flex items-start gap-2">
              <component :is="validationIcon(check)" class="h-4 w-4 mt-0.5 flex-shrink-0" :class="validationColor(check)" />
              <div class="min-w-0 flex-1">
                <div class="text-xs font-medium">
                  {{ check.level }} · {{ check.name }}
                  <span class="text-muted-foreground font-normal">[{{ check.origin }}]</span>
                </div>
                <div v-for="(err, i) in check.errors" :key="i" class="text-xs text-muted-foreground mt-0.5">
                  <button class="text-left hover:underline" @click="goToError(err.line, err.col)">
                    <span v-if="err.severity === 'error'" class="text-destructive">✗</span>
                    <span v-else class="text-warning">⚠</span>
                    Line {{ err.line }}:{{ err.col }} — {{ err.message }}
                  </button>
                </div>
              </div>
            </div>
            <div v-if="store.validation.degraded" class="text-xs text-warning bg-warning/10 dark:bg-warning/20 rounded p-2">
              Server validation unavailable — L1/L2 only. Save allowed with warning.
            </div>
          </div>
          <div v-else class="p-4 text-center text-xs text-muted-foreground">
            Press Validate or Save to check.
          </div>
        </ScrollArea>

        <div v-if="showArchive" class="border-t">
          <div class="p-3 border-b">
            <h3 class="text-sm font-medium">Archive History</h3>
          </div>
          <ScrollArea class="max-h-[200px]">
            <ul class="space-y-0.5 p-2">
              <li v-for="entry in store.archive" :key="entry.bakPath" class="flex items-center gap-2">
                <button
                  @click="doRestore(entry.bakPath)"
                  class="flex-1 text-left rounded px-2 py-1.5 text-xs hover:bg-accent"
                >
                  <div class="font-medium">{{ entry.timestamp }}</div>
                  <div class="text-muted-foreground">{{ entry.diffSummary }} · {{ entry.author }}</div>
                </button>
              </li>
              <li v-if="store.archive.length === 0" class="p-2 text-xs text-muted-foreground">
                No archives yet.
              </li>
            </ul>
          </ScrollArea>
        </div>
      </Card>
    </div>

    <div v-if="confirmDiscard" class="fixed inset-0 z-50 flex items-center justify-center bg-black/50">
      <Card class="w-[400px] p-4 space-y-4">
        <h3 class="text-sm font-medium">Unsaved changes</h3>
        <p class="text-xs text-muted-foreground">
          You have unsaved changes. Discard them and switch?
        </p>
        <div class="flex justify-end gap-2">
          <Button @click="cancelDiscard" variant="outline" size="sm">Cancel</Button>
          <Button @click="confirmDiscardAndSwitch" variant="destructive" size="sm">Discard</Button>
        </div>
      </Card>
    </div>
    <CubeWizard v-model:open="wizardOpen" @created="onWizardCreated" />

    <Dialog v-model:open="newFileDialogOpen" title="Create Schema YAML">
      <form @submit.prevent="confirmCreateNewFile" class="space-y-3 p-4">
        <div class="space-y-1.5">
          <Label for="new-schema-path">Schema file path</Label>
          <Input id="new-schema-path" v-model="newFilePath" placeholder="schemas/examples/new_cube.yaml" />
        </div>
        <div class="space-y-1.5">
          <Label for="new-cube-name">Initial cube name</Label>
          <Input id="new-cube-name" v-model="newCubeName" placeholder="NewCube" />
        </div>
        <div class="flex flex-wrap items-center justify-between gap-2 pt-2">
          <button
            type="button"
            class="text-xs font-medium text-primary hover:underline"
            @click="newFileDialogOpen = false; router.push('/cubes/new')"
          >
            Prefer guided Cube Wizard (no YAML)?
          </button>
          <div class="flex items-center gap-2">
            <Button type="button" variant="outline" size="sm" @click="newFileDialogOpen = false">Cancel</Button>
            <Button type="submit" size="sm" :disabled="creatingFile || !newFilePath.trim()">Create</Button>
          </div>
        </div>
      </form>
    </Dialog>
  </div>
</template>
