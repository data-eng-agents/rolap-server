<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import {
  Bug, RefreshCw, Copy, Check, ChevronLeft, ChevronRight, FolderOpen,
  XCircle, AlertTriangle, Info, RotateCcw, AlertCircle,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Input from '@/components/ui/input.vue'
import { useLogStore, type LogEntry } from '@/stores/logs'
import { useToast } from '@/composables/useToast'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'

const store = useLogStore()
const toast = useToast()
const expanded = ref<Set<string>>(new Set())
const copied = ref<string | null>(null)
const dirInput = ref('')
const savingDir = ref(false)

const LEVELS = [
  { value: 'problems', label: 'Errors + warnings' },
  { value: 'error', label: 'Errors only' },
  { value: 'warn', label: 'Warnings only' },
  { value: 'all', label: 'All levels' },
  { value: 'info', label: 'Info' },
  { value: 'debug', label: 'Debug' },
]

const entries = computed(() => store.page?.entries ?? [])
const totalPages = computed(() => {
  const p = store.page
  if (!p || p.pageSize <= 0) return 1
  return Math.max(1, Math.ceil(p.total / p.pageSize))
})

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

const saveDir = async () => {
  savingDir.value = true
  try {
    const dir = await store.setLogDir(dirInput.value)
    toast.success(`Logs now written to ${dir}`)
  } catch (e: any) {
    toast.error(String(e?.message ?? e))
  } finally {
    savingDir.value = false
  }
}

onMounted(async () => {
  await store.load(0)
  const s = await store.loadSettings()
  dirInput.value = s?.dir ?? ''
  syncBreadcrumbs()
})

/**
 * `Errors & Logs > <level> > Page N`.
 *
 * The filter and the page are in the trail because they are the two things that
 * decide what the table below contains, and both are easy to lose track of: the
 * page number is in the footer and the level in a dropdown. With them in the
 * header, a screenshot of the trail says what you were looking at.
 */
const { setBreadcrumbs } = useBreadcrumbs()

function syncBreadcrumbs() {
  const level = LEVELS.find((l) => l.value === store.level)?.label ?? store.level
  const total = store.page?.total ?? 0
  const size = store.page?.pageSize ?? store.pageSize ?? 50
  const pages = Math.max(1, Math.ceil(total / size))
  setBreadcrumbs([
    { label: 'Errors & Logs', to: '/logs' },
    { label: level },
    { label: `Page ${store.currentPage + 1} of ${pages}` },
  ])
}

watch(
  () => [store.level, store.currentPage, store.page?.total, store.search] as const,
  syncBreadcrumbs,
)
</script>

<template>
  <div class="space-y-4">
    <div class="flex items-center justify-between gap-4 flex-wrap">
      <div>
        <h1 class="flex items-center gap-2 text-lg font-semibold tracking-tight">
          <Bug class="h-5 w-5" /> Errors &amp; Logs
        </h1>
        <p class="text-sm text-muted-foreground">
          {{ store.page?.logDir }} · {{ store.page?.files?.join(', ') || 'no log file yet' }}
        </p>
      </div>
      <div class="flex items-center gap-2">
        <span class="text-xs text-muted-foreground">
          {{ store.errorCount }} errors · {{ (store.page?.warnCount ?? 0) }} warnings
        </span>
        <Button variant="outline" size="sm" class="h-8 px-2 text-xs" @click="store.load(store.currentPage)">
          <RefreshCw class="mr-1 h-3.5 w-3.5" :class="{ 'animate-spin': store.loading }" /> Refresh
        </Button>
      </div>
    </div>

    <Card class="p-3">
      <div class="flex items-end gap-3 flex-wrap">
        <div>
          <label class="text-xs font-medium mb-1 block">Level</label>
          <select
            :value="store.level"
            class="h-8 rounded border bg-background px-2 text-xs"
            @change="store.setLevel(($event.target as HTMLSelectElement).value)"
          >
            <option v-for="l in LEVELS" :key="l.value" :value="l.value">{{ l.label }}</option>
          </select>
        </div>
        <div class="flex-1 min-w-[14rem]">
          <label class="text-xs font-medium mb-1 block">Filter</label>
          <Input
            :model-value="store.search"
            class="h-8 text-xs"
            placeholder="message, module or field"
            @update:model-value="store.setSearch(String($event ?? ''))"
          />
        </div>
        <div class="min-w-[20rem]">
          <label class="text-xs font-medium mb-1 block">Log folder</label>
          <div class="flex items-center gap-1">
            <Input v-model="dirInput" class="h-8 text-xs font-mono" placeholder="<project>\logs" />
            <Button
              variant="outline"
              size="icon"
              class="h-8 w-8"
              title="Use the project folder (logs/)"
              @click="dirInput = store.settings?.projectLogDir ?? store.settings?.configuredDir ?? ''"
            >
              <FolderOpen class="h-3.5 w-3.5" />
            </Button>
            <Button
              variant="outline"
              size="icon"
              class="h-8 w-8"
              :title="`Use the ${store.settings?.tempDirSource ?? '%TEMP%'} fallback`"
              @click="dirInput = store.settings?.tempDir ?? ''"
            >
              <RotateCcw class="h-3.5 w-3.5" />
            </Button>
            <Button size="sm" class="h-8 px-2 text-xs" :disabled="savingDir" @click="saveDir">
              Save
            </Button>
          </div>
          <p v-if="store.settings?.projectRoot" class="mt-1 text-[10px] text-muted-foreground">
            Project folder: {{ store.settings.projectRoot }} · logs default to
            <span class="font-mono">{{ store.settings.projectLogDir }}</span>
          </p>
          <p v-else class="mt-1 text-[10px] text-muted-foreground">
            No project folder set — falling back to
            <span class="font-mono">{{ store.settings?.tempDirSource }} → {{ store.settings?.tempDir }}</span>
          </p>
        </div>
      </div>
    </Card>

    <Card>
      <!--
        A failed read is stated plainly. Without this the table below renders
        empty and the empty state reads "No entries match the current filter",
        which on the page whose whole job is diagnosis says "no problems" when
        the truth is "I could not look".
      -->
      <div
        v-if="store.loadError"
        class="flex items-start gap-2 border-b border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
      >
        <AlertCircle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
        <span>Could not read the log: {{ store.loadError }}</span>
      </div>
      <table class="w-full text-xs">
        <thead class="bg-muted/40">
          <tr class="text-left">
            <th class="w-[11rem] px-3 py-2 font-medium">Timestamp</th>
            <th class="w-[5rem] px-2 py-2 font-medium">Level</th>
            <th class="w-[11rem] px-2 py-2 font-medium">Module</th>
            <th class="px-2 py-2 font-medium">Message</th>
            <th class="w-10 px-2 py-2"></th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="e in entries"
            :key="e.id"
            class="border-t align-top hover:bg-accent/40 cursor-pointer"
            @click="toggle(e.id)"
          >
            <td class="px-3 py-2 font-mono text-[11px] text-muted-foreground whitespace-nowrap">
              {{ timeOf(e.timestamp) }}
            </td>
            <td class="px-2 py-2">
              <span class="inline-flex items-center gap-1 uppercase" :class="colorFor(e.level)">
                <component :is="iconFor(e.level)" class="h-3 w-3" />
                {{ e.level }}
              </span>
            </td>
            <td class="px-2 py-2 font-mono text-[11px] text-muted-foreground truncate" :title="e.target">
              {{ e.target }}
            </td>
            <td class="px-2 py-2">
              <div>{{ e.message }}</div>
              <pre
                v-if="expanded.has(e.id)"
                class="mt-2 max-h-72 overflow-auto rounded bg-muted/60 p-2 font-mono text-[10px] leading-relaxed"
              >{{ e.raw }}</pre>
              <div v-else-if="e.extra" class="text-[10px] text-muted-foreground">{{ e.extra }}</div>
            </td>
            <td class="px-2 py-2">
              <Button
                variant="ghost"
                size="icon"
                class="h-7 w-7"
                :title="copied === e.id ? 'Copied' : 'Copy raw JSON'"
                @click.stop="copyEntry(e)"
              >
                <Check v-if="copied === e.id" class="h-3.5 w-3.5 text-success" />
                <Copy v-else class="h-3.5 w-3.5" />
              </Button>
            </td>
          </tr>
          <tr v-if="!entries.length">
            <td colspan="5" class="px-3 py-12 text-center text-muted-foreground">
              No entries match the current filter.
            </td>
          </tr>
        </tbody>
      </table>

      <div class="flex items-center justify-between border-t px-3 py-2 text-xs text-muted-foreground">
        <span>
          Page {{ (store.page?.page ?? 0) + 1 }} of {{ totalPages }} · {{ store.page?.total ?? 0 }} entries
        </span>
        <div class="flex items-center gap-1">
          <Button
            variant="outline"
            size="icon"
            class="h-8 w-8"
            :disabled="!store.page?.hasPrev || store.loading"
            title="Previous page"
            @click="store.prev()"
          >
            <ChevronLeft class="h-4 w-4" />
          </Button>
          <Button
            variant="outline"
            size="icon"
            class="h-8 w-8"
            :disabled="!store.page?.hasNext || store.loading"
            title="Next page"
            @click="store.next()"
          >
            <ChevronRight class="h-4 w-4" />
          </Button>
        </div>
      </div>
    </Card>
  </div>
</template>
