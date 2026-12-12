<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Database,
  KeyRound,
  Lock,
  RefreshCw,
  Save,
  TestTube,
  Wand2,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import { useToast } from '@/composables/useToast'
import {
  dbTypeLabel,
  type ConnectionDraft,
  type SupportedDbType,
} from '@/lib/connectionPresets'
import { invoke, isTauriRuntime } from '@/lib/tauri'
import {
  buildDraftForEngine,
  CONNECTION_ENGINE_CATALOG,
  validateConnectionDraft,
} from '@/lib/wizardFlows'
import { useConnectionsStore } from '@/stores/connections'
import { useLicenseStore } from '@/stores/license'

const router = useRouter()
const toast = useToast()
const connStore = useConnectionsStore()
const licenseStore = useLicenseStore()
const { setBreadcrumbs } = useBreadcrumbs()

type Step = 1 | 2 | 3
const step = ref<Step>(1)
const selectedType = ref<SupportedDbType>('clickhouse')
const form = ref<ConnectionDraft>(buildDraftForEngine('clickhouse'))
const showAdvanced = ref(false)
const setAsActive = ref(true)
const allowConfigStorage = ref(false)
const showConfigStorageOptIn = ref(false)

const probingHost = ref(false)
const hostProbeStatus = ref<{ ok: boolean; message: string } | null>(null)

const saving = ref(false)
const verifyingSaved = ref(false)
const savedState = ref<{
  savedName: string
  verifiedOk: boolean | null
  verifyMessage: string | null
} | null>(null)

const currentGuide = computed(
  () =>
    CONNECTION_ENGINE_CATALOG.find((g) => g.type === selectedType.value) ??
    CONNECTION_ENGINE_CATALOG[0],
)

const draftCheck = computed(() => validateConnectionDraft(form.value))
const isSqlHttpEngine = computed(
  () => form.value.type === 'starrocks' || form.value.type === 'doris',
)
const isIcebergRest = computed(() => form.value.type === 'iceberg_rest')
const selectedEngineUnlocked = computed(() => licenseStore.supportsEngine(selectedType.value))
const selectedRequiredTier = computed(() => licenseStore.engineRequirement(selectedType.value))

const engineTierBadge = (engineType: SupportedDbType) => {
  const req = licenseStore.engineRequirement(engineType)
  if (req === 'community') return { label: 'Free forever', unlocked: true }
  if (licenseStore.supportsEngine(engineType)) {
    return { label: req === 'enterprise' ? 'Enterprise · Unlocked' : 'Pro · Unlocked', unlocked: true }
  }
  return { label: req === 'enterprise' ? 'Enterprise / Trial' : 'Pro / Trial', unlocked: false }
}

const pickEngine = (engineType: SupportedDbType, advance = false) => {
  selectedType.value = engineType
  const existingNames = connStore.connections.map((c) => c.name)
  form.value = buildDraftForEngine(engineType, existingNames)
  showAdvanced.value = engineType === 'iceberg_rest'
  hostProbeStatus.value = null
  savedState.value = null
  if (advance) {
    step.value = 2
  }
}

const setOption = (key: string, value: string) => {
  form.value.options = {
    ...form.value.options,
    [key]: value,
  }
}

const probeHostReachability = async () => {
  if (!isTauriRuntime()) {
    hostProbeStatus.value = {
      ok: false,
      message: 'Live TCP/HTTP probes require the desktop runtime.',
    }
    return
  }
  probingHost.value = true
  hostProbeStatus.value = null
  try {
    await invoke('probe_connection', {
      host: form.value.host,
      port: Number(form.value.port) || 8123,
      user: form.value.user || null,
      password: form.value.password || null,
      database: form.value.database || null,
    })
    hostProbeStatus.value = {
      ok: true,
      message: `Endpoint ${form.value.host}:${form.value.port} answered HTTP health check.`,
    }
    toast.success('Host reachable')
  } catch (e: any) {
    const msg = typeof e === 'string' ? e : e?.message || 'Host probe failed'
    hostProbeStatus.value = { ok: false, message: msg }
    toast.error(msg)
  } finally {
    probingHost.value = false
  }
}

