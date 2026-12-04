export type ColumnRole = 'numeric' | 'time' | 'id' | 'text' | 'boolean'

export type MeasureAggregation = 'sum' | 'count' | 'count_distinct' | 'avg' | 'min' | 'max'

export type JoinRelationship = 'many_to_one' | 'one_to_one'

export type TimePart = 'year' | 'quarter' | 'month' | 'day'

export interface SourceSummary {
  name: string
  engine: string
  detail: string
  origin: 'configured' | 'server'
  isLakehouse?: boolean
}

export interface RawTableInfo {
  schema: string
  name: string
  full_name: string
  table_type: string
  row_count: number | null
}

export interface RawColumnInfo {
  name: string
  data_type: string
  nullable: boolean
  is_key: boolean
}

export interface PreviewColumn {
  name: string
  type: string
}

export interface PreviewTableResult {
  source: string
  schema: string
  table: string
  full_name: string
  columns: PreviewColumn[]
  rows: unknown[][]
  row_count: number
}

export interface WizardMeasureDraft {
  id: string
  name: string
  column: string
  aggregation: MeasureAggregation
  formatString: string
  calculated: boolean
  expression: string
}

export interface WizardLevelDraft {
  id: string
  name: string
  column: string
  timePart?: TimePart | ''
}

export interface WizardDimensionDraft {
  id: string
  name: string
  /** Empty / null when defining a degenerate dimension directly on the fact table. */
  table: string
  degenerate: boolean
  factColumn: string
  dimColumn: string
  relationship: JoinRelationship
  hierarchyName: string
  levels: WizardLevelDraft[]
}

export interface WizardCubeDraft {
  name: string
  description: string
  datasource: string
  factTable: string
  grain: string
  defaultMeasure: string
  filePath: string
  measures: WizardMeasureDraft[]
  dimensions: WizardDimensionDraft[]
}

export interface WizardValidation {
  valid: boolean
  errors: string[]
  warnings: string[]
}

const AUDIT_COLUMNS = new Set([
  'created_at',
  'updated_at',
  'inserted_at',
  'deleted_at',
  'created_by',
  'updated_by',
  '_etl_loaded_at',
  'etl_loaded_at',
])

const LEVEL_RANK_RULES: Array<[RegExp, number]> = [
  [/^(?:world|region|continent)$/i, 5],
  [/(?:country|nation)/i, 10],
  [/(?:state|province|prefecture|territory)/i, 20],
  [/(?:county|district)/i, 30],
  [/(?:city|town|municipality)/i, 40],
  [/(?:postal|zip)/i, 45],
  [/(?:family|product_family)/i, 12],
  [/(?:department|dept|division|group)/i, 18],
  [/(?:category|cat)(?!.*sub)/i, 24],
  [/(?:sub_?category|subcat)/i, 32],
  [/(?:brand|manufacturer|vendor)/i, 38],
  [/(?:sku|code)$/i, 46],
  [/^(?:the_)?year$|^yr$/i, 10],
  [/^quarter$|^qtr$/i, 20],
  [/^month(?:_name|_num)?$/i, 30],
  [/^week(?:_of_year)?$/i, 40],
  [/^(?:day|day_of_month|date|the_date)$/i, 50],
  [/^(?:segment|tier|channel|status|type|payment_method)$/i, 25],
  [/(?:^|_)name$|^title$|^label$/i, 80],
]

