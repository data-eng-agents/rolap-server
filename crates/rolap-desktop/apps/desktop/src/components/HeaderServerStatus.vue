<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import { AlertTriangle, RefreshCw, Server, Settings } from '@lucide/vue'
import {
  PopoverRoot as Popover,
  PopoverTrigger,
  PopoverPortal,
  PopoverContent,
} from 'reka-ui'
import Button from '@/components/ui/button.vue'
import { isTauriRuntime } from '@/lib/tauri'
import {
  formatCheckedTime,
  summarizeHeaderServerStatus,
  useServerStatusStore,
} from '@/stores/serverStatus'

const POLL_INTERVAL_MS = 15_000
const MIN_FOCUS_REFRESH_AGE_SECS = 5

const router = useRouter()
const serverStatus = useServerStatusStore()
const open = ref(false)
let pollTimer: number | null = null

const summary = computed(() =>
  summarizeHeaderServerStatus(serverStatus.status, serverStatus.liveInfo, serverStatus.loading),
)

const lastChecked = computed(() => formatCheckedTime(serverStatus.status?.checked_at_unix))

const dotClass = computed(() => {
  switch (summary.value.tone) {
    case 'ok':
      return 'bg-success'
    case 'warn':
      return 'bg-warning'
    case 'error':
      return 'bg-destructive'
    default:
      return 'bg-fg-disabled'
  }
})

const labelClass = computed(() => {
  switch (summary.value.tone) {
    case 'warn':
      return 'text-warning'
    case 'error':
      return 'text-destructive'
    case 'idle':
      return 'text-fg-secondary'
    default:
      return 'text-foreground'
  }
})

const tooltipTitle = computed(() => {
  const s = serverStatus.status
  if (!s) return 'Checking main backend OLAP server…'
  if (s.fault) return `${s.fault.message}\n${s.fault.remediation}`
  return `${summary.value.ariaLabel} · Click for backend server details`
})

const probeNow = async (includeInfo = true) => {
  const next = await serverStatus.refresh()
  if (includeInfo && (next.state === 'connected' || next.state === 'degraded')) {
    await serverStatus.fetchLiveInfo()
  }
}

const onVisibilityChange = () => {
  if (document.visibilityState !== 'visible' || !isTauriRuntime()) return
  const ageSecs = Math.floor(Date.now() / 1000) - (serverStatus.status?.checked_at_unix ?? 0)
  if (ageSecs >= MIN_FOCUS_REFRESH_AGE_SECS) {
    void probeNow(open.value)
  }
}

watch(open, (isOpen) => {
  if (isOpen && isTauriRuntime()) {
    void probeNow(true)
  }
})

onMounted(() => {
  void serverStatus.ensure()
  if (isTauriRuntime()) {
    pollTimer = window.setInterval(() => {
      if (document.visibilityState === 'visible') {
        void probeNow(open.value)
      }
    }, POLL_INTERVAL_MS)
    document.addEventListener('visibilitychange', onVisibilityChange)
  }
})

onUnmounted(() => {
  if (pollTimer !== null) {
    window.clearInterval(pollTimer)
    pollTimer = null
  }
  document.removeEventListener('visibilitychange', onVisibilityChange)
})

const openSettings = () => {
  open.value = false
  void router.push('/settings')
}
</script>

