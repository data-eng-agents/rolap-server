<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { invoke } from '@/lib/tauri'
import { useToast } from '@/composables/useToast'
import Card from '@/components/ui/card.vue'
import Button from '@/components/ui/button.vue'

/**
 * What the *server* has loaded, as opposed to what this machine has on disk.
 *
 * `SchemaPicker` lists schema files found locally (`list_schema_files`); this asks
 * the running server what it actually loaded and which cubes came out of it. Those
 * are different questions and they disagree more often than you would hope — a
 * schema edited on disk but not reloaded still shows the old cube list, which is
 * exactly the kind of thing that wastes an afternoon.
 *
 * This panel rendered `{{ s }}` for each entry, where `s` is the object
 * `{path, cubes, cube_count}` — so it printed `[object Object]`. It was never
 * mounted, which is the only reason that survived.
 */
interface LoadedSchema {
  path: string
  cubes: string[]
  cube_count: number
}

const schemas = ref<LoadedSchema[]>([])
const loading = ref(false)
const error = ref('')

const toast = useToast()

async function refresh() {
  loading.value = true
  error.value = ''
  try {
    const result = await invoke<{ schemas?: LoadedSchema[] }>('list_schemas')
    schemas.value = result?.schemas ?? []
  } catch (e: any) {
    // `String(e)` on a Tauri rejection gives "[object Object]", so the panel
    // showed that instead of the reason the server could not be reached.
    const message = String(e?.message ?? e)
    error.value = message
    toast.error(`Could not read the loaded schema: ${message}`)
  } finally {
    loading.value = false
  }
}

onMounted(refresh)

defineExpose({ refresh })
</script>

<template>
  <Card class="p-3">
    <div class="mb-2 flex items-center justify-between">
      <h2 class="text-sm font-semibold uppercase tracking-wide text-muted-foreground">
        Loaded on server
      </h2>
      <Button variant="ghost" size="sm" :disabled="loading" @click="refresh">
        {{ loading ? 'Loading…' : 'Refresh' }}
      </Button>
    </div>

    <p v-if="error" class="text-sm text-destructive">{{ error }}</p>

    <ul v-else class="space-y-1 text-sm">
      <li
        v-for="s in schemas"
        :key="s.path"
        class="rounded border px-2 py-1"
      >
        <p class="truncate font-medium" :title="s.path">{{ s.path }}</p>
        <p class="text-xs text-muted-foreground">
          {{ s.cube_count }} cube{{ s.cube_count === 1 ? '' : 's' }}
          <template v-if="s.cubes?.length">
            · {{ s.cubes.join(', ') }}
          </template>
        </p>
      </li>
      <li v-if="!loading && schemas.length === 0" class="text-muted-foreground">
        No schema loaded on the server.
      </li>
    </ul>
  </Card>
</template>