/** Strip SQL wrapper types like `Nullable(Int32)` or `LowCardinality(String)`. */
export function unwrapDataType(rawType: string): string {
  let inner = rawType.trim()
  let changed = true
  while (changed) {
    changed = false
    const m = /^(?:Nullable|LowCardinality|SimpleAggregateFunction\([^,]+,\s*|Array)\((.+)\)$/i.exec(
      inner,
    )
    if (m && m[1]) {
      inner = m[1].trim()
      changed = true
    }
  }
  return inner
}

/** Convert `store_sales` or `sales_fact_1997` into `Store Sales` / `Sales Fact 1997`. */
export function humanizeIdentifier(raw: string): string {
  const leaf = raw.includes('.') ? raw.split('.').pop() || raw : raw
  const cleaned = leaf
    .replace(/^fact_/, '')
    .replace(/^dim_/, '')
    .replace(/_dim$/, '')
    .replace(/_fact$/, '')
    .replace(/[_\-]+/g, ' ')
    .trim()
  if (!cleaned) return leaf.trim() || 'Item'
  return cleaned
    .split(/\s+/)
    .map((part) => {
      if (/^(?:id|sku|url|usd|eur|kpi)$/i.test(part)) return part.toUpperCase()
      return part.charAt(0).toUpperCase() + part.slice(1)
    })
    .join(' ')
}

export function suggestCubeName(tableName: string): string {
  const leaf = tableName.includes('.') ? tableName.split('.').pop() || tableName : tableName
  const withoutYear = leaf.replace(/_\d{4}$/, '')
  const normalized = withoutYear
    .replace(/^fact_/, '')
    .replace(/_fact$/, '')
    .replace(/_lines$/, '')
  const label = humanizeIdentifier(normalized || leaf)
  return label.replace(/\s+/g, '') || 'NewCube'
}

export function suggestSchemaFilePath(cubeName: string): string {
  const slug = cubeName
    .trim()
    .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '_')
    .replace(/^_+|_+$/g, '')
  const base = slug || 'new_cube'
  return `schemas/${base.endsWith('_cube') ? base : `${base}_cube`}.yaml`
}

export function classifyRawColumn(col: RawColumnInfo): ColumnRole {
  const name = col.name.trim().toLowerCase()
  const ty = unwrapDataType(col.data_type).toLowerCase()

  if (ty.startsWith('bool') || name.startsWith('is_') || name.startsWith('has_')) {
    return 'boolean'
  }
  if (
    /date|time|timestamp/.test(ty) ||
    /(?:^|_)(?:date|ts|timestamp|year|quarter|month|day|week)$/.test(name) ||
    name === 'the_year' ||
    name === 'the_date' ||
    name === 'month_name'
  ) {
    return 'time'
  }
  if (
    col.is_key ||
    name === 'id' ||
    /(?:_id|_key|_pk|_fk)$/.test(name) ||
    name === 'line_no'
  ) {
    return 'id'
  }
  if (
    /^(?:u?int|tinyint|smallint|mediumint|bigint|float|double|decimal|numeric|real|hugeint)/.test(
      ty,
    ) ||
    /\b(?:decimal|numeric|int|float|double|number)\b/.test(ty)
  ) {
    return 'numeric'
  }
  return 'text'
}

export function inferTimePart(columnName: string, dataType: string): TimePart | '' {
  const name = columnName.trim().toLowerCase()
  if (/^(?:the_)?year$|^yr$/.test(name)) return 'year'
  if (/^quarter$|^qtr$/.test(name)) return 'quarter'
  if (/^month(?:_name|_num)?$/.test(name)) return 'month'
  if (/^(?:day|the_date)$/.test(name)) return 'day'
  const ty = unwrapDataType(dataType).toLowerCase()
  if (ty === 'date' || ty.startsWith('date32')) return 'day'
  return ''
}