const saveAndVerify = async (runVerify: boolean) => {
  if (!draftCheck.value.valid) {
    toast.error(draftCheck.value.errors[0] || 'Fix validation errors before saving')
    return
  }
  if (!isTauriRuntime()) {
    toast.error('Saving connections into OlapAssist.yaml requires the desktop runtime.')
    return
  }

  saving.value = true
  try {
    await connStore.save(form.value, undefined, allowConfigStorage.value)
    const savedName = form.value.name.trim()
    if (setAsActive.value) {
      await connStore.setActive(savedName)
    }

    let verifiedOk: boolean | null = null
    let verifyMessage: string | null = null
    if (runVerify) {
      verifyingSaved.value = true
      try {
        await connStore.test(savedName)
        verifiedOk = true
        verifyMessage = `Connected and verified "${savedName}" via ${dbTypeLabel(form.value.type)}.`
        toast.success('Connection saved and verified')
      } catch (e: any) {
        verifiedOk = false
        verifyMessage = typeof e === 'string' ? e : e?.message || 'Verification probe failed'
        toast.error(`Saved "${savedName}", but verification failed: ${verifyMessage}`)
      } finally {
        verifyingSaved.value = false
      }
    } else {
      toast.success(`Saved "${savedName}"`)
    }

    savedState.value = {
      savedName,
      verifiedOk,
      verifyMessage,
    }
  } catch (e: any) {
    const msg = typeof e === 'string' ? e : e?.message || 'Failed to save connection'
    if (msg.toLowerCase().includes('keychain')) {
      showConfigStorageOptIn.value = true
    } else if (
      msg.toLowerCase().includes('requires olapassist') ||
      msg.toLowerCase().includes('requires olap reaver') ||
      msg.toLowerCase().includes('license')
    ) {
      licenseStore.openLicenseModal(msg)
    }
    toast.error(msg)
  } finally {
    saving.value = false
  }
}

const retestSaved = async () => {
  if (!savedState.value) return
  verifyingSaved.value = true
  try {
    await connStore.test(savedState.value.savedName)
    savedState.value = {
      ...savedState.value,
      verifiedOk: true,
      verifyMessage: `Verified "${savedState.value.savedName}" is reachable.`,
    }
    toast.success('Connection OK')
  } catch (e: any) {
    const msg = typeof e === 'string' ? e : e?.message || 'Probe failed'
    savedState.value = {
      ...savedState.value,
      verifiedOk: false,
      verifyMessage: msg,
    }
    toast.error(msg)
  } finally {
    verifyingSaved.value = false
  }
}

onMounted(() => {
  setBreadcrumbs([
    { label: 'Connections', to: '/connections' },
    { label: 'New Connection Wizard' },
  ])
  void connStore.ensureLoaded()
  void licenseStore.ensureLoaded()
})
</script>

