/**
 * Pure domain helpers for guided onboarding, the Connection Wizard, the Cube
 * Starter Templates, and dynamic starter MDX generation.
 *
 * Kept dependency-free (only `./*` pure modules) so `node --test` can execute
 * it directly without Vite or Tauri runtime shims.
 */
import {
  BLOCKED_SECRET_OPTION_KEYS,
  defaultPortForType,
  templatePresetFor,
  type ConnectionDraft,
  type SupportedDbType,
} from './connectionPresets.ts'
import {
  suggestSchemaFilePath,
  type WizardCubeDraft,
} from './cubeWizard.ts'
import type { CubeMeta } from './mdxLanguage.ts'

export interface ConnectionEngineGuide {
  type: SupportedDbType
  label: string
  tagline: string
  whenToUse: string
  defaultHost: string
  defaultPort: number
  defaultUser: string
  defaultDatabase: string
  defaultSchemaFile: string
  hints: string[]
}

export const CONNECTION_ENGINE_CATALOG: readonly ConnectionEngineGuide[] = [
  {
    type: 'clickhouse',
    label: 'ClickHouse',
    tagline: 'Sub-second columnar analytics over massive event & fact tables.',
    whenToUse: 'Best default for high-volume OLAP stars and daily reporting workloads.',
    defaultHost: '127.0.0.1',
    defaultPort: 9000,
    defaultUser: 'rolap',
    defaultDatabase: 'foodmart',
    defaultSchemaFile: 'schemas/examples/foodmart_cube.yaml',
    hints: [
      'Use 127.0.0.1 instead of localhost on Windows so native TCP port 9000 connects reliably.',
      'Native TCP port is 9000; HTTP monitoring/health probes automatically check 8123.',
    ],
  },
  {
    type: 'starrocks',
    label: 'StarRocks',
    tagline: 'MPP vectorized SQL engine with primary-key upserts and materialized views.',
    whenToUse: 'Great for real-time mutable business tables and external Iceberg catalogs.',
    defaultHost: '127.0.0.1',
    defaultPort: 8030,
    defaultUser: 'root',
    defaultDatabase: 'rolap_sales',
    defaultSchemaFile: 'templates/connections/starrocks_cube.yaml',
    hints: [
      'Connects via Frontend (FE) HTTP SQL on port 8030.',
      'Specify an external or internal catalog name under Advanced Options if not using default_catalog.',
    ],
  },
  {
    type: 'doris',
    label: 'Apache Doris',
    tagline: 'Unified real-time analytical database with MySQL protocol & HTTP SQL.',
    whenToUse: 'Ideal when your warehouse runs Apache Doris FE clusters for operational BI.',
    defaultHost: '127.0.0.1',
    defaultPort: 8030,
    defaultUser: 'root',
    defaultDatabase: 'sales',
    defaultSchemaFile: 'schemas/doris_sales_cube.yaml',
    hints: [
      'Uses FE HTTP SQL (default port 8030). Verify query_port / http_port in fe.conf.',
    ],
  },
  {
    type: 'iceberg_rest',
    label: 'Iceberg REST (Lakehouse)',
    tagline: 'Query Apache Iceberg tables in S3/MinIO/RustFS via DuckDB v2 federation.',
    whenToUse: 'Use when your analytical tables live in Polaris / Nessie / Tabular REST catalogs.',
    defaultHost: '127.0.0.1',
    defaultPort: 8181,
    defaultUser: 'root',
    defaultDatabase: 'rustfs_catalog',
    defaultSchemaFile: 'templates/connections/iceberg_cube.yaml',
    hints: [
      'Store S3 credentials in environment variables and reference them with env:VAR_NAME.',
      'Requires a reachable Iceberg REST Catalog URI and S3-compatible object endpoint.',
    ],
  },
  {
    type: 'duckdb',
    label: 'DuckDB (Local / Embedded)',
    tagline: 'Zero-ops local Parquet & CSV warehouse for fast prototyping and CI checks.',
    whenToUse: 'Best for exploring local .duckdb files or trying semantic cubes without a cluster.',
    defaultHost: ':memory:',
    defaultPort: 0,
    defaultUser: 'duckdb',
    defaultDatabase: 'main',
    defaultSchemaFile: 'schemas/examples/sales_cube.yaml',
    hints: [
      'Set Host to a local .duckdb file path or :memory: for ephemeral testing.',
      'Port is unused for embedded DuckDB.',
    ],
  },
] as const

