<script setup lang="ts">
import { ref, computed } from 'vue'
import { RouterView } from 'vue-router'
import { useThemeStore } from '@/stores/theme'
import { useTheme } from '@/composables/useTheme'
import { useShortcuts } from '@/composables/useShortcuts'
import { useBreakpoint } from '@/composables/useBreakpoint'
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

// Responsive: below 1100 px the sidebar collapses (explorer overlay behavior,
// spec §3.6 §8). Above 1100 px it stays open unless the user collapses it.
const below1100 = useBreakpoint(1100)
const userCollapsed = ref(false)
const sidebarCollapsed = computed(() => below1100.value || userCollapsed.value)
const toggleSidebar = () => {
  userCollapsed.value = !userCollapsed.value
}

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
    <Sidebar :collapsed="sidebarCollapsed" @update:collapsed="toggleSidebar" />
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

      <!-- Sub-header row: breadcrumbs (left) + section tabs / chips (right).
           Chips are rendered by the active page into its own content; this area
           reserves the right side of the sub-header so the layout stays
           consistent across pages. -->
      <div class="flex shrink-0 border-b bg-background px-3 h-9 items-center justify-between">
        <Breadcrumbs />
        <div class="flex items-center gap-1 text-xs text-muted-foreground" />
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
