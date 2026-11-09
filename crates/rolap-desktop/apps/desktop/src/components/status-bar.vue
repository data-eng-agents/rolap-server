<script setup lang="ts">
import { computed } from 'vue'
import { useQueryTabsStore } from '@/stores/queryTabs'

const store = useQueryTabsStore()

const activeTab = computed(() => store.activeTab)

const status = computed(() => {
  const tab = activeTab.value
  if (!tab) return { dot: 'bg-fg-disabled', label: 'Idle', tone: 'idle' as const }
  if (tab.running) return { dot: 'bg-warning animate-pulse', label: 'Running…', tone: 'busy' as const }
  if (tab.cancelled) return { dot: 'bg-destructive', label: 'Cancelled', tone: 'error' as const }
  if (tab.error) return { dot: 'bg-destructive', label: 'Error', tone: 'error' as const }
  if (tab.result)
    return {
      dot: 'bg-success',
      label: `${tab.result.rowCount} row${tab.result.rowCount !== 1 ? 's' : ''}`,
      tone: 'ok' as const,
    }
  return { dot: 'bg-fg-disabled', label: 'Idle', tone: 'idle' as const }
})

const timing = computed(() => {
  const tab = activeTab.value
  return tab && tab.result ? `${tab.result.executionTimeMs} ms` : '—'
})
</script>

<template>
  <div
    class="relative flex h-[26px] shrink-0 items-center justify-between border-t bg-surface-2 px-3 text-[11px] text-fg-tertiary"
    role="status"
    aria-live="polite"
  >
    <div class="flex items-center gap-2">
      <span class="flex items-center gap-1.5">
        <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="status.dot" :aria-hidden="true" />
        <span :class="status.tone === 'error' ? 'text-destructive' : 'text-fg-secondary'">{{ status.label }}</span>
      </span>
      <span v-if="activeTab?.result" class="text-fg-disabled">·</span>
      <span v-if="activeTab?.result">{{ activeTab.result.columns.length }} columns</span>
    </div>
    <div class="flex items-center gap-2">
      <span class="tabular-nums">round trip {{ timing }}</span>
      <span class="h-3 w-px bg-border" />
      <span class="font-medium uppercase tracking-[0.08em] text-[9px]">MDX</span>
    </div>
    <!-- Thin accent line: a visual "busy" cue that does not shift layout. -->
    <span
      class="absolute inset-x-0 top-0 h-px bg-primary/60 transition-opacity"
      :class="status.tone === 'busy' ? 'opacity-100' : 'opacity-0'"
      aria-hidden="true"
    />
  </div>
</template>