export function buildDraftForEngine(
  engineType: SupportedDbType,
  existingNames: string[] = [],
): ConnectionDraft {
  let base: ConnectionDraft
  if (engineType === 'starrocks' || engineType === 'iceberg_rest') {
    base = templatePresetFor(engineType)
  } else {
    const guide =
      CONNECTION_ENGINE_CATALOG.find((g) => g.type === engineType) ??
      CONNECTION_ENGINE_CATALOG[0]
    base = {
      name: `${guide.label.split(' ')[0]} Local`,
      type: guide.type,
      host: guide.defaultHost,
      port: guide.defaultPort ?? defaultPortForType(guide.type),
      user: guide.defaultUser,
      password: '',
      database: guide.defaultDatabase,
      schema_file: guide.defaultSchemaFile,
      options:
        guide.type === 'doris'
          ? { protocol: 'http', fe_http_port: '8030', catalog: 'internal' }
          : {},
    }
  }

  const taken = new Set(existingNames.map((n) => n.trim().toLowerCase()))
  let candidate = base.name
  let suffix = 2
  while (taken.has(candidate.toLowerCase())) {
    candidate = `${base.name} ${suffix}`
    suffix += 1
  }
  return {
    ...base,
    name: candidate,
    options: { ...base.options },
  }
}

export interface ConnectionDraftValidation {
  valid: boolean
  errors: string[]
  warnings: string[]
}

export function validateConnectionDraft(
  draft: ConnectionDraft,
): ConnectionDraftValidation {
  const errors: string[] = []
  const warnings: string[] = []

  if (!draft.name.trim()) errors.push('Connection name is required.')
  if (!draft.type.trim()) errors.push('Engine type is required.')
  if (!draft.host.trim()) errors.push('Host (or file path / :memory: for DuckDB) is required.')
  if (!draft.database.trim()) errors.push('Default database or catalog name is required.')

  if (draft.type !== 'duckdb') {
    const portNum = Number(draft.port)
    if (!Number.isInteger(portNum) || portNum <= 0 || portNum > 65535) {
      errors.push('Port must be an integer between 1 and 65535.')
    }
  }

  if (draft.type === 'clickhouse' && draft.host.trim().toLowerCase() === 'localhost') {
    warnings.push(
      'On Windows, prefer 127.0.0.1 over localhost for ClickHouse native TCP (9000) to avoid IPv6 resolution timeouts.',
    )
  }

  if (draft.type === 'iceberg_rest') {
    const uri = (draft.options?.catalog_uri ?? '').trim()
    if (!uri) {
      errors.push('Iceberg REST connections require a Catalog URI (e.g. http://127.0.0.1:8181/api/catalog).')
    }
  }

  for (const key of Object.keys(draft.options ?? {})) {
    const norm = key.trim().toLowerCase()
    if (BLOCKED_SECRET_OPTION_KEYS.has(norm)) {
      errors.push(
        `Option '${key}' cannot store plaintext secrets. Use Password or an env:VAR_NAME reference instead.`,
      )
    }
  }

  return {
    valid: errors.length === 0,
    errors,
    warnings,
  }
}

export interface CubeStarterTemplate {
  id: 'star_sales' | 'wide_orders' | 'inventory_snapshot'
  title: string
  badge: string
  summary: string
  bestFor: string
}

