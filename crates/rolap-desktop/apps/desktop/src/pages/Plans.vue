<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import {
  ArrowLeft,
  Check,
  KeyRound,
  Lock,
  Minus,
  Plus,
  Search,
  ShieldCheck,
  Users,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import Badge from '@/components/ui/badge.vue'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import { useToast } from '@/composables/useToast'
import { useLicenseStore } from '@/stores/license'
import {
  CAPABILITY_FILTER_TABS,
  clampSeats,
  computePlanTotal,
  filterCapabilities,
  formatPurchaseUrl,
  PRICING_PLANS,
  type BillingCycle,
  type CapabilityCategory,
  type PlanSlug,
} from '@/lib/licensing'

const router = useRouter()
const toast = useToast()
const licenseStore = useLicenseStore()
const { setBreadcrumbs } = useBreadcrumbs()

const billingCycle = ref<BillingCycle>('annual')
const seatsByPlan = ref<Record<'pro' | 'enterprise', number>>({
  pro: 5,
  enterprise: 10,
})
const activeCategory = ref<'all' | CapabilityCategory>('all')
const searchQuery = ref('')

const snap = computed(() => licenseStore.snapshot)

const proTotal = computed(() =>
  computePlanTotal('pro', billingCycle.value, seatsByPlan.value.pro),
)
const enterpriseTotal = computed(() =>
  computePlanTotal('enterprise', billingCycle.value, seatsByPlan.value.enterprise),
)

const capabilityGroups = computed(() =>
  filterCapabilities(activeCategory.value, searchQuery.value),
)

const stepSeats = (plan: 'pro' | 'enterprise', delta: number) => {
  seatsByPlan.value[plan] = clampSeats(seatsByPlan.value[plan] + delta)
}

const isCurrentPlan = (slug: PlanSlug) => snap.value.edition === slug

const formatMoney = (usd: number) => `$${usd.toLocaleString('en-US')}`

const switchToCommunity = async () => {
  if (isCurrentPlan('community') && !snap.value.is_trial) return
  try {
    await licenseStore.deactivate()
    toast.info('Active edition switched to Community (ClickHouse free forever).')
  } catch (e: unknown) {
    toast.error(e instanceof Error ? e.message : String(e))
  }
}

const openProAction = () => {
  if (snap.value.trial_eligible) {
    licenseStore.openLicenseModal(
      `Start your one-time 14-day Pro trial or activate a ${seatsByPlan.value.pro}-seat OLAP-PRO license key.`,
    )
  } else {
    licenseStore.openLicenseModal(
      `One-time 14-day trial was already claimed on this installation. Enter an OLAP-PRO license key (${seatsByPlan.value.pro} seats).`,
    )
  }
}

const openEnterpriseAction = () => {
  licenseStore.openLicenseModal(
    `Paste an OLAP-ENT license key or air-gapped offline .lic certificate (${seatsByPlan.value.enterprise} seats) to unlock Apache Iceberg REST & OIDC SSO.`,
  )
}

onMounted(() => {
  setBreadcrumbs([{ label: 'Plans & Licensing' }])
  void licenseStore.ensureLoaded()
})
</script>

<template>
  <div class="mx-auto flex w-full max-w-6xl flex-col gap-6 pb-8">
    <!-- Top Header Strip (Screenshot 1 parity) -->
    <div class="flex flex-wrap items-center justify-between gap-3 border-b border-border pb-3">
      <div class="flex items-center gap-3">
        <Button
          variant="ghost"
          size="sm"
          class="h-8 gap-1.5 px-2.5 text-xs text-fg-secondary"
          @click="router.back()"
        >
          <ArrowLeft class="h-3.5 w-3.5" />
          Back
        </Button>
        <div class="flex items-center gap-2">
          <div class="flex h-6 w-6 items-center justify-center rounded bg-primary text-primary-foreground">
            <ShieldCheck class="h-3.5 w-3.5" />
          </div>
          <span class="text-sm font-semibold tracking-tight text-foreground">
            Plans, Pricing &amp; Feature Matrix
          </span>
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-3">
        <span class="text-xs text-fg-secondary">
          Current edition:
          <strong class="font-semibold text-foreground">{{ licenseStore.badgeLabel }}</strong>
        </span>
        <Button
          size="sm"
          class="h-8 gap-1.5 px-3.5 text-xs"
          data-testid="plans-enter-license-btn"
          @click="licenseStore.openLicenseModal()"
        >
          <KeyRound class="h-3.5 w-3.5" />
          Enter license key
        </Button>
      </div>
    </div>

    <!-- Hero & Billing Cycle Toggle -->
    <section class="flex flex-col justify-between gap-4 lg:flex-row lg:items-end">
      <div class="max-w-3xl space-y-2">
        <p class="text-[11px] font-semibold uppercase tracking-[0.14em] text-primary">
          Transparent Per-User Pricing
        </p>
        <h1 class="text-2xl font-semibold tracking-tight text-foreground sm:text-3xl">
          Free forever for ClickHouse.
          <span class="block">Priced fairly for multi-engine teams.</span>
        </h1>
        <p class="text-xs leading-relaxed text-fg-secondary sm:text-sm">
          Community stays Apache 2.0 free forever for ClickHouse server, Studio dashboard, XMLA/MDX, and Browser Pivot.
          Pro and Enterprise unlock Apache Doris, StarRocks, DuckDB federation, Power BI DirectQuery, Iceberg REST, and OIDC SSO in-place inside the same binary.
        </p>
      </div>

      <div
        class="inline-flex shrink-0 items-center rounded-lg border border-border bg-surface p-1 shadow-panel self-start"
        role="group"
        aria-label="Billing cycle"
      >
        <button
          type="button"
          data-testid="billing-annual-btn"
          class="rounded-md px-3.5 py-1.5 text-xs font-medium transition-colors"
          :class="
            billingCycle === 'annual'
              ? 'bg-primary text-primary-foreground'
              : 'text-fg-secondary hover:text-foreground'
          "
          @click="billingCycle = 'annual'"
        >
          Annual · Save 21%
        </button>
        <button
          type="button"
          data-testid="billing-monthly-btn"
          class="rounded-md px-3.5 py-1.5 text-xs font-medium transition-colors"
          :class="
            billingCycle === 'monthly'
              ? 'bg-primary text-primary-foreground'
              : 'text-fg-secondary hover:text-foreground'
          "
          @click="billingCycle = 'monthly'"
        >
          Monthly
        </button>
      </div>
    </section>

    <!-- 3 Pricing Cards Grid -->
    <section class="grid grid-cols-1 gap-4 lg:grid-cols-3">
      <!-- COMMUNITY CARD -->
      <article
        class="flex flex-col justify-between rounded-xl border border-border bg-surface p-5 shadow-panel"
        data-testid="plan-card-community"
      >
        <div class="space-y-4">
          <div class="flex items-start justify-between gap-2">
            <div>
              <h2 class="text-base font-semibold text-foreground">{{ PRICING_PLANS[0].name }}</h2>
              <p class="text-xs text-fg-tertiary">{{ PRICING_PLANS[0].subtitle }}</p>
            </div>
            <Badge
              v-if="isCurrentPlan('community') && !snap.is_trial"
              variant="secondary"
              class="text-[11px] font-semibold text-primary"
            >
              Active
            </Badge>
          </div>

          <div class="space-y-1">
            <div class="flex items-baseline gap-1.5">
              <span class="text-3xl font-bold tracking-tight text-foreground tabular-nums">$0</span>
              <span class="text-xs text-fg-tertiary">/ forever</span>
            </div>
            <p class="text-[11px] text-fg-tertiary">
              Unlimited ClickHouse cubes &amp; users · No license key required
            </p>
          </div>

          <p class="text-xs leading-relaxed text-fg-secondary">
            {{ PRICING_PLANS[0].summary }}
          </p>

          <ul class="space-y-2 border-t border-border/60 pt-3.5 text-xs text-fg-secondary">
            <li
              v-for="item in PRICING_PLANS[0].highlights"
              :key="item"
              class="flex items-start gap-2"
            >
              <Check class="mt-0.5 h-3.5 w-3.5 shrink-0 text-success" />
              <span>{{ item }}</span>
            </li>
          </ul>
        </div>

        <div class="mt-5 pt-3 border-t border-border/60">
          <Button
            variant="outline"
            size="sm"
            class="w-full h-9 text-xs"
            :disabled="(isCurrentPlan('community') && !snap.is_trial) || licenseStore.mutating"
            @click="switchToCommunity"
          >
            {{
              isCurrentPlan('community') && !snap.is_trial
                ? 'Active on this machine (ClickHouse free)'
                : 'Switch back to Community'
            }}
          </Button>
        </div>
      </article>

      <!-- PRO CARD (Most popular) -->
      <article
        class="flex flex-col justify-between rounded-xl border-2 border-primary bg-surface p-5 shadow-panel"
        data-testid="plan-card-pro"
      >
        <div class="space-y-4">
          <div class="flex items-start justify-between gap-2">
            <div>
              <h2 class="text-base font-semibold text-foreground">{{ PRICING_PLANS[1].name }}</h2>
              <p class="text-xs text-fg-tertiary">{{ PRICING_PLANS[1].subtitle }}</p>
            </div>
            <span class="text-[11px] font-semibold text-primary">
              {{
                isCurrentPlan('pro')
                  ? snap.is_trial
                    ? 'Trial active'
                    : 'Active'
                  : PRICING_PLANS[1].badge
              }}
            </span>
          </div>

          <div class="space-y-1">
            <div class="flex items-baseline gap-1.5">
              <span class="text-3xl font-bold tracking-tight text-foreground tabular-nums">
                {{ formatMoney(proTotal.perUser) }}
              </span>
              <span class="text-xs text-fg-tertiary">/ user / month</span>
            </div>
            <p class="text-[11px] text-fg-tertiary">
              {{ billingCycle === 'annual' ? 'Billed annually' : 'Billed monthly' }} · 2 devices / user
            </p>
          </div>

          <!-- Seat Stepper (Screenshot 1 parity) -->
          <div class="space-y-1.5">
            <div class="flex items-center justify-between rounded-lg border border-border bg-surface-2/50 px-3 py-1.5">
              <span class="flex items-center gap-1.5 text-xs font-medium text-foreground">
                <Users class="h-3.5 w-3.5 text-fg-secondary" />
                Users
              </span>
              <div class="flex items-center gap-1">
                <button
                  type="button"
                  aria-label="Decrease Pro users"
                  class="flex h-6 w-6 items-center justify-center rounded border border-border bg-surface text-foreground hover:bg-surface-3"
                  @click="stepSeats('pro', -1)"
                >
                  <Minus class="h-3 w-3" />
                </button>
                <input
                  v-model.number="seatsByPlan.pro"
                  type="number"
                  min="1"
                  max="10000"
                  aria-label="Pro user count"
                  class="h-6 w-12 rounded border border-input bg-surface text-center font-mono text-xs text-foreground tabular-nums"
                  @change="seatsByPlan.pro = clampSeats(seatsByPlan.pro)"
                />
                <button
                  type="button"
                  aria-label="Increase Pro users"
                  class="flex h-6 w-6 items-center justify-center rounded border border-border bg-surface text-foreground hover:bg-surface-3"
                  @click="stepSeats('pro', 1)"
                >
                  <Plus class="h-3 w-3" />
                </button>
              </div>
            </div>
            <div class="flex items-center justify-between text-[11px]">
              <span class="text-fg-tertiary">{{ proTotal.seats }} {{ proTotal.seats === 1 ? 'user' : 'users' }} total</span>
              <span class="font-medium text-foreground tabular-nums">
                <strong>{{ formatMoney(proTotal.monthlyTotal) }}/mo</strong>
                <span class="text-fg-tertiary"> ({{ formatMoney(proTotal.annualTotal) }}/yr)</span>
              </span>
            </div>
          </div>

          <p class="text-xs leading-relaxed text-fg-secondary">
            {{ PRICING_PLANS[1].summary }}
          </p>

          <ul class="space-y-2 border-t border-border/60 pt-3.5 text-xs text-fg-secondary">
            <li
              v-for="item in PRICING_PLANS[1].highlights"
              :key="item"
              class="flex items-start gap-2"
            >
              <Check class="mt-0.5 h-3.5 w-3.5 shrink-0 text-success" />
              <span>{{ item }}</span>
            </li>
          </ul>
        </div>

        <div class="mt-5 space-y-2 border-t border-border/60 pt-3">
          <Button
            size="sm"
            class="w-full h-9 text-xs"
            data-testid="pro-plan-cta"
            @click="openProAction"
          >
            {{
              snap.trial_eligible
                ? 'Start 14-day Free Trial'
                : 'Activate Pro License Key'
            }}
          </Button>
          <div class="flex items-center justify-between text-[11px] text-fg-tertiary">
            <span v-if="!snap.trial_eligible" class="inline-flex items-center gap-1 text-warning">
              <Lock class="h-3 w-3" /> Trial already claimed
            </span>
            <span v-else>Includes Doris, StarRocks, DuckDB &amp; Power BI</span>
            <a
              :href="formatPurchaseUrl('pro', billingCycle, proTotal.seats)"
              target="_blank"
              rel="noopener noreferrer"
              class="font-medium text-primary hover:underline"
            >
              Buy seats
            </a>
          </div>
        </div>
      </article>

      <!-- ENTERPRISE CARD -->
      <article
        class="flex flex-col justify-between rounded-xl border border-border bg-surface p-5 shadow-panel"
        data-testid="plan-card-enterprise"
      >
        <div class="space-y-4">
          <div class="flex items-start justify-between gap-2">
            <div>
              <h2 class="text-base font-semibold text-foreground">{{ PRICING_PLANS[2].name }}</h2>
              <p class="text-xs text-fg-tertiary">{{ PRICING_PLANS[2].subtitle }}</p>
            </div>
            <Badge v-if="isCurrentPlan('enterprise')" variant="secondary" class="text-[11px] font-semibold text-primary">
              Active
            </Badge>
          </div>

          <div class="space-y-1">
            <div class="flex items-baseline gap-1.5">
              <span class="text-3xl font-bold tracking-tight text-foreground tabular-nums">
                {{ formatMoney(enterpriseTotal.perUser) }}
              </span>
              <span class="text-xs text-fg-tertiary">/ user / month</span>
            </div>
            <p class="text-[11px] text-fg-tertiary">
              {{ billingCycle === 'annual' ? 'Billed annually' : 'Billed monthly' }} · 3 devices / user + offline .lic
            </p>
          </div>

          <div class="space-y-1.5">
            <div class="flex items-center justify-between rounded-lg border border-border bg-surface-2/50 px-3 py-1.5">
              <span class="flex items-center gap-1.5 text-xs font-medium text-foreground">
                <Users class="h-3.5 w-3.5 text-fg-secondary" />
                Users
              </span>
              <div class="flex items-center gap-1">
                <button
                  type="button"
                  aria-label="Decrease Enterprise users"
                  class="flex h-6 w-6 items-center justify-center rounded border border-border bg-surface text-foreground hover:bg-surface-3"
                  @click="stepSeats('enterprise', -1)"
                >
                  <Minus class="h-3 w-3" />
                </button>
                <input
                  v-model.number="seatsByPlan.enterprise"
                  type="number"
                  min="1"
                  max="10000"
                  aria-label="Enterprise user count"
                  class="h-6 w-12 rounded border border-input bg-surface text-center font-mono text-xs text-foreground tabular-nums"
                  @change="seatsByPlan.enterprise = clampSeats(seatsByPlan.enterprise)"
                />
                <button
                  type="button"
                  aria-label="Increase Enterprise users"
                  class="flex h-6 w-6 items-center justify-center rounded border border-border bg-surface text-foreground hover:bg-surface-3"
                  @click="stepSeats('enterprise', 1)"
                >
                  <Plus class="h-3 w-3" />
                </button>
              </div>
            </div>
            <div class="flex items-center justify-between text-[11px]">
              <span class="text-fg-tertiary">{{ enterpriseTotal.seats }} {{ enterpriseTotal.seats === 1 ? 'user' : 'users' }} total</span>
              <span class="font-medium text-foreground tabular-nums">
                <strong>{{ formatMoney(enterpriseTotal.monthlyTotal) }}/mo</strong>
                <span class="text-fg-tertiary"> ({{ formatMoney(enterpriseTotal.annualTotal) }}/yr)</span>
              </span>
            </div>
          </div>

          <p class="text-xs leading-relaxed text-fg-secondary">
            {{ PRICING_PLANS[2].summary }}
          </p>

          <ul class="space-y-2 border-t border-border/60 pt-3.5 text-xs text-fg-secondary">
            <li
              v-for="item in PRICING_PLANS[2].highlights"
              :key="item"
              class="flex items-start gap-2"
            >
              <Check class="mt-0.5 h-3.5 w-3.5 shrink-0 text-success" />
              <span>{{ item }}</span>
            </li>
          </ul>
        </div>

        <div class="mt-5 space-y-2 border-t border-border/60 pt-3">
          <Button
            variant="outline"
            size="sm"
            class="w-full h-9 text-xs"
            data-testid="enterprise-plan-cta"
            @click="openEnterpriseAction"
          >
            Enter Enterprise Key / Offline .lic
          </Button>
          <div class="flex items-center justify-between text-[11px] text-fg-tertiary">
            <span>Includes Iceberg REST &amp; OIDC SSO</span>
            <a
              :href="formatPurchaseUrl('enterprise', billingCycle, enterpriseTotal.seats)"
              target="_blank"
              rel="noopener noreferrer"
              class="font-medium text-primary hover:underline"
            >
              Request quote
            </a>
          </div>
        </div>
      </article>
    </section>

    <!-- Capability Matrix (Screenshot 2 parity) -->
    <section class="space-y-3 pt-2">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="flex flex-wrap items-center gap-1.5">
          <button
            v-for="tab in CAPABILITY_FILTER_TABS"
            :key="tab.id"
            type="button"
            class="rounded-md px-3 py-1.5 text-xs font-medium transition-colors"
            :class="
              activeCategory === tab.id
                ? 'bg-primary text-primary-foreground'
                : 'text-fg-secondary hover:bg-surface-2 hover:text-foreground'
            "
            @click="activeCategory = tab.id"
          >
            {{ tab.label }}
          </button>
        </div>

        <div class="relative w-full sm:w-72">
          <Search class="pointer-events-none absolute left-2.5 top-2.5 h-3.5 w-3.5 text-fg-tertiary" />
          <Input
            v-model="searchQuery"
            data-testid="capability-search-input"
            placeholder="Filter features (Iceberg, StarRocks, Flight SQL)"
            class="h-8 pl-8 text-xs"
          />
        </div>
      </div>

      <div class="overflow-x-auto rounded-xl border border-border bg-surface shadow-panel">
        <table class="w-full min-w-[720px] border-collapse text-left text-xs">
          <thead>
            <tr class="border-b border-border bg-surface-2/70 text-[11px] font-semibold uppercase tracking-wider text-fg-secondary">
              <th class="w-[46%] px-4 py-3">Capability</th>
              <th class="w-[18%] px-4 py-3 text-center">Community ($0)</th>
              <th class="w-[18%] bg-primary-soft/50 px-4 py-3 text-center text-primary">
                Pro ({{ formatMoney(proTotal.perUser) }}/user)
              </th>
              <th class="w-[18%] px-4 py-3 text-center">
                Enterprise ({{ formatMoney(enterpriseTotal.perUser) }}/user)
              </th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border/70">
            <template v-for="group in capabilityGroups" :key="group.category">
              <tr class="bg-surface-2/40">
                <td colspan="4" class="px-4 py-2 text-[11px] font-semibold text-foreground">
                  {{ group.title }}
                </td>
              </tr>
              <tr
                v-for="row in group.rows"
                :key="row.id"
                class="hover:bg-surface-2/30 transition-colors"
              >
                <td class="px-4 py-3 align-top">
                  <div class="font-medium text-foreground">{{ row.name }}</div>
                  <p class="mt-0.5 text-[11px] leading-relaxed text-fg-tertiary">
                    {{ row.description }}
                  </p>
                </td>
                <td class="px-4 py-3 text-center align-middle">
                  <Check v-if="row.community === 'check'" class="mx-auto h-4 w-4 text-success" />
                  <Minus v-else-if="row.community === 'dash'" class="mx-auto h-4 w-4 text-fg-disabled" />
                  <span v-else class="text-[11px] font-semibold text-foreground">{{ row.community }}</span>
                </td>
                <td class="bg-primary-soft/25 px-4 py-3 text-center align-middle">
                  <Check v-if="row.pro === 'check'" class="mx-auto h-4 w-4 text-success" />
                  <Minus v-else-if="row.pro === 'dash'" class="mx-auto h-4 w-4 text-fg-disabled" />
                  <span v-else class="text-[11px] font-semibold text-foreground">{{ row.pro }}</span>
                </td>
                <td class="px-4 py-3 text-center align-middle">
                  <Check v-if="row.enterprise === 'check'" class="mx-auto h-4 w-4 text-success" />
                  <Minus v-else-if="row.enterprise === 'dash'" class="mx-auto h-4 w-4 text-fg-disabled" />
                  <span v-else class="text-[11px] font-semibold text-foreground">{{ row.enterprise }}</span>
                </td>
              </tr>
            </template>
            <tr v-if="capabilityGroups.length === 0">
              <td colspan="4" class="px-4 py-8 text-center text-xs text-fg-tertiary">
                No capabilities match "{{ searchQuery }}". Clear the search filter to view all plans.
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>
  </div>
</template>
