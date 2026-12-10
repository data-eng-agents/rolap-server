<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { useRouter } from 'vue-router'
import {
  Layers, RefreshCw, ShieldCheck, AlertTriangle, Play, Ban,
  ExternalLink, CheckCircle2, Clock, FileCode2, AlertCircle,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Input from '@/components/ui/input.vue'
import { invoke } from '@/lib/tauri'
import { buildLogCorrelationRoute } from '@/lib/auditManager'
import {
  ICEBERG_ACTION_OPTIONS,
  TASK_STATUS_OPTIONS,
  isTaskActive,
  mapTaskPage,
  parseCheckpointSummary,
  summarizeSnapshotHealth,
  taskStatusLabel,
  validateMaintenanceParams,
  type DurableTask,
  type IcebergMaintenanceAction,
  type IcebergMaintenancePlanResult,
  type IcebergSnapshotItem,
  type IcebergTableItem,
  type TaskPage,
  type TaskPageWire,
  type TaskStatusName,
} from '@/lib/lakehouseTasks'
import { useToast } from '@/composables/useToast'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'

const router = useRouter()
const toast = useToast()
const { setBreadcrumbs } = useBreadcrumbs()

// --- Catalog & Snapshots state ---------------------------------------------
const datasources = ref<Array<{ name: string; dialect: string; database: string }>>([])
const selectedDatasource = ref<string>('')
const tables = ref<IcebergTableItem[]>([])
const catalogNote = ref<string | null>(null)
const selectedTable = ref<string>('')
const snapshots = ref<IcebergSnapshotItem[]>([])
const loadingCatalog = ref(false)
const loadingSnapshots = ref(false)
const snapshotError = ref<string | null>(null)

// --- Guarded Maintenance form state ----------------------------------------
const action = ref<IcebergMaintenanceAction>('compact_data_files')
const olderThanHours = ref(168)
const retainLast = ref(5)
const targetFileSizeMb = ref(256)
const forceOverride = ref(false)
const previewLoading = ref(false)
const executeLoading = ref(false)
const dryRunPlan = ref<IcebergMaintenancePlanResult | null>(null)
const confirmOpen = ref(false)

// --- Durable Tasks state ---------------------------------------------------
const taskPage = ref<TaskPage | null>(null)
const taskStatusFilter = ref<'' | TaskStatusName>('')
const loadingTasks = ref(false)
const taskError = ref<string | null>(null)
const cancellingTaskId = ref<string | null>(null)
const expandedTaskId = ref<string | null>(null)
let pollTimer: ReturnType<typeof setInterval> | null = null

const validation = computed(() =>
  validateMaintenanceParams({
    action: action.value,
    table: selectedTable.value,
    olderThanHours: Number(olderThanHours.value),
    retainLast: Number(retainLast.value),
    targetFileSizeMb: Number(targetFileSizeMb.value),
    forceOverride: forceOverride.value,
  }),
)

const snapshotHealth = computed(() => summarizeSnapshotHealth(snapshots.value))
const tasks = computed(() => taskPage.value?.entries ?? [])
const activeTaskCount = computed(() =>
  tasks.value.filter((t) => isTaskActive(t.status)).length,
)

const statusColorClass = (status: string) => {
  if (status === 'succeeded') return 'text-success'
  if (status === 'failed') return 'text-destructive'
  if (status === 'cancelled' || status === 'stale_recovered') return 'text-warning'
  if (status === 'running' || status === 'queued') return 'text-primary'
  return 'text-muted-foreground'
}

const formatEpochMs = (ms: number | null) => {
  if (ms === null || !Number.isFinite(ms)) return '—'
  return new Date(ms).toISOString().replace('T', ' ').slice(0, 19)
}

const formatIso = (iso: string) => (iso ? iso.replace('T', ' ').replace('Z', '') : '—')

const loadCatalog = async () => {
  loadingCatalog.value = true
  try {
    const res = await invoke<{
      datasource: string | null
      datasources?: Array<{ name: string; dialect: string; database: string }>
      tables?: IcebergTableItem[]
      note?: string
    }>('list_iceberg_tables', {
      datasource: selectedDatasource.value || null,
    })
    datasources.value = res.datasources ?? []
    if (!selectedDatasource.value && res.datasource) {
      selectedDatasource.value = res.datasource
    }
    tables.value = res.tables ?? []
    catalogNote.value = res.note ?? null
    if (!selectedTable.value && tables.value.length > 0) {
      selectedTable.value = tables.value[0].full_name
      void loadSnapshots()
    }
  } catch (e: any) {
    catalogNote.value = String(e?.message ?? e)
  } finally {
    loadingCatalog.value = false
  }
}

const loadSnapshots = async () => {
  const tbl = selectedTable.value.trim()
  if (!tbl) return
  loadingSnapshots.value = true
  snapshotError.value = null
  try {
    const res = await invoke<{ snapshots?: IcebergSnapshotItem[] }>(
      'list_iceberg_snapshots',
      {
        datasource: selectedDatasource.value || null,
        table: tbl,
      },
    )
    snapshots.value = res.snapshots ?? []
  } catch (e: any) {
    snapshotError.value = String(e?.message ?? e)
    snapshots.value = []
  } finally {
    loadingSnapshots.value = false
  }
}

const loadTasks = async (targetPage = taskPage.value?.page ?? 0) => {
  loadingTasks.value = true
  try {
    const res = await invoke<TaskPageWire>('list_tasks', {
      filter: {
        status: taskStatusFilter.value || null,
        page: targetPage,
        pageSize: 25,
      },
    })
    taskPage.value = mapTaskPage(res)
    taskError.value = null
  } catch (e: any) {
    taskError.value = String(e?.message ?? e)
  } finally {
    loadingTasks.value = false
  }
}

const previewDryRun = async () => {
  if (!validation.value.valid) return
  previewLoading.value = true
  try {
    const res = await invoke<IcebergMaintenancePlanResult>('run_iceberg_maintenance', {
      payload: {
        datasource: selectedDatasource.value || null,
        table: selectedTable.value.trim(),
        action: action.value,
        dry_run: true,
        confirm: false,
        older_than_hours: Number(olderThanHours.value),
        retain_last: Number(retainLast.value),
        target_file_size_mb: Number(targetFileSizeMb.value),
        force_override: forceOverride.value,
      },
    })
    dryRunPlan.value = res
    toast.success('Dry-run plan generated')
  } catch (e: any) {
    toast.error(`Dry-run validation failed: ${String(e?.message ?? e)}`)
  } finally {
    previewLoading.value = false
  }
}

const openExecuteConfirm = async () => {
  if (!validation.value.valid) return
  if (!dryRunPlan.value || dryRunPlan.value.table !== selectedTable.value.trim() || dryRunPlan.value.action !== action.value) {
    await previewDryRun()
  }
  if (dryRunPlan.value?.safeguard_ok !== false && validation.value.valid) {
    confirmOpen.value = true
  }
}

const confirmExecute = async () => {
  executeLoading.value = true
  try {
    const res = await invoke<IcebergMaintenancePlanResult>('run_iceberg_maintenance', {
      payload: {
        datasource: selectedDatasource.value || null,
        table: selectedTable.value.trim(),
        action: action.value,
        dry_run: false,
        confirm: true,
        older_than_hours: Number(olderThanHours.value),
        retain_last: Number(retainLast.value),
        target_file_size_mb: Number(targetFileSizeMb.value),
        force_override: forceOverride.value,
      },
    })
    confirmOpen.value = false
    const label = res.task?.task_id ? `Task ${res.task.task_id.slice(0, 8)}` : selectedTable.value
    toast.success(`Maintenance task queued (${label})`)
    await loadTasks(0)
  } catch (e: any) {
    toast.error(`Failed to start maintenance task: ${String(e?.message ?? e)}`)
  } finally {
    executeLoading.value = false
  }
}

const handleCancelTask = async (task: DurableTask) => {
  cancellingTaskId.value = task.taskId
  try {
    await invoke('cancel_task', {
      taskId: task.taskId,
      reason: 'Cancelled from Lakehouse Console',
    })
    toast.success(`Task ${task.taskId.slice(0, 8)} cancelled`)
    await loadTasks(taskPage.value?.page ?? 0)
  } catch (e: any) {
    toast.error(`Cancel failed: ${String(e?.message ?? e)}`)
  } finally {
    cancellingTaskId.value = null
  }
}

const inspectInLogs = (requestId: string) => {
  void router.push(buildLogCorrelationRoute(requestId, { tab: 'events', source: 'server' }))
}

const refreshAll = async () => {
  await Promise.all([loadCatalog(), loadTasks(0)])
  if (selectedTable.value.trim()) {
    await loadSnapshots()
  }
}

onMounted(() => {
  setBreadcrumbs([{ label: 'Lakehouse Maintenance' }])
  void loadCatalog()
  void loadTasks(0)
  pollTimer = setInterval(() => {
    if (activeTaskCount.value > 0 && !loadingTasks.value) {
      void loadTasks(taskPage.value?.page ?? 0)
    }
  }, 3000)
})

onUnmounted(() => {
  if (pollTimer) {
    clearInterval(pollTimer)
    pollTimer = null
  }
})
</script>

<template>
  <div class="space-y-4">
    <!-- Header -->
    <div class="flex items-center justify-between gap-4 flex-wrap">
      <div>
        <h1 class="flex items-center gap-2 text-lg font-semibold tracking-tight">
          <Layers class="h-5 w-5" /> Lakehouse Maintenance &amp; Durable Tasks
        </h1>
        <p class="text-sm text-muted-foreground">
          Iceberg snapshot health, guarded compaction dry-runs, and restart-safe background jobs
        </p>
      </div>
      <div class="flex items-center gap-2">
        <span class="text-xs text-muted-foreground">
          {{ tables.length }} tables · {{ taskPage?.total ?? 0 }} tasks
        </span>
        <Button variant="outline" size="sm" class="h-8 px-2 text-xs" @click="refreshAll">
          <RefreshCw
            class="mr-1 h-3.5 w-3.5"
            :class="{ 'animate-spin': loadingCatalog || loadingTasks }"
          />
          Refresh
        </Button>
      </div>
    </div>

    <div class="grid gap-4 lg:grid-cols-2">
      <!-- Left: Iceberg Catalog & Snapshots -->
      <Card class="p-4 space-y-3">
        <div class="flex items-center justify-between gap-2">
          <h2 class="text-sm font-semibold">Iceberg Table &amp; Snapshot Inspector</h2>
          <span
            class="rounded px-2 py-0.5 text-[11px] font-medium"
            :class="{
              'bg-success/10 text-success': snapshotHealth.tier === 'healthy',
              'bg-warning/10 text-warning': snapshotHealth.tier !== 'healthy',
            }"
          >
            {{ snapshotHealth.count }} snapshots
          </span>
        </div>

        <div class="grid gap-2 sm:grid-cols-2">
          <div>
            <label class="text-xs font-medium mb-1 block" for="lh-datasource">Datasource</label>
            <select
              id="lh-datasource"
              v-model="selectedDatasource"
              class="h-8 w-full rounded border bg-background px-2 text-xs"
              @change="loadCatalog()"
            >
              <option value="">Auto-detect lakehouse</option>
              <option v-for="ds in datasources" :key="ds.name" :value="ds.name">
                {{ ds.name }} ({{ ds.dialect }})
              </option>
            </select>
          </div>
          <div>
            <label class="text-xs font-medium mb-1 block" for="lh-table-pick">Discovered table</label>
            <select
              id="lh-table-pick"
              v-model="selectedTable"
              class="h-8 w-full rounded border bg-background px-2 text-xs"
              @change="loadSnapshots()"
            >
              <option value="" disabled>Select or type table below</option>
              <option v-for="tbl in tables" :key="tbl.full_name" :value="tbl.full_name">
                {{ tbl.full_name }}
              </option>
            </select>
          </div>
        </div>

        <div class="flex items-end gap-2">
          <div class="flex-1">
            <label class="text-xs font-medium mb-1 block" for="lh-table-input">Target table identifier</label>
            <Input
              id="lh-table-input"
              v-model="selectedTable"
              class="h-8 text-xs font-mono"
              placeholder="catalog.schema.table"
            />
          </div>
          <Button
            variant="outline"
            size="sm"
            class="h-8 px-3 text-xs whitespace-nowrap"
            :disabled="!selectedTable.trim() || loadingSnapshots"
            @click="loadSnapshots"
          >
            Inspect snapshots
          </Button>
        </div>

        <p v-if="catalogNote" class="text-[11px] text-muted-foreground">
          {{ catalogNote }}
        </p>

        <div
          v-if="snapshotError"
          class="flex items-start gap-2 rounded border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
        >
          <AlertCircle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span>{{ snapshotError }}</span>
        </div>

        <div class="rounded border bg-muted/20 px-3 py-2 text-xs text-muted-foreground">
          {{ snapshotHealth.summaryText }}
          <span v-if="snapshotHealth.latestIso" class="ml-1 font-mono text-[10px]">
            (latest: {{ formatIso(snapshotHealth.latestIso) }})
          </span>
        </div>

        <div class="max-h-56 overflow-auto rounded border">
          <table class="w-full text-xs">
            <thead class="bg-muted/40 sticky top-0">
              <tr class="text-left">
                <th class="px-2 py-1.5 font-medium">Seq</th>
                <th class="px-2 py-1.5 font-medium">Snapshot ID</th>
                <th class="px-2 py-1.5 font-medium">Timestamp (UTC)</th>
                <th class="px-2 py-1.5 font-medium">Manifest List</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="snap in snapshots" :key="snap.snapshot_id" class="border-t">
                <td class="px-2 py-1.5 font-mono text-[11px]">{{ snap.sequence_number ?? '—' }}</td>
                <td class="px-2 py-1.5 font-mono text-[11px]">{{ snap.snapshot_id }}</td>
                <td class="px-2 py-1.5 font-mono text-[11px] text-muted-foreground whitespace-nowrap">
                  {{ formatEpochMs(snap.timestamp_ms) }}
                </td>
                <td class="px-2 py-1.5 font-mono text-[10px] text-muted-foreground truncate max-w-[12rem]" :title="snap.manifest_list">
                  {{ snap.manifest_list || '—' }}
                </td>
              </tr>
              <tr v-if="!snapshots.length">
                <td colspan="4" class="px-3 py-6 text-center text-muted-foreground">
                  Select a table and click Inspect snapshots.
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </Card>

      <!-- Right: Guarded Maintenance Planner -->
      <Card class="p-4 space-y-3">
        <div class="flex items-center justify-between gap-2">
          <h2 class="flex items-center gap-1.5 text-sm font-semibold">
            <ShieldCheck class="h-4 w-4 text-primary" /> Guarded Maintenance Plan
          </h2>
          <span class="text-[11px] text-muted-foreground">Dry-run required before execute</span>
        </div>

        <div>
          <label class="text-xs font-medium mb-1 block" for="lh-action">Operation</label>
          <select
            id="lh-action"
            v-model="action"
            class="h-8 w-full rounded border bg-background px-2 text-xs"
          >
            <option v-for="opt in ICEBERG_ACTION_OPTIONS" :key="opt.value" :value="opt.value">
              {{ opt.label }}
            </option>
          </select>
          <p class="mt-1 text-[11px] text-muted-foreground">
            {{ ICEBERG_ACTION_OPTIONS.find((o) => o.value === action)?.description }}
          </p>
        </div>

        <div class="grid gap-3 sm:grid-cols-3">
          <div v-if="action === 'compact_data_files'">
            <label class="text-xs font-medium mb-1 block" for="lh-target-mb">Target size (MB)</label>
            <Input
              id="lh-target-mb"
              v-model.number="targetFileSizeMb"
              type="number"
              min="16"
              max="4096"
              class="h-8 text-xs font-mono"
            />
          </div>
          <div v-if="action === 'expire_snapshots' || action === 'remove_orphan_files'">
            <label class="text-xs font-medium mb-1 block" for="lh-older-hours">
              Older than (hours)
            </label>
            <Input
              id="lh-older-hours"
              v-model.number="olderThanHours"
              type="number"
              min="0"
              class="h-8 text-xs font-mono"
            />
          </div>
          <div v-if="action === 'expire_snapshots'">
            <label class="text-xs font-medium mb-1 block" for="lh-retain-last">Retain last</label>
            <Input
              id="lh-retain-last"
              v-model.number="retainLast"
              type="number"
              min="1"
              class="h-8 text-xs font-mono"
            />
          </div>
        </div>

        <label
          v-if="action === 'expire_snapshots' && olderThanHours < 24"
          class="flex items-center gap-2 text-xs text-warning"
        >
          <input v-model="forceOverride" type="checkbox" />
          Override 24h snapshot safety floor
        </label>

        <div
          v-if="validation.errors.length > 0"
          class="space-y-1 rounded border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
        >
          <div v-for="err in validation.errors" :key="err">{{ err }}</div>
        </div>
        <div
          v-else-if="validation.warnings.length > 0"
          class="space-y-1 rounded border border-warning/40 bg-warning/10 px-3 py-2 text-xs text-warning"
        >
          <div v-for="w in validation.warnings" :key="w" class="flex items-center gap-1.5">
            <AlertTriangle class="h-3.5 w-3.5 shrink-0" />
            <span>{{ w }}</span>
          </div>
        </div>

        <div class="flex items-center gap-2 flex-wrap">
          <Button
            variant="outline"
            size="sm"
            class="h-8 px-3 text-xs"
            data-testid="lakehouse-dry-run"
            :disabled="!validation.valid || previewLoading"
            @click="previewDryRun"
          >
            <FileCode2 class="mr-1.5 h-3.5 w-3.5" /> Preview dry-run SQL
          </Button>
          <Button
            size="sm"
            class="h-8 px-3 text-xs"
            data-testid="lakehouse-execute"
            :disabled="!validation.valid || executeLoading"
            @click="openExecuteConfirm"
          >
            <Play class="mr-1.5 h-3.5 w-3.5" /> Execute maintenance…
          </Button>
        </div>

        <div v-if="dryRunPlan" class="space-y-1.5 rounded border bg-muted/30 p-3">
          <div class="flex items-center justify-between text-[11px] font-medium">
            <span>Dry-run SQL plan ({{ dryRunPlan.action }})</span>
            <span class="text-success flex items-center gap-1">
              <CheckCircle2 class="h-3 w-3" /> Safeguard check passed
            </span>
          </div>
          <pre
            v-for="(stmt, idx) in dryRunPlan.plan_sql ?? []"
            :key="idx"
            class="overflow-auto rounded bg-background p-2 font-mono text-[10px] leading-relaxed"
          >{{ stmt }}</pre>
        </div>
      </Card>
    </div>

    <!-- Bottom: Durable Task Engine Queue -->
    <Card class="p-4 space-y-3">
      <div class="flex items-center justify-between gap-3 flex-wrap">
        <div>
          <h2 class="text-sm font-semibold">Durable Task Queue</h2>
          <p class="text-xs text-muted-foreground">
            Idempotent, lease-tracked operations persisted in the control metadata store
          </p>
        </div>
        <div class="flex items-center gap-2">
          <select
            v-model="taskStatusFilter"
            class="h-8 rounded border bg-background px-2 text-xs"
            aria-label="Filter task status"
            @change="loadTasks(0)"
          >
            <option v-for="opt in TASK_STATUS_OPTIONS" :key="opt.value" :value="opt.value">
              {{ opt.label }}
            </option>
          </select>
        </div>
      </div>

      <div
        v-if="taskError"
        class="flex items-start gap-2 rounded border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
      >
        <AlertCircle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
        <span>Could not load durable tasks: {{ taskError }}</span>
      </div>

      <table class="w-full text-xs">
        <thead class="bg-muted/40">
          <tr class="text-left">
            <th class="px-3 py-2 font-medium">Created</th>
            <th class="px-2 py-2 font-medium">Task</th>
            <th class="px-2 py-2 font-medium">Target</th>
            <th class="px-2 py-2 font-medium">Status</th>
            <th class="w-[9rem] px-2 py-2 font-medium">Progress</th>
            <th class="px-2 py-2 font-medium">Checkpoint / Error</th>
            <th class="px-2 py-2 text-right font-medium">Actions</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="task in tasks"
            :key="task.taskId"
            class="border-t align-top hover:bg-accent/30 cursor-pointer"
            @click="expandedTaskId = expandedTaskId === task.taskId ? null : task.taskId"
          >
            <td class="px-3 py-2 font-mono text-[11px] text-muted-foreground whitespace-nowrap">
              {{ formatIso(task.createdAt) }}
            </td>
            <td class="px-2 py-2 font-mono text-[11px]">{{ task.taskType }}</td>
            <td class="px-2 py-2 truncate max-w-[14rem]" :title="task.target">{{ task.target || '—' }}</td>
            <td class="px-2 py-2">
              <span class="inline-flex items-center gap-1 font-medium" :class="statusColorClass(task.status)">
                <Clock v-if="isTaskActive(task.status)" class="h-3 w-3 animate-pulse" />
                {{ taskStatusLabel(task.status) }}
              </span>
            </td>
            <td class="px-2 py-2">
              <div class="flex items-center gap-2">
                <div class="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                  <div class="h-full bg-primary transition-all" :style="{ width: `${task.progressPct}%` }" />
                </div>
                <span class="font-mono text-[10px] tabular-nums">{{ task.progressPct }}%</span>
              </div>
            </td>
            <td class="px-2 py-2">
              <div v-if="task.errorMessage" class="text-[11px] text-destructive">{{ task.errorMessage }}</div>
              <div v-else class="font-mono text-[11px] text-muted-foreground">
                {{ parseCheckpointSummary(task.checkpointJson) }}
              </div>
              <pre
                v-if="expandedTaskId === task.taskId && task.checkpointJson"
                class="mt-1.5 max-h-40 overflow-auto rounded bg-muted/60 p-2 font-mono text-[10px]"
              >{{ task.checkpointJson }}</pre>
            </td>
            <td class="px-2 py-2 text-right whitespace-nowrap" @click.stop>
              <div class="inline-flex items-center gap-1.5">
                <Button
                  v-if="isTaskActive(task.status)"
                  variant="destructive"
                  size="sm"
                  class="h-7 px-2 text-[11px]"
                  :disabled="cancellingTaskId === task.taskId"
                  @click="handleCancelTask(task)"
                >
                  <Ban class="mr-1 h-3 w-3" /> Cancel
                </Button>
                <button
                  v-if="task.requestId"
                  type="button"
                  class="inline-flex items-center gap-1 rounded border bg-background px-2 py-1 text-[10px] font-medium hover:bg-accent"
                  @click="inspectInLogs(task.requestId)"
                >
                  <ExternalLink class="h-3 w-3" /> Logs
                </button>
              </div>
            </td>
          </tr>
          <tr v-if="!tasks.length && !taskError">
            <td colspan="7" class="px-3 py-8 text-center text-muted-foreground">
              No durable background tasks recorded yet.
            </td>
          </tr>
        </tbody>
      </table>
    </Card>

    <!-- Explicit execution confirmation dialog -->
    <div
      v-if="confirmOpen"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      @click.self="confirmOpen = false"
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Confirm Iceberg maintenance"
        class="w-full max-w-lg rounded-lg border bg-background p-4 shadow-lg space-y-3"
      >
        <h2 class="text-sm font-semibold">Confirm Iceberg Maintenance</h2>
        <p class="text-xs text-muted-foreground">
          You are about to queue a durable background task for
          <span class="font-mono text-foreground">{{ selectedTable }}</span>
          ({{ ICEBERG_ACTION_OPTIONS.find((o) => o.value === action)?.label }}).
        </p>
        <div v-if="dryRunPlan?.plan_sql?.length" class="space-y-1">
          <div class="text-[11px] font-medium">SQL plan</div>
          <pre
            v-for="(stmt, idx) in dryRunPlan.plan_sql"
            :key="idx"
            class="overflow-auto rounded border bg-muted/40 p-2 font-mono text-[10px]"
          >{{ stmt }}</pre>
        </div>
        <div class="flex justify-end gap-2 pt-1">
          <Button variant="outline" size="sm" @click="confirmOpen = false">Cancel</Button>
          <Button
            size="sm"
            data-testid="lakehouse-confirm-execute"
            :disabled="executeLoading"
            @click="confirmExecute"
          >
            Confirm &amp; Queue Task
          </Button>
        </div>
      </div>
    </div>
  </div>
</template>
