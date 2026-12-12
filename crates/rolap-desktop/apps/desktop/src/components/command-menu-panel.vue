<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { useRouter } from 'vue-router'
import { Search, FileText, Sun, Moon, Monitor, GitBranch, List, PieChart, Sparkles, Database, Wand2, Bug, Layers, Activity } from '@lucide/vue'
import { useThemeStore, type ThemeMode } from '@/stores/theme'
import {
  DialogRoot as Dialog,
  DialogPortal,
  DialogOverlay,
  DialogContent,
  DialogTitle,
  DialogDescription,
} from 'reka-ui'

const router = useRouter()
const themeStore = useThemeStore()
const open = ref(false)
const query = ref('')
const searchInput = ref<HTMLInputElement | null>(null)

const pages = [
  { name: 'Dashboard', path: '/', icon: FileText },
  { name: 'Setup Guide', path: '/onboarding', icon: Sparkles },
  { name: 'Connections', path: '/connections', icon: Database },
  { name: 'New Connection Wizard', path: '/connections/new', icon: Database },
  { name: 'Schema', path: '/schema', icon: FileText },
  { name: 'New Cube Wizard', path: '/cubes/new', icon: Wand2 },
  { name: 'Explorer', path: '/explorer', icon: GitBranch },
  { name: 'Filter', path: '/filter', icon: List },
  { name: 'Profile', path: '/profile', icon: PieChart },
  { name: 'Query Console & Pivot', path: '/query', icon: FileText },
  { name: 'XMLA & AI Studio', path: '/xmla', icon: FileText },
  { name: 'Arrow Flight SQL Stream Latency', path: '/xmla?tab=flight', icon: Activity },
  { name: 'Lakehouse Maintenance & Tasks', path: '/lakehouse', icon: Layers },
  { name: 'Logs & Audit', path: '/logs', icon: Bug },
  { name: 'Settings', path: '/settings', icon: FileText },
]

const themeCommands = [
  { name: 'Light', mode: 'light' as ThemeMode, icon: Sun },
  { name: 'Dark', mode: 'dark' as ThemeMode, icon: Moon },
  { name: 'System', mode: 'system' as ThemeMode, icon: Monitor },
]

const filteredPages = computed(() => {
  if (!query.value) return pages
  return pages.filter(p => p.name.toLowerCase().includes(query.value.toLowerCase()))
})

const filteredThemes = computed(() => {
  if (!query.value) return themeCommands
  return themeCommands.filter(t => t.name.toLowerCase().includes(query.value.toLowerCase()))
})

const navigate = (path: string) => {
  router.push(path)
  open.value = false
  query.value = ''
}

const setTheme = (mode: ThemeMode) => {
  themeStore.setMode(mode)
  open.value = false
  query.value = ''
}

const toggle = () => {
  open.value = !open.value
  if (open.value) {
    query.value = ''
    setTimeout(() => searchInput.value?.focus(), 50)
  }
}

defineExpose({ toggle })

const onKeydown = (e: KeyboardEvent) => {
  if (e.key === 'Escape') {
    open.value = false
  }
}

onMounted(() => window.addEventListener('keydown', onKeydown))
onUnmounted(() => window.removeEventListener('keydown', onKeydown))
</script>

<template>
  <div>
    <button
      @click="open = true"
      class="flex h-7 w-52 items-center gap-1.5 rounded-md border bg-surface-2 px-2 text-xs text-fg-tertiary transition-colors hover:bg-accent hover:text-foreground"
    >
      <Search class="h-3.5 w-3.5" />
      <span class="flex-1 text-left">Search…</span>
      <kbd class="pointer-events-none inline-flex h-4 select-none items-center gap-1 rounded border bg-surface px-1 font-mono text-[10px] text-fg-tertiary">
        Ctrl K
      </kbd>
    </button>

    <Dialog v-model:open="open">
      <DialogPortal>
        <DialogOverlay class="fixed inset-0 z-50 bg-black/60 backdrop-blur-sm data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0" />
        <DialogContent
          class="fixed left-[50%] top-[20%] z-50 w-full max-w-lg translate-x-[-50%] gap-0 overflow-hidden rounded-xl border bg-popover p-0 text-popover-foreground shadow-2xl duration-200 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[state=open]:zoom-in-95 data-[state=closed]:slide-out-to-top-[2%] data-[state=open]:slide-in-from-top-[2%]"
        >
          <DialogTitle class="sr-only">Search</DialogTitle>
          <DialogDescription class="sr-only">Search pages and commands</DialogDescription>
          <div class="flex items-center border-b px-4">
            <Search class="h-4 w-4 shrink-0 text-muted-foreground" />
            <input
              ref="searchInput"
              v-model="query"
              placeholder="Search pages and commands..."
              class="flex h-12 w-full bg-transparent px-3 text-sm outline-none placeholder:text-muted-foreground"
            />
            <kbd class="pointer-events-none inline-flex h-5 select-none items-center gap-1 rounded border bg-muted px-1.5 font-mono text-xs text-muted-foreground">
              ESC
            </kbd>
          </div>

          <div class="max-h-80 overflow-y-auto p-2">
            <div v-if="filteredPages.length > 0" class="mb-1">
              <h3 class="px-2 py-1.5 text-xs font-medium text-muted-foreground">Pages</h3>
              <button
                v-for="page in filteredPages"
                :key="page.path"
                @click="navigate(page.path)"
                class="flex w-full items-center gap-2 rounded-md px-2 py-2 text-sm transition-colors hover:bg-accent"
              >
                <component :is="page.icon" class="h-4 w-4 text-muted-foreground" />
                <span>{{ page.name }}</span>
              </button>
            </div>

            <div v-if="filteredThemes.length > 0" class="mb-1">
              <h3 class="px-2 py-1.5 text-xs font-medium text-muted-foreground">Theme</h3>
              <button
                v-for="cmd in filteredThemes"
                :key="cmd.mode"
                @click="setTheme(cmd.mode)"
                class="flex w-full items-center gap-2 rounded-md px-2 py-2 text-sm transition-colors hover:bg-accent"
              >
                <component :is="cmd.icon" class="h-4 w-4 text-muted-foreground" />
                <span>{{ cmd.name }}</span>
              </button>
            </div>

            <div v-if="filteredPages.length === 0 && filteredThemes.length === 0" class="px-2 py-8 text-center text-sm text-muted-foreground">
              No results found.
            </div>
          </div>
        </DialogContent>
      </DialogPortal>
    </Dialog>
  </div>
</template>