<script setup lang="ts">
import { RouterView } from 'vue-router'
import { useThemeStore } from '@/stores/theme'
import { useTheme } from '@/composables/useTheme'
import Sidebar from '@/components/ui/sidebar.vue'
import CommandMenuPanel from '@/components/command-menu-panel.vue'
import ConnectionSelect from '@/components/connection-select.vue'
import LogViewer from '@/components/LogViewer.vue'
import ToggleTheme from '@/components/toggle-theme.vue'
import ThemePopover from '@/components/theme-popover.vue'
import { computed } from 'vue'

const themeStore = useThemeStore()
useTheme()

const currentConnection = computed(() => {
  const saved = localStorage.getItem('olapassist_connections')
  if (saved) {
    const connections = JSON.parse(saved)
    return connections.find((c: any) => c.active)
  }
  return null
})
</script>

<template>
  <div class="flex h-screen bg-background">
    <Sidebar />
    <main class="flex-1 flex flex-col overflow-hidden min-w-0">
      <header class="sticky top-0 z-40 flex h-14 items-center justify-between gap-3 border-b bg-background px-4">
        <div class="flex min-w-0 items-center gap-2">
          <ConnectionSelect />
          <CommandMenuPanel />
        </div>
        <div class="flex items-center gap-1">
          <LogViewer />
          <ToggleTheme />
          <ThemePopover />
        </div>
      </header>
      <div class="flex-1 overflow-y-auto p-6 min-w-0" :class="themeStore.contentLayout === 'centered' ? 'container mx-auto' : ''">
        <RouterView />
      </div>
    </main>
  </div>
</template>