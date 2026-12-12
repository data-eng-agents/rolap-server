<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { RouterView, useRoute } from 'vue-router'
import { KeyRound } from '@lucide/vue'
import { useTheme } from '@/composables/useTheme'
import { useShortcuts } from '@/composables/useShortcuts'
import { useBreakpoint } from '@/composables/useBreakpoint'
import Sidebar from '@/components/ui/sidebar.vue'
import CommandMenuPanel from '@/components/command-menu-panel.vue'
import ConnectionSelect from '@/components/connection-select.vue'
import LogViewer from '@/components/LogViewer.vue'
import HeaderServerStatus from '@/components/HeaderServerStatus.vue'
import ToggleTheme from '@/components/toggle-theme.vue'
import ThemePopover from '@/components/theme-popover.vue'
import Breadcrumbs from '@/components/Breadcrumbs.vue'
import StatusBar from '@/components/status-bar.vue'
import ApiVersionBanner from '@/components/ApiVersionBanner.vue'
import TabBar from '@/components/tab-bar.vue'
import LicenseModal from '@/components/LicenseModal.vue'
import { useLicenseStore } from '@/stores/license'

useTheme()
const route = useRoute()
const licenseStore = useLicenseStore()
onMounted(() => {
  void licenseStore.ensureLoaded()
})

// Responsive: below 1100 px the sidebar collapses (explorer overlay behavior,
// spec §3.6 §8). Above 1100 px it stays open unless the user collapses it.
const below1100 = useBreakpoint(1100)
const userCollapsed = ref(false)
const sidebarCollapsed = computed(() => below1100.value || userCollapsed.value)
const toggleSidebar = () => {
  userCollapsed.value = !userCollapsed.value
}

// Data-heavy pages own their whole viewport: scrolling, splitters and the grid
// all live inside them, so the shell must not add padding or a second scroller.
const fullBleed = computed(() => route.name === 'query')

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
  <div class="flex h-screen overflow-hidden bg-background" data-testid="app-shell">
    <Sidebar :collapsed="sidebarCollapsed" @update:collapsed="toggleSidebar" />
    <div class="flex min-w-0 flex-1 flex-col overflow-hidden">
      <!-- 44 px header row: connection, document tabs, actions -->
      <header class="flex h-11 shrink-0 items-center border-b bg-surface px-3">
        <div class="flex h-full min-w-0 flex-1 items-center gap-3">
          <ConnectionSelect />
          <div class="h-5 w-px shrink-0 bg-border" />
          <TabBar />
        </div>
        <div class="flex h-full items-center gap-1.5">
          <CommandMenuPanel ref="commandMenu" />
          <div class="mx-1 h-5 w-px bg-border" />
          <LogViewer />
          <HeaderServerStatus />
          <ToggleTheme />
          <ThemePopover />
        </div>
      </header>

      <!-- 32 px sub-header: breadcrumb trail (left), contextual actions (right) -->
      <div class="flex h-8 shrink-0 items-center justify-between border-b bg-background px-3">
        <Breadcrumbs />
        <div class="flex items-center gap-2 text-[11px] text-fg-tertiary">
          <router-link
            to="/plans"
            data-testid="shell-current-edition"
            class="hidden sm:inline-flex items-center gap-1 text-fg-secondary hover:text-foreground transition-colors"
            title="Compare OLAP Reaver Community, Pro & Enterprise plans"
          >
            <span>Edition:</span>
            <strong class="font-semibold text-foreground">{{ licenseStore.badgeLabel }}</strong>
          </router-link>
          <button
            type="button"
            data-testid="shell-license-btn"
            class="inline-flex h-5.5 items-center gap-1 rounded bg-primary px-2 text-[11px] font-medium text-primary-foreground transition-colors hover:bg-primary/90"
            @click="licenseStore.openLicenseModal()"
          >
            <KeyRound class="h-3 w-3" />
            <span>{{ licenseStore.isPaidOrTrial ? 'License' : 'Enter license key' }}</span>
          </button>
        </div>
      </div>

      <!-- One banner, only for a server whose contract is too old. -->
      <ApiVersionBanner />

      <!-- Main content. Full-bleed pages scroll themselves. -->
      <main
        class="min-h-0 min-w-0 flex-1"
        :class="fullBleed ? 'overflow-hidden' : 'overflow-y-auto p-5'"
      >
        <RouterView />
      </main>

      <!-- Status bar: state dot, round-trip timing, column count -->
      <StatusBar />
    </div>
    <LicenseModal />
  </div>
</template>