<template>
  <div class="mx-auto flex w-full max-w-4xl flex-col gap-5">
    <!-- Header -->
    <div class="flex flex-wrap items-end justify-between gap-3">
      <div>
        <p class="text-[10px] font-semibold uppercase tracking-[0.14em] text-fg-tertiary">Setup</p>
        <h1 class="mt-0.5 text-xl font-semibold tracking-tight">New Connection Wizard</h1>
        <p class="mt-0.5 text-xs text-fg-tertiary">
          Choose your engine, enter endpoint credentials, verify connectivity, and jump straight into building a Cube.
        </p>
      </div>
      <Button
        variant="outline"
        size="sm"
        class="h-8 whitespace-nowrap px-3 text-xs"
        @click="router.push('/connections')"
      >
        All Connections
      </Button>
    </div>

    <!-- Stepper Bar -->
    <nav
      aria-label="Connection wizard steps"
      class="grid grid-cols-3 overflow-hidden rounded-xl border bg-surface text-xs shadow-panel"
    >
      <button
        type="button"
        @click="step = 1"
        class="flex items-center justify-center gap-2 border-b-2 px-3 py-3 font-medium transition-colors"
        :class="
          step === 1
            ? 'border-primary bg-background text-foreground'
            : 'border-transparent text-muted-foreground hover:text-foreground'
        "
      >
        <span class="font-mono text-[11px] text-primary">01</span>
        <span class="truncate">Choose Engine</span>
      </button>
      <button
        type="button"
        @click="step = 2"
        class="flex items-center justify-center gap-2 border-b-2 px-3 py-3 font-medium transition-colors"
        :class="
          step === 2
            ? 'border-primary bg-background text-foreground'
            : 'border-transparent text-muted-foreground hover:text-foreground'
        "
      >
        <span class="font-mono text-[11px] text-primary">02</span>
        <span class="truncate">Endpoint &amp; Credentials</span>
      </button>
      <button
        type="button"
        @click="step = 3"
        class="flex items-center justify-center gap-2 border-b-2 px-3 py-3 font-medium transition-colors"
        :class="
          step === 3
            ? 'border-primary bg-background text-foreground'
            : 'border-transparent text-muted-foreground hover:text-foreground'
        "
      >
        <span class="font-mono text-[11px] text-primary">03</span>
        <span class="truncate">Test &amp; Save</span>
      </button>
    </nav>

    <!-- STEP 1: Engine Selector Cards -->
    <section v-if="step === 1" class="space-y-4">
      <div class="grid grid-cols-1 gap-3 md:grid-cols-2">
        <button
          v-for="eng in CONNECTION_ENGINE_CATALOG"
          :key="eng.type"
          type="button"
          :data-testid="`engine-card-${eng.type}`"
          @click="pickEngine(eng.type, true)"
          class="flex flex-col justify-between gap-2 rounded-xl border p-4 text-left shadow-panel transition-colors hover:border-primary hover:bg-surface-2"
          :class="
            selectedType === eng.type
              ? 'border-primary bg-surface'
              : 'border-border bg-surface'
          "
        >
          <div class="space-y-1.5">
            <div class="flex items-center justify-between gap-2">
              <span class="flex items-center gap-2 text-sm font-semibold text-foreground">
                <Database class="h-4 w-4 text-primary" />
                {{ eng.label }}
              </span>
              <span class="flex items-center gap-1.5 font-mono text-[11px] text-fg-tertiary tabular-nums">
                <span
                  class="rounded border px-1.5 py-0.5 font-sans text-[10px] font-semibold"
                  :class="
                    engineTierBadge(eng.type).unlocked
                      ? 'border-success/30 bg-success/10 text-success'
                      : 'border-primary/30 bg-primary-soft/60 text-primary'
                  "
                >
                  {{ engineTierBadge(eng.type).label }}
                </span>
                {{ eng.defaultPort > 0 ? `Port ${eng.defaultPort}` : 'Embedded' }}
              </span>
            </div>
            <p class="text-xs leading-relaxed text-fg-secondary">{{ eng.tagline }}</p>
          </div>
          <p class="border-t border-border/60 pt-2 text-[11px] text-fg-tertiary">
            {{ eng.whenToUse }}
          </p>
        </button>
      </div>
    </section>

    <!-- STEP 2: Endpoint & Credentials Form -->
    <section v-else-if="step === 2" class="space-y-4">
      <!-- Tier Lock Callout when selected engine requires Pro / Enterprise -->
      <div
        v-if="!selectedEngineUnlocked"
        data-testid="wizard-license-callout"
        class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-primary/30 bg-primary-soft/50 px-4 py-3 text-xs"
      >
        <div class="flex items-start gap-2.5">
          <Lock class="mt-0.5 h-4 w-4 shrink-0 text-primary" />
          <div>
            <p class="font-semibold text-foreground">
              {{ currentGuide.label }} requires OLAP Reaver
              {{ selectedRequiredTier === 'enterprise' ? 'Enterprise' : 'Pro' }}
              (ClickHouse remains free forever)
            </p>
            <p class="text-fg-secondary">
              {{
                licenseStore.snapshot.trial_eligible
                  ? 'Start a one-time 14-day free trial or activate a license key in-place before saving.'
                  : 'One-time trial already claimed on this machine. Activate a license key to save paid connectors.'
              }}
            </p>
          </div>
        </div>
        <div class="flex items-center gap-2">
          <Button
            size="sm"
            variant="outline"
            class="h-7 px-2.5 text-xs"
            @click="router.push('/plans')"
          >
            Compare Plans
          </Button>
          <Button
            size="sm"
            class="h-7 gap-1 px-2.5 text-xs"
            @click="
              licenseStore.openLicenseModal(
                `${currentGuide.label} connector requires ${selectedRequiredTier === 'enterprise' ? 'Enterprise' : 'Pro'} or an active 14-day trial.`,
              )
            "
          >
            <KeyRound class="h-3 w-3" />
            {{ licenseStore.snapshot.trial_eligible ? 'Start 14-day Trial / Key' : 'Enter License Key' }}
          </Button>
        </div>
      </div>

      <!-- Engine Guidance Banner -->
      <div class="rounded-xl border bg-surface-2/60 px-4 py-3 text-xs space-y-1">
        <div class="flex items-center justify-between gap-2">
          <span class="font-semibold text-foreground">{{ currentGuide.label }} Tips</span>
          <button
            type="button"
            class="text-[11px] font-medium text-primary hover:underline"
            @click="step = 1"
          >
            Change engine
          </button>
        </div>
        <ul class="list-disc space-y-0.5 pl-4 text-fg-secondary">
          <li v-for="hint in currentGuide.hints" :key="hint">{{ hint }}</li>
        </ul>
      </div>

      <!-- Warnings (e.g. localhost on ClickHouse Windows) -->
      <div
        v-for="w in draftCheck.warnings"
        :key="w"
        class="flex items-start gap-2 rounded-lg border border-warning/30 bg-warning/10 px-3.5 py-2.5 text-xs text-warning"
      >
        <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" />
        <span>{{ w }}</span>
      </div>

      <!-- Basic Connection Details -->
      <div class="rounded-xl border bg-surface p-5 shadow-panel space-y-4">
        <h2 class="text-sm font-semibold text-foreground">1. Connection Identity &amp; Host</h2>
        <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div class="space-y-1.5">
            <Label for="wiz-conn-name">Connection Name</Label>
            <Input id="wiz-conn-name" v-model="form.name" placeholder="clickhouse_prod" />
          </div>
          <div class="space-y-1.5">
            <Label for="wiz-conn-db">Default Database / Catalog</Label>
            <Input id="wiz-conn-db" v-model="form.database" placeholder="sales" />
          </div>
          <div class="space-y-1.5">
            <Label for="wiz-conn-host">
              {{ form.type === 'duckdb' ? 'DuckDB File Path or :memory:' : 'Host / IP Address' }}
            </Label>
            <Input id="wiz-conn-host" v-model="form.host" placeholder="127.0.0.1" class="font-mono" />
          </div>
          <div v-if="form.type !== 'duckdb'" class="space-y-1.5">
            <Label for="wiz-conn-port">Port</Label>
            <Input id="wiz-conn-port" type="number" v-model.number="form.port" class="font-mono tabular-nums" />
          </div>
        </div>

        <h2 class="border-t border-border/60 pt-4 text-sm font-semibold text-foreground">2. Credentials</h2>
        <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div class="space-y-1.5">
            <Label for="wiz-conn-user">Username</Label>
            <Input id="wiz-conn-user" v-model="form.user" placeholder="rolap" />
          </div>
          <div class="space-y-1.5">
            <Label for="wiz-conn-pw">Password (OS keychain or env:VAR_NAME — prefer read-only role)</Label>
            <Input
              id="wiz-conn-pw"
              type="password"
              v-model="form.password"
              placeholder="Optional for unauthenticated local dev, or env:CH_PASS"
              autocomplete="new-password"
            />
          </div>
        </div>

        <!-- Collapsible Advanced Options -->
        <div class="border-t border-border/60 pt-3">
          <button
            type="button"
            class="inline-flex items-center gap-1.5 text-xs font-medium text-fg-secondary hover:text-foreground"
            @click="showAdvanced = !showAdvanced"
          >
            <ChevronUp v-if="showAdvanced" class="h-3.5 w-3.5" />
            <ChevronDown v-else class="h-3.5 w-3.5" />
            Advanced Engine &amp; Schema Options
          </button>

          <div v-if="showAdvanced" class="mt-3 space-y-3 rounded-lg border bg-surface-2/40 p-3.5">
            <div class="space-y-1.5">
              <Label for="wiz-schema-file">Default Schema YAML Path (optional)</Label>
              <Input
                id="wiz-schema-file"
                v-model="form.schema_file"
                placeholder="schemas/examples/sales_cube.yaml"
                class="font-mono text-xs"
              />
            </div>

            <div v-if="isSqlHttpEngine" class="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div class="space-y-1.5">
                <Label for="wiz-opt-catalog">Engine Catalog</Label>
                <Input
                  id="wiz-opt-catalog"
                  :model-value="form.options.catalog ?? ''"
                  placeholder="default_catalog"
                  @update:model-value="setOption('catalog', String($event ?? ''))"
                />
              </div>
              <div class="space-y-1.5">
                <Label for="wiz-opt-fe-port">FE HTTP Port</Label>
                <Input
                  id="wiz-opt-fe-port"
                  :model-value="form.options.fe_http_port ?? ''"
                  placeholder="8030"
                  @update:model-value="setOption('fe_http_port', String($event ?? ''))"
                />
              </div>
            </div>

            <div v-if="isIcebergRest" class="space-y-3">
              <div class="space-y-1.5">
                <Label for="wiz-opt-cat-uri">Iceberg REST Catalog URI</Label>
                <Input
                  id="wiz-opt-cat-uri"
                  :model-value="form.options.catalog_uri ?? ''"
                  placeholder="http://127.0.0.1:8181/api/catalog"
                  class="font-mono text-xs"
                  @update:model-value="setOption('catalog_uri', String($event ?? ''))"
                />
              </div>
              <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <div class="space-y-1.5">
                  <Label for="wiz-opt-alias">Catalog Alias</Label>
                  <Input
                    id="wiz-opt-alias"
                    :model-value="form.options.catalog_alias ?? ''"
                    placeholder="lake"
                    @update:model-value="setOption('catalog_alias', String($event ?? ''))"
                  />
                </div>
                <div class="space-y-1.5">
                  <Label for="wiz-opt-s3-ep">S3 Endpoint</Label>
                  <Input
                    id="wiz-opt-s3-ep"
                    :model-value="form.options.s3_endpoint ?? ''"
                    placeholder="127.0.0.1:9005"
                    class="font-mono text-xs"
                    @update:model-value="setOption('s3_endpoint', String($event ?? ''))"
                  />
                </div>
                <div class="space-y-1.5">
                  <Label for="wiz-opt-s3-reg">S3 Region</Label>
                  <Input
                    id="wiz-opt-s3-reg"
                    :model-value="form.options.s3_region ?? ''"
                    placeholder="us-east-1"
                    @update:model-value="setOption('s3_region', String($event ?? ''))"
                  />
                </div>
              </div>
              <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div class="space-y-1.5">
                  <Label for="wiz-opt-ak">S3 Access Key Env Ref</Label>
                  <Input
                    id="wiz-opt-ak"
                    :model-value="form.options.s3_access_key_ref ?? ''"
                    placeholder="env:RUSTFS_ACCESS_KEY"
                    class="font-mono text-xs"
                    @update:model-value="setOption('s3_access_key_ref', String($event ?? ''))"
                  />
                </div>
                <div class="space-y-1.5">
                  <Label for="wiz-opt-sk">S3 Secret Key Env Ref</Label>
                  <Input
                    id="wiz-opt-sk"
                    :model-value="form.options.s3_secret_key_ref ?? ''"
                    placeholder="env:RUSTFS_SECRET_KEY"
                    class="font-mono text-xs"
                    @update:model-value="setOption('s3_secret_key_ref', String($event ?? ''))"
                  />
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>

      <!-- Footer nav -->
      <div class="flex items-center justify-between gap-2">
        <Button variant="outline" size="sm" class="whitespace-nowrap" @click="step = 1">
          Back
        </Button>
        <div class="flex items-center gap-2">
          <span v-if="!draftCheck.valid" class="text-xs text-destructive">
            {{ draftCheck.errors[0] }}
          </span>
          <Button
            size="sm"
            class="whitespace-nowrap gap-1.5"
            :disabled="!draftCheck.valid"
            @click="step = 3"
          >
            Review &amp; Test
            <ArrowRight class="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>
    </section>

    <!-- STEP 3: Review, Verify & Next Journey Handoff -->
    <section v-else class="space-y-4">
      <div class="rounded-xl border bg-surface p-5 shadow-panel space-y-4">
        <div class="flex flex-wrap items-start justify-between gap-3">
          <div>
            <h2 class="text-sm font-semibold text-foreground">Connection Summary</h2>
            <p class="text-xs text-fg-tertiary">
              Writes to <code class="font-mono">OlapAssist.yaml</code> and optionally sets this connection active.
            </p>
          </div>
          <span class="rounded border bg-surface-2 px-2 py-0.5 text-xs font-medium text-fg-secondary">
            {{ currentGuide.label }}
          </span>
        </div>

        <dl class="grid grid-cols-2 gap-3 rounded-lg border bg-surface-2/40 p-3.5 text-xs sm:grid-cols-4">
          <div>
            <dt class="text-[10px] uppercase tracking-wider text-fg-tertiary">Name</dt>
            <dd class="mt-0.5 font-medium text-foreground truncate">{{ form.name }}</dd>
          </div>
          <div>
            <dt class="text-[10px] uppercase tracking-wider text-fg-tertiary">Endpoint</dt>
            <dd class="mt-0.5 font-mono text-foreground truncate">
              {{ form.type === 'duckdb' ? form.host : `${form.host}:${form.port}` }}
            </dd>
          </div>
          <div>
            <dt class="text-[10px] uppercase tracking-wider text-fg-tertiary">Database</dt>
            <dd class="mt-0.5 font-mono text-foreground truncate">{{ form.database }}</dd>
          </div>
          <div>
            <dt class="text-[10px] uppercase tracking-wider text-fg-tertiary">User</dt>
            <dd class="mt-0.5 font-mono text-foreground truncate">{{ form.user || '—' }}</dd>
          </div>
        </dl>

        <label class="inline-flex items-center gap-2 text-xs text-fg-secondary">
          <input type="checkbox" v-model="setAsActive" class="accent-primary" />
          Set as the active workspace connection immediately after saving
        </label>

        <label
          v-if="showConfigStorageOptIn"
          class="flex items-start gap-2 rounded-lg border border-warning/40 bg-warning/10 px-3.5 py-2.5 text-xs text-warning"
        >
          <input type="checkbox" v-model="allowConfigStorage" class="mt-0.5 accent-primary" />
          <span>
            OS keychain could not store this secret. Store password in local OlapAssist.yaml instead (less protected; badged on connection cards).
          </span>
        </label>

        <!-- Optional Pre-Save ClickHouse HTTP Probe -->
        <div
          v-if="form.type === 'clickhouse' && !savedState"
          class="flex flex-wrap items-center justify-between gap-2 rounded-lg border bg-surface-2/40 px-3.5 py-2.5 text-xs"
        >
          <span class="text-fg-secondary">
            Check ClickHouse HTTP reachability before writing config:
          </span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="h-7 gap-1.5 whitespace-nowrap text-xs"
            :disabled="probingHost"
            @click="probeHostReachability"
          >
            <RefreshCw v-if="probingHost" class="h-3 w-3 animate-spin" />
            <TestTube v-else class="h-3 w-3" />
            Test Reachability
          </Button>
        </div>

        <div
          v-if="hostProbeStatus"
          class="rounded-lg border px-3.5 py-2.5 text-xs"
          :class="
            hostProbeStatus.ok
              ? 'border-success/30 bg-success/10 text-success'
              : 'border-destructive/30 bg-destructive/10 text-destructive'
          "
        >
          {{ hostProbeStatus.message }}
        </div>

        <!-- Saved & Engine Verification Outcome -->
        <div
          v-if="savedState"
          data-testid="connection-wizard-success"
          class="space-y-3 rounded-lg border p-4"
          :class="
            savedState.verifiedOk === false
              ? 'border-warning/30 bg-warning/10'
              : 'border-success/30 bg-success/10'
          "
        >
          <div class="flex items-start justify-between gap-3">
            <div class="flex items-start gap-2.5">
              <CheckCircle2
                class="mt-0.5 h-4 w-4 shrink-0"
                :class="savedState.verifiedOk === false ? 'text-warning' : 'text-success'"
              />
              <div class="space-y-0.5 text-xs">
                <p class="font-semibold text-foreground">
                  Connection "{{ savedState.savedName }}" saved
                </p>
                <p v-if="savedState.verifyMessage" class="text-fg-secondary">
                  {{ savedState.verifyMessage }}
                </p>
              </div>
            </div>
            <Button
              v-if="savedState.verifiedOk === false"
              variant="outline"
              size="sm"
              class="h-7 gap-1 whitespace-nowrap text-xs"
              :disabled="verifyingSaved"
              @click="retestSaved"
            >
              <RefreshCw class="h-3 w-3" :class="{ 'animate-spin': verifyingSaved }" />
              Retry Verify
            </Button>
          </div>

          <div class="flex flex-wrap items-center gap-2 border-t border-border/50 pt-3">
            <Button
              size="sm"
              class="h-8 gap-1.5 whitespace-nowrap px-3 text-xs"
              @click="router.push({ path: '/cubes/new', query: { datasource: savedState.savedName } })"
            >
              <Wand2 class="h-3.5 w-3.5" />
              Next: Create a Cube from "{{ savedState.savedName }}"
              <ArrowRight class="h-3.5 w-3.5" />
            </Button>
            <Button
              variant="outline"
              size="sm"
              class="h-8 whitespace-nowrap px-3 text-xs"
              @click="router.push('/connections')"
            >
              Back to Connections
            </Button>
          </div>
        </div>
      </div>

      <!-- Actions when not yet saved -->
      <div v-if="!savedState" class="flex flex-wrap items-center justify-between gap-2">
        <Button variant="outline" size="sm" class="whitespace-nowrap" @click="step = 2">
          Back
        </Button>
        <div class="flex flex-wrap items-center gap-2">
          <Button
            variant="outline"
            size="sm"
            class="whitespace-nowrap gap-1.5"
            :disabled="saving || !draftCheck.valid"
            @click="saveAndVerify(false)"
          >
            <Save class="h-3.5 w-3.5" />
            Save Only
          </Button>
          <Button
            size="sm"
            class="whitespace-nowrap gap-1.5"
            :disabled="saving || verifyingSaved || !draftCheck.valid"
            @click="saveAndVerify(true)"
          >
            <RefreshCw v-if="saving || verifyingSaved" class="h-3.5 w-3.5 animate-spin" />
            <TestTube v-else class="h-3.5 w-3.5" />
            Save &amp; Verify Connection
          </Button>
        </div>
      </div>
    </section>
  </div>
</template>