export const CUBE_STARTER_TEMPLATES: readonly CubeStarterTemplate[] = [
  {
    id: 'star_sales',
    title: 'Retail Star Schema',
    badge: 'Recommended',
    summary: 'Fact order lines joined to Product and Calendar dimensions with Prior-Year Revenue.',
    bestFor: 'Classic Kimball star models with lookup tables and year-over-year comparisons.',
  },
  {
    id: 'wide_orders',
    title: 'Single Wide Table (Zero Joins)',
    badge: 'Fastest setup',
    summary: 'One flat table using degenerate dimensions and auto-derived Year / Month / Day levels.',
    bestFor: 'Denormalized warehouse views or beginners starting from a single table.',
  },
  {
    id: 'inventory_snapshot',
    title: 'Inventory Snapshot (Semi-Additive)',
    badge: 'Balance tracking',
    summary: 'Daily warehouse stock balances configured with last_non_empty rollups across Time.',
    bestFor: 'Point-in-time metrics like closing stock, headcount, or account balances.',
  },
] as const

export function applyCubeStarterTemplate(
  templateId: CubeStarterTemplate['id'],
  datasource = 'clickhouse_prod',
): WizardCubeDraft {
  const ds = datasource.trim() || 'clickhouse_prod'

  if (templateId === 'wide_orders') {
    return {
      name: 'OrdersWide',
      description: 'Denormalized order metrics directly on a single table without joins.',
      datasource: ds,
      factTable: 'sales.orders',
      grain: 'one row per order line',
      defaultMeasure: 'Revenue',
      filePath: suggestSchemaFilePath('OrdersWide'),
      measures: [
        {
          id: 'tpl_m_rev',
          name: 'Revenue',
          column: 'net_amount',
          aggregation: 'sum',
          formatString: '#,##0.00',
          calculated: false,
          expression: '',
          folder: 'Sales',
        },
        {
          id: 'tpl_m_cnt',
          name: 'Order Count',
          column: 'order_id',
          aggregation: 'count_distinct',
          formatString: '#,##0',
          calculated: false,
          expression: '',
          folder: 'Sales',
        },
      ],
      dimensions: [
        {
          id: 'tpl_d_time',
          name: 'Order Date',
          table: '',
          degenerate: true,
          factColumn: '',
          dimColumn: '',
          relationship: 'many_to_one',
          hierarchyName: 'Calendar',
          isCalendar: true,
          levels: [
            { id: 'tpl_l_yr', name: 'Year', column: 'order_date', timePart: 'year' },
            { id: 'tpl_l_mo', name: 'Month', column: 'order_date', timePart: 'month' },
            { id: 'tpl_l_dy', name: 'Day', column: 'order_date', timePart: 'day' },
          ],
        },
        {
          id: 'tpl_d_ch',
          name: 'Channel',
          table: '',
          degenerate: true,
          factColumn: '',
          dimColumn: '',
          relationship: 'many_to_one',
          hierarchyName: 'Channel',
          levels: [
            { id: 'tpl_l_ch', name: 'Sales Channel', column: 'sales_channel', timePart: '' },
          ],
        },
      ],
    }
  }

  if (templateId === 'inventory_snapshot') {
    return {
      name: 'Inventory',
      description: 'Daily closing stock balance cube with semi-additive Time aggregation.',
      datasource: ds,
      factTable: 'warehouse.inventory_daily',
      grain: 'one row per warehouse, SKU, and day',
      defaultMeasure: 'Closing Stock',
      filePath: suggestSchemaFilePath('Inventory'),
      measures: [
        {
          id: 'tpl_m_stock',
          name: 'Closing Stock',
          column: 'on_hand_qty',
          aggregation: 'sum',
          formatString: '#,##0',
          calculated: false,
          expression: '',
          semiAdditive: 'last_non_empty',
          folder: 'Balances',
        },
        {
          id: 'tpl_m_val',
          name: 'Stock Value',
          column: 'stock_value',
          aggregation: 'sum',
          formatString: '$#,##0.00',
          calculated: false,
          expression: '',
          semiAdditive: 'last_non_empty',
          folder: 'Balances',
        },
      ],
      dimensions: [
        {
          id: 'tpl_d_inv_date',
          name: 'Time',
          table: 'warehouse.dim_date',
          degenerate: false,
          factColumn: 'snapshot_date_id',
          dimColumn: 'id',
          relationship: 'many_to_one',
          hierarchyName: 'Calendar',
          isCalendar: true,
          levels: [
            { id: 'tpl_l_inv_yr', name: 'Year', column: 'year', timePart: '' },
            { id: 'tpl_l_inv_mo', name: 'Month', column: 'month', timePart: '' },
            { id: 'tpl_l_inv_dt', name: 'Date', column: 'the_date', timePart: '' },
          ],
        },
        {
          id: 'tpl_d_wh',
          name: 'Warehouse',
          table: 'warehouse.dim_warehouse',
          degenerate: false,
          factColumn: 'warehouse_id',
          dimColumn: 'id',
          relationship: 'many_to_one',
          hierarchyName: 'Warehouse',
          levels: [
            { id: 'tpl_l_wh_reg', name: 'Region', column: 'region', timePart: '' },
            { id: 'tpl_l_wh_name', name: 'Warehouse Name', column: 'name', timePart: '' },
          ],
        },
      ],
    }
  }

  return {
    name: 'RetailSales',
    description: 'Order-line star schema with Product and Calendar dimensions.',
    datasource: ds,
    factTable: 'sales.fact_order_lines',
    grain: 'one row per order line',
    defaultMeasure: 'Sales Amount',
    filePath: suggestSchemaFilePath('RetailSales'),
    measures: [
      {
        id: 'tpl_m_sales',
        name: 'Sales Amount',
        column: 'net_amount',
        aggregation: 'sum',
        formatString: '$#,##0.00',
        calculated: false,
        expression: '',
        folder: 'Revenue',
      },
      {
        id: 'tpl_m_orders',
        name: 'Order Count',
        column: 'order_id',
        aggregation: 'count_distinct',
        formatString: '#,##0',
        calculated: false,
        expression: '',
        folder: 'Volume',
      },
      {
        id: 'tpl_m_py',
        name: 'Prior Year Sales',
        column: 'net_amount',
        aggregation: 'sum',
        formatString: '$#,##0.00',
        calculated: false,
        expression: '',
        offset: '-1 year',
        folder: 'Revenue',
      },
    ],
    dimensions: [
      {
        id: 'tpl_d_prod',
        name: 'Product',
        table: 'sales.dim_product',
        degenerate: false,
        factColumn: 'product_id',
        dimColumn: 'id',
        relationship: 'many_to_one',
        hierarchyName: 'Product',
        levels: [
          { id: 'tpl_l_cat', name: 'Category', column: 'category', timePart: '' },
          { id: 'tpl_l_sub', name: 'Subcategory', column: 'subcategory', timePart: '' },
          { id: 'tpl_l_prod', name: 'Product Name', column: 'name', timePart: '' },
        ],
      },
      {
        id: 'tpl_d_cal',
        name: 'Time',
        table: 'sales.dim_date',
        degenerate: false,
        factColumn: 'order_date_id',
        dimColumn: 'id',
        relationship: 'many_to_one',
        hierarchyName: 'Calendar',
        isCalendar: true,
        pyDayColumn: 'py_date_id',
        levels: [
          { id: 'tpl_l_cy', name: 'Year', column: 'year', timePart: '' },
          { id: 'tpl_l_cq', name: 'Quarter', column: 'quarter', timePart: '' },
          { id: 'tpl_l_cm', name: 'Month', column: 'month', timePart: '' },
          { id: 'tpl_l_cd', name: 'Date', column: 'the_date', timePart: '' },
        ],
      },
    ],
  }
}

