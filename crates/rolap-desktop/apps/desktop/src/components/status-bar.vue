<script setup lang="ts">
import { computed, onMounted } from 'vue'
import { useQueryTabsStore } from '@/stores/queryTabs'
import { useServerStatusStore, statusTone } from '@/stores/serverStatus'
import { RefreshCw } from '@lucide/vue'

const store = useQueryTabsStore()
const serverStatus = useServerStatusStore()

// One cached verdict per session: the status bar never polls, and it shows
// what the shell already knows rather than an unchecked label.
onMounted(() => {
  void serverStatus.ensure()
})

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

// R5 P4d: the status bar is where the connect sequence's verdict lives, so the
// one question asked before every other click ("is the server even there?") has
// a permanent answer. Clicking re-probes: the shell caches the verdict per
// profile, so a re-check has to be deliberate rather than a background poll.
const tone = computed(() => statusTone(serverStatus.status?.state ?? 'unconfigured'))
const serverLabel = computed(() => serverStatus.status?.label ?? 'server unknown')
const serverTitle = computed(() => {
  if (!serverStatus.status) return 'Checking the server…'
  const fault = serverStatus.status.fault
  if (!fault) return serverStatus.status.label
  return `${fault.message}\n${fault.remediation}`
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
      <span class="text-fg-disabled">·</span>
      <!-- The connect sequence's verdict. A button, not a label: the cached answer
           is only as fresh as the last deliberate check. -->
      <button
        data-testid="server-status"
        class="flex items-center gap-1.5 rounded px-1 py-0.5 hover:bg-surface-3 hover:text-fg-secondary disabled:opacity-60"
        :class="{
          'text-success': tone === 'ok',
          'text-warning': tone === 'warn',
          'text-destructive': tone === 'error',
        }"
        :title="serverTitle"
        :disabled="serverStatus.loading"
        @click="serverStatus.refresh()"
      >
        <span
          class="h-1.5 w-1.5 shrink-0 rounded-full"
          :class="{
            'bg-success': tone === 'ok',
            'bg-warning': tone === 'warn',
            'bg-destructive': tone === 'error',
            'bg-fg-disabled': tone === 'idle',
          }"
          :aria-hidden="true"
        />
        <span>{{ serverLabel }}</span>
        <RefreshCw class="h-2.5 w-2.5" :class="{ 'animate-spin': serverStatus.loading }" />
      </button>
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
