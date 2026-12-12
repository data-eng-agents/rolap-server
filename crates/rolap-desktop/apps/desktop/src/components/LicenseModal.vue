<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  ExternalLink,
  KeyRound,
  Layers,
  Lock,
  Shield,
  ShieldCheck,
  Sparkles,
} from '@lucide/vue'
import Dialog from '@/components/ui/dialog.vue'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import { useLicenseStore } from '@/stores/license'
import { useToast } from '@/composables/useToast'

const router = useRouter()
const licenseStore = useLicenseStore()
const toast = useToast()

const keyInput = ref('')
const licensedToInput = ref('')
const trialEmailInput = ref('')
const trialPromoInput = ref('')
const showTrialForm = ref(false)
const localError = ref<string | null>(null)

const snap = computed(() => licenseStore.snapshot)
const canSubmitKey = computed(() => keyInput.value.trim().length > 0 && !licenseStore.mutating)
const canStartTrial = computed(
  () =>
    snap.value.trial_eligible &&
    trialEmailInput.value.trim().includes('@') &&
    !licenseStore.mutating,
)

watch(
  () => licenseStore.modalOpen,
  (open) => {
    if (open) {
      localError.value = null
      if (!trialEmailInput.value && snap.value.licensed_to?.includes('@')) {
        trialEmailInput.value = snap.value.licensed_to
      }
      showTrialForm.value = snap.value.trial_eligible && !licenseStore.isPaidOrTrial
      void licenseStore.ensureLoaded()
    }
  },
)

const submitKey = async () => {
  localError.value = null
  try {
    const updated = await licenseStore.activateKey(
      keyInput.value,
      licensedToInput.value || undefined,
    )
    toast.success(`Unlocked ${updated.edition_label}`)
    keyInput.value = ''
    licenseStore.closeLicenseModal()
  } catch (e: unknown) {
    localError.value = e instanceof Error ? e.message : String(e)
  }
}

const submitTrial = async () => {
  localError.value = null
  try {
    const updated = await licenseStore.startTrial(
      trialEmailInput.value,
      trialPromoInput.value || undefined,
    )
    toast.success(`Activated ${updated.edition_label}`)
    trialPromoInput.value = ''
    licenseStore.closeLicenseModal()
  } catch (e: unknown) {
    localError.value = e instanceof Error ? e.message : String(e)
  }
}

const handleDeactivate = async () => {
  localError.value = null
  try {
    await licenseStore.deactivate()
    toast.info('Reverted to Community edition (ClickHouse stays free forever).')
  } catch (e: unknown) {
    localError.value = e instanceof Error ? e.message : String(e)
  }
}

const openPlansPage = () => {
  licenseStore.closeLicenseModal()
  void router.push('/plans')
}

const displayError = computed(() => localError.value ?? licenseStore.lastError)
</script>

