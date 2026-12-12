/**
 * Commercial packaging catalog, seat calculator, capability matrix filter, and
 * engine entitlement helpers for OLAP Reaver (`ADR-0025`).
 *
 * Kept dependency-free so `node --test` verifies it directly alongside Vite.
 * ClickHouse core integration (server + dashboard + XMLA/MDX + Browser Pivot)
 * ALWAYS stays free forever on Community tier.
 */

export type PlanSlug = 'community' | 'pro' | 'enterprise'
export type BillingCycle = 'annual' | 'monthly'
export type CapabilityCategory = 'engines' | 'core' | 'bi' | 'governance' | 'enterprise'

export interface LicenseSnapshot {
  edition: PlanSlug
  edition_label: string
  tier: string
  status: string
  licensed_to: string | null
  seats: number
  is_trial: boolean
  trial_days_remaining: number | null
  trial_eligible: boolean
  trial_claimed_at: number | null
  trial_blocked_reason: string | null
  expires_at: number | null
  grace_active: boolean
  masked_key: string | null
  unlocked_engines: string[]
  unlocked_features: string[]
  clickhouse_free_forever: boolean
  fingerprint_prefix: string
  reason?: string | null
}

export interface PlanDefinition {
  slug: PlanSlug
  name: string
  subtitle: string
  badge: string | null
  annualPerUserUsd: number
  monthlyPerUserUsd: number
  annualDiscountPct: number
  defaultSeats: number
  devicesPerUser: number | null
  trialDays: number
  summary: string
  highlights: string[]
}

export const PRICING_PLANS: readonly PlanDefinition[] = [
  {
    slug: 'community',
    name: 'Community',
    subtitle: 'Free forever · Apache 2.0',
    badge: null,
    annualPerUserUsd: 0,
    monthlyPerUserUsd: 0,
    annualDiscountPct: 0,
    defaultSeats: 1,
    devicesPerUser: null,
    trialDays: 0,
    summary:
      'Run ClickHouse OLAP server, Studio dashboard, XMLA/MDX for Excel (.odc), Visual Cube Designer, and Browser Pivot with zero row caps and zero telemetry.',
    highlights: [
      'ClickHouse native server + Studio dashboard (unlimited)',
      'XMLA / MDX semantic engine & Excel PivotTables (.odc)',
      'Visual Cube Designer, Schema Studio & L1-L4 validation',
      'Browser Pivot workbench + unlimited CSV / XLSX / JSONL export',
    ],
  },
  {
    slug: 'pro',
    name: 'Pro',
    subtitle: 'Individual & BI Teams',
    badge: 'Most popular',
    annualPerUserUsd: 19,
    monthlyPerUserUsd: 24,
    annualDiscountPct: 21,
    defaultSeats: 5,
    devicesPerUser: 2,
    trialDays: 14,
    summary:
      'Unlock Apache Doris, StarRocks, DuckDB federation, Power BI DirectQuery (Arrow Flight SQL + Tabular DAX), PG-Wire SQL, and Governed MCP.',
    highlights: [
      'Everything in Community + ClickHouse core',
      'Apache Doris, StarRocks & DuckDB (S3 / Parquet / Delta) connectors',
      'Power BI DirectQuery (Flight SQL :8815 .mez/.pbids + XMLA DAX)',
      'PG-Wire SQL (:5433), Governed MCP tools & multi-user share links',
    ],
  },
  {
    slug: 'enterprise',
    name: 'Enterprise',
    subtitle: 'Organizations & Lakehouse Governance',
    badge: 'Lakehouse & SSO',
    annualPerUserUsd: 39,
    monthlyPerUserUsd: 49,
    annualDiscountPct: 21,
    defaultSeats: 10,
    devicesPerUser: 3,
    trialDays: 14,
    summary:
      'Everything in Pro plus Apache Iceberg REST catalogs (Polaris / Nessie / Unity), OIDC/JWKS SSO with dynamic RLS, HA audit persistence, and offline .lic certificates.',
    highlights: [
      'Everything in Pro + Apache Doris / StarRocks / DuckDB / Power BI',
      'Apache Iceberg REST (Polaris / Nessie / Unity) + safe compaction',
      'OIDC / JWKS SSO (Entra ID, Okta, Keycloak) + dynamic RLS binding',
      'Postgres HA audit, durable background tasks & offline Ed25519 .lic',
    ],
  },
] as const

export interface CapabilityFilterTab {
  id: 'all' | CapabilityCategory
  label: string
}

export const CAPABILITY_FILTER_TABS: readonly CapabilityFilterTab[] = [
  { id: 'all', label: 'All capabilities' },
  { id: 'engines', label: 'Engines & Lakehouse' },
  { id: 'core', label: 'Core & ClickHouse' },
  { id: 'bi', label: 'BI & Protocols' },
  { id: 'governance', label: 'Governance & SSO' },
  { id: 'enterprise', label: 'Enterprise & Seats' },
] as const

