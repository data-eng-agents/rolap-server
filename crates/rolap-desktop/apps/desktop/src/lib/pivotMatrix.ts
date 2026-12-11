/**
 * Pure Browser Pivot Builder, Cross-Tab Matrix, Drillthrough MDX, OOXML `.xlsx`,
 * Office Data Connection (`.odc`), CSV, and RLS-Safe Share Codec.
 *
 * Kept free of `@/` aliases and external npm dependencies so `node --test`
 * executes every function directly without Vite or bundled binary packages.
 */

export interface PivotFieldRef {
  dimension: string
  hierarchy?: string | null
  level: string
}

export interface PivotFilterSpec {
  member: string
}

export interface PivotZoneConfig {
  catalog?: string
  cube: string
  role?: string
  rows: PivotFieldRef[]
  columns: PivotFieldRef[]
  values: string[]
  filters: PivotFilterSpec[]
}

export interface TabularColumn {
  name: string
  type?: string | null
}

export interface PivotAxisHeader {
  key: string
  labels: string[]
  coordinates: string[]
}

export interface PivotMeasureMeta {
  name: string
  aggregation?: string | null
  calculated?: boolean
  expression?: string | null
  semi_additive?: string | null
}

export interface PivotColumnHeader extends PivotAxisHeader {
  measure: string
  displayLabel: string
  additive: boolean
}

export interface PivotCrossTabMatrix {
  cube: string
  rowFieldLabels: string[]
  rowHeaders: PivotAxisHeader[]
  colHeaders: PivotColumnHeader[]
  cells: (number | null)[][]
  rowTotals: (number | null)[]
  colTotals: (number | null)[]
  grandTotal: number | null
  hasNonAdditiveMeasures: boolean
}

export function isAdditiveMeasure(meta?: PivotMeasureMeta | null): boolean {
  if (!meta) return true
  if (meta.semi_additive && meta.semi_additive.trim() !== '') return false
  if (meta.calculated) return false
  if (meta.expression && meta.expression.trim() !== '') return false
  const agg = (meta.aggregation ?? 'sum').trim().toLowerCase()
  return agg === '' || agg === 'sum' || agg === 'count'
}

function escapeMdxBracket(raw: string): string {
  return `[${raw.replace(/\]/g, ']]')}]`
}

function formatMeasureRef(name: string): string {
  const trimmed = name.trim()
  const clean = trimmed.replace(/^\[Measures\]\.\s*/i, '').replace(/^\[|\]$/g, '')
  return `[Measures].${escapeMdxBracket(clean)}`
}

function formatLevelMembersSet(field: PivotFieldRef): string {
  const dim = escapeMdxBracket(field.dimension.trim())
  const level = escapeMdxBracket(field.level.trim())
  const hier = field.hierarchy?.trim()
  if (hier && hier.toLowerCase() !== field.dimension.trim().toLowerCase()) {
    return `${dim}.${escapeMdxBracket(hier)}.${level}.Members`
  }
  return `${dim}.${level}.Members`
}

function formatMemberPath(memberPath: string): string {
  const trimmed = memberPath.trim()
  if (!trimmed) return ''
  const parts = trimmed
    .split('.')
    .map((p) => p.trim().replace(/^\[|\]$/g, ''))
    .filter(Boolean)
  if (parts.length === 0) return ''
  return parts.map(escapeMdxBracket).join('.')
}

export function formatCoordinateMember(field: PivotFieldRef, value: unknown): string {
  const rawVal = value == null || value === '' ? 'Unknown' : String(value)
  const dim = escapeMdxBracket(field.dimension.trim())
  const hier = field.hierarchy?.trim()
  const level = escapeMdxBracket(field.level.trim())
  const member = escapeMdxBracket(rawVal)
  if (hier && hier.toLowerCase() !== field.dimension.trim().toLowerCase()) {
    return `${dim}.${escapeMdxBracket(hier)}.${level}.${member}`
  }
  return `${dim}.${level}.${member}`
}

function buildSlicerClause(filters: PivotFilterSpec[], extraCoordinates: string[] = []): string {
  const seen = new Set<string>()
  const members: string[] = []
  for (const raw of [...filters.map((f) => f.member), ...extraCoordinates]) {
    const formatted = formatMemberPath(raw)
    if (formatted && !seen.has(formatted)) {
      seen.add(formatted)
      members.push(formatted)
    }
  }
  if (members.length === 0) return ''
  if (members.length === 1) return ` WHERE ${members[0]}`
  return ` WHERE (${members.join(', ')})`
}

function joinSetExpr(sets: string[]): string {
  if (sets.length === 0) return '{}'
  if (sets.length === 1) return sets[0]
  return sets.reduce((acc, cur) => `CrossJoin(${acc}, ${cur})`)
}

/**
 * Generates an MDX `SELECT` statement for the 4-zone Pivot Builder.
 */
