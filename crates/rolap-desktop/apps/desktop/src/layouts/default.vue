<script setup lang="ts">
import { ref } from 'vue'
import { RouterView } from 'vue-router'
import { useThemeStore } from '@/stores/theme'
import { useTheme } from '@/composables/useTheme'
import { useShortcuts } from '@/composables/useShortcuts'
import Sidebar from '@/components/ui/sidebar.vue'
import CommandMenuPanel from '@/components/command-menu-panel.vue'
import ConnectionSelect from '@/components/connection-select.vue'
import LogViewer from '@/components/LogViewer.vue'
import ToggleTheme from '@/components/toggle-theme.vue'
import ThemePopover from '@/components/theme-popover.vue'
import Breadcrumbs from '@/components/Breadcrumbs.vue'
import StatusBar from '@/components/status-bar.vue'
import TabBar from '@/components/tab-bar.vue'

const themeStore = useThemeStore()
useTheme()

// Wire the single shell keydown listener: Ctrl+K opens the command palette,
// Ctrl+R/F/S/W are preventDefaulted so the WebView never navigates.
const commandMenu = ref<InstanceType<typeof CommandMenuPanel> | null>(null)
useShortcuts({
  editorFocused: () => false,
  onCommandPalette: () => {
    commandMenu.value?.toggle()
  },
})
</script>

<template>
  <!--
    `data-testid="app-shell"` marks the chrome as a unit (header, sub-header,
    sidebar, status bar). A route added as a *sibling* of this layout renders
    with no shell, and this attribute is what makes that failure loud in e2e.
  -->
  <div class="flex h-screen bg-background overflow-hidden" data-testid="app-shell">
    <Sidebar />
    <div class="flex min-w-0 flex-1 flex-col overflow-hidden">
      <!-- Merged 40 px header row: brand, connection/query tabs, actions -->
      <header class="flex shrink-0 border-b bg-background px-3" style="height: 40px">
        <div class="flex h-full items-center gap-2 flex-1 min-w-0">
          <ConnectionSelect />
          <TabBar />
        </div>
        <div class="flex h-full items-center gap-1">
          <CommandMenuPanel ref="commandMenu" />
          <LogViewer />
          <ToggleTheme />
          <ThemePopover />
        </div>
      </header>

      <!-- Sub-header row: breadcrumbs -->
      <div class="flex shrink-0 border-b bg-background px-3">
        <Breadcrumbs />
      </div>

      <!-- Main content -->
      <main class="min-w-0 flex-1 overflow-y-auto p-6" :class="themeStore.contentLayout === 'centered' ? 'container mx-auto' : ''">
        <RouterView />
      </main>

      <!-- Status bar: state dot, round-trip timing, column count -->
      <StatusBar />
    </div>
  </div>
</template>