export interface OnboardingSignals {
  serverConnected: boolean
  databaseCount: number
  cubeCount: number
  queryCount: number
}

export interface OnboardingStepItem {
  id: 'connect' | 'model' | 'explore' | 'bi'
  stepNumber: number
  title: string
  description: string
  status: 'done' | 'current' | 'upcoming'
  route: string
  ctaLabel: string
}

export interface OnboardingSummary {
  completedCount: number
  totalCount: number
  progressPercent: number
  allComplete: boolean
  steps: OnboardingStepItem[]
}

export function computeOnboardingSteps(signals: OnboardingSignals): OnboardingSummary {
  const hasDb = signals.databaseCount > 0
  const hasCube = signals.cubeCount > 0
  const hasQuery = signals.queryCount > 0
  const biReady = signals.serverConnected && hasCube

  const raw: Array<Omit<OnboardingStepItem, 'status'> & { done: boolean }> = [
    {
      id: 'connect',
      stepNumber: 1,
      title: 'Connect a Warehouse or Lakehouse',
      description: hasDb
        ? `${signals.databaseCount} database connection configured.`
        : 'Pick ClickHouse, StarRocks, Doris, Iceberg REST, or local DuckDB with live probe verification.',
      done: hasDb,
      route: '/connections/new',
      ctaLabel: hasDb ? 'Add Another' : 'Add Connection',
    },
    {
      id: 'model',
      stepNumber: 2,
      title: 'Design & Deploy Your First Cube',
      description: hasCube
        ? `${signals.cubeCount} semantic cube active on the server.`
        : 'Browse live tables, import a SQL SELECT, or start from a guided star-schema template.',
      done: hasCube,
      route: '/cubes/new',
      ctaLabel: hasCube ? 'Create Another Cube' : 'Create Cube',
    },
    {
      id: 'explore',
      stepNumber: 3,
      title: 'Slice & Pivot Without Writing Code',
      description: hasQuery
        ? `${signals.queryCount} analytical queries run cleanly.`
        : 'Drag fields into Rows, Columns, and Values in Visual Pivot or test an auto-generated MDX query.',
      done: hasQuery,
      route: '/query',
      ctaLabel: 'Open Pivot & Query',
    },
    {
      id: 'bi',
      stepNumber: 4,
      title: 'Connect Excel, Power BI, or AI (MCP)',
      description: biReady
        ? 'Live XMLA, .odc PivotTable, MCP, and PG-Wire endpoints are ready for clients.'
        : 'Once a cube is deployed online, copy one-click Excel .odc, Claude MCP, or DBeaver PG-Wire strings.',
      done: biReady && hasQuery,
      route: '/xmla',
      ctaLabel: 'View BI Endpoints',
    },
  ]

  let assignedCurrent = false
  const steps: OnboardingStepItem[] = raw.map((item) => {
    let status: 'done' | 'current' | 'upcoming'
    if (item.done) {
      status = 'done'
    } else if (!assignedCurrent) {
      status = 'current'
      assignedCurrent = true
    } else {
      status = 'upcoming'
    }
    const { done: _done, ...rest } = item
    return { ...rest, status }
  })

  const completedCount = steps.filter((s) => s.status === 'done').length
  const totalCount = steps.length
  return {
    completedCount,
    totalCount,
    progressPercent: Math.round((completedCount / totalCount) * 100),
    allComplete: completedCount === totalCount,
    steps,
  }
}