export function suggestMeasureFromColumn(
  col: RawColumnInfo,
  idPrefix = 'm',
): WizardMeasureDraft {
  const role = classifyRawColumn(col)
  const ty = unwrapDataType(col.data_type).toLowerCase()
  const nameLower = col.name.trim().toLowerCase()

  let aggregation: MeasureAggregation = 'sum'
  let formatString = '#,###.00'
  let measureName = humanizeIdentifier(col.name)

  if (role === 'id') {
    aggregation = 'count_distinct'
    formatString = '#,###'
    const base = humanizeIdentifier(col.name.replace(/(?:_id|_key|_pk|_fk)$/i, ''))
    measureName = `${base} Count`
  } else if (role === 'numeric') {
    if (/(?:price|rate|discount|pct|percent|ratio|margin)/.test(nameLower)) {
      aggregation = /discount|price|rate|ratio|margin/.test(nameLower) ? 'avg' : 'sum'
      formatString = '#,###.00'
    } else if (/^(?:u?int|tinyint|smallint|mediumint|bigint)/.test(ty) && !/amount|total|sales|cost|revenue|profit/.test(nameLower)) {
      aggregation = 'sum'
      formatString = '#,###'
    } else {
      aggregation = 'sum'
      formatString = '#,###.00'
    }
  } else {
    aggregation = 'count'
    formatString = '#,###'
    measureName = `${humanizeIdentifier(col.name)} Count`
  }

  return {
    id: `${idPrefix}_${col.name}_${Math.random().toString(36).slice(2, 7)}`,
    name: measureName,
    column: col.name,
    aggregation,
    formatString,
    calculated: false,
    expression: '',
  }
}

export function suggestJoinColumns(
  factCols: RawColumnInfo[],
  dimCols: RawColumnInfo[],
  dimTableName: string,
): { factColumn: string; dimColumn: string } {
  const factByLower = new Map(factCols.map((c) => [c.name.toLowerCase(), c.name]))
  const dimByLower = new Map(dimCols.map((c) => [c.name.toLowerCase(), c.name]))

  // 1. Exact shared key / *_id / *_key / id column.
  for (const fc of factCols) {
    const fl = fc.name.toLowerCase()
    if ((fl === 'id' || /(?:_id|_key)$/.test(fl)) && dimByLower.has(fl)) {
      return { factColumn: fc.name, dimColumn: dimByLower.get(fl)! }
    }
  }

  // 2. `<dim_base>_id` on fact matching `id` on dim (e.g. `product_id` -> `dim_product.id`).
  const dimLeaf = (dimTableName.split('.').pop() || dimTableName).toLowerCase()
  const dimStem = dimLeaf.replace(/^dim_/, '').replace(/_dim$/, '').replace(/s$/, '')
  const candidateFactKeys = [
    `${dimStem}_id`,
    `${dimLeaf}_id`,
    `${dimStem}_key`,
  ]
  if (dimByLower.has('id')) {
    for (const key of candidateFactKeys) {
      if (factByLower.has(key)) {
        return { factColumn: factByLower.get(key)!, dimColumn: dimByLower.get('id')! }
      }
    }
  }

  // 3. Shared column containing table stem on both sides or any shared non-audit column.
  for (const fc of factCols) {
    const fl = fc.name.toLowerCase()
    if (!AUDIT_COLUMNS.has(fl) && dimByLower.has(fl)) {
      return { factColumn: fc.name, dimColumn: dimByLower.get(fl)! }
    }
  }

  // 4. First id/key column on each side as last resort.
  const firstFactKey = factCols.find((c) => classifyRawColumn(c) === 'id')?.name ?? factCols[0]?.name ?? ''
  const firstDimKey = dimCols.find((c) => classifyRawColumn(c) === 'id')?.name ?? dimCols[0]?.name ?? ''
  return { factColumn: firstFactKey, dimColumn: firstDimKey }
}

function levelRank(colName: string): number {
  const lower = colName.trim().toLowerCase()
  for (const [pattern, rank] of LEVEL_RANK_RULES) {
    if (pattern.test(lower)) return rank
  }
  return 60
}

export function suggestLevelsFromColumns(
  dimCols: RawColumnInfo[],
  joinDimCol: string,
  maxLevels = 6,
): WizardLevelDraft[] {
  const joinLower = joinDimCol.trim().toLowerCase()
  const descriptive = dimCols.filter((c) => {
    const lower = c.name.trim().toLowerCase()
    if (lower === joinLower) return false
    if (AUDIT_COLUMNS.has(lower)) return false
    if (classifyRawColumn(c) === 'id' && /(?:_id|_key)$/.test(lower)) return false
    return true
  })

  const pool =
    descriptive.length > 0
      ? descriptive
      : dimCols.filter((c) => !AUDIT_COLUMNS.has(c.name.trim().toLowerCase())).slice(0, maxLevels)

  const sorted = [...pool].sort((a, b) => levelRank(a.name) - levelRank(b.name))
  return sorted.slice(0, maxLevels).map((c, idx) => ({
    id: `lvl_${idx}_${c.name}_${Math.random().toString(36).slice(2, 6)}`,
    name: humanizeIdentifier(c.name),
    column: c.name,
    timePart: inferTimePart(c.name, c.data_type),
  }))
}

