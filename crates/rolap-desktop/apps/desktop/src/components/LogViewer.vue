<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import {
  Bug, RefreshCw, Copy, Check, ChevronLeft, ChevronRight,
  AlertTriangle, XCircle, Info, ExternalLink,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import { useLogStore, type LogEntry } from '@/stores/logs'
import { useToast } from '@/composables/useToast'

const store = useLogStore()
const toast = useToast()
const open = ref(false)
const expanded = ref<Set<string>>(new Set())
const copied = ref<string | null>(null)

const LEVELS = [
  { value: 'problems', label: 'Errors + warnings' },
  { value: 'error', label: 'Errors only' },
  { value: 'warn', label: 'Warnings only' },
  { value: 'all', label: 'All levels' },
]

const entries = computed(() => store.page?.entries ?? [])

const iconFor = (level: string) => {
  if (level === 'error') return XCircle
  if (level === 'warn' || level === 'warning') return AlertTriangle
  return Info
}

const colorFor = (level: string) => {
  if (level === 'error') return 'text-destructive'
  if (level === 'warn' || level === 'warning') return 'text-warning'
  return 'text-muted-foreground'
}

const timeOf = (ts: string) => (ts ? ts.replace('T', ' ').replace('Z', '') : '')

const toggle = (id: string) => {
  const next = new Set(expanded.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  expanded.value = next
}

const copyEntry = async (entry: LogEntry) => {
  await navigator.clipboard.writeText(entry.raw)
  copied.value = entry.id
  setTimeout(() => (copied.value = null), 1500)
  toast.success('Log entry copied')
}

const openViewer = async () => {
  open.value = !open.value
  if (open.value) await store.load(0)
}

const refresh = async () => {
  await store.load(store.currentPage)
  toast.info('Logs reloaded')
}

onMounted(() => {
  // Load once so the header badge is correct before the panel is ever opened.
  void store.load(0)
})
</script>

<template>
  <div class="relative">
    <button
      class="relative flex h-9 w-9 items-center justify-center rounded-md hover:bg-accent transition-colors"
      :title="`Logs (${store.problemCount} problems)`"
      aria-label="Open logs"
      @click="openViewer"
    >
      <Bug class="h-4 w-4" />
      <span
        v-if="store.errorCount > 0"
        class="absolute -right-0.5 -top-0.5 flex h-4 min-w-4 items-center justify-center rounded-full bg-destructive px-1 text-[10px] font-semibold text-destructive-foreground"
      >
        {{ store.errorCount > 99 ? '99+' : store.errorCount }}
      </span>
    </button>

    <!--
      `fixed`, not `absolute`. Anchored to the button, the panel's right edge
      sits near the window edge and its 56 rem width then grows leftwards over
      the sidebar - which paints on top of it, so the panel appeared cut off at
      small window sizes. Viewport-anchored with viewport-relative caps keeps
      the whole panel on screen at any width, and the body scrolls instead of
      running past the bottom.
    -->
    <div
      v-if="open"
      class="fixed right-3 top-12 z-50 w-[min(56rem,calc(100vw-1.5rem))] max-h-[calc(100vh-4rem)] overflow-hidden rounded-lg border bg-background shadow-xl"
    >
      <div class="flex items-center justify-between border-b px-3 py-2">
        <div class="flex items-center gap-2">
          <Bug class="h-4 w-4" />
          <span class="text-sm font-medium">Logs</span>
          <span class="text-xs text-muted-foreground">
            {{ store.page?.logDir }}
          </span>
        </div>
        <div class="flex items-center gap-1">
          <Button variant="ghost" size="icon" class="h-7 w-7" title="Reload" @click="refresh">
            <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': store.loading }" />
          </Button>
          <RouterLink to="/logs">
            <Button variant="ghost" size="icon" class="h-7 w-7" title="Open full log page">
              <ExternalLink class="h-3.5 w-3.5" />
            </Button>
          </RouterLink>
        </div>
      </div>

      <div class="flex items-center gap-2 border-b px-3 py-2">
        <select
          :value="store.level"
          class="h-7 rounded border bg-background px-2 text-xs"
          @change="store.setLevel(($event.target as HTMLSelectElement).value)"
        >
          <option v-for="l in LEVELS" :key="l.value" :value="l.value">{{ l.label }}</option>
        </select>
        <Input
          :model-value="store.search"
          class="h-7 flex-1 text-xs"
          placeholder="Filter message / module"
          @update:model-value="store.setSearch(String($event ?? ''))"
        />
      </div>

      <div class="max-h-[min(22rem,calc(100vh-14rem))] overflow-y-auto">
        <table class="w-full text-xs">
          <thead class="sticky top-0 bg-muted/60 backdrop-blur">
            <tr class="text-left">
              <th class="w-[10.5rem] px-3 py-1.5 font-medium">Time</th>
              <th class="w-[4.5rem] px-2 py-1.5 font-medium">Level</th>
              <th class="w-[9rem] px-2 py-1.5 font-medium">Module</th>
              <th class="px-2 py-1.5 font-medium">Message</th>
              <th class="w-8 px-2 py-1.5"></th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="e in entries"
              :key="e.id"
              class="border-t align-top hover:bg-accent/50 cursor-pointer"
              @click="toggle(e.id)"
            >
              <td class="px-3 py-1.5 font-mono text-[11px] text-muted-foreground whitespace-nowrap">
                {{ timeOf(e.timestamp) }}
              </td>
              <td class="px-2 py-1.5">
                <span class="inline-flex items-center gap-1 uppercase" :class="colorFor(e.level)">
                  <component :is="iconFor(e.level)" class="h-3 w-3" />
                  {{ e.level }}
                </span>
              </td>
              <td class="px-2 py-1.5 font-mono text-[11px] text-muted-foreground truncate">
                {{ e.target }}
              </td>
              <td class="px-2 py-1.5">
                <div>{{ e.message }}</div>
                <pre
                  v-if="expanded.has(e.id)"
                  class="mt-1.5 max-h-56 overflow-auto rounded bg-muted/60 p-2 font-mono text-[10px] leading-relaxed"
                >{{ e.raw }}</pre>
                <div v-if="e.extra && !expanded.has(e.id)" class="text-[10px] text-muted-foreground">
                  {{ e.extra }}
                </div>
              </td>
              <td class="px-2 py-1.5">
                <Button
                  variant="ghost"
                  size="icon"
                  class="h-6 w-6"
                  :title="copied === e.id ? 'Copied' : 'Copy raw JSON'"
                  @click.stop="copyEntry(e)"
                >
                  <Check v-if="copied === e.id" class="h-3 w-3 text-success" />
                  <Copy v-else class="h-3 w-3" />
                </Button>
              </td>
            </tr>
            <tr v-if="!entries.length">
              <td colspan="5" class="px-3 py-8 text-center text-muted-foreground">
                No log entries match. Nothing is broken here.
              </td>
            </tr>
          </tbody>
        </table>
      </div>

      <div class="flex items-center justify-between border-t px-3 py-2 text-xs text-muted-foreground">
        <span>
          Page {{ (store.page?.page ?? 0) + 1 }} · {{ store.page?.total ?? 0 }} entries
        </span>
        <div class="flex items-center gap-1">
          <Button
            variant="outline"
            size="icon"
            class="h-7 w-7"
            :disabled="!store.page?.hasPrev || store.loading"
            title="Previous page"
            @click="store.prev()"
          >
            <ChevronLeft class="h-3.5 w-3.5" />
          </Button>
          <Button
            variant="outline"
            size="icon"
            class="h-7 w-7"
            :disabled="!store.page?.hasNext || store.loading"
            title="Next page"
            @click="store.next()"
          >
            <ChevronRight class="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>
    </div>
  </div>
</template>