export function buildPivotMdx(config: PivotZoneConfig): string {
  const cube = config.cube.trim() || 'Cube'
  const measures = config.values.length > 0 ? config.values : ['Count']
  const measureSet = `{${measures.map(formatMeasureRef).join(', ')}}`

  const colDimSets = config.columns.map(formatLevelMembersSet)
  const colAxis =
    colDimSets.length > 0
      ? `NON EMPTY ${joinSetExpr([measureSet, ...colDimSets])} ON COLUMNS`
      : `${measureSet} ON COLUMNS`

  const axes = [colAxis]
  if (config.rows.length > 0) {
    const rowDimSets = config.rows.map(formatLevelMembersSet)
    axes.push(`NON EMPTY ${joinSetExpr(rowDimSets)} ON ROWS`)
  }

  const whereClause = buildSlicerClause(config.filters)
  return `SELECT ${axes.join(', ')} FROM ${escapeMdxBracket(cube)}${whereClause}`
}

/**
 * Generates a governed `DRILLTHROUGH MAXROWS <N>` statement anchored to a cell's
 * dimension coordinates and active slicer filters.
 */
export function buildDrillthroughMdx(
  config: PivotZoneConfig,
  coordinates: string[],
  maxRows = 1000,
): string {
  const clampedRows = Math.max(1, Math.min(10_000, Math.floor(maxRows || 1000)))
  const cube = config.cube.trim() || 'Cube'
  const measures = config.values.length > 0 ? config.values : ['Count']
  const measureSet = `{${measures.map(formatMeasureRef).join(', ')}}`
  const whereClause = buildSlicerClause(config.filters, coordinates)
  return `DRILLTHROUGH MAXROWS ${clampedRows} SELECT ${measureSet} ON COLUMNS FROM ${escapeMdxBracket(cube)}${whereClause}`
}

function normalizeColKey(name: string): string {
  return name.toLowerCase().replace(/[^a-z0-9]+/g, '')
}

function resolveColumnIndices(
  columns: TabularColumn[],
  config: PivotZoneConfig,
): {
  rowIndices: number[]
  colIndices: number[]
  measureIndices: { measure: string; idx: number }[]
} {
  const used = new Set<number>()
  const findCol = (candidates: string[]): number => {
    const normCandidates = candidates.map(normalizeColKey).filter(Boolean)
    for (const norm of normCandidates) {
      const idx = columns.findIndex((c, i) => !used.has(i) && normalizeColKey(c.name) === norm)
      if (idx >= 0) return idx
    }
    for (const norm of normCandidates) {
      const idx = columns.findIndex(
        (c, i) => !used.has(i) && normalizeColKey(c.name).endsWith(norm),
      )
      if (idx >= 0) return idx
    }
    return -1
  }

  const rowIndices: number[] = []
  for (const rf of config.rows) {
    let idx = findCol([
      `${rf.dimension}_${rf.level}`,
      `${rf.dimension}.${rf.level}`,
      rf.level,
      rf.dimension,
    ])
    if (idx < 0) {
      idx = columns.findIndex((_, i) => !used.has(i))
    }
    if (idx >= 0) used.add(idx)
    rowIndices.push(idx)
  }

  const colIndices: number[] = []
  for (const cf of config.columns) {
    let idx = findCol([
      `${cf.dimension}_${cf.level}`,
      `${cf.dimension}.${cf.level}`,
      cf.level,
      cf.dimension,
    ])
    if (idx < 0) {
      idx = columns.findIndex((_, i) => !used.has(i))
    }
    if (idx >= 0) used.add(idx)
    colIndices.push(idx)
  }

  const measures = config.values.length > 0 ? config.values : ['Value']
  const measureIndices: { measure: string; idx: number }[] = []
  for (const m of measures) {
    let idx = findCol([m, `Measures_${m}`, `Measures.${m}`])
    if (idx < 0) {
      idx = columns.findIndex((_, i) => !used.has(i))
    }
    if (idx >= 0) used.add(idx)
    measureIndices.push({ measure: m, idx })
  }

  return { rowIndices, colIndices, measureIndices }
}

function toNumber(v: unknown): number | null {
  if (typeof v === 'number' && Number.isFinite(v)) return v
  if (typeof v === 'string') {
    const trimmed = v.trim()
    if (!trimmed) return null
    const parsed = Number(trimmed)
    return Number.isFinite(parsed) ? parsed : null
  }
  return null
}

interface CellAccumulator {
  values: number[]
  additive: boolean
  aggregation: string
}

function lookupMeasureMeta(
  measureName: string,
  catalog: PivotMeasureMeta[],
): PivotMeasureMeta | undefined {
  const clean = measureName
    .trim()
    .replace(/^\[Measures\]\.\s*/i, '')
    .replace(/^\[|\]$/g, '')
  const exact = catalog.find(
    (m) => m.name.trim().toLowerCase() === clean.toLowerCase(),
  )
  if (exact) return exact
  const norm = normalizeColKey(clean)
  return catalog.find((m) => normalizeColKey(m.name) === norm)
}

function resolveCollapsedCell(acc: CellAccumulator | undefined): number | null {
  if (!acc || acc.values.length === 0) return null
  if (acc.additive) {
    return acc.values.reduce((sum, v) => sum + v, 0)
  }
  if (acc.values.length === 1) {
    return acc.values[0]
  }
  // Exact re-aggregation is only mathematically sound for plain MIN/MAX;
  // AVG, COUNT_DISTINCT, semi-additive, and calculated ratios cannot be
  // reconstructed once fine-grain weights/distinct sets are collapsed.
  if (acc.aggregation === 'min') {
    return Math.min(...acc.values)
  }
  if (acc.aggregation === 'max') {
    return Math.max(...acc.values)
  }
  return null
}