/**
 * Parse manual column input such as `order_id:Int64, net_amount:Decimal(12,2)`
 * or one column per line (`store_sales Decimal(10, 4)`). Commas inside
 * parentheses like `Decimal(12,2)` are preserved.
 */
export function parseManualColumns(rawText: string): RawColumnInfo[] {
  const chunks: string[] = []
  let current = ''
  let parenDepth = 0

  for (const ch of rawText) {
    if (ch === '(') parenDepth += 1
    else if (ch === ')' && parenDepth > 0) parenDepth -= 1

    if ((ch === '\n' || ch === ';' || (ch === ',' && parenDepth === 0))) {
      const trimmed = current.trim()
      if (trimmed) chunks.push(trimmed)
      current = ''
    } else {
      current += ch
    }
  }
  if (current.trim()) chunks.push(current.trim())

  const cols: RawColumnInfo[] = []
  const seen = new Set<string>()
  for (const chunk of chunks) {
    const colonIdx = chunk.indexOf(':')
    let name = ''
    let dataType = 'String'
    if (colonIdx > 0) {
      name = chunk.slice(0, colonIdx).trim()
      dataType = chunk.slice(colonIdx + 1).trim() || 'String'
    } else {
      const parts = chunk.split(/\s+/)
      name = (parts[0] || '').trim()
      dataType = parts.slice(1).join(' ').trim() || 'String'
    }
    if (!name || seen.has(name.toLowerCase())) continue
    seen.add(name.toLowerCase())
    const isKey = name.toLowerCase() === 'id' || /(?:_id|_key)$/.test(name.toLowerCase())
    cols.push({ name, data_type: dataType, nullable: !isKey, is_key: isKey })
  }
  return cols
}

export function validateWizardDraft(draft: WizardCubeDraft): WizardValidation {
  const errors: string[] = []
  const warnings: string[] = []

  if (!draft.name.trim()) errors.push('Cube name is required.')
  if (!draft.datasource.trim()) errors.push('Datasource name is required.')
  if (!draft.factTable.trim()) errors.push('Fact table is required.')
  if (!draft.grain.trim()) warnings.push('Adding a grain description improves governance.')
  if (!draft.filePath.trim().endsWith('.yaml') && !draft.filePath.trim().endsWith('.yml')) {
    errors.push('Output file path must end with .yaml or .yml.')
  }

  if (draft.measures.length === 0) {
    errors.push('Add at least one measure.')
  } else {
    const mNames = new Set<string>()
    for (const m of draft.measures) {
      if (!m.name.trim()) {
        errors.push('Every measure must have a name.')
      } else {
        const key = m.name.trim().toLowerCase()
        if (mNames.has(key)) errors.push(`Duplicate measure name '${m.name}'.`)
        mNames.add(key)
      }
      if (m.calculated) {
        if (!m.expression.trim()) errors.push(`Calculated measure '${m.name || 'unnamed'}' needs an expression.`)
      } else if (!m.column.trim()) {
        errors.push(`Measure '${m.name || 'unnamed'}' must specify a source column.`)
      }
    }
  }

  const dNames = new Set<string>()
  for (const d of draft.dimensions) {
    if (!d.name.trim()) {
      errors.push('Every dimension must have a name.')
    } else {
      const key = d.name.trim().toLowerCase()
      if (dNames.has(key)) errors.push(`Duplicate dimension name '${d.name}'.`)
      dNames.add(key)
    }
    if (!d.degenerate) {
      if (!d.table.trim()) errors.push(`Dimension '${d.name || 'unnamed'}' requires a table.`)
      if (!d.factColumn.trim() || !d.dimColumn.trim()) {
        errors.push(`Dimension '${d.name || 'unnamed'}' needs fact and dimension join columns.`)
      }
    }
    if (d.levels.length === 0) {
      errors.push(`Dimension '${d.name || 'unnamed'}' needs at least one hierarchy level.`)
    } else {
      for (const lvl of d.levels) {
        if (!lvl.name.trim() || !lvl.column.trim()) {
          errors.push(`Every level in '${d.name || 'unnamed'}' requires both a name and column.`)
        }
      }
    }
  }

  return {
    valid: errors.length === 0,
    errors,
    warnings,
  }
}