export type MatrixCellValue = 'check' | 'dash' | string

export interface CapabilityRow {
  id: string
  category: CapabilityCategory
  categoryTitle: string
  name: string
  description: string
  community: MatrixCellValue
  pro: MatrixCellValue
  enterprise: MatrixCellValue
}

export interface CapabilityGroup {
  category: CapabilityCategory
  title: string
  rows: CapabilityRow[]
}

export const CAPABILITY_MATRIX: readonly CapabilityRow[] = [
  {
    id: 'clickhouse-connector',
    category: 'engines',
    categoryTitle: 'Physical Engines & Lakehouse Federation',
    name: 'ClickHouse Native Server & Studio Dashboard',
    description:
      'Sub-second native ClickHouse pushdown, Schema Studio L1-L4 validation, query history, and connection diagnostics.',
    community: 'Free forever',
    pro: 'check',
    enterprise: 'check',
  },
  {
    id: 'doris-starrocks',
    category: 'engines',
    categoryTitle: 'Physical Engines & Lakehouse Federation',
    name: 'Apache Doris & StarRocks MPP Pushdown',
    description:
      'Vectorized FE HTTP SQL connector, StarRocks external catalog routing, and multi-datasource cube binding.',
    community: 'dash',
    pro: 'check',
    enterprise: 'check',
  },
  {
    id: 'duckdb-federation',
    category: 'engines',
    categoryTitle: 'Physical Engines & Lakehouse Federation',
    name: 'DuckDB Federation (Local, S3/Parquet, Delta, DuckLake)',
    description:
      'Embedded and S3/RustFS DuckDB v2 Path B engine with federated SQL pushdown and cross-table joins.',
    community: 'dash',
    pro: 'check',
    enterprise: 'check',
  },
  {
    id: 'iceberg-rest',
    category: 'engines',
    categoryTitle: 'Physical Engines & Lakehouse Federation',
    name: 'Apache Iceberg REST Catalog & Maintenance Safeguards',
    description:
      'Polaris, Nessie & Unity REST catalog integration with snapshot time-travel, dry-run preview & guarded compaction.',
    community: 'dash',
    pro: '14-day Trial preview',
    enterprise: 'check',
  },
  {
    id: 'xmla-mdx-excel',
    category: 'core',
    categoryTitle: 'Core Semantic Engine & Workbench',
    name: 'XMLA / MDX Server & Excel PivotTable (.odc)',
    description:
      'Full eMondrian-compatible Discover + Execute SOAP endpoints, custom .odc downloads, and MSOLAP drillthrough.',
    community: 'check',
    pro: 'check',
    enterprise: 'check',
  },
  {
    id: 'visual-designer-pivot',
    category: 'core',
    categoryTitle: 'Core Semantic Engine & Workbench',
    name: 'Visual Cube Designer & Browser Pivot Table',
    description:
      'Interactive star-schema graph builder, live MDX Explain pipeline inspector, and drag-and-drop Browser Pivot.',
    community: 'check',
    pro: 'check',
    enterprise: 'check',
  },
  {
    id: 'export-csv-xlsx',
    category: 'core',
    categoryTitle: 'Core Semantic Engine & Workbench',
    name: 'Streaming CSV, XLSX & Audit Log Export',
    description:
      'Formula-injection safe exports with zero artificial row caps across ClickHouse queries and audit tables.',
    community: 'Unlimited',
    pro: 'Unlimited',
    enterprise: 'Unlimited',
  },
  {
    id: 'powerbi-flightsql',
    category: 'bi',
    categoryTitle: 'BI Connectors, DirectQuery & Agent Protocols',
    name: 'Power BI DirectQuery (Arrow Flight SQL + .mez / .pbids)',
    description:
      'High-throughput Arrow Flight SQL (:8815) with Power Query M connector bundle (.mez) and one-click .pbids files.',
    community: 'dash',
    pro: 'check',
    enterprise: 'check',
  },
  {
    id: 'tabular-dax-pgwire',
    category: 'bi',
    categoryTitle: 'BI Connectors, DirectQuery & Agent Protocols',
    name: 'XMLA Tabular Level 3 (TMSCHEMA / DAX) & PG-Wire (:5433)',
    description:
      'Power BI / SSAS Tabular CSDL metadata, ms-binxml compression, DAX evaluator, and Postgres wire SQL.',
    community: 'dash',
    pro: 'check',
    enterprise: 'check',
  },
  {
    id: 'governed-mcp',
    category: 'bi',
    categoryTitle: 'BI Connectors, DirectQuery & Agent Protocols',
    name: 'Governed AI / MCP Endpoint & Pivot Share Links',
    description:
      'Role-enforced /mcp JSON-RPC semantic tools and zero-row-cache Pivot share links evaluated per opening user.',
    community: 'dash',
    pro: 'check',
    enterprise: 'check',
  },
  {
    id: 'oidc-jwks-rls',
    category: 'governance',
    categoryTitle: 'Security, Identity & Compliance',
    name: 'OIDC / JWKS SSO & Dynamic EffectiveUserName RLS',
    description:
      'Zero-secret asymmetric JWT verification (Entra ID, Okta, Keycloak) mapped dynamically into OLAP IR security predicates.',
    community: 'Basic / HS256',
    pro: 'Role RLS',
    enterprise: 'OIDC + Dynamic RLS',
  },
  {
    id: 'postgres-ha-tasks',
    category: 'governance',
    categoryTitle: 'Security, Identity & Compliance',
    name: 'Postgres HA Audit Store, Durable Tasks & OTLP Export',
    description:
      'Multi-node Postgres query/event ledger, crash-safe background task leasing, and OpenTelemetry SIEM export.',
    community: 'Single-node Turso',
    pro: 'Turso + Tasks',
    enterprise: 'Postgres HA + OTLP',
  },
  {
    id: 'offline-lic-seats',
    category: 'enterprise',
    categoryTitle: 'Licensing, Activation & Deployment',
    name: '14-Day Trial, Seat Licensing & Air-Gapped Offline .lic',
    description:
      'Machine-locked one-time 14-day evaluation, instant in-place key unlock, and signed Ed25519 .lic certificates.',
    community: '1 device / free',
    pro: '2 devices / user',
    enterprise: '3 devices + .lic',
  },
] as const

