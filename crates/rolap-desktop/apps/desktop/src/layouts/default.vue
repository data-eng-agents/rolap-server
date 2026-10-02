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
import Breadcrumbs from '@/components/Breadcrumbs.vue'

const themeStore = useThemeStore()
useTheme()
</script>

<template>
  <div class="flex h-screen bg-background">
    <Sidebar />
    <!--
      The header and the breadcrumb row are siblings of <main>, not children of
      it. They are chrome: putting them inside the main landmark made them part
      of the page content, which is wrong for assistive technology and also made
      the file name in the trail collide with the same name in the page body -
      two elements with identical text, one meaning "where am I" and one meaning
      "edit this".
    -->
    <div class="flex min-w-0 flex-1 flex-col overflow-hidden">
      <header class="z-40 flex h-14 shrink-0 items-center justify-between gap-3 border-b bg-background px-4">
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
      <!--
        Its own row rather than inside the header: the header is a fixed h-14 and
        already carries the connection selector, the command palette and three
        view controls. Squeezing a trail in beside them truncates the file names
        that make the trail useful, and these pages are about which file you are
        editing.
      -->
      <div class="flex h-9 shrink-0 items-center border-b bg-background px-4">
        <Breadcrumbs />
      </div>
      <main class="min-w-0 flex-1 overflow-y-auto p-6" :class="themeStore.contentLayout === 'centered' ? 'container mx-auto' : ''">
        <RouterView />
      </main>
    </div>
  </div>
</template>