export function yamlScalar(value: string): string {
  if (value === '') return '""'
  if (
    /[:#\[\]{},&*?|<>=!%@`'"\\]/.test(value) ||
    /^\s|\s$/.test(value) ||
    /^(?:true|false|null|yes|no|on|off|~)$/i.test(value) ||
    /^-?\d+(?:\.\d+)?$/.test(value)
  ) {
    return `"${value.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"`
  }
  return value
}

export function generateCubeYaml(draft: WizardCubeDraft): string {
  const lines: string[] = ['cube:']
  lines.push(`  name: ${yamlScalar(draft.name.trim() || 'NewCube')}`)
  if (draft.description.trim()) {
    lines.push(`  description: ${yamlScalar(draft.description.trim())}`)
  }
  lines.push(`  datasource: ${yamlScalar(draft.datasource.trim() || 'default')}`)
  lines.push(`  fact_table: ${yamlScalar(draft.factTable.trim() || 'schema.fact_table')}`)
  if (draft.grain.trim()) {
    lines.push(`  grain: ${yamlScalar(draft.grain.trim())}`)
  }
  if (
    draft.defaultMeasure.trim() &&
    draft.measures.some((m) => m.name.trim() === draft.defaultMeasure.trim())
  ) {
    lines.push(`  default_measure: ${yamlScalar(draft.defaultMeasure.trim())}`)
  }

  lines.push('')
  if (draft.measures.length === 0) {
    lines.push('  measures: []')
  } else {
    lines.push('  measures:')
    for (const m of draft.measures) {
      lines.push(`    - name: ${yamlScalar(m.name.trim())}`)
      if (m.calculated) {
        lines.push('      calculated: true')
        lines.push(`      expression: ${yamlScalar(m.expression.trim())}`)
      } else {
        lines.push(`      column: ${yamlScalar(m.column.trim())}`)
        lines.push(`      aggregation: ${m.aggregation}`)
      }
      if (m.formatString.trim()) {
        lines.push(`      format_string: ${yamlScalar(m.formatString.trim())}`)
      }
    }
  }

  lines.push('')
  if (draft.dimensions.length === 0) {
    lines.push('  dimensions: []')
  } else {
    lines.push('  dimensions:')
    for (const d of draft.dimensions) {
      lines.push(`    - name: ${yamlScalar(d.name.trim())}`)
      if (!d.degenerate) {
        lines.push(`      table: ${yamlScalar(d.table.trim())}`)
        lines.push('      join:')
        lines.push(`        fact_column: ${yamlScalar(d.factColumn.trim())}`)
        lines.push(`        dim_column: ${yamlScalar(d.dimColumn.trim())}`)
        lines.push(`        relationship: ${d.relationship}`)
      }
      lines.push('      hierarchies:')
      lines.push(`        - name: ${yamlScalar((d.hierarchyName || d.name).trim())}`)
      lines.push('          levels:')
      for (const lvl of d.levels) {
        lines.push(`            - name: ${yamlScalar(lvl.name.trim())}`)
        lines.push(`              column: ${yamlScalar(lvl.column.trim())}`)
        if (lvl.timePart) {
          lines.push(`              time_part: ${lvl.timePart}`)
        }
      }
    }
  }

  lines.push('')
  lines.push('  roles: []')
  return `${lines.join('\n')}\n`
}
