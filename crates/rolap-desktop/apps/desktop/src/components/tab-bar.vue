<script setup lang="ts">
import { computed } from 'vue'
import { X } from '@lucide/vue'
import { useQueryTabsStore } from '@/stores/queryTabs'
import { useConnectionsStore } from '@/stores/connections'
import { truncateMiddle } from '@/lib/truncateMiddle'

const store = useQueryTabsStore()
const connStore = useConnectionsStore()

const TAB_TITLE_MAX = 44

const activeTab = computed(() => store.activeTab)
const activeConnection = computed(() => connStore.activeConnection)

const displayTitle = computed(() => {
  const tab = activeTab.value
  if (!tab) return 'No query'
  return truncateMiddle(tab.title, TAB_TITLE_MAX)
})
</script>

<template>
  <div
    class="flex items-center gap-1 border-r bg-sidebar px-2 min-w-[150px]"
  >
    <!-- Active connection (chips-style pill) -->
    <span
      v-if="activeConnection"
      class="inline-flex items-center gap-1 rounded-md border px-2 py-0.5 text-xs text-muted-foreground"
    >
      <span class="h-1.5 w-1.5 shrink-0 rounded-full"
        :class="`${activeConnection.active ? 'bg-success' : 'bg-fg-disabled'}`"
      />
      <span class="truncate max-w-[120px]">{{ activeConnection.name }}</span>
    </span>

    <!-- Active query tab: middle-ellipsis title, full path in tooltip -->
    <div v-if="activeTab" class="flex items-center gap-1 min-w-0" :title="activeTab.title">
      <span
        class="inline-flex items-center truncate max-w-[200px] text-xs"
        :title="activeTab.title"
      >
        {{ displayTitle }}
      </span>
      <button
        @click="store.closeTab(activeTab.id)"
        class="p-0.5 rounded hover:bg-accent text-fg-tertiary hover:text-fg-disabled"
        aria-label="Close tab"
      >
        <X class="h-3 w-3" />
      </button>
    </div>
  </div>
</template>