export function defaultCommunitySnapshot(): LicenseSnapshot {
  return {
    edition: 'community',
    edition_label: 'Community',
    tier: 'community',
    status: 'community_free',
    licensed_to: null,
    seats: 1,
    is_trial: false,
    trial_days_remaining: null,
    trial_eligible: true,
    trial_claimed_at: null,
    trial_blocked_reason: null,
    expires_at: null,
    grace_active: false,
    masked_key: null,
    unlocked_engines: ['clickhouse'],
    unlocked_features: [
      'clickhouse',
      'server_dashboard',
      'xmla_mdx',
      'excel_odc',
      'visual_cube_designer',
      'browser_pivot',
      'csv_xlsx_export',
    ],
    clickhouse_free_forever: true,
    fingerprint_prefix: 'local-dev',
    reason: null,
  }
}

export function clampSeats(seats: number): number {
  if (!Number.isFinite(seats)) return 1
  return Math.max(1, Math.min(10_000, Math.round(seats)))
}

export function computePlanTotal(plan: PlanSlug, cycle: BillingCycle, seats: number) {
  const def = PRICING_PLANS.find((p) => p.slug === plan) ?? PRICING_PLANS[0]
  const safeSeats = plan === 'community' ? 1 : clampSeats(seats)
  const perUser = cycle === 'annual' ? def.annualPerUserUsd : def.monthlyPerUserUsd
  const monthlyTotal = perUser * safeSeats
  const annualTotal = monthlyTotal * 12
  return {
    perUser,
    seats: safeSeats,
    monthlyTotal,
    annualTotal,
    discountPct: cycle === 'annual' ? def.annualDiscountPct : 0,
  }
}

export function filterCapabilities(
  category: 'all' | CapabilityCategory,
  searchQuery: string,
): CapabilityGroup[] {
  const q = searchQuery.trim().toLowerCase()
  const groups = new Map<CapabilityCategory, CapabilityGroup>()

  for (const row of CAPABILITY_MATRIX) {
    if (category !== 'all' && row.category !== category) continue
    if (q) {
      const hay = `${row.name} ${row.description} ${row.categoryTitle} ${row.community} ${row.pro} ${row.enterprise}`.toLowerCase()
      if (!hay.includes(q)) continue
    }
    let group = groups.get(row.category)
    if (!group) {
      group = { category: row.category, title: row.categoryTitle, rows: [] }
      groups.set(row.category, group)
    }
    group.rows.push(row)
  }

  return Array.from(groups.values())
}

export function requiredPlanForEngine(engineType: string): PlanSlug {
  const norm = engineType.trim().toLowerCase()
  if (norm === 'clickhouse') return 'community'
  if (norm === 'iceberg_rest' || norm === 'iceberg') return 'enterprise'
  return 'pro'
}

export function isEngineUnlocked(snapshot: LicenseSnapshot, engineType: string): boolean {
  const norm = engineType.trim().toLowerCase()
  // ClickHouse integration + server + dashboard NEVER require a license (ADR-0025).
  if (norm === 'clickhouse') return true
  if (snapshot.unlocked_engines.some((e) => e.toLowerCase() === norm)) return true
  if (snapshot.edition === 'enterprise') return true
  if (snapshot.edition === 'pro' && norm !== 'iceberg_rest') return true
  return snapshot.is_trial
}

