<script setup lang="ts">
import { useRoute, useRouter } from 'vue-router'
import { X, Plus, Terminal } from '@lucide/vue'
import { useQueryTabsStore } from '@/stores/queryTabs'
import { truncateMiddle } from '@/lib/truncateMiddle'

const store = useQueryTabsStore()
const route = useRoute()
const router = useRouter()

const TAB_TITLE_MAX = 30

const displayTitle = (title: string) => truncateMiddle(title, TAB_TITLE_MAX)

const activate = (id: string) => {
  store.activateTab(id)
  if (route.name !== 'query') router.push('/query')
}

const create = () => {
  store.createTab()
  if (route.name !== 'query') router.push('/query')
}
</script>

<template>
  <div class="flex h-full min-w-0 items-center gap-0.5 overflow-hidden">
    <!-- Query documents, flat tabs with a 2 px active indicator (DataVu §3). -->
    <div
      v-for="tab in store.tabs"
      :key="tab.id"
      role="tab"
      :aria-selected="tab.id === store.activeTabId"
      :tabindex="tab.id === store.activeTabId ? 0 : -1"
      @click="activate(tab.id)"
      @keydown.enter="activate(tab.id)"
      @keydown.space.prevent="activate(tab.id)"
      class="group relative flex h-full max-w-[220px] min-w-0 cursor-pointer items-center gap-1.5 border-b-2 px-2.5 text-xs transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
      :class="
        tab.id === store.activeTabId
          ? 'border-primary text-foreground'
          : 'border-transparent text-fg-tertiary hover:bg-accent hover:text-foreground'
      "
    >
      <Terminal class="h-3.5 w-3.5 shrink-0" :class="tab.id === store.activeTabId ? 'text-primary' : 'text-fg-disabled'" />
      <span class="truncate">{{ displayTitle(tab.title) }}</span>
      <!--
        The close control is deliberately labelled "Close query tab", not
        "Close tab": the Query page keeps its own tab rail, and `getByTitle`
        in the e2e suite must resolve exactly one kind of control per action.
        Same reason there is no `title` on the tab itself - it would collide
        with the rail's "Pin"/"Close tab" controls by substring.
      -->
      <button
        class="ml-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded text-fg-tertiary opacity-0 transition-opacity hover:bg-surface-3 hover:text-foreground group-hover:opacity-100 focus-visible:opacity-100"
        aria-label="Close query tab"
        @click.stop="store.closeTab(tab.id)"
      >
        <X class="h-3 w-3" />
      </button>
    </div>

    <button
      @click="create"
      class="ml-0.5 flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-fg-tertiary transition-colors hover:bg-accent hover:text-foreground"
      title="New query"
      aria-label="New query"
    >
      <Plus class="h-3.5 w-3.5" />
    </button>

    <span v-if="store.tabs.length === 0" class="px-1 text-xs text-fg-tertiary">No query</span>
  </div>
</template>