/**
 * Indicates whether a horizontal row total column is semantically valid:
 * only when all columns belong to a single purely additive measure.
 */
export function hasAdditiveRowTotals(matrix: PivotCrossTabMatrix): boolean {
  if (matrix.colHeaders.length <= 1) return false
  const distinctMeasures = new Set(matrix.colHeaders.map((c) => c.measure))
  if (distinctMeasures.size !== 1) return false
  return matrix.colHeaders.every((c) => c.additive)
}

/**
 * Reshapes flat tabular backend results into a 2D cross-tab matrix with
 * distinct column headers, row headers, additivity-aware row/column totals,
 * and drillthrough coordinates per cell.
 */
export function buildCrossTabMatrix(
  columns: TabularColumn[],
  rows: unknown[][],
  config: PivotZoneConfig,
  measureCatalog: PivotMeasureMeta[] = [],
): PivotCrossTabMatrix {
  const { rowIndices, colIndices, measureIndices } = resolveColumnIndices(columns, config)
  const rowFieldLabels = config.rows.map((r) => r.level || r.dimension)
  const multiMeasure = measureIndices.length > 1

  const measureSemantics = new Map<
    string,
    { additive: boolean; aggregation: string }
  >()
  for (const mi of measureIndices) {
    const meta = lookupMeasureMeta(mi.measure, measureCatalog)
    const additive = isAdditiveMeasure(meta)
    const rawAgg = (meta?.aggregation ?? 'sum').trim().toLowerCase()
    const aggregation =
      meta?.semi_additive && meta.semi_additive.trim() !== ''
        ? 'semi_additive'
        : meta?.calculated || (meta?.expression && meta.expression.trim() !== '')
          ? 'calculated'
          : rawAgg || 'sum'
    measureSemantics.set(mi.measure, { additive, aggregation })
  }

  const rowMap = new Map<string, PivotAxisHeader>()
  const colMap = new Map<string, PivotColumnHeader>()
  const cellAccs = new Map<string, CellAccumulator>()

  for (const rawRow of rows) {
    const rowLabels =
      config.rows.length > 0
        ? rowIndices.map((idx) => (idx >= 0 && rawRow[idx] != null ? String(rawRow[idx]) : '—'))
        : ['All']
    const rowCoords =
      config.rows.length > 0
        ? config.rows.map((field, i) => {
            const idx = rowIndices[i]
            return formatCoordinateMember(field, idx >= 0 ? rawRow[idx] : 'Unknown')
          })
        : []
    const rowKey = rowLabels.join('\u0000')
    if (!rowMap.has(rowKey)) {
      rowMap.set(rowKey, { key: rowKey, labels: rowLabels, coordinates: rowCoords })
    }

    const colDimLabels = colIndices.map((idx) =>
      idx >= 0 && rawRow[idx] != null ? String(rawRow[idx]) : '—',
    )
    const colDimCoords = config.columns.map((field, i) => {
      const idx = colIndices[i]
      return formatCoordinateMember(field, idx >= 0 ? rawRow[idx] : 'Unknown')
    })

    for (const mi of measureIndices) {
      const sem = measureSemantics.get(mi.measure) ?? {
        additive: true,
        aggregation: 'sum',
      }
      const colLabels = colDimLabels.length > 0
        ? (multiMeasure ? [...colDimLabels, mi.measure] : colDimLabels)
        : [mi.measure]
      const colKey = [...colDimLabels, mi.measure].join('\u0000')
      if (!colMap.has(colKey)) {
        colMap.set(colKey, {
          key: colKey,
          labels: colLabels,
          measure: mi.measure,
          displayLabel: colLabels.join(' · '),
          coordinates: colDimCoords,
          additive: sem.additive,
        })
      }

      if (mi.idx >= 0) {
        const val = toNumber(rawRow[mi.idx])
        if (val !== null) {
          const cellKey = `${rowKey}\u0001${colKey}`
          let acc = cellAccs.get(cellKey)
          if (!acc) {
            acc = {
              values: [],
              additive: sem.additive,
              aggregation: sem.aggregation,
            }
            cellAccs.set(cellKey, acc)
          }
          acc.values.push(val)
        }
      }
    }
  }

  const rowHeaders = Array.from(rowMap.values())
  const colHeaders = Array.from(colMap.values())

  const cells: (number | null)[][] = rowHeaders.map((rh) =>
    colHeaders.map((ch) => {
      const key = `${rh.key}\u0001${ch.key}`
      return resolveCollapsedCell(cellAccs.get(key))
    }),
  )

  const distinctMeasures = new Set(colHeaders.map((c) => c.measure))
  const singleAdditiveMeasure =
    distinctMeasures.size === 1 && colHeaders.every((c) => c.additive)

  const rowTotals: (number | null)[] = cells.map((r) => {
    if (!singleAdditiveMeasure || colHeaders.length === 0) return null
    let hasValue = false
    let sum = 0
    for (const v of r) {
      if (v !== null) {
        hasValue = true
        sum += v
      }
    }
    return hasValue ? sum : null
  })

  const colTotals: (number | null)[] = colHeaders.map((ch, ci) => {
    if (!ch.additive) return null
    let hasValue = false
    let sum = 0
    for (const r of cells) {
      const v = r[ci]
      if (v !== null) {
        hasValue = true
        sum += v
      }
    }
    return hasValue ? sum : null
  })

  const grandTotal: number | null = singleAdditiveMeasure
    ? rowTotals.reduce<number | null>((acc, v) => {
        if (v === null) return acc
        return (acc ?? 0) + v
      }, null)
    : null

  const hasNonAdditiveMeasures = colHeaders.some((c) => !c.additive)

  return {
    cube: config.cube,
    rowFieldLabels: rowFieldLabels.length > 0 ? rowFieldLabels : ['Scope'],
    rowHeaders,
    colHeaders,
    cells,
    rowTotals,
    colTotals,
    grandTotal,
    hasNonAdditiveMeasures,
  }
}

