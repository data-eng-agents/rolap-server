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
// Zero-dependency OOXML `.xlsx` generator (PKZIP STORE + CRC-32)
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

function renderSheetXml(matrix: PivotCrossTabMatrix): string {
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
          const style = isHeaderOrTotal ? ' s="1"' : ''
          return `<c r="${ref}"${style} t="inlineStr"><is><t>${escapeXml(sanitizeFormulaText(String(val)))}</t></is></c>`
        })
        .filter(Boolean)
        .join('')
      return `<row r="${rowNum}">${cellXml}</row>`
    })
    .join('')

  return `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>${rowXml}</sheetData></worksheet>`
}

interface ZipEntry {
  name: string
  data: Uint8Array
}

function buildZipStore(entries: ZipEntry[]): Uint8Array {
  const encoder = new TextEncoder()
  const localParts: Uint8Array[] = []
  const centralParts: Uint8Array[] = []
  let offset = 0

  for (const entry of entries) {
    const nameBytes = encoder.encode(entry.name)
    const data = entry.data
    const crc = crc32(data)

    const local = new Uint8Array(30 + nameBytes.length + data.length)
    const lv = new DataView(local.buffer)
    lv.setUint32(0, 0x04034b50, true) // local file header signature
    lv.setUint16(4, 20, true) // version needed to extract
    lv.setUint16(6, 0x0800, true) // UTF-8 filename flag
    lv.setUint16(8, 0, true) // compression method = STORE
    lv.setUint16(10, 0, true)
    lv.setUint16(12, 0, true)
    lv.setUint32(14, crc, true)
    lv.setUint32(18, data.length, true)
    lv.setUint32(22, data.length, true)
    lv.setUint16(26, nameBytes.length, true)
    lv.setUint16(28, 0, true)
    local.set(nameBytes, 30)
    local.set(data, 30 + nameBytes.length)
    localParts.push(local)

    const central = new Uint8Array(46 + nameBytes.length)
    const cv = new DataView(central.buffer)
    cv.setUint32(0, 0x02014b50, true) // central file header signature
    cv.setUint16(4, 20, true)
    cv.setUint16(6, 20, true)
    cv.setUint16(8, 0x0800, true)
    cv.setUint16(10, 0, true)
    cv.setUint16(12, 0, true)
    cv.setUint16(14, 0, true)
    cv.setUint32(16, crc, true)
    cv.setUint32(20, data.length, true)
    cv.setUint32(24, data.length, true)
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

/**
 * Generates a valid binary OOXML workbook (`.xlsx`) from a `PivotCrossTabMatrix`
 * without third-party dependencies or legacy HTML `.xls` fallbacks.
 */
export function buildXlsxBytes(options: {
  sheetName?: string
  matrix: PivotCrossTabMatrix
}): Uint8Array {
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

  const sheetXml = renderSheetXml(options.matrix)

  return buildZipStore([
    { name: '[Content_Types].xml', data: encoder.encode(contentTypes) },
    { name: '_rels/.rels', data: encoder.encode(rootRels) },
    { name: 'xl/workbook.xml', data: encoder.encode(workbookXml) },
    { name: 'xl/_rels/workbook.xml.rels', data: encoder.encode(workbookRels) },
    { name: 'xl/styles.xml', data: encoder.encode(stylesXml) },
    { name: 'xl/worksheets/sheet1.xml', data: encoder.encode(sheetXml) },
  ])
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
