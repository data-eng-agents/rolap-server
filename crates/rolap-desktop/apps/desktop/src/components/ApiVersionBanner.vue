<script setup lang="ts">
/**
 * One banner for a server whose contract is older than this app speaks
 * (REMOTE-SERVER-SPEC 6.5), and nothing else.
 *
 * It exists because "the server is too old" used to surface as a failed request
 * on whatever page happened to aim at a missing endpoint. The connect sequence
 * knows this before any page loads, so it is said once, here, with the version
 * numbers the operator needs. Dismissible for the session: the read-only pages
 * keep working, so a banner that cannot be dismissed would be a nag rather than
 * an instruction.
 */
import { computed, onMounted, ref } from 'vue'
import { useServerStatusStore } from '@/stores/serverStatus'
import { X } from '@lucide/vue'

const serverStatus = useServerStatusStore()
const dismissed = ref(false)

onMounted(() => {
  void serverStatus.ensure()
})

const fault = computed(() =>
  serverStatus.status?.state === 'degraded' ? serverStatus.status.fault : null,
)
</script>

<template>
  <div
    v-if="fault && !dismissed"
    data-testid="api-banner"
    role="status"
    class="flex shrink-0 items-start gap-2 border-b border-warning/30 bg-warning/10 px-3 py-1.5 text-[11px] text-warning"
  >
    <span class="flex-1 leading-snug">
      <span class="font-medium text-fg-secondary">{{ serverStatus?.status?.label }}</span>
      <span class="text-fg-disabled"> · </span>
      <span>{{ fault.message }}</span>
      <span class="ml-1 text-fg-tertiary">How to fix: {{ fault.remediation }}</span>
    </span>
    <button
      class="shrink-0 rounded px-1 py-0.5 hover:bg-warning/20"
      title="Dismiss for this session"
      @click="dismissed = true"
    >
      <X class="h-3 w-3" aria-hidden="true" />
      <span class="sr-only">Dismiss</span>
    </button>
  </div>
</template>