function sanitizeFormulaText(raw: string): string {
  return /^[=+\-@\t\r]/.test(raw) ? `'${raw}` : raw
}

function escapeCsvCell(val: unknown): string {
  if (val === null || val === undefined) return ''
  if (typeof val === 'number' && Number.isFinite(val)) return String(val)
  const str = sanitizeFormulaText(String(val))
  if (str.includes(',') || str.includes('"') || str.includes('\n') || str.includes('\r')) {
    return `"${str.replace(/"/g, '""')}"`
  }
  return str
}

/**
 * Exports a cross-tab matrix as RFC 4180 CSV including additivity-aware totals.
 */
export function buildPivotCsv(matrix: PivotCrossTabMatrix): string {
  const showRowTotal = hasAdditiveRowTotals(matrix)
  const header = [
    ...matrix.rowFieldLabels,
    ...matrix.colHeaders.map((c) => c.displayLabel),
    ...(showRowTotal ? ['Total'] : []),
  ]
  const lines: string[] = [header.map(escapeCsvCell).join(',')]

  matrix.rowHeaders.forEach((rh, ri) => {
    const rowCells = matrix.cells[ri] ?? []
    const row = [
      ...rh.labels,
      ...rowCells.map((v) => (v === null ? '' : v)),
      ...(showRowTotal ? [matrix.rowTotals[ri] ?? ''] : []),
    ]
    lines.push(row.map(escapeCsvCell).join(','))
  })

  if (matrix.rowHeaders.length > 1) {
    const padding = Math.max(0, matrix.rowFieldLabels.length - 1)
    const totalRow = [
      'Total',
      ...Array.from({ length: padding }, () => ''),
      ...matrix.colTotals.map((v) => (v === null ? '' : v)),
      ...(showRowTotal ? [matrix.grandTotal ?? ''] : []),
    ]
    lines.push(totalRow.map(escapeCsvCell).join(','))
  }

  return lines.join('\r\n')
}

export interface PivotMemberOption {
  label: string
  member: string
}

/**
 * Builds an MDX query that lists populated members for a dimension level
 * to power PivotMatrix's metadata-driven filter picker.
 */
export function buildMemberLookupMdx(
  cubeName: string,
  field: PivotFieldRef,
  measureName?: string,
): string {
  const cube = escapeMdxBracket(cubeName.trim() || 'Cube')
  const levelSet = formatLevelMembersSet(field)
  const colAxis =
    measureName && measureName.trim()
      ? `{${formatMeasureRef(measureName)}} ON COLUMNS`
      : '{} ON COLUMNS'
  return `SELECT ${colAxis}, NON EMPTY ${levelSet} ON ROWS FROM ${cube}`
}

/**
 * Extracts deduplicated, sorted member filter options from `execute_mdx` output
 * for a requested dimension level.
 */
export function parseMemberLookupRows(
  columns: TabularColumn[],
  rows: unknown[][],
  field: PivotFieldRef,
): PivotMemberOption[] {
  const candidates = [
    `${field.dimension}_${field.level}`,
    `${field.dimension}.${field.level}`,
    field.level,
    field.dimension,
  ]
    .map(normalizeColKey)
    .filter(Boolean)

  let colIdx = -1
  for (const norm of candidates) {
    colIdx = columns.findIndex((c) => normalizeColKey(c.name) === norm)
    if (colIdx >= 0) break
  }
  if (colIdx < 0) {
    for (const norm of candidates) {
      colIdx = columns.findIndex((c) => normalizeColKey(c.name).endsWith(norm))
      if (colIdx >= 0) break
    }
  }
  if (colIdx < 0) colIdx = 0

  const seen = new Set<string>()
  const options: PivotMemberOption[] = []
  for (const row of rows) {
    const raw = row[colIdx]
    if (raw === null || raw === undefined) continue
    const label = String(raw).trim()
    if (!label || seen.has(label)) continue
    seen.add(label)
    options.push({
      label,
      member: formatCoordinateMember(field, label),
    })
  }
  return options.sort((a, b) => a.label.localeCompare(b.label, undefined, { numeric: true }))
}

/** Formats `[Dim].[Level].[Member]` as a compact readable filter label (`Dim · Level = Member`). */
export function formatFilterMemberLabel(member: string): string {
  const parts = member
    .split('.')
    .map((p) => p.trim().replace(/^\[|\]$/g, '').replace(/\]\]/g, ']'))
    .filter(Boolean)
  if (parts.length >= 3) {
    return `${parts.slice(0, parts.length - 1).join(' · ')} = ${parts[parts.length - 1]}`
  }
  return member
}