export function editionBadgeLabel(snapshot: LicenseSnapshot): string {
  if (snapshot.is_trial && snapshot.edition !== 'community') {
    const days = snapshot.trial_days_remaining
    return days !== null ? `14-Day Trial (${days}d left)` : '14-Day Trial'
  }
  if (snapshot.edition === 'enterprise') {
    return snapshot.seats > 1 ? `Enterprise · ${snapshot.seats} seats` : 'Enterprise'
  }
  if (snapshot.edition === 'pro') {
    return snapshot.seats > 1 ? `Pro · ${snapshot.seats} seats` : 'Pro'
  }
  return 'Community'
}

export function formatPurchaseUrl(plan: PlanSlug, cycle: BillingCycle, seats: number): string {
  const safeSeats = clampSeats(seats)
  return `https://olapreaver.dev/pricing?plan=${plan}&billing=${cycle}&seats=${safeSeats}`
}

export type PreviewLicenseParseResult =
  | { kind: 'trial'; key: string; licensedTo?: string }
  | { kind: 'paid'; edition: 'pro' | 'enterprise'; maskedKey: string; seats?: number; licensedTo?: string }

const STRUCTURED_KEY_RE = /^OLAP-(PRO|ENT|BIZ|TRIAL)-([A-Z0-9]{4})-([A-Z0-9]{4})-([A-Z0-9]{4})-([A-Z0-9]{4})$/

export function parsePreviewLicenseInput(rawInput: string): PreviewLicenseParseResult {
  const trimmed = rawInput.trim()
  if (!trimmed) {
    throw new Error('Enter a license key or signed .lic JSON certificate.')
  }

  if (trimmed.startsWith('{')) {
    let parsed: { token?: unknown; license_key?: unknown; tier?: unknown; seats?: unknown; licensed_to?: unknown }
    try {
      parsed = JSON.parse(trimmed)
    } catch {
      throw new Error('Invalid .lic JSON payload.')
    }
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
      throw new Error('.lic JSON must be an object containing a signed token or license_key.')
    }
    if (typeof parsed.token === 'string' && parsed.token.trim().startsWith('OLAP1.')) {
      const tierRaw = String(parsed.tier ?? '').toLowerCase()
      const edition = tierRaw === 'enterprise' || tierRaw === 'business' ? 'enterprise' : 'pro'
      return {
        kind: 'paid',
        edition,
        maskedKey: 'OLAP1.****',
        seats: typeof parsed.seats === 'number' ? clampSeats(parsed.seats) : undefined,
        licensedTo: typeof parsed.licensed_to === 'string' ? parsed.licensed_to.trim() || undefined : undefined,
      }
    }
    if (typeof parsed.license_key === 'string' && parsed.license_key.trim()) {
      const inner = parsed.license_key.trim()
      if (inner.startsWith('{')) {
        throw new Error('.lic JSON license_key cannot contain nested JSON.')
      }
      const res = parsePreviewLicenseInput(inner)
      if (res.kind === 'paid') {
        return {
          ...res,
          seats: typeof parsed.seats === 'number' ? clampSeats(parsed.seats) : res.seats,
          licensedTo:
            typeof parsed.licensed_to === 'string' ? parsed.licensed_to.trim() || res.licensedTo : res.licensedTo,
        }
      }
      return res
    }
    throw new Error('.lic JSON must contain a signed Ed25519 token or license_key.')
  }

  const upper = trimmed.toUpperCase()
  const m = STRUCTURED_KEY_RE.exec(upper)
  if (m) {
    const [, prefix, s1, s2, s3] = m
    if ([s1, s2, s3].every((seg) => seg === 'XXXX' || seg === '0000')) {
      throw new Error('Placeholder sample key is not an activated license.')
    }
    if (prefix === 'TRIAL') {
      return { kind: 'trial', key: upper }
    }
    const edition = prefix === 'ENT' || prefix === 'BIZ' ? 'enterprise' : 'pro'
    return {
      kind: 'paid',
      edition,
      maskedKey: `${upper.slice(0, 9)}****-****-${upper.slice(-4)}`,
    }
  }

  if (trimmed.startsWith('OLAP1.')) {
    const parts = trimmed.split('.')
    if (parts.length === 3 && parts[1].length > 0 && parts[2].length > 0) {
      return {
        kind: 'paid',
        edition: 'enterprise',
        maskedKey: 'OLAP1.****',
      }
    }
  }

  throw new Error(
    'Expected OLAP-PRO-XXXX-XXXX-XXXX-XXXX, OLAP-ENT-..., OLAP-TRIAL-..., OLAP1.<payload>.<sig>, or signed .lic JSON.',
  )
}