export interface StarterMdxExample {
  name: string
  mdx: string
}

const DEFAULT_FOODMART_EXAMPLES: StarterMdxExample[] = [
  {
    name: 'Unit Sales by Brand',
    mdx: `SELECT\n  {[Measures].[Unit Sales]} ON COLUMNS,\n  {[Product].[Brand].Members} ON ROWS\nFROM [Sales]`,
  },
  {
    name: 'Unit and Store Sales by Brand and Quarter',
    mdx: `SELECT\n  {[Measures].[Unit Sales], [Measures].[Store Sales]} ON COLUMNS,\n  CROSSJOIN(\n    {[Product].[Brand].Members},\n    {[Time].[Quarter].Members}\n  ) ON ROWS\nFROM [Sales]`,
  },
  {
    name: 'Store Sales by Year',
    mdx: `SELECT\n  {[Measures].[Store Sales]} ON COLUMNS,\n  {[Time].[Year].Members} ON ROWS\nFROM [Sales]`,
  },
]

function levelRef(dimName: string, hierName: string | undefined, levelName: string): string {
  const h = (hierName ?? '').trim()
  if (h && h.toLowerCase() !== dimName.toLowerCase()) {
    return `[${dimName}].[${h}].[${levelName}]`
  }
  return `[${dimName}].[${levelName}]`
}