export interface DrillthroughPage<T = unknown[]> {
  items: T[]
  page: number
  pageSize: number
  pageCount: number
  total: number
  startRow: number
  endRow: number
}

/** Slices drillthrough rows into bounded client pages cleanly. */
export function sliceDrillthroughPage<T>(
  rows: T[],
  requestedPage: number,
  requestedPageSize = 25,
): DrillthroughPage<T> {
  const total = rows.length
  const pageSize = Math.max(1, Math.min(500, Math.floor(requestedPageSize || 25)))
  const pageCount = Math.max(1, Math.ceil(total / pageSize))
  const page = Math.max(1, Math.min(pageCount, Math.floor(requestedPage || 1)))
  const startIdx = (page - 1) * pageSize
  const items = rows.slice(startIdx, startIdx + pageSize)
  return {
    items,
    page,
    pageSize,
    pageCount,
    total,
    startRow: total === 0 ? 0 : startIdx + 1,
    endRow: startIdx + items.length,
  }
}

/** Exports drillthrough detail rows as formula-injection-safe RFC 4180 CSV. */
export function buildDrillthroughCsv(columns: string[], rows: unknown[][]): string {
  const lines: string[] = [columns.map(escapeCsvCell).join(',')]
  for (const row of rows) {
    lines.push(row.map(escapeCsvCell).join(','))
  }
  return lines.join('\r\n')
}

export interface PowerQueryAuthNote {
  mode: 'anonymous' | 'basic' | 'bearer' | 'oauth'
  label: string
  powerBiPrompt: string
  serverRequirement: string
  recommendedFor: string
}

/**
 * Generates a Power BI `.pbids` connection bundle targeting either ROLAP's
 * PG-Wire (`5433`) or Arrow Flight SQL (`8815`, `.mez`) BI endpoint without
 * embedding plaintext credentials.
 */
export function buildPbidsDocument(options: {
  host: string
  port?: number
  catalog?: string
  mode?: 'DirectQuery' | 'Import'
  protocol?: 'postgresql' | 'flightsql'
}): string {
  const host = options.host.trim() || '127.0.0.1'
  const isFlight = options.protocol === 'flightsql'
  const port = options.port ?? (isFlight ? 8815 : 5433)
  const database = options.catalog?.trim() || 'FoodMart'
  return JSON.stringify(
    {
      version: '0.1',
      connections: [
        {
          details: {
            protocol: isFlight ? 'arrow-flight-sql' : 'postgresql',
            address: {
              server: `${host}:${port}`,
              database,
            },
          },
          options: isFlight
            ? {
                connector: 'OlapAssist.Connector',
                encryption: 'tls-when-non-loopback',
              }
            : {},
          mode: options.mode ?? 'DirectQuery',
        },
      ],
    },
    null,
    2,
  )
}

/**
 * Returns structured Power Query M / `.mez` authentication UX guidance so
 * analysts select the right Power BI Desktop / Excel credential dialog option.
 */
export function buildPowerQueryMAuthNotes(): PowerQueryAuthNote[] {
  return [
    {
      mode: 'basic',
      label: 'Basic (Username & Password)',
      powerBiPrompt: 'Choose Basic in Power BI Desktop / Excel and enter your ROLAP control-plane credentials.',
      serverRequirement: 'ROLAP_USERNAME + ROLAP_PASSWORD (or multi-user credentials map).',
      recommendedFor: 'Single-server deployments and PG-Wire / Flight SQL local DirectQuery.',
    },
    {
      mode: 'oauth',
      label: 'OIDC / Bearer SSO (Entra ID, Keycloak, Okta)',
      powerBiPrompt: 'Choose Organizational Account (OAuth2) in OlapAssist.mez or pass an Authorization Bearer header.',
      serverRequirement: 'ROLAP_OIDC_ISSUER + ROLAP_OIDC_AUDIENCE + ROLAP_OIDC_JWKS_URL.',
      recommendedFor: 'Power BI Service scheduled refresh & dynamic $user.* RLS enforcement.',
    },
    {
      mode: 'anonymous',
      label: 'Anonymous (Loopback Dev Only)',
      powerBiPrompt: 'Select Anonymous only when running an unauthenticated loopback sandbox.',
      serverRequirement: 'Loopback bind (127.0.0.1) without auth enforcement.',
      recommendedFor: 'Local smoke tests and CI sample queries.',
    },
  ]
}

/**
 * Generates an Excel / Power BI Power Query M script (`.pq`) targeting
 * `POST /semantic/query` cleanly without embedding plaintext credentials.
 */
