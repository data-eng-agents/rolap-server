<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { Server, FileCode, Network, FileText } from '@lucide/vue'
import Select from '@/components/ui/select.vue'
import Button from '@/components/ui/button.vue'
import DiscoverPanel from '@/components/xmla/DiscoverPanel.vue'
import CubeGraphPanel from '@/components/xmla/CubeGraphPanel.vue'
import { useSchemaStore } from '@/stores/schema'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'

type Tab = 'discover' | 'schema' | 'graph'

const store = useSchemaStore()
const tab = ref<Tab>('discover')

// The graph follows whichever schema file is active in the store, so the
// canvas and the Schema Studio editor never disagree about what is loaded.
const activePath = computed(() => store.activePath)

const fileOptions = computed(() =>
  store.files.map((f) => ({ value: f.path, label: f.name })),
)

const tabs: Array<{ id: Tab; label: string; icon: typeof Server }> = [
  { id: 'discover', label: 'Discover', icon: Server },
  { id: 'schema', label: 'Schema', icon: FileCode },
  { id: 'graph', label: 'Cube Graph', icon: Network },
]

/**
 * `XMLA Studio > <section> > <schema file>`.
 *
 * The middle crumb is the section, so the trail shows which of the three views
 * is open - otherwise switching tabs changed the page with no change in the
 * trail to explain it. The schema file is included because Discover and the Cube
 * Graph both act on whichever file is active in the shared store.
 */
const { setBreadcrumbs } = useBreadcrumbs()

function syncBreadcrumbs() {
  const label = tabs.find((t) => t.id === tab.value)?.label ?? 'Discover'
  const file = store.files.find((f) => f.path === store.activePath)
  setBreadcrumbs([
    { label: 'XMLA Studio', to: '/xmla' },
    { label },
    ...(file ? [{ label: file.name, title: file.path }] : []),
  ])
}

watch([tab, () => store.activePath], syncBreadcrumbs, { immediate: true })

const onPickFile = async (path: string) => {
  try {
    await store.selectFile(path)
  } catch {
    // A file that cannot be read should not break the tab shell.
  }
}

onMounted(async () => {
  if (store.files.length === 0) {
    try {
      await store.loadFiles()
    } catch {
      // Workspace may have no schemas/ yet; the tabs still work.
    }
  }
})
</script>

<template>
  <div class="space-y-4">
    <div class="flex items-center justify-between gap-4 flex-wrap">
      <div>
        <h1 class="text-lg font-semibold tracking-tight">XMLA Studio</h1>
        <p class="text-sm text-muted-foreground">Protocol · Schema · Cube model</p>
      </div>
      <div class="flex items-center gap-2">
        <Select
          v-if="fileOptions.length"
          :model-value="activePath ?? undefined"
          :options="fileOptions"
          class="w-[220px]"
          @update:model-value="onPickFile"
        />
      </div>
    </div>

    <div class="flex items-center gap-1 border-b">
      <button
        v-for="t in tabs"
        :key="t.id"
        class="flex items-center gap-2 px-3 py-2 text-sm font-medium border-b-2 -mb-px transition-colors"
        :class="tab === t.id
          ? 'border-primary text-foreground'
          : 'border-transparent text-muted-foreground hover:text-foreground'"
        @click="tab = t.id"
      >
        <component :is="t.icon" class="h-4 w-4" />
        {{ t.label }}
      </button>
    </div>

    <DiscoverPanel v-if="tab === 'discover'" />

    <div v-else-if="tab === 'schema'" class="py-2">
      <div class="rounded-lg border bg-muted/30 p-8 text-center space-y-3">
        <FileText class="h-8 w-8 mx-auto text-muted-foreground" />
        <div>
          <p class="text-sm font-medium">Schema editing lives in Schema Studio</p>
          <p class="text-sm text-muted-foreground mt-1">
            Editing, validation, archiving and deploy are handled there — one place, no duplication.
          </p>
        </div>
        <RouterLink to="/schema">
          <Button variant="outline" size="sm" class="h-8 px-2 text-xs">Open Schema Studio</Button>
        </RouterLink>
      </div>
    </div>

    <CubeGraphPanel v-else :path="activePath" />
  </div>
</template>