<template>
  <Dialog
    :open="licenseStore.modalOpen"
    @update:open="(val) => (val ? licenseStore.openLicenseModal() : licenseStore.closeLicenseModal())"
  >
    <template #title>
      <div class="flex items-start gap-3 pr-6">
        <div class="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-primary text-primary-foreground shadow-panel">
          <ShieldCheck class="h-5 w-5" />
        </div>
        <div class="min-w-0">
          <div class="text-base font-semibold tracking-tight text-foreground">
            License &amp; Unlock Features
          </div>
          <p class="mt-1 text-xs font-normal leading-relaxed text-fg-secondary">
            Enter a license key, start a 14-day free trial, or paste a signed <code class="font-mono">.lic</code> certificate to unlock Pro &amp; Enterprise in-place.
          </p>
        </div>
      </div>
    </template>

    <div class="space-y-4">
      <!-- Current Edition Status Row (Screenshot 3 parity) -->
      <div class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-surface-2/60 px-3.5 py-2.5">
        <div class="flex min-w-0 items-center gap-2 text-xs">
          <Shield class="h-4 w-4 shrink-0 text-fg-secondary" />
          <span class="font-semibold text-foreground">
            OLAP Reaver {{ snap.edition_label }}
          </span>
          <span class="text-fg-tertiary">·</span>
          <span class="truncate text-fg-secondary">
            <template v-if="snap.is_trial && snap.trial_days_remaining !== null">
              {{ snap.trial_days_remaining }} days left · One-time trial locked
            </template>
            <template v-else-if="snap.edition !== 'community'">
              {{ snap.seats }} {{ snap.seats === 1 ? 'seat' : 'seats' }}
              <template v-if="snap.masked_key"> · {{ snap.masked_key }}</template>
            </template>
            <template v-else>
              ClickHouse free forever
            </template>
          </span>
        </div>
        <Button
          v-if="licenseStore.isPaidOrTrial"
          variant="ghost"
          size="sm"
          class="h-7 px-2 text-[11px] text-fg-secondary hover:text-foreground"
          :disabled="licenseStore.mutating"
          @click="handleDeactivate"
        >
          Deactivate
        </Button>
      </div>

      <!-- Contextual Upgrade Notice when opened from gated workflow -->
      <div
        v-if="licenseStore.modalReason"
        class="flex items-start gap-2 rounded-lg border border-primary/30 bg-primary-soft/60 px-3.5 py-2.5 text-xs text-foreground"
      >
        <Sparkles class="mt-0.5 h-4 w-4 shrink-0 text-primary" />
        <span>{{ licenseStore.modalReason }}</span>
      </div>

      <!-- Error Banner -->
      <div
        v-if="displayError"
        data-testid="license-error-banner"
        class="flex items-start gap-2 rounded-lg border border-destructive/40 bg-destructive/10 px-3.5 py-2.5 text-xs text-destructive"
      >
        <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" />
        <span>{{ displayError }}</span>
      </div>

      <!-- License Key / .lic Input -->
      <div class="space-y-2">
        <Label for="license-key-input" class="flex items-center gap-1.5 text-xs font-medium text-foreground">
          <KeyRound class="h-3.5 w-3.5 text-primary" />
          License key or signed .lic certificate
        </Label>
        <textarea
          id="license-key-input"
          v-model="keyInput"
          rows="3"
          spellcheck="false"
          autocomplete="off"
          data-testid="license-key-textarea"
          placeholder="OLAP-PRO-XXXX-XXXX-XXXX-XXXX  or paste signed .lic JSON..."
          class="w-full rounded-lg border border-input bg-surface px-3 py-2.5 font-mono text-xs text-foreground placeholder:text-fg-tertiary focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        />
        <div class="grid grid-cols-1 gap-2 sm:grid-cols-2 sm:items-center">
          <Input
            v-model="licensedToInput"
            placeholder="Organization or work email (optional)"
            class="h-8 text-xs"
          />
          <p class="text-[11px] leading-snug text-fg-tertiary">
            Unlocks immediately in-place with zero download or restart. Open tabs stay untouched.
          </p>
        </div>
      </div>

      <!-- Footer Action Row -->
      <div class="flex flex-wrap items-center justify-between gap-2 pt-0.5">
        <span class="text-xs text-fg-secondary">
          ClickHouse remains free forever.
        </span>
        <div class="flex items-center gap-2">
          <Button variant="ghost" size="sm" class="h-8 px-3 text-xs" @click="licenseStore.closeLicenseModal()">
            Cancel
          </Button>
          <Button
            size="sm"
            class="h-8 px-4 text-xs"
            data-testid="activate-license-submit"
            :disabled="!canSubmitKey"
            @click="submitKey"
          >
            {{ licenseStore.mutating ? 'Activating...' : 'Activate & Unlock' }}
          </Button>
        </div>
      </div>

      <!-- 14-Day Free Trial Anti-Reuse Block -->
      <div class="rounded-lg border border-border bg-surface-2/40 p-3.5 space-y-2.5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div class="flex items-center gap-2 text-xs font-semibold text-foreground">
            <Lock v-if="!snap.trial_eligible" class="h-3.5 w-3.5 text-warning" />
            <CheckCircle2 v-else class="h-3.5 w-3.5 text-success" />
            <span>14-Day Free Trial (Pro + Lakehouse preview)</span>
          </div>
          <button
            v-if="snap.trial_eligible"
            type="button"
            class="text-[11px] font-medium text-primary hover:underline"
            @click="showTrialForm = !showTrialForm"
          >
            {{ showTrialForm ? 'Hide trial form' : 'Claim 14-day trial' }}
          </button>
          <span
            v-else
            class="rounded border border-warning/40 bg-warning/10 px-2 py-0.5 text-[10px] font-medium text-warning"
          >
            Claimed on {{ snap.fingerprint_prefix }}
          </span>
        </div>

        <template v-if="snap.trial_eligible && showTrialForm">
          <p class="text-[11px] leading-relaxed text-fg-secondary">
            Unlocks Doris, StarRocks, DuckDB federation, Power BI DirectQuery, and Iceberg preview once on this installation. Repeat trials with another email or key are blocked permanently.
          </p>
          <div class="grid grid-cols-1 gap-2 sm:grid-cols-[1fr_1fr_auto]">
            <Input
              v-model="trialEmailInput"
              type="email"
              data-testid="trial-email-input"
              placeholder="you@company.com"
              class="h-8 text-xs"
            />
            <Input
              v-model="trialPromoInput"
              placeholder="Optional OLAP-TRIAL-XXXX key"
              class="h-8 font-mono text-xs"
            />
            <Button
              variant="outline"
              size="sm"
              class="h-8 whitespace-nowrap px-3 text-xs"
              data-testid="start-trial-submit"
              :disabled="!canStartTrial"
              @click="submitTrial"
            >
              Start 14-day Trial
            </Button>
          </div>
        </template>

        <p
          v-else-if="!snap.trial_eligible"
          data-testid="trial-locked-notice"
          class="text-[11px] leading-relaxed text-fg-secondary"
        >
          {{ snap.trial_blocked_reason ?? 'The one-time 14-day trial has already been claimed on this installation.' }}
          Enter a purchased <code class="font-mono">OLAP-PRO-*</code>, <code class="font-mono">OLAP-ENT-*</code>, or offline <code class="font-mono">.lic</code> key above to unlock paid engines.
        </p>
      </div>

      <!-- Bottom Plan Comparison Card (Screenshot 3 parity) -->
      <div class="rounded-lg border border-border bg-surface p-3.5 space-y-2.5">
        <div>
          <p class="text-xs font-semibold text-foreground">Don&apos;t have a license key yet?</p>
          <p class="mt-0.5 text-[11px] leading-relaxed text-fg-secondary">
            Compare Community (ClickHouse free forever), Pro, and Enterprise side-by-side, or receive a team license at <code class="font-mono">olapreaver.dev</code>.
          </p>
        </div>
        <div class="flex flex-wrap items-center gap-3">
          <Button
            variant="outline"
            size="sm"
            class="h-8 gap-1.5 text-xs"
            data-testid="compare-plans-button"
            @click="openPlansPage"
          >
            <Layers class="h-3.5 w-3.5" />
            Compare Plans &amp; Features
            <ArrowRight class="h-3.5 w-3.5" />
          </Button>
          <a
            href="https://olapreaver.dev/pricing"
            target="_blank"
            rel="noopener noreferrer"
            class="inline-flex items-center gap-1 text-xs font-medium text-primary hover:underline"
          >
            Pricing on olapreaver.dev
            <ExternalLink class="h-3.5 w-3.5" />
          </a>
        </div>
      </div>
    </div>
  </Dialog>
</template>