export function buildPowerQueryMDocument(options: {
  serverUrl: string
  catalog?: string
  cube: string
  rows?: PivotFieldRef[]
  columns?: PivotFieldRef[]
  values?: string[]
  filters?: PivotFilterSpec[]
  limit?: number
  authMode?: 'anonymous' | 'basic' | 'bearer' | 'oauth'
}): string {
  const base = options.serverUrl.trim().replace(/\/+$/, '') || 'http://127.0.0.1:8081'
  const url = `${base}/semantic/query`
  const catalog = options.catalog?.trim() || 'FoodMart'
  const cube = options.cube.trim() || 'Sales'
  const authMode = options.authMode ?? 'basic'
  const dims = [...(options.rows ?? []), ...(options.columns ?? [])]
  const measures = (options.values && options.values.length > 0 ? options.values : ['Unit Sales'])
  const payload = {
    catalog,
    cube,
    measures,
    dimensions: dims.map((d) => ({
      dimension: d.dimension,
      ...(d.hierarchy ? { hierarchy: d.hierarchy } : {}),
      level: d.level,
    })),
    filters: (options.filters ?? []).map((f) => ({ member: f.member })),
    format: 'json',
    ...(options.limit ? { limit: options.limit } : {}),
  }
  const authHint =
    authMode === 'oauth' || authMode === 'bearer'
      ? 'Power Query Auth: Select Organizational account / Bearer token in Data Source Settings (zero secrets stored here).'
      : authMode === 'anonymous'
        ? 'Power Query Auth: Select Anonymous only on loopback dev instances.'
        : 'Power Query Auth: Select Basic in Excel / Power BI Data Source Settings and enter your ROLAP username & password.'
  const escapedJson = JSON.stringify(payload).replace(/"/g, '""')
  return `// ${authHint}
// Endpoint: ${url} (never embed credentials directly inside .pq source code)
let
    Url = "${url}",
    Body = Text.ToBinary("${escapedJson}"),
    Source = Json.Document(Web.Contents(Url, [
        Headers = [#"Content-Type" = "application/json"],
        Content = Body
    ])),
    Columns = Source[columns],
    ColumnNames = List.Transform(Columns, each [name]),
    Rows = Source[rows],
    TableResult = Table.FromRows(Rows, ColumnNames)
in
    TableResult`
}

function escapeXml(raw: string): string {
  return raw
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&apos;')
}

/**
 * Generates a live Microsoft Office Data Connection (`.odc`) document bound to
 * the OLAP engine's XMLA SOAP endpoint.
 */
export function buildOdcDocument(options: {
  serverUrl: string
  catalog?: string
  cube: string
  title?: string
}): string {
  const base = options.serverUrl.trim().replace(/\/+$/, '') || 'http://127.0.0.1:8081'
  const xmlaUrl = base.endsWith('/xmla') ? base : `${base}/xmla`
  const catalog = options.catalog?.trim() || 'FoodMart'
  const cube = options.cube.trim() || 'Sales'
  const title = options.title?.trim() || `${catalog} - ${cube}`

  return `<html xmlns:o="urn:schemas-microsoft-com:office:office"
xmlns:x="urn:schemas-microsoft-com:office:excel"
xmlns="http://www.w3.org/TR/REC-html40">
<head>
<meta http-equiv=Content-Type content="text/x-ms-odc; charset=utf-8">
<meta name=ProgId content=ODC.Cube>
<meta name=SourceType content=OLEDB>
<title>${escapeXml(title)}</title>
<xml id=docprops><o:DocumentProperties xmlns:o="urn:schemas-microsoft-com:office:office">
  <o:Name>${escapeXml(title)}</o:Name>
</o:DocumentProperties></xml><xml id=msodc><odc:OfficeDataConnection xmlns:odc="urn:schemas-microsoft-com:office:odc" xmlns="http://www.w3.org/TR/REC-html40">
  <odc:Connection odc:Type="OLEDB">
    <odc:ConnectionString>Provider=MSOLAP;Data Source=${escapeXml(xmlaUrl)};Initial Catalog=${escapeXml(catalog)};Cube Name=${escapeXml(cube)}</odc:ConnectionString>
    <odc:CommandType>Cube</odc:CommandType>
    <odc:CommandText>${escapeXml(cube)}</odc:CommandText>
  </odc:Connection>
</odc:OfficeDataConnection></xml>
</head>
</html>`
}

// ---------------------------------------------------------------------------
// Zero-dependency OOXML `.xlsx` generator (`sharedStrings.xml` + CRC-32 + DEFLATE/STORE)
// ---------------------------------------------------------------------------

const CRC_TABLE = (() => {
  const table = new Uint32Array(256)
  for (let i = 0; i < 256; i++) {
    let c = i
    for (let k = 0; k < 8; k++) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    }
    table[i] = c >>> 0
  }
  return table
})()

function crc32(data: Uint8Array): number {
  let crc = 0xffffffff
  for (let i = 0; i < data.length; i++) {
    crc = CRC_TABLE[(crc ^ data[i]) & 0xff] ^ (crc >>> 8)
  }
  return (crc ^ 0xffffffff) >>> 0
}

function columnLetters(colIndex: number): string {
  let n = colIndex + 1
  let out = ''
  while (n > 0) {
    const rem = (n - 1) % 26
    out = String.fromCharCode(65 + rem) + out
    n = Math.floor((n - 1) / 26)
  }
  return out
}

