<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { invoke } from '@tauri-apps/api/core'

const schemas = ref<unknown[]>([])
const loading = ref(false)
const error = ref('')

async function refresh() {
  loading.value = true
  error.value = ''
  try {
    const result = await invoke('list_schemas')
    schemas.value = (result as { schemas?: unknown[] })?.schemas ?? []
  } catch (e) {
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

onMounted(refresh)
</script>

<template>
  <div class="space-y-3">
    <div class="flex items-center justify-between">
      <h2 class="text-sm font-semibold uppercase tracking-wide text-muted">Schemas</h2>
      <button
        class="rounded bg-primary px-2 py-1 text-xs text-primary-foreground hover:bg-primary/90"
        :disabled="loading"
        @click="refresh"
      >
        {{ loading ? 'Loading…' : 'Refresh' }}
      </button>
    </div>
    <p v-if="error" class="text-sm text-red-600">{{ error }}</p>
    <ul v-else class="space-y-1 text-sm">
      <li v-for="s in schemas" :key="String(s)" class="rounded border px-2 py-1">
        {{ s }}
      </li>
      <li v-if="schemas.length === 0" class="text-muted">No schemas loaded.</li>
    </ul>
  </div>
</template>


