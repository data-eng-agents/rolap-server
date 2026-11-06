<script setup lang="ts">
import { computed } from 'vue'
import { useQueryTabsStore } from '@/stores/queryTabs'

const store = useQueryTabsStore()

const activeTab = computed(() => store.activeTab)

const status = computed(() => {
  const tab = activeTab.value
  if (!tab) return { dot: 'bg-muted', label: 'Idle' }
  if (tab.running) return { dot: 'bg-warning animate-pulse', label: 'Running…' }
  if (tab.cancelled) return { dot: 'bg-destructive', label: 'Cancelled' }
  if (tab.error) return { dot: 'bg-destructive', label: 'Error' }
  if (tab.result)
    return { dot: 'bg-success', label: `${tab.result.rowCount} row${tab.result.rowCount !== 1 ? 's' : ''}` }
  return { dot: 'bg-muted', label: 'Idle' }
})

const timing = computed(() => {
  const tab = activeTab.value
  return tab && tab.result ? `${tab.result.executionTimeMs}ms` : '—'
})
</script>

<template>
  <div
    class="flex h-7 items-center justify-between border-t bg-background px-3 text-xs text-muted-foreground"
    role="status"
    aria-live="polite"
  >
    <div class="flex items-center gap-1">
      <span
        class="flex h-1.5 w-1.5 shrink-0 rounded-full"
        :class="status.dot"
        :aria-label="status.label"
      />
      <span>{{ status.label }}</span>
    </div>
    <div class="flex items-center gap-2 border-l pl-2">
      <span>round trip {{ timing }}</span>
      <span v-if="activeTab?.result" class="text-fg-tertiary">| {{ activeTab.result.columns.length }} columns</span>
    </div>
  </div>
</template>