export function buildStarterQueriesForCube(cube?: CubeMeta | null): StarterMdxExample[] {
  if (!cube || !cube.name) return DEFAULT_FOODMART_EXAMPLES
  const visibleMeasures = (cube.measures ?? []).filter((m) => !m.hidden)
  const m1 = visibleMeasures[0] ?? cube.measures?.[0]
  const m2 = visibleMeasures[1] ?? cube.measures?.[1]
  if (!m1) return DEFAULT_FOODMART_EXAMPLES

  const levelSlots: Array<{ dimName: string; ref: string; label: string }> = []
  for (const dim of cube.dimensions ?? []) {
    const h = dim.hierarchies?.[0]
    const l = h?.levels?.[0]
    if (l) {
      levelSlots.push({
        dimName: dim.name,
        ref: levelRef(dim.name, h?.name, l.name),
        label: l.name,
      })
    }
  }

  const slot1 = levelSlots[0]
  const slot2 = levelSlots[1]

  if (!slot1) {
    return [
      {
        name: `${cube.name}: ${m1.name}`,
        mdx: `SELECT\n  {[Measures].[${m1.name}]} ON COLUMNS\nFROM [${cube.name}]`,
      },
    ]
  }

  const out: StarterMdxExample[] = [
    {
      name: `${m1.name} by ${slot1.label}`,
      mdx: `SELECT\n  {[Measures].[${m1.name}]} ON COLUMNS,\n  NON EMPTY {${slot1.ref}.Members} ON ROWS\nFROM [${cube.name}]`,
    },
  ]

  if (m2 && slot2) {
    out.push({
      name: `${m1.name} & ${m2.name} by ${slot1.label} × ${slot2.label}`,
      mdx: `SELECT\n  {[Measures].[${m1.name}], [Measures].[${m2.name}]} ON COLUMNS,\n  NON EMPTY CROSSJOIN(\n    {${slot1.ref}.Members},\n    {${slot2.ref}.Members}\n  ) ON ROWS\nFROM [${cube.name}]`,
    })
  } else if (m2) {
    out.push({
      name: `${m1.name} vs ${m2.name}`,
      mdx: `SELECT\n  {[Measures].[${m1.name}], [Measures].[${m2.name}]} ON COLUMNS,\n  NON EMPTY {${slot1.ref}.Members} ON ROWS\nFROM [${cube.name}]`,
    })
  }

  if (slot2) {
    out.push({
      name: `${m1.name} by ${slot2.label}`,
      mdx: `SELECT\n  {[Measures].[${m1.name}]} ON COLUMNS,\n  NON EMPTY {${slot2.ref}.Members} ON ROWS\nFROM [${cube.name}]`,
    })
  } else {
    out.push({
      name: `${cube.name} Total (${m1.name})`,
      mdx: `SELECT\n  {[Measures].[${m1.name}]} ON COLUMNS\nFROM [${cube.name}]`,
    })
  }

  return out
}