function renderSheetAndSharedStrings(matrix: PivotCrossTabMatrix): {
  sheetXml: string
  sharedStringsXml: string
} {
  const showRowTotal = hasAdditiveRowTotals(matrix)
  const header = [
    ...matrix.rowFieldLabels,
    ...matrix.colHeaders.map((c) => c.displayLabel),
    ...(showRowTotal ? ['Total'] : []),
  ]

  const allRows: (string | number | null)[][] = [header]
  matrix.rowHeaders.forEach((rh, ri) => {
    const rowCells = matrix.cells[ri] ?? []
    allRows.push([
      ...rh.labels,
      ...rowCells,
      ...(showRowTotal ? [matrix.rowTotals[ri] ?? null] : []),
    ])
  })
  if (matrix.rowHeaders.length > 1) {
    const padding = Math.max(0, matrix.rowFieldLabels.length - 1)
    allRows.push([
      'Total',
      ...Array.from({ length: padding }, () => ''),
      ...matrix.colTotals,
      ...(showRowTotal ? [matrix.grandTotal] : []),
    ])
  }

  const uniqueStrings: string[] = []
  const stringMap = new Map<string, number>()
  let totalStringCount = 0

  const internString = (raw: string): number => {
    const safe = sanitizeFormulaText(raw)
    totalStringCount += 1
    const existing = stringMap.get(safe)
    if (existing !== undefined) return existing
    const idx = uniqueStrings.length
    uniqueStrings.push(safe)
    stringMap.set(safe, idx)
    return idx
  }

  const rowXml = allRows
    .map((cells, rIdx) => {
      const rowNum = rIdx + 1
      const isHeaderOrTotal = rIdx === 0 || (matrix.rowHeaders.length > 1 && rIdx === allRows.length - 1)
      const cellXml = cells
        .map((val, cIdx) => {
          if (val === null || val === undefined) return ''
          const ref = `${columnLetters(cIdx)}${rowNum}`
          if (typeof val === 'number' && Number.isFinite(val)) {
            const style = isHeaderOrTotal ? '1' : '2'
            return `<c r="${ref}" s="${style}"><v>${val}</v></c>`
          }
          const strIdx = internString(String(val))
          const style = isHeaderOrTotal ? ' s="1"' : ''
          return `<c r="${ref}"${style} t="s"><v>${strIdx}</v></c>`
        })
        .filter(Boolean)
        .join('')
      return `<row r="${rowNum}">${cellXml}</row>`
    })
    .join('')

  const sharedStringsBody = uniqueStrings
    .map((s) => `<si><t xml:space="preserve">${escapeXml(s)}</t></si>`)
    .join('')

  return {
    sheetXml: `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>${rowXml}</sheetData></worksheet>`,
    sharedStringsXml: `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="${totalStringCount}" uniqueCount="${uniqueStrings.length}">${sharedStringsBody}</sst>`,
  }
}

interface ZipEntry {
  name: string
  data: Uint8Array
  compressedData?: Uint8Array
  method?: number
}

function packZipEntries(entries: ZipEntry[]): Uint8Array {
  const encoder = new TextEncoder()
  const localParts: Uint8Array[] = []
  const centralParts: Uint8Array[] = []
  let offset = 0

  for (const entry of entries) {
    const nameBytes = encoder.encode(entry.name)
    const rawData = entry.data
    const payload = entry.compressedData ?? rawData
    const method = entry.method ?? 0
    const crc = crc32(rawData)

    const local = new Uint8Array(30 + nameBytes.length + payload.length)
    const lv = new DataView(local.buffer)
    lv.setUint32(0, 0x04034b50, true) // local file header signature
    lv.setUint16(4, 20, true) // version needed to extract
    lv.setUint16(6, 0x0800, true) // UTF-8 filename flag
    lv.setUint16(8, method, true) // 0 = STORE, 8 = DEFLATE
    lv.setUint16(10, 0, true)
    lv.setUint16(12, 0, true)
    lv.setUint32(14, crc, true)
    lv.setUint32(18, payload.length, true)
    lv.setUint32(22, rawData.length, true)
    lv.setUint16(26, nameBytes.length, true)
    lv.setUint16(28, 0, true)
    local.set(nameBytes, 30)
    local.set(payload, 30 + nameBytes.length)
    localParts.push(local)

    const central = new Uint8Array(46 + nameBytes.length)
    const cv = new DataView(central.buffer)
    cv.setUint32(0, 0x02014b50, true) // central file header signature
    cv.setUint16(4, 20, true)
    cv.setUint16(6, 20, true)
    cv.setUint16(8, 0x0800, true)
    cv.setUint16(10, method, true)
    cv.setUint16(12, 0, true)
    cv.setUint16(14, 0, true)
    cv.setUint32(16, crc, true)
    cv.setUint32(20, payload.length, true)
    cv.setUint32(24, rawData.length, true)
    cv.setUint16(28, nameBytes.length, true)
    cv.setUint16(30, 0, true)
    cv.setUint16(32, 0, true)
    cv.setUint16(34, 0, true)
    cv.setUint16(36, 0, true)
    cv.setUint32(38, 0, true)
    cv.setUint32(42, offset, true)
    central.set(nameBytes, 46)
    centralParts.push(central)

    offset += local.length
  }

  const centralSize = centralParts.reduce((acc, p) => acc + p.length, 0)
  const eocd = new Uint8Array(22)
  const ev = new DataView(eocd.buffer)
  ev.setUint32(0, 0x06054b50, true)
  ev.setUint16(4, 0, true)
  ev.setUint16(6, 0, true)
  ev.setUint16(8, entries.length, true)
  ev.setUint16(10, entries.length, true)
  ev.setUint32(12, centralSize, true)
  ev.setUint32(16, offset, true)
  ev.setUint16(20, 0, true)

  const totalLen = offset + centralSize + eocd.length
  const out = new Uint8Array(totalLen)
  let cursor = 0
  for (const part of localParts) {
    out.set(part, cursor)
    cursor += part.length
  }
  for (const part of centralParts) {
    out.set(part, cursor)
    cursor += part.length
  }
  out.set(eocd, cursor)
  return out
}

