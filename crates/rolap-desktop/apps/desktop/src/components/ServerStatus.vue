<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { invoke } from '@tauri-apps/api/core'

defineProps<{ connected: boolean }>()

const info = ref<Record<string, unknown> | null>(null)

onMounted(async () => {
  try {
    info.value = await invoke('get_server_info')
  } catch {
    info.value = null
  }
})
</script>

<template>
  <div class="space-y-3">
    <h2 class="text-sm font-semibold uppercase tracking-wide text-muted">Server</h2>
    <dl class="space-y-1 text-sm">
      <div class="flex justify-between">
        <dt class="text-muted">Version</dt>
        <dd>{{ info?.version ?? '—' }}</dd>
      </div>
      <div class="flex justify-between">
        <dt class="text-muted">Backend</dt>
        <dd>{{ info?.backend ?? '—' }}</dd>
      </div>
      <div class="flex justify-between">
        <dt class="text-muted">Uptime</dt>
        <dd>{{ info?.uptime ?? '—' }}</dd>
      </div>
    </dl>
  </div>
</template>