<template>
  <Popover v-model:open="open">
    <PopoverTrigger as-child>
      <button
        type="button"
        data-testid="header-server-status"
        class="inline-flex h-7 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md border border-border/70 bg-surface-2/60 px-2 text-[11px] font-medium transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :aria-label="summary.ariaLabel"
        :title="tooltipTitle"
      >
        <span class="relative flex h-2 w-2 shrink-0 items-center justify-center" aria-hidden="true">
          <span
            v-if="summary.tone === 'ok'"
            class="absolute inline-flex h-full w-full rounded-full bg-success/50 motion-safe:animate-ping"
          />
          <span class="relative inline-flex h-1.5 w-1.5 rounded-full" :class="dotClass" />
        </span>
        <span :class="labelClass">{{ summary.stateLabel }}</span>
        <span
          v-if="serverStatus.liveInfo?.backend"
          class="hidden text-fg-tertiary xl:inline"
        >
          · {{ serverStatus.liveInfo.backend }}
        </span>
      </button>
    </PopoverTrigger>

    <PopoverPortal>
      <PopoverContent
        align="end"
        :side-offset="6"
        class="z-50 w-80 rounded-lg border border-border bg-popover p-3.5 text-popover-foreground shadow-popover outline-none"
      >
        <div class="space-y-3">
          <div class="flex items-start justify-between gap-2">
            <div class="min-w-0">
              <div class="flex items-center gap-1.5 text-xs font-semibold text-foreground">
                <Server class="h-3.5 w-3.5 shrink-0 text-primary" />
                <span class="truncate">Main OLAP Server</span>
              </div>
              <p class="mt-0.5 text-[11px] text-fg-tertiary">
                {{ isTauriRuntime() ? 'Live backend poll every 15s' : 'Browser preview mode (desktop IPC inactive)' }}
              </p>
            </div>
            <div class="flex items-center gap-1.5 shrink-0">
              <span class="inline-flex items-center gap-1 text-[11px] font-semibold" :class="labelClass">
                <span class="h-1.5 w-1.5 rounded-full" :class="dotClass" aria-hidden="true" />
                {{ summary.stateLabel }}
              </span>
              <button
                type="button"
                class="inline-flex h-6 w-6 items-center justify-center rounded border border-border/70 text-fg-secondary transition-colors hover:bg-accent hover:text-foreground disabled:opacity-50"
                title="Probe backend server now"
                aria-label="Probe backend server now"
                :disabled="serverStatus.loading"
                @click="probeNow(true)"
              >
                <RefreshCw class="h-3 w-3" :class="{ 'animate-spin': serverStatus.loading }" />
              </button>
            </div>
          </div>

          <div class="divide-y divide-border/60 border-t border-border/70 text-xs">
            <div class="flex items-center justify-between gap-3 py-1.5">
              <span class="text-fg-tertiary">Profile</span>
              <span class="font-medium text-foreground truncate">{{ serverStatus.status?.profile || 'default' }}</span>
            </div>
            <div class="flex items-center justify-between gap-3 py-1.5">
              <span class="text-fg-tertiary">Endpoint</span>
              <span
                class="max-w-[185px] truncate font-mono text-[11px] text-foreground"
                :title="serverStatus.status?.url || '—'"
              >
                {{ serverStatus.status?.url || '—' }}
              </span>
            </div>
            <div class="flex items-center justify-between gap-3 py-1.5">
              <span class="text-fg-tertiary">Backend engine</span>
              <span class="font-medium text-foreground">
                {{ serverStatus.liveInfo?.backend || '—' }}
              </span>
            </div>
            <div class="flex items-center justify-between gap-3 py-1.5">
              <span class="text-fg-tertiary">Version · API</span>
              <span class="font-mono text-[11px] tabular-nums text-foreground">
                {{
                  serverStatus.status?.version
                    ? `v${serverStatus.status.version} · API v${serverStatus.status.api_version}`
                    : '—'
                }}
              </span>
            </div>
            <div
              v-if="serverStatus.liveInfo"
              class="flex items-center justify-between gap-3 py-1.5"
            >
              <span class="text-fg-tertiary">Cubes · Active queries</span>
              <span class="font-mono text-[11px] tabular-nums text-foreground">
                {{ serverStatus.liveInfo.cube_count ?? 0 }} cubes · {{ serverStatus.liveInfo.active_queries ?? 0 }} running
              </span>
            </div>
            <div class="flex items-center justify-between gap-3 py-1.5">
              <span class="text-fg-tertiary">Last checked</span>
              <span class="font-mono text-[11px] tabular-nums text-fg-secondary">{{ lastChecked }}</span>
            </div>
          </div>

          <div
            v-if="serverStatus.status?.fault"
            class="rounded-md border border-destructive/35 bg-destructive/10 p-2.5 text-[11px] text-foreground space-y-1"
          >
            <div class="flex items-center gap-1.5 font-semibold text-destructive">
              <AlertTriangle class="h-3.5 w-3.5 shrink-0" />
              <span>{{ serverStatus.status.fault.message }}</span>
            </div>
            <p class="text-fg-secondary leading-snug">
              How to fix: {{ serverStatus.status.fault.remediation }}
            </p>
          </div>

          <div class="flex items-center justify-between gap-2 border-t border-border/70 pt-2">
            <Button
              variant="outline"
              size="sm"
              class="h-7 px-2.5 text-xs"
              :disabled="serverStatus.loading"
              @click="probeNow(true)"
            >
              <RefreshCw class="mr-1.5 h-3 w-3" :class="{ 'animate-spin': serverStatus.loading }" />
              Probe Now
            </Button>
            <Button
              variant="ghost"
              size="sm"
              class="h-7 px-2.5 text-xs text-fg-secondary hover:text-foreground"
              @click="openSettings"
            >
              <Settings class="mr-1.5 h-3 w-3" />
              Server Settings
            </Button>
          </div>
        </div>
      </PopoverContent>
    </PopoverPortal>
  </Popover>
</template>