function buildXlsxEntries(options: {
  sheetName?: string
  matrix: PivotCrossTabMatrix
}): ZipEntry[] {
  const encoder = new TextEncoder()
  const safeSheet =
    (options.sheetName?.trim() || options.matrix.cube || 'Pivot')
      .replace(/[\[\]*?:/\\]/g, ' ')
      .slice(0, 31) || 'Pivot'

  const contentTypes = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
  <Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>
</Types>`

  const rootRels = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>`

  const workbookXml = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="${escapeXml(safeSheet)}" sheetId="1" r:id="rId1"/></sheets>
</workbook>`

  const workbookRels = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
</Relationships>`

  const stylesXml = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts>
  <fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
  <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="3">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>
    <xf numFmtId="4" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
  </cellXfs>
</styleSheet>`

  const { sheetXml, sharedStringsXml } = renderSheetAndSharedStrings(options.matrix)

  return [
    { name: '[Content_Types].xml', data: encoder.encode(contentTypes) },
    { name: '_rels/.rels', data: encoder.encode(rootRels) },
    { name: 'xl/workbook.xml', data: encoder.encode(workbookXml) },
    { name: 'xl/_rels/workbook.xml.rels', data: encoder.encode(workbookRels) },
    { name: 'xl/styles.xml', data: encoder.encode(stylesXml) },
    { name: 'xl/sharedStrings.xml', data: encoder.encode(sharedStringsXml) },
    { name: 'xl/worksheets/sheet1.xml', data: encoder.encode(sheetXml) },
  ]
}

/**
 * Generates a valid binary OOXML workbook (`.xlsx`) with `sharedStrings.xml`
 * string deduplication using synchronous PKZIP STORE.
 */
export function buildXlsxBytes(options: {
  sheetName?: string
  matrix: PivotCrossTabMatrix
}): Uint8Array {
  return packZipEntries(buildXlsxEntries(options))
}

async function deflateRawBytes(input: Uint8Array): Promise<Uint8Array | null> {
  if (typeof CompressionStream !== 'function') return null
  try {
    const cs = new CompressionStream('deflate-raw')
    const writer = cs.writable.getWriter()
    const copy = new Uint8Array(input.byteLength)
    copy.set(input)
    void writer.write(copy)
    void writer.close()
    const buf = await new Response(cs.readable).arrayBuffer()
    return new Uint8Array(buf)
  } catch {
    return null
  }
}

/**
 * Generates a DEFLATE-compressed OOXML `.xlsx` archive (`sharedStrings.xml` +
 * PKZIP method `8`), falling back gracefully to STORE when `CompressionStream`
 * is unavailable.
 */
export async function buildCompressedXlsxBytes(options: {
  sheetName?: string
  matrix: PivotCrossTabMatrix
}): Promise<Uint8Array> {
  const entries = buildXlsxEntries(options)
  const packedEntries = await Promise.all(
    entries.map(async (entry): Promise<ZipEntry> => {
      const compressed = await deflateRawBytes(entry.data)
      if (compressed && compressed.length < entry.data.length) {
        return {
          name: entry.name,
          data: entry.data,
          compressedData: compressed,
          method: 8,
        }
      }
      return { ...entry, method: 0 }
    }),
  )
  return packZipEntries(packedEntries)
}

// ---------------------------------------------------------------------------
// UTF-8 safe base64url share-state codec (definition only, zero cached rows)
// ---------------------------------------------------------------------------

function toBase64Url(bytes: Uint8Array): string {
  let binary = ''
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i])
  }
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

function fromBase64Url(str: string): Uint8Array {
  const padded = str.replace(/-/g, '+').replace(/_/g, '/') + '==='.slice((str.length + 3) % 4)
  const binary = atob(padded)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i)
  }
  return bytes
}

export function encodePivotShareState(config: PivotZoneConfig): string {
  const normalized: PivotZoneConfig = {
    ...(config.catalog ? { catalog: config.catalog } : {}),
    cube: config.cube,
    ...(config.role ? { role: config.role } : {}),
    rows: config.rows,
    columns: config.columns,
    values: config.values,
    filters: config.filters,
  }
  return toBase64Url(new TextEncoder().encode(JSON.stringify(normalized)))
}

export function decodePivotShareState(encoded: string): PivotZoneConfig | null {
  try {
    const jsonText = new TextDecoder().decode(fromBase64Url(encoded.trim()))
    const parsed = JSON.parse(jsonText) as Partial<PivotZoneConfig>
    if (!parsed || typeof parsed.cube !== 'string' || !parsed.cube.trim()) {
      return null
    }
    return {
      ...(typeof parsed.catalog === 'string' && parsed.catalog ? { catalog: parsed.catalog } : {}),
      cube: parsed.cube,
      ...(typeof parsed.role === 'string' && parsed.role ? { role: parsed.role } : {}),
      rows: Array.isArray(parsed.rows) ? parsed.rows : [],
      columns: Array.isArray(parsed.columns) ? parsed.columns : [],
      values: Array.isArray(parsed.values) ? parsed.values : [],
      filters: Array.isArray(parsed.filters) ? parsed.filters : [],
    }
  } catch {
    return null
  }
}
