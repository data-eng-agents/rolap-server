import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { invoke, isTauriRuntime } from '@/lib/tauri'
import {
  defaultCommunitySnapshot,
  editionBadgeLabel,
  isEngineUnlocked,
  parsePreviewLicenseInput,
  requiredPlanForEngine,
  type LicenseSnapshot,
  type PlanSlug,
} from '@/lib/licensing'

interface LicenseApiEnvelope {
  license: LicenseSnapshot
  offlineLocal?: boolean
}

export const useLicenseStore = defineStore('license', () => {
  const snapshot = ref<LicenseSnapshot>(defaultCommunitySnapshot())
  const loading = ref(false)
  const mutating = ref(false)
  const modalOpen = ref(false)
  const modalReason = ref<string | null>(null)
  const lastError = ref<string | null>(null)
  const initialized = ref(false)

  // Local browser preview anti-reuse guard when running outside Tauri shell.
  const previewTrialClaimedKey = 'olapassist.preview.trial_claimed'

  const edition = computed<PlanSlug>(() => snapshot.value.edition)
  const badgeLabel = computed(() => editionBadgeLabel(snapshot.value))
  const isPaidOrTrial = computed(
    () => snapshot.value.edition !== 'community' || snapshot.value.is_trial,
  )

  function openLicenseModal(reason?: string | null) {
    modalReason.value = reason ?? null
    lastError.value = null
    modalOpen.value = true
  }

  function closeLicenseModal() {
    modalOpen.value = false
    modalReason.value = null
  }

  function supportsEngine(engineType: string): boolean {
    return isEngineUnlocked(snapshot.value, engineType)
  }

  function engineRequirement(engineType: string): PlanSlug {
    return requiredPlanForEngine(engineType)
  }

  async function refresh(): Promise<LicenseSnapshot> {
    loading.value = true
    try {
      if (isTauriRuntime()) {
        const res = await invoke<LicenseApiEnvelope>('get_license_status')
        if (res?.license) {
          snapshot.value = res.license
        }
      } else {
        try {
          const claimed = window.localStorage.getItem(previewTrialClaimedKey)
          if (claimed) {
            const parsed = JSON.parse(claimed) as { startedAt?: number; active?: LicenseSnapshot }
            if (parsed.active) {
              snapshot.value = {
                ...parsed.active,
                trial_eligible: false,
                trial_claimed_at: parsed.startedAt ?? Math.floor(Date.now() / 1000),
                trial_blocked_reason: '14-day trial already claimed on this browser/machine.',
              }
            } else {
              snapshot.value = {
                ...snapshot.value,
                trial_eligible: false,
                trial_claimed_at: parsed.startedAt ?? Math.floor(Date.now() / 1000),
                trial_blocked_reason:
                  '14-day free trial has already been claimed on this installation.',
              }
            }
          }
        } catch {
          // ignore localStorage access failures in restricted previews
        }
      }
      initialized.value = true
      return snapshot.value
    } catch {
      initialized.value = true
      return snapshot.value
    } finally {
      loading.value = false
    }
  }

  async function ensureLoaded(): Promise<LicenseSnapshot> {
    if (initialized.value) return snapshot.value
    return refresh()
  }

  async function activateKey(
    licenseKey: string,
    licensedTo?: string,
    seats?: number,
  ): Promise<LicenseSnapshot> {
    mutating.value = true
    lastError.value = null
    try {
      const trimmed = licenseKey.trim()
      if (!trimmed) {
        throw new Error('Enter a license key or signed .lic JSON certificate.')
      }
      if (isTauriRuntime()) {
        const res = await invoke<LicenseApiEnvelope>('activate_license_key', {
          licenseKey: trimmed,
          licensedTo: licensedTo?.trim() || null,
          seats: seats ?? null,
        })
        if (res?.license) {
          snapshot.value = res.license
        }
        return snapshot.value
      }

      // Browser-only preview validation for OLAP-PRO-* / OLAP-ENT-* / .lic JSON
      const parsed = parsePreviewLicenseInput(trimmed)
      if (parsed.kind === 'trial') {
        return startTrial(
          licensedTo?.trim() || parsed.licensedTo || 'preview@olapassist.dev',
          parsed.key,
        )
      }
      const isEnt = parsed.edition === 'enterprise'
      const next: LicenseSnapshot = {
        ...snapshot.value,
        edition: parsed.edition,
        edition_label: isEnt ? 'Enterprise' : 'Pro',
        tier: isEnt ? 'enterprise' : 'professional',
        status: 'valid',
        licensed_to: licensedTo?.trim() || parsed.licensedTo || 'Preview Workspace',
        seats: seats ?? parsed.seats ?? (isEnt ? 10 : 5),
        is_trial: false,
        trial_days_remaining: null,
        masked_key: parsed.maskedKey,
        unlocked_engines: isEnt
          ? ['clickhouse', 'doris', 'starrocks', 'duckdb', 'iceberg_rest', 'delta', 'parquet_s3', 'ducklake']
          : ['clickhouse', 'doris', 'starrocks', 'duckdb', 'delta', 'parquet_s3', 'ducklake'],
        unlocked_features: ['clickhouse', 'doris', 'starrocks', 'duckdb_federation', 'powerbi_directquery_flightsql'],
      }
      snapshot.value = next
      return next
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : String(e)
      lastError.value = msg
      throw new Error(msg)
    } finally {
      mutating.value = false
    }
  }

  async function startTrial(email: string, trialKey?: string): Promise<LicenseSnapshot> {
    mutating.value = true
    lastError.value = null
    try {
      const cleanEmail = email.trim().toLowerCase()
      if (!cleanEmail || !cleanEmail.includes('@') || !cleanEmail.split('@')[1]?.includes('.')) {
        throw new Error('Enter a valid work or personal email address to start your 14-day trial.')
      }

      if (isTauriRuntime()) {
        const res = await invoke<LicenseApiEnvelope>('start_trial_license', {
          email: cleanEmail,
          trialKey: trialKey?.trim() || null,
        })
        if (res?.license) {
          snapshot.value = res.license
        }
        return snapshot.value
      }

      // Preview anti-reuse enforcement matching backend trial.lock
      const existing = window.localStorage.getItem(previewTrialClaimedKey)
      if (existing || !snapshot.value.trial_eligible) {
        snapshot.value = {
          ...snapshot.value,
          trial_eligible: false,
          trial_blocked_reason: '14-day free trial has already been claimed on this installation.',
        }
        throw new Error(
          '14-day free trial has already been claimed on this installation (repeat email/key blocked).',
        )
      }

      const nowSec = Math.floor(Date.now() / 1000)
      const expiresSec = nowSec + 14 * 86_400
      const next: LicenseSnapshot = {
        ...defaultCommunitySnapshot(),
        edition: 'pro',
        edition_label: '14-Day Trial (Pro + Lakehouse)',
        tier: 'server_eval',
        status: 'valid',
        licensed_to: `14-Day Trial (${cleanEmail})`,
        seats: 5,
        is_trial: true,
        trial_days_remaining: 14,
        trial_eligible: false,
        trial_claimed_at: nowSec,
        trial_blocked_reason: 'Active 14-day trial already running on this machine.',
        expires_at: expiresSec,
        masked_key: trialKey?.trim() ? `${trialKey.trim().slice(0, 10)}****` : 'TRIAL-14D-ACTIVE',
        unlocked_engines: [
          'clickhouse',
          'doris',
          'starrocks',
          'duckdb',
          'iceberg_rest',
          'delta',
          'parquet_s3',
          'ducklake',
        ],
        unlocked_features: [
          'clickhouse',
          'doris',
          'starrocks',
          'duckdb_federation',
          'iceberg_rest',
          'powerbi_directquery_flightsql',
        ],
      }
      window.localStorage.setItem(
        previewTrialClaimedKey,
        JSON.stringify({ startedAt: nowSec, active: next }),
      )
      snapshot.value = next
      return next
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : String(e)
      lastError.value = msg
      throw new Error(msg)
    } finally {
      mutating.value = false
    }
  }

  async function deactivate(): Promise<LicenseSnapshot> {
    mutating.value = true
    lastError.value = null
    try {
      if (isTauriRuntime()) {
        const res = await invoke<LicenseApiEnvelope>('deactivate_license')
        if (res?.license) {
          snapshot.value = res.license
        }
        return snapshot.value
      }

      const claimedRaw = window.localStorage.getItem(previewTrialClaimedKey)
      let startedAt: number | null = snapshot.value.trial_claimed_at
      if (claimedRaw) {
        const parsed = JSON.parse(claimedRaw) as { startedAt?: number }
        startedAt = parsed.startedAt ?? startedAt
        window.localStorage.setItem(
          previewTrialClaimedKey,
          JSON.stringify({ startedAt, active: null }),
        )
      }
      snapshot.value = {
        ...defaultCommunitySnapshot(),
        trial_eligible: claimedRaw ? false : snapshot.value.trial_eligible,
        trial_claimed_at: startedAt,
        trial_blocked_reason: claimedRaw
          ? '14-day free trial was already claimed on this installation.'
          : null,
      }
      return snapshot.value
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : String(e)
      lastError.value = msg
      throw new Error(msg)
    } finally {
      mutating.value = false
    }
  }

  return {
    snapshot,
    loading,
    mutating,
    modalOpen,
    modalReason,
    lastError,
    initialized,
    edition,
    badgeLabel,
    isPaidOrTrial,
    openLicenseModal,
    closeLicenseModal,
    supportsEngine,
    engineRequirement,
    refresh,
    ensureLoaded,
    activateKey,
    startTrial,
    deactivate,
  }
})
