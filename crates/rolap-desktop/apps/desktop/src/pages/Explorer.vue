<script setup lang="ts">
import { onMounted } from 'vue'
import { useSchemaStore } from '@/stores/schema'
import { useToast } from '@/composables/useToast'
import DataExplorer from '@/components/DataExplorer.vue'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'

const store = useSchemaStore()
const toast = useToast()
const { setBreadcrumbs } = useBreadcrumbs()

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

const onChange = (_nodes: unknown[]) => {
  // Selection changes are reflected in the DataExplorer's tri-state UI.
  // Downstream consumers (e.g. the results grid) read the emitted nodes.
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex items-center justify-between">
      <h1 class="text-lg font-semibold tracking-tight">Data Explorer</h1>
      <p class="text-sm text-muted-foreground">
        cubes · dimensions · hierarchies · levels · measures
      </p>
    </div>

    <DataExplorer
      v-if="store.activePath"
      @change="onChange"
    />
    <div v-else class="p-6 text-center text-xs text-muted-foreground">
      No schema file loaded. Open one in Schema Studio.
    </div>
  </div>
</template>
