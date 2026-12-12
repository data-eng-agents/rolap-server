<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { useRouter } from 'vue-router'
import {
  ArrowRight,
  Boxes,
  CheckCircle2,
  Database,
  RefreshCw,
  Server,
  Sparkles,
  Table2,
  Terminal,
  Wand2,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import { invoke } from '@/lib/tauri'
import { computeOnboardingSteps, type OnboardingSignals } from '@/lib/wizardFlows'
import { useQueryTabsStore } from '@/stores/queryTabs'

const router = useRouter()
const queryTabs = useQueryTabsStore()
const { setBreadcrumbs } = useBreadcrumbs()

const loading = ref(true)
const signals = ref<OnboardingSignals>({
  serverConnected: false,
  databaseCount: 0,
  cubeCount: 0,
  queryCount: 0,
})

const summary = computed(() => computeOnboardingSteps(signals.value))

const loadStatus = async () => {
  loading.value = true
  try {
    const [info, dbs] = await Promise.all([
      invoke<{ cube_count?: number; capabilities?: string[] }>('get_server_info').catch(() => null),
      invoke<{ databases?: unknown[] }>('list_databases').catch(() => ({ databases: [] })),
    ])

    let serverQueriesCount = 0
    if (info?.capabilities?.includes('logs.queries')) {
      const qh = await invoke<{ total?: number; entries?: unknown[] }>('query_history', {
        filter: { page: 0, page_size: 1 },
      }).catch(() => null)
      serverQueriesCount = qh?.total ?? qh?.entries?.length ?? 0
    }

    signals.value = {
      serverConnected: info !== null,
      databaseCount: dbs.databases?.length ?? 0,
      cubeCount: info?.cube_count ?? 0,
      queryCount: Math.max(serverQueriesCount, queryTabs.history.length),
    }
  } finally {
    loading.value = false
  }
}

const stepIcon = (id: 'connect' | 'model' | 'explore' | 'bi') => {
  switch (id) {
    case 'connect':
      return Database
    case 'model':
      return Wand2
    case 'explore':
      return Table2
    case 'bi':
      return Server
  }
}

onMounted(() => {
  setBreadcrumbs([{ label: 'Setup Guide', to: '/onboarding' }])
  void loadStatus()
})
</script>

<template>
  <div class="mx-auto flex w-full max-w-5xl flex-col gap-6">
    <!-- Header -->
    <div class="flex flex-wrap items-end justify-between gap-3">
      <div>
        <p class="text-[10px] font-semibold uppercase tracking-[0.14em] text-fg-tertiary">Onboarding</p>
        <h1 class="mt-0.5 text-xl font-semibold tracking-tight">Getting Started Guide</h1>
        <p class="mt-0.5 text-xs text-fg-tertiary">
          Go from raw warehouse tables to a live semantic cube and Excel PivotTable in four guided steps.
        </p>
      </div>
      <Button
        variant="outline"
        size="sm"
        class="h-8 gap-1.5 whitespace-nowrap px-3 text-xs"
        :disabled="loading"
        @click="loadStatus"
      >
        <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': loading }" />
        Refresh Status
      </Button>
    </div>

    <!-- Overall Progress Card -->
    <section class="rounded-xl border bg-surface p-5 shadow-panel space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="flex items-center gap-2.5">
          <div class="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-primary-soft text-primary">
            <Sparkles class="h-4 w-4" />
          </div>
          <div>
            <h2 class="text-sm font-semibold">
              {{ summary.allComplete ? 'Workspace ready for analytical traffic' : 'Setup Checklist' }}
            </h2>
            <p class="text-xs text-fg-tertiary tabular-nums">
              {{ summary.completedCount }} of {{ summary.totalCount }} steps completed ({{ summary.progressPercent }}%)
            </p>
          </div>
        </div>

        <div class="flex items-center gap-2">
          <Button
            size="sm"
            variant="outline"
            class="h-8 whitespace-nowrap px-3 text-xs"
            @click="router.push('/connections/new')"
          >
            New Connection
          </Button>
          <Button
            size="sm"
            class="h-8 whitespace-nowrap px-3 text-xs"
            @click="router.push('/cubes/new')"
          >
            <Wand2 class="mr-1.5 h-3.5 w-3.5" />
            Create Cube
          </Button>
        </div>
      </div>

      <div class="h-2 w-full overflow-hidden rounded-full bg-surface-2">
        <div
          class="h-full bg-primary transition-[width] duration-300"
          :style="{ width: `${summary.progressPercent}%` }"
        />
      </div>
    </section>

    <!-- 4 Step Journey Cards -->
    <section class="grid grid-cols-1 gap-3 md:grid-cols-2">
      <div
        v-for="step in summary.steps"
        :key="step.id"
        :data-testid="`onboarding-step-${step.id}`"
        class="flex flex-col justify-between gap-4 rounded-xl border p-4 shadow-panel transition-colors"
        :class="
          step.status === 'current'
            ? 'border-primary bg-surface'
            : step.status === 'done'
              ? 'border-border bg-surface/70'
              : 'border-border bg-surface-2/40'
        "
      >
        <div class="space-y-2">
          <div class="flex items-center justify-between gap-2">
            <div class="flex items-center gap-2">
              <div
                class="flex h-7 w-7 shrink-0 items-center justify-center rounded-md"
                :class="
                  step.status === 'done'
                    ? 'bg-success/15 text-success'
                    : step.status === 'current'
                      ? 'bg-primary text-primary-foreground'
                      : 'bg-surface-2 text-fg-tertiary'
                "
              >
                <CheckCircle2 v-if="step.status === 'done'" class="h-4 w-4" />
                <component v-else :is="stepIcon(step.id)" class="h-4 w-4" />
              </div>
              <span class="text-[11px] font-semibold uppercase tracking-wider text-fg-tertiary tabular-nums">
                Step {{ step.stepNumber }}
              </span>
            </div>

            <span
              class="text-[11px] font-medium"
              :class="
                step.status === 'done'
                  ? 'text-success'
                  : step.status === 'current'
                    ? 'text-primary'
                    : 'text-fg-tertiary'
              "
            >
              {{ step.status === 'done' ? 'Completed' : step.status === 'current' ? 'Recommended next' : 'Upcoming' }}
            </span>
          </div>

          <div>
            <h3 class="text-sm font-semibold text-foreground">{{ step.title }}</h3>
            <p class="mt-1 text-xs leading-relaxed text-fg-secondary">{{ step.description }}</p>
          </div>
        </div>

        <div class="flex items-center justify-end border-t border-border/60 pt-3">
          <Button
            :variant="step.status === 'current' ? 'default' : 'outline'"
            size="sm"
            class="h-7 gap-1.5 whitespace-nowrap px-3 text-xs"
            @click="router.push(step.id === 'explore' ? { path: '/query', query: { mode: 'pivot' } } : step.route)"
          >
            {{ step.ctaLabel }}
            <ArrowRight class="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>
    </section>

    <!-- 60-Second Architecture Cheat Sheet for Newbies -->
    <section class="rounded-xl border bg-surface p-5 shadow-panel space-y-3">
      <div>
        <h2 class="text-xs font-semibold uppercase tracking-[0.12em] text-fg-tertiary">
          How OLAP Reaver Works (60-Second Cheat Sheet)
        </h2>
      </div>
      <div class="grid grid-cols-1 gap-4 md:grid-cols-3 text-xs">
        <div class="space-y-1">
          <div class="flex items-center gap-1.5 font-semibold text-foreground">
            <Database class="h-3.5 w-3.5 text-primary" />
            1. Datasource Connection
          </div>
          <p class="leading-relaxed text-fg-secondary">
            Points to your warehouse (ClickHouse, StarRocks, Doris, DuckDB, or Polaris Iceberg). Data stays in your warehouse; nothing is copied into proprietary storage.
          </p>
        </div>
        <div class="space-y-1">
          <div class="flex items-center gap-1.5 font-semibold text-foreground">
            <Boxes class="h-3.5 w-3.5 text-primary" />
            2. Semantic Cube
          </div>
          <p class="leading-relaxed text-fg-secondary">
            Maps your Fact table (numbers to sum/count), Dimensions (Product, Time, Store hierarchies), and row-level security once in YAML so every BI tool gets the exact same numbers.
          </p>
        </div>
        <div class="space-y-1">
          <div class="flex items-center gap-1.5 font-semibold text-foreground">
            <Terminal class="h-3.5 w-3.5 text-primary" />
            3. Pivot, Excel &amp; AI
          </div>
          <p class="leading-relaxed text-fg-secondary">
            Explore visually with drag-and-drop Pivot Builder, download live Excel <code class="font-mono">.odc</code> or <code class="font-mono">.xlsx</code> files, or connect Claude MCP &amp; DBeaver PG-Wire.
          </p>
        </div>
      </div>
    </section>
  </div>
</template>
