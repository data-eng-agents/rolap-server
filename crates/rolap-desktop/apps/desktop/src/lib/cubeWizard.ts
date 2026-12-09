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

export type SemiAdditiveMode = 'last_non_empty' | 'last_period_day' | 'first_non_empty' | ''

export interface WizardMeasureDraft {
  id: string
  name: string
  column: string
  aggregation: MeasureAggregation
  formatString: string
  calculated: boolean
  expression: string
  folder?: string
  hidden?: boolean
  offset?: string
  offsetKey?: string
  excludeDimensions?: string[]
  semiAdditive?: SemiAdditiveMode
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
  isCalendar?: boolean
  pyDayColumn?: string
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
  if (/^(?:day|the_date|date)$|_date$/.test(name)) return 'day'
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

  const dimSet = new Set(draft.dimensions.map((d) => d.name.trim().toLowerCase()).filter(Boolean))
  const hasCalendarDim = draft.dimensions.some(
    (d) => Boolean(d.isCalendar) || d.levels.some((l) => Boolean(l.timePart)),
  )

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
      if (m.offset?.trim()) {
        if (!/^-\d+\s+(?:year|years|quarter|quarters|month|months|week|weeks|day|days)$/i.test(m.offset.trim())) {
          errors.push(`Measure '${m.name || 'unnamed'}' offset '${m.offset}' must look like '-1 year' or '-1 month'.`)
        }
        if (!hasCalendarDim && !m.offsetKey?.trim()) {
          errors.push(`Measure '${m.name || 'unnamed'}' offset requires a calendar dimension or offset_key.`)
        }
      }
      if (m.semiAdditive && !hasCalendarDim) {
        errors.push(`Measure '${m.name || 'unnamed'}' semi_additive requires a calendar dimension (is_calendar: true).`)
      }
      for (const excl of m.excludeDimensions ?? []) {
        const prefix = excl.split('.')[0]?.trim().toLowerCase()
        if (prefix && !dimSet.has(prefix)) {
          errors.push(`Measure '${m.name || 'unnamed'}' excludes unknown dimension '${excl}'.`)
        }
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
      if (m.folder?.trim()) {
        lines.push(`      folder: ${yamlScalar(m.folder.trim())}`)
      }
      if (m.hidden) {
        lines.push('      hidden: true')
      }
      if (m.offset?.trim()) {
        lines.push(`      offset: ${yamlScalar(m.offset.trim())}`)
      }
      if (m.offsetKey?.trim()) {
        lines.push(`      offset_key: ${yamlScalar(m.offsetKey.trim())}`)
      }
      const excludes = (m.excludeDimensions ?? []).map((x) => x.trim()).filter(Boolean)
      if (excludes.length > 0) {
        lines.push(`      exclude_dimensions: [${excludes.map((x) => yamlScalar(x)).join(', ')}]`)
      }
      if (m.semiAdditive) {
        lines.push(`      semi_additive: ${m.semiAdditive}`)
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
      if (d.isCalendar) {
        lines.push('      is_calendar: true')
      }
      if (d.pyDayColumn?.trim()) {
        lines.push(`      py_day_column: ${yamlScalar(d.pyDayColumn.trim())}`)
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

export interface SqlImportResult {
  draft: WizardCubeDraft
  warnings: string[]
}

interface SqlToken {
  type: 'word' | 'quoted' | 'string' | 'number' | 'op' | 'punct'
  value: string
  upper: string
}

const SQL_CLAUSE_KEYWORDS = new Set([
  'FROM',
  'WHERE',
  'GROUP',
  'HAVING',
  'ORDER',
  'LIMIT',
  'UNION',
  'INTERSECT',
  'EXCEPT',
  'WINDOW',
  'QUALIFY',
  'SETTINGS',
  'FORMAT',
])

const SQL_NON_ALIAS_WORDS = new Set([
  ...SQL_CLAUSE_KEYWORDS,
  'AS',
  'JOIN',
  'INNER',
  'LEFT',
  'RIGHT',
  'FULL',
  'OUTER',
  'CROSS',
  'NATURAL',
  'ON',
  'USING',
  'AND',
  'OR',
  'NOT',
  'IN',
  'IS',
  'NULL',
  'CASE',
  'WHEN',
  'THEN',
  'ELSE',
  'END',
  'DISTINCT',
  'ALL',
  'BY',
  'ASC',
  'DESC',
  'OVER',
])

/** Tokenize SQL cleanly preserving strings, quoted identifiers, operators, and nesting delimiters. */
export function tokenizeSql(sql: string): SqlToken[] {
  const tokens: SqlToken[] = []
  let i = 0
  const n = sql.length

  while (i < n) {
    const ch = sql[i]

    if (/\s/.test(ch)) {
      i += 1
      continue
    }

    // Line comment -- ...
    if (ch === '-' && sql[i + 1] === '-') {
      i += 2
      while (i < n && sql[i] !== '\n' && sql[i] !== '\r') i += 1
      continue
    }

    // Block comment /* ... */
    if (ch === '/' && sql[i + 1] === '*') {
      i += 2
      while (i < n && !(sql[i] === '*' && sql[i + 1] === '/')) i += 1
      i += 2
      continue
    }

    // Single-quoted string literal
    if (ch === "'") {
      let val = ''
      i += 1
      while (i < n) {
        if (sql[i] === "'" && sql[i + 1] === "'") {
          val += "'"
          i += 2
        } else if (sql[i] === '\\' && i + 1 < n) {
          val += sql[i + 1]
          i += 2
        } else if (sql[i] === "'") {
          i += 1
          break
        } else {
          val += sql[i]
          i += 1
        }
      }
      tokens.push({ type: 'string', value: val, upper: val.toUpperCase() })
      continue
    }

    // Quoted identifiers (`...`, "...", [...])
    if (ch === '`' || ch === '"' || ch === '[') {
      const endCh = ch === '[' ? ']' : ch
      let val = ''
      i += 1
      while (i < n) {
        if (sql[i] === endCh && endCh !== ']' && sql[i + 1] === endCh) {
          val += endCh
          i += 2
        } else if (sql[i] === endCh) {
          i += 1
          break
        } else {
          val += sql[i]
          i += 1
        }
      }
      tokens.push({ type: 'quoted', value: val, upper: val.toUpperCase() })
      continue
    }

    // Numeric literal
    if (/[0-9]/.test(ch)) {
      let val = ''
      while (i < n && /[0-9.]/.test(sql[i])) {
        val += sql[i]
        i += 1
      }
      tokens.push({ type: 'number', value: val, upper: val })
      continue
    }

    // Identifier / keyword
    if (/[a-zA-Z_$]/.test(ch)) {
      let val = ''
      while (i < n && /[a-zA-Z0-9_$]/.test(sql[i])) {
        val += sql[i]
        i += 1
      }
      tokens.push({ type: 'word', value: val, upper: val.toUpperCase() })
      continue
    }

    // Two-character operators
    const two = sql.slice(i, i + 2)
    if (two === '<=' || two === '>=' || two === '<>' || two === '!=' || two === '||') {
      tokens.push({ type: 'op', value: two, upper: two })
      i += 2
      continue
    }

    if ('=<>+-*/%'.includes(ch)) {
      tokens.push({ type: 'op', value: ch, upper: ch })
      i += 1
      continue
    }

    if ('(),.;'.includes(ch)) {
      tokens.push({ type: 'punct', value: ch, upper: ch })
      i += 1
      continue
    }

    i += 1
  }

  return tokens
}

function findMatchingParen(tokens: SqlToken[], openIdx: number): number {
  let depth = 0
  for (let i = openIdx; i < tokens.length; i += 1) {
    if (tokens[i].type === 'punct' && tokens[i].value === '(') depth += 1
    else if (tokens[i].type === 'punct' && tokens[i].value === ')') {
      depth -= 1
      if (depth === 0) return i
    }
  }
  return tokens.length - 1
}

function stripOuterParens(tokens: SqlToken[]): SqlToken[] {
  let start = 0
  let end = tokens.length
  while (
    end - start >= 2 &&
    tokens[start].type === 'punct' &&
    tokens[start].value === '(' &&
    findMatchingParen(tokens, start) === end - 1
  ) {
    start += 1
    end -= 1
  }
  return tokens.slice(start, end)
}

function splitTokensByComma(tokens: SqlToken[]): SqlToken[][] {
  const groups: SqlToken[][] = []
  let depth = 0
  let start = 0
  for (let i = 0; i < tokens.length; i += 1) {
    const t = tokens[i]
    if (t.type === 'punct' && t.value === '(') depth += 1
    else if (t.type === 'punct' && t.value === ')' && depth > 0) depth -= 1
    else if (t.type === 'punct' && t.value === ',' && depth === 0) {
      if (i > start) groups.push(tokens.slice(start, i))
      start = i + 1
    }
  }
  if (start < tokens.length) groups.push(tokens.slice(start))
  return groups
}

function splitTokensByTopKeyword(tokens: SqlToken[], kw: string): SqlToken[][] {
  const parts: SqlToken[][] = []
  let depth = 0
  let start = 0
  for (let i = 0; i < tokens.length; i += 1) {
    const t = tokens[i]
    if (t.type === 'punct' && t.value === '(') depth += 1
    else if (t.type === 'punct' && t.value === ')' && depth > 0) depth -= 1
    else if (depth === 0 && t.type === 'word' && t.upper === kw) {
      parts.push(tokens.slice(start, i))
      start = i + 1
    }
  }
  parts.push(tokens.slice(start))
  return parts
}

function readQualifiedName(tokens: SqlToken[], startIdx: number): { name: string; parts: string[]; nextIdx: number } | null {
  if (startIdx >= tokens.length) return null
  const first = tokens[startIdx]
  if (first.type !== 'word' && first.type !== 'quoted') return null
  const parts = [first.value]
  let idx = startIdx + 1
  while (
    idx + 1 < tokens.length &&
    tokens[idx].type === 'punct' &&
    tokens[idx].value === '.' &&
    (tokens[idx + 1].type === 'word' || tokens[idx + 1].type === 'quoted')
  ) {
    parts.push(tokens[idx + 1].value)
    idx += 2
  }
  return { name: parts.join('.'), parts, nextIdx: idx }
}

function isJoinStartAt(tokens: SqlToken[], idx: number): { joinTokenIdx: number; len: number } | null {
  const t0 = tokens[idx]
  if (!t0 || t0.type !== 'word') return null
  if (t0.upper === 'JOIN') return { joinTokenIdx: idx, len: 1 }
  if (
    (t0.upper === 'INNER' || t0.upper === 'CROSS' || t0.upper === 'NATURAL') &&
    tokens[idx + 1]?.type === 'word' &&
    tokens[idx + 1].upper === 'JOIN'
  ) {
    return { joinTokenIdx: idx, len: 2 }
  }
  if (t0.upper === 'LEFT' || t0.upper === 'RIGHT' || t0.upper === 'FULL') {
    if (tokens[idx + 1]?.type === 'word' && tokens[idx + 1].upper === 'JOIN') {
      return { joinTokenIdx: idx, len: 2 }
    }
    if (
      tokens[idx + 1]?.type === 'word' &&
      tokens[idx + 1].upper === 'OUTER' &&
      tokens[idx + 2]?.type === 'word' &&
      tokens[idx + 2].upper === 'JOIN'
    ) {
      return { joinTokenIdx: idx, len: 3 }
    }
  }
  return null
}

function tokensToRawString(tokens: SqlToken[]): string {
  return tokens
    .map((t) => (t.type === 'string' ? `'${t.value}'` : t.type === 'quoted' ? `"${t.value}"` : t.value))
    .join(' ')
    .replace(/\s*\(\s*/g, '(')
    .replace(/\s*\)\s*/g, ')')
    .replace(/\s*\.\s*/g, '.')
    .replace(/\s*,\s*/g, ', ')
    .trim()
}

interface JoinTableSpec {
  table: string
  alias: string
  factCol: string
  dimCol: string
  cols: Array<{ col: string; alias?: string; timePart?: TimePart | '' }>
  compositeKeys?: boolean
}

interface ParsedSqlSelectModel {
  factTable: string
  factAlias: string
  joins: JoinTableSpec[]
  measures: WizardMeasureDraft[]
  degenerateCols: Array<{ col: string; alias?: string; timePart?: TimePart | '' }>
  colLineage: Map<string, { table?: string; col: string; agg?: MeasureAggregation }>
  warnings: string[]
}

function isAggregateFn(upper: string): boolean {
  return upper === 'SUM' || upper === 'COUNT' || upper === 'AVG' || upper === 'MIN' || upper === 'MAX'
}

const TIME_FN_MAP: Record<string, TimePart> = {
  YEAR: 'year',
  QUARTER: 'quarter',
  MONTH: 'month',
  WEEK: 'day',
  DAY: 'day',
  DAYOFMONTH: 'day',
  TO_YEAR: 'year',
  TOYEAR: 'year',
  TOQUARTER: 'quarter',
  TOMONTH: 'month',
  TOSTARTOFYEAR: 'year',
  TOSTARTOFQUARTER: 'quarter',
  TOSTARTOFMONTH: 'month',
  TOSTARTOFWEEK: 'day',
  TODATE: 'day',
  TO_DATE: 'day',
  DATE: 'day',
}

function collectColumnRefs(tokens: SqlToken[]): Array<{ table?: string; col: string }> {
  const refs: Array<{ table?: string; col: string }> = []
  let i = 0
  while (i < tokens.length) {
    const t = tokens[i]
    if (
      (t.type === 'word' || t.type === 'quoted') &&
      !(t.type === 'word' && SQL_NON_ALIAS_WORDS.has(t.upper))
    ) {
      // Skip function calls (followed immediately by '(')
      if (tokens[i + 1]?.type === 'punct' && tokens[i + 1].value === '(') {
        i += 1
        continue
      }
      const q = readQualifiedName(tokens, i)
      if (q) {
        if (q.parts.length >= 2) {
          refs.push({ table: q.parts[q.parts.length - 2], col: q.parts[q.parts.length - 1] })
        } else if (t.type !== 'word' || !SQL_NON_ALIAS_WORDS.has(t.upper)) {
          refs.push({ col: q.parts[0] })
        }
        i = q.nextIdx
        continue
      }
    }
    i += 1
  }
  return refs
}

function extractTimeExprRef(
  tokens: SqlToken[],
): { table?: string; col: string; timePart: TimePart } | null {
  const inner = stripOuterParens(tokens)
  if (inner.length < 4 || inner[0].type !== 'word' || inner[1].value !== '(') return null
  const fnUpper = inner[0].upper
  const closeIdx = findMatchingParen(inner, 1)
  if (closeIdx !== inner.length - 1) return null
  const argsTokens = inner.slice(2, closeIdx)

  if (fnUpper === 'DATE_TRUNC') {
    const args = splitTokensByComma(argsTokens)
    if (args.length >= 2 && args[0][0]?.type === 'string') {
      const partRaw = args[0][0].value.toLowerCase()
      const part: TimePart =
        partRaw === 'year' || partRaw === 'quarter' || partRaw === 'month' || partRaw === 'day'
          ? partRaw
          : 'day'
      const refs = collectColumnRefs(args[1])
      if (refs[0]) return { ...refs[0], timePart: part }
    }
  }

  if (fnUpper === 'EXTRACT') {
    const fromIdx = argsTokens.findIndex((t) => t.type === 'word' && t.upper === 'FROM')
    if (fromIdx > 0) {
      const partRaw = argsTokens[0]?.upper.toLowerCase()
      const part: TimePart =
        partRaw === 'year' || partRaw === 'quarter' || partRaw === 'month' || partRaw === 'day'
          ? partRaw
          : 'day'
      const refs = collectColumnRefs(argsTokens.slice(fromIdx + 1))
      if (refs[0]) return { ...refs[0], timePart: part }
    }
  }

  if (fnUpper === 'CAST') {
    const asIdx = argsTokens.findIndex((t) => t.type === 'word' && t.upper === 'AS')
    const typeName = asIdx >= 0 ? argsTokens[asIdx + 1]?.upper : ''
    if (typeName === 'DATE' || typeName === 'DATETIME' || typeName === 'TIMESTAMP') {
      const refs = collectColumnRefs(argsTokens.slice(0, Math.max(0, asIdx)))
      if (refs[0]) return { ...refs[0], timePart: inferTimePart(refs[0].col, typeName) || 'day' }
    }
  }

  if (fnUpper in TIME_FN_MAP) {
    const refs = collectColumnRefs(argsTokens)
    if (refs[0]) return { ...refs[0], timePart: TIME_FN_MAP[fnUpper] }
  }

  return null
}

function extractCaseBranchColumn(tokens: SqlToken[]): { table?: string; col: string } | null {
  const thenRefs: Array<{ table?: string; col: string }> = []
  const allRefs: Array<{ table?: string; col: string }> = []
  let inResultBranch = false
  for (let i = 0; i < tokens.length; i += 1) {
    const t = tokens[i]
    if (t.type === 'word' && (t.upper === 'THEN' || t.upper === 'ELSE')) {
      inResultBranch = true
      continue
    }
    if (t.type === 'word' && (t.upper === 'WHEN' || t.upper === 'END')) {
      inResultBranch = false
      continue
    }
    if (
      (t.type === 'word' || t.type === 'quoted') &&
      !(t.type === 'word' && SQL_NON_ALIAS_WORDS.has(t.upper)) &&
      tokens[i + 1]?.value !== '('
    ) {
      const q = readQualifiedName(tokens, i)
      if (q) {
        const ref =
          q.parts.length >= 2
            ? { table: q.parts[q.parts.length - 2], col: q.parts[q.parts.length - 1] }
            : { col: q.parts[0] }
        allRefs.push(ref)
        if (inResultBranch) thenRefs.push(ref)
        i = q.nextIdx - 1
      }
    }
  }
  return thenRefs[0] ?? allRefs[0] ?? null
}

function resolveSimpleAggregateCall(tokens: SqlToken[]): {
  fn: 'SUM' | 'COUNT' | 'AVG' | 'MIN' | 'MAX'
  isDistinct: boolean
  argTokens: SqlToken[]
} | null {
  const inner = stripOuterParens(tokens)
  if (inner.length < 4 || inner[0].type !== 'word' || !isAggregateFn(inner[0].upper)) return null
  if (inner[1].value !== '(' || findMatchingParen(inner, 1) !== inner.length - 1) return null
  const fn = inner[0].upper as 'SUM' | 'COUNT' | 'AVG' | 'MIN' | 'MAX'
  let argTokens = inner.slice(2, inner.length - 1)
  let isDistinct = false
  if (argTokens[0]?.type === 'word' && argTokens[0].upper === 'DISTINCT') {
    isDistinct = true
    argTokens = argTokens.slice(1)
  }
  return { fn, isDistinct, argTokens }
}

function splitProjectionAlias(tokens: SqlToken[]): { exprTokens: SqlToken[]; alias?: string } {
  // Check top-level AS <ident>
  let depth = 0
  for (let i = tokens.length - 2; i >= 1; i -= 1) {
    const t = tokens[i]
    if (t.type === 'punct' && t.value === ')') depth += 1
    else if (t.type === 'punct' && t.value === '(' && depth > 0) depth -= 1
    else if (depth === 0 && t.type === 'word' && t.upper === 'AS' && i === tokens.length - 2) {
      const next = tokens[tokens.length - 1]
      if (next.type === 'word' || next.type === 'quoted') {
        return { exprTokens: tokens.slice(0, i), alias: next.value }
      }
    }
  }

  // Implicit trailing identifier alias (e.g., `SUM(x) revenue` or `CASE ... END bucket`)
  if (tokens.length >= 2) {
    const last = tokens[tokens.length - 1]
    const prev = tokens[tokens.length - 2]
    const prevIsExprCloser =
      (prev.type === 'punct' && prev.value === ')') ||
      (prev.type === 'word' && prev.upper === 'END') ||
      prev.type === 'word' ||
      prev.type === 'quoted'
    if (
      prevIsExprCloser &&
      !(prev.type === 'word' && (prev.upper === 'FROM' || prev.upper === 'AS' || SQL_NON_ALIAS_WORDS.has(prev.upper)) && prev.upper !== 'END') &&
      ((last.type === 'word' && !SQL_NON_ALIAS_WORDS.has(last.upper)) || last.type === 'quoted')
    ) {
      // Ensure it is not a qualified `tbl.col` where `prev` is `.`
      if (prev.value !== '.') {
        return { exprTokens: tokens.slice(0, tokens.length - 1), alias: last.value }
      }
    }
  }

  return { exprTokens: tokens }
}

function containsTopOrNestedAggregate(tokens: SqlToken[]): boolean {
  return tokens.some(
    (t, idx) => t.type === 'word' && isAggregateFn(t.upper) && tokens[idx + 1]?.value === '(',
  )
}

function parseSqlSelectBlock(
  rawTokens: SqlToken[],
  ctes: Map<string, ParsedSqlSelectModel>,
  warnings: string[],
  measureSeqPrefix = 'sql',
): ParsedSqlSelectModel {
  const tokens = stripOuterParens(rawTokens)
  let cursor = 0
  if (tokens[cursor]?.type !== 'word' || tokens[cursor].upper !== 'SELECT') {
    throw new Error('Expected a SQL SELECT statement containing SELECT ... FROM <table>')
  }
  cursor += 1
  if (tokens[cursor]?.type === 'word' && (tokens[cursor].upper === 'DISTINCT' || tokens[cursor].upper === 'ALL')) {
    cursor += 1
  }

  // Find top-level FROM
  let depth = 0
  let fromIdx = -1
  for (let i = cursor; i < tokens.length; i += 1) {
    const t = tokens[i]
    if (t.value === '(') depth += 1
    else if (t.value === ')' && depth > 0) depth -= 1
    else if (depth === 0 && t.type === 'word' && t.upper === 'FROM') {
      fromIdx = i
      break
    }
  }
  if (fromIdx < 0 || fromIdx === cursor) {
    throw new Error('Expected a SQL SELECT statement containing SELECT ... FROM <table>')
  }

  const selectTokens = tokens.slice(cursor, fromIdx)
  // Find tail clause (WHERE / GROUP BY / HAVING / ORDER BY / LIMIT / UNION ...)
  let tailIdx = tokens.length
  depth = 0
  for (let i = fromIdx + 1; i < tokens.length; i += 1) {
    const t = tokens[i]
    if (t.value === '(') depth += 1
    else if (t.value === ')' && depth > 0) depth -= 1
    else if (depth === 0 && t.type === 'word' && SQL_CLAUSE_KEYWORDS.has(t.upper) && t.upper !== 'FROM') {
      tailIdx = i
      break
    }
  }

  const tailTokens = tokens.slice(tailIdx)
  if (tailTokens.some((t) => t.type === 'word' && t.upper === 'WHERE')) {
    warnings.push('WHERE predicates in SQL are not imported automatically; add role security predicates in Schema Studio if needed.')
  }

  const fromSection = tokens.slice(fromIdx + 1, tailIdx)
  // Locate top-level JOIN boundaries inside fromSection
  const joinBoundaries: Array<{ start: number; len: number }> = []
  depth = 0
  for (let i = 0; i < fromSection.length; i += 1) {
    if (fromSection[i].value === '(') depth += 1
    else if (fromSection[i].value === ')' && depth > 0) depth -= 1
    else if (depth === 0) {
      const j = isJoinStartAt(fromSection, i)
      if (j) {
        joinBoundaries.push({ start: j.joinTokenIdx, len: j.len })
        i += j.len - 1
      }
    }
  }

  const factSpecTokens =
    joinBoundaries.length > 0 ? fromSection.slice(0, joinBoundaries[0].start) : fromSection
  const commaInFact = splitTokensByComma(factSpecTokens)
  if (commaInFact.length > 1) {
    warnings.push('Comma-separated FROM tables detected; rewrite old-style joins with explicit JOIN ... ON syntax for full dimension inference.')
  }

  const primaryFrom = commaInFact[0] ?? factSpecTokens
  let factTable = ''
  let factAlias = ''
  let baseCte: ParsedSqlSelectModel | undefined

  if (primaryFrom[0]?.value === '(') {
    const closeIdx = findMatchingParen(primaryFrom, 0)
    const innerSub = parseSqlSelectBlock(primaryFrom.slice(1, closeIdx), ctes, warnings, `${measureSeqPrefix}_sub`)
    factTable = innerSub.factTable
    baseCte = innerSub
    const rest = primaryFrom.slice(closeIdx + 1)
    const aliasTok = rest[0]?.type === 'word' && rest[0].upper === 'AS' ? rest[1] : rest[0]
    factAlias = (aliasTok?.value || innerSub.factAlias || factTable.split('.').pop() || factTable).toLowerCase()
    warnings.push(`Unwrapped derived subquery FROM (...) -> physical fact table '${factTable}'.`)
  } else {
    const q = readQualifiedName(primaryFrom, 0)
    if (!q) {
      throw new Error(`Could not parse FROM table specification '${tokensToRawString(primaryFrom)}'`)
    }
    const rest = primaryFrom.slice(q.nextIdx)
    const aliasTok = rest[0]?.type === 'word' && rest[0].upper === 'AS' ? rest[1] : rest[0]
    const rawTableName = q.name
    const matchedCte = ctes.get(rawTableName.toLowerCase())
    if (matchedCte) {
      baseCte = matchedCte
      factTable = matchedCte.factTable
      factAlias = (aliasTok?.value || rawTableName).toLowerCase()
      warnings.push(`Resolved CTE '${rawTableName}' -> underlying fact table '${factTable}'.`)
    } else {
      factTable = rawTableName
      factAlias = (aliasTok?.value || factTable.split('.').pop() || factTable).toLowerCase()
    }
  }

  const joins: JoinTableSpec[] = baseCte ? baseCte.joins.map((j) => ({ ...j, cols: [...j.cols] })) : []
  const aliasToJoin = new Map<string, JoinTableSpec>()
  const tableKeyToAlias = new Map<string, string>()
  for (const existingJoin of joins) {
    aliasToJoin.set(existingJoin.alias, existingJoin)
    tableKeyToAlias.set(existingJoin.table.toLowerCase(), existingJoin.alias)
  }

  for (let ji = 0; ji < joinBoundaries.length; ji += 1) {
    const start = joinBoundaries[ji].start + joinBoundaries[ji].len
    const end = ji + 1 < joinBoundaries.length ? joinBoundaries[ji + 1].start : fromSection.length
    const clause = fromSection.slice(start, end)
    const onIdx = clause.findIndex((t) => t.type === 'word' && t.upper === 'ON')
    if (onIdx < 0) {
      warnings.push(`Skipped complex JOIN clause '${tokensToRawString(clause)}'; verify join keys manually.`)
      continue
    }
    const targetTokens = clause.slice(0, onIdx)
    const onTokens = stripOuterParens(clause.slice(onIdx + 1))

    let dimTable = ''
    let dimAlias = ''
    if (targetTokens[0]?.value === '(') {
      const closeIdx = findMatchingParen(targetTokens, 0)
      const subDim = parseSqlSelectBlock(targetTokens.slice(1, closeIdx), ctes, warnings, `${measureSeqPrefix}_j${ji}`)
      dimTable = subDim.factTable
      const rest = targetTokens.slice(closeIdx + 1)
      const aliasTok = rest[0]?.type === 'word' && rest[0].upper === 'AS' ? rest[1] : rest[0]
      dimAlias = (aliasTok?.value || dimTable.split('.').pop() || dimTable).toLowerCase()
    } else {
      const q = readQualifiedName(targetTokens, 0)
      if (!q) {
        warnings.push(`Skipped JOIN target '${tokensToRawString(targetTokens)}'.`)
        continue
      }
      const matchedDimCte = ctes.get(q.name.toLowerCase())
      dimTable = matchedDimCte ? matchedDimCte.factTable : q.name
      const rest = targetTokens.slice(q.nextIdx)
      const aliasTok = rest[0]?.type === 'word' && rest[0].upper === 'AS' ? rest[1] : rest[0]
      dimAlias = (aliasTok?.value || q.name.split('.').pop() || q.name).toLowerCase()
    }

    const andGroups = splitTokensByTopKeyword(onTokens, 'AND')
    const eqPairs: Array<{ factCol: string; dimCol: string }> = []
    for (const predTokensRaw of andGroups) {
      const predTokens = stripOuterParens(predTokensRaw)
      const eqPos = predTokens.findIndex((t) => t.type === 'op' && t.value === '=')
      if (eqPos > 0) {
        const lq = readQualifiedName(predTokens.slice(0, eqPos), 0)
        const rq = readQualifiedName(predTokens.slice(eqPos + 1), 0)
        if (lq && rq) {
          let fCol = lq.parts[lq.parts.length - 1] || 'id'
          let dCol = rq.parts[rq.parts.length - 1] || 'id'
          if (lq.parts.length >= 2 && lq.parts[0].toLowerCase() === dimAlias) {
            dCol = lq.parts[lq.parts.length - 1]
            fCol = rq.parts[rq.parts.length - 1] || dCol
          } else if (rq.parts.length >= 2 && rq.parts[0].toLowerCase() === factAlias) {
            fCol = rq.parts[rq.parts.length - 1]
            dCol = lq.parts[lq.parts.length - 1] || fCol
          }
          eqPairs.push({ factCol: fCol, dimCol: dCol })
        }
      }
    }

    if (eqPairs.length === 0) {
      warnings.push(`Skipped non-equi JOIN '${tokensToRawString(clause)}'; verify join keys manually.`)
      continue
    }
    if (eqPairs.length > 1) {
      warnings.push(
        `Multi-key JOIN detected on '${dimTable}' (${eqPairs.length} keys); mapped primary key '${eqPairs[0].factCol} = ${eqPairs[0].dimCol}'.`,
      )
    }

    const spec: JoinTableSpec = {
      table: dimTable,
      alias: dimAlias,
      factCol: eqPairs[0].factCol,
      dimCol: eqPairs[0].dimCol,
      cols: [],
      compositeKeys: eqPairs.length > 1,
    }
    joins.push(spec)
    aliasToJoin.set(dimAlias, spec)
    tableKeyToAlias.set(dimTable.toLowerCase(), dimAlias)
  }

  const measures: WizardMeasureDraft[] = []
  const usedMeasureNames = new Map<string, string>()
  const ensureBaseMeasure = (
    id: string,
    labelHint: string,
    column: string,
    aggregation: MeasureAggregation,
  ): string => {
    const existingSame = measures.find(
      (m) => !m.calculated && m.column.toLowerCase() === column.toLowerCase() && m.aggregation === aggregation,
    )
    if (existingSame) return existingSame.name
    let candidate = labelHint
    let suffix = 2
    while (usedMeasureNames.has(candidate.toLowerCase())) {
      candidate = `${labelHint} ${suffix}`
      suffix += 1
    }
    usedMeasureNames.set(candidate.toLowerCase(), candidate)
    measures.push({
      id,
      name: candidate,
      column,
      aggregation,
      formatString: aggregation === 'count' || aggregation === 'count_distinct' ? '#,###' : '#,###.00',
      calculated: false,
      expression: '',
    })
    return candidate
  }

  const uniqueMeasureName = (rawName: string): string => {
    let candidate = rawName
    let suffix = 2
    while (usedMeasureNames.has(candidate.toLowerCase())) {
      candidate = `${rawName} ${suffix}`
      suffix += 1
    }
    usedMeasureNames.set(candidate.toLowerCase(), candidate)
    return candidate
  }

  const degenerateCols: Array<{ col: string; alias?: string; timePart?: TimePart | '' }> = []
  const colLineage = new Map<string, { table?: string; col: string; agg?: MeasureAggregation }>()

  const routeDimensionCol = (
    table: string | undefined,
    col: string,
    alias?: string,
    timePart?: TimePart | '',
  ) => {
    const resolvedFromCte = baseCte?.colLineage.get(col.toLowerCase())
    const targetTable = table ?? resolvedFromCte?.table
    const targetCol = resolvedFromCte?.col ?? col

    colLineage.set((alias || col).toLowerCase(), { table: targetTable, col: targetCol })

    if (targetTable) {
      const key = targetTable.toLowerCase()
      const joined =
        aliasToJoin.get(key) ??
        (tableKeyToAlias.has(key) ? aliasToJoin.get(tableKeyToAlias.get(key)!) : undefined)
      if (joined) {
        joined.cols.push({ col: targetCol, alias, timePart })
        return
      }
    }
    degenerateCols.push({ col: targetCol, alias, timePart })
  }

  const projections = splitTokensByComma(selectTokens)
  for (let pi = 0; pi < projections.length; pi += 1) {
    const rawProj = projections[pi]
    const rawStr = tokensToRawString(rawProj)

    // Handle `SELECT *` or `alias.*`
    if (
      (rawProj.length === 1 && rawProj[0].value === '*') ||
      (rawProj.length === 3 && rawProj[1].value === '.' && rawProj[2].value === '*')
    ) {
      if (baseCte && baseCte.measures.length + baseCte.degenerateCols.length + baseCte.joins.length > 0) {
        for (const m of baseCte.measures) {
          if (m.calculated) {
            measures.push({ ...m, id: `${measureSeqPrefix}_c_${pi}_${measures.length}`, name: uniqueMeasureName(m.name) })
          } else {
            ensureBaseMeasure(`${measureSeqPrefix}_c_${pi}_${measures.length}`, m.name, m.column, m.aggregation)
          }
        }
        for (const dc of baseCte.degenerateCols) {
          degenerateCols.push({ ...dc })
        }
      } else {
        warnings.push('Wildcard `*` was skipped; add concrete measures/levels from the table inspector.')
      }
      continue
    }

    const { exprTokens, alias: outputAlias } = splitProjectionAlias(rawProj)
    const trimmedExpr = stripOuterParens(exprTokens)

    // 1. Direct aggregate call: SUM(...), COUNT(...), AVG(...), MIN(...), MAX(...)
    const aggCall = resolveSimpleAggregateCall(trimmedExpr)
    if (aggCall) {
      const aggregation: MeasureAggregation =
        aggCall.fn === 'SUM'
          ? 'sum'
          : aggCall.fn === 'AVG'
            ? 'avg'
            : aggCall.fn === 'MIN'
              ? 'min'
              : aggCall.fn === 'MAX'
                ? 'max'
                : aggCall.isDistinct
                  ? 'count_distinct'
                  : 'count'

      let argCol = 'id'
      const argRefs = collectColumnRefs(aggCall.argTokens)
      if (aggCall.argTokens.length === 1 && aggCall.argTokens[0].value === '*') {
        argCol = 'id'
      } else if (aggCall.argTokens.some((t) => t.type === 'word' && t.upper === 'CASE')) {
        const branchRef = extractCaseBranchColumn(aggCall.argTokens)
        argCol = branchRef?.col || argRefs[0]?.col || 'id'
        warnings.push(
          `Conditional CASE inside ${aggCall.fn}(...) mapped to column '${argCol}'; verify predicate or calculated measure.`,
        )
      } else if (argRefs.length >= 1) {
        argCol = argRefs[0].col
        const hasMathOp = aggCall.argTokens.some((t) => t.type === 'op' && '+-*/'.includes(t.value))
        if (hasMathOp) {
          warnings.push(
            `Arithmetic expression '${tokensToRawString(aggCall.argTokens)}' inside ${aggCall.fn}(...) mapped to column '${argCol}'; consider precomputing a SQL view column or calculated measure.`,
          )
        }
      }

      const mappedCteCol = baseCte?.colLineage.get(argCol.toLowerCase())
      if (mappedCteCol) argCol = mappedCteCol.col

      const label = uniqueMeasureName(
        outputAlias
          ? humanizeIdentifier(outputAlias)
          : humanizeIdentifier(argCol === 'id' ? 'Row Count' : argCol),
      )
      colLineage.set((outputAlias || argCol).toLowerCase(), { col: argCol, agg: aggregation })
      measures.push({
        id: `${measureSeqPrefix}_m_${pi}`,
        name: label,
        column: argCol,
        aggregation,
        formatString: aggregation === 'count' || aggregation === 'count_distinct' ? '#,###' : '#,###.00',
        calculated: false,
        expression: '',
      })
      continue
    }

    // 2. Composite / ratio aggregate expression, e.g. `SUM(a) / NULLIF(SUM(b), 0) AS ratio`
    if (containsTopOrNestedAggregate(trimmedExpr)) {
      let mdxParts: string[] = []
      let validCalc = true
      let k = 0
      while (k < trimmedExpr.length) {
        const tk = trimmedExpr[k]
        // Unwrap NULLIF(expr, 0) -> (expr)
        if (tk.type === 'word' && tk.upper === 'NULLIF' && trimmedExpr[k + 1]?.value === '(') {
          const closeIdx = findMatchingParen(trimmedExpr, k + 1)
          const nullifArgs = splitTokensByComma(trimmedExpr.slice(k + 2, closeIdx))
          const innerSlice = nullifArgs[0] ?? []
          // Parse inner aggregate tokens recursively via sub-call
          const innerAgg = resolveSimpleAggregateCall(innerSlice)
          if (innerAgg) {
            const agg: MeasureAggregation =
              innerAgg.fn === 'SUM' ? 'sum' : innerAgg.fn === 'AVG' ? 'avg' : innerAgg.fn === 'MIN' ? 'min' : innerAgg.fn === 'MAX' ? 'max' : innerAgg.isDistinct ? 'count_distinct' : 'count'
            const innerRefs = collectColumnRefs(innerAgg.argTokens)
            const col = innerRefs[0]?.col || 'id'
            const baseName = ensureBaseMeasure(
              `${measureSeqPrefix}_m_${pi}_${k}`,
              humanizeIdentifier(col === 'id' ? 'Row Count' : col),
              col,
              agg,
            )
            mdxParts.push(`[Measures].[${baseName}]`)
          } else {
            validCalc = false
          }
          k = closeIdx + 1
          continue
        }

        if (tk.type === 'word' && isAggregateFn(tk.upper) && trimmedExpr[k + 1]?.value === '(') {
          const closeIdx = findMatchingParen(trimmedExpr, k + 1)
          const callSlice = trimmedExpr.slice(k, closeIdx + 1)
          const call = resolveSimpleAggregateCall(callSlice)
          if (call) {
            const agg: MeasureAggregation =
              call.fn === 'SUM' ? 'sum' : call.fn === 'AVG' ? 'avg' : call.fn === 'MIN' ? 'min' : call.fn === 'MAX' ? 'max' : call.isDistinct ? 'count_distinct' : 'count'
            const refs = collectColumnRefs(call.argTokens)
            const col = call.argTokens.length === 1 && call.argTokens[0].value === '*' ? 'id' : (refs[0]?.col || 'id')
            const baseName = ensureBaseMeasure(
              `${measureSeqPrefix}_m_${pi}_${k}`,
              humanizeIdentifier(col === 'id' ? 'Row Count' : col),
              col,
              agg,
            )
            mdxParts.push(`[Measures].[${baseName}]`)
          } else {
            validCalc = false
          }
          k = closeIdx + 1
          continue
        }

        if (tk.type === 'op' && '+-*/'.includes(tk.value)) {
          mdxParts.push(tk.value)
        } else if (tk.type === 'number' || tk.value === '(' || tk.value === ')') {
          mdxParts.push(tk.value)
        } else {
          validCalc = false
        }
        k += 1
      }

      if (validCalc && mdxParts.length > 0) {
        const calcLabel = uniqueMeasureName(humanizeIdentifier(outputAlias || `Calculated ${pi + 1}`))
        measures.push({
          id: `${measureSeqPrefix}_cm_${pi}`,
          name: calcLabel,
          column: '',
          aggregation: 'sum',
          formatString: '#,###.00',
          calculated: true,
          expression: mdxParts.join(' ').replace(/\(\s+/g, '(').replace(/\s+\)/g, ')'),
        })
        continue
      }
      warnings.push(`Skipped unsupported composite aggregate '${rawStr}'.`)
      continue
    }

    // 3. Time/Date function wrapper (DATE_TRUNC, EXTRACT, YEAR, MONTH, CAST AS DATE)
    const timeRef = extractTimeExprRef(trimmedExpr)
    if (timeRef) {
      routeDimensionCol(timeRef.table, timeRef.col, outputAlias, timeRef.timePart)
      continue
    }

    // 4. Non-aggregate CASE WHEN ... END dimensional expression
    if (trimmedExpr[0]?.type === 'word' && trimmedExpr[0].upper === 'CASE') {
      const caseRef = extractCaseBranchColumn(trimmedExpr)
      if (caseRef) {
        routeDimensionCol(caseRef.table, caseRef.col, outputAlias)
        warnings.push(`Mapped CASE dimension expression '${outputAlias || caseRef.col}' to column '${caseRef.col}'.`)
      } else {
        warnings.push(`Skipped literal-only CASE expression '${rawStr}'.`)
      }
      continue
    }

    // 5. Qualified or simple dimension column (or pass-through from aggregated CTE measure)
    const q = readQualifiedName(trimmedExpr, 0)
    if (q && q.nextIdx === trimmedExpr.length) {
      const tablePrefix = q.parts.length >= 2 ? q.parts[q.parts.length - 2] : undefined
      const colName = q.parts[q.parts.length - 1]
      const cteLineage = baseCte?.colLineage.get(colName.toLowerCase())
      if (cteLineage?.agg) {
        const label = uniqueMeasureName(humanizeIdentifier(outputAlias || colName))
        measures.push({
          id: `${measureSeqPrefix}_m_${pi}`,
          name: label,
          column: cteLineage.col,
          aggregation: cteLineage.agg,
          formatString: cteLineage.agg === 'count' || cteLineage.agg === 'count_distinct' ? '#,###' : '#,###.00',
          calculated: false,
          expression: '',
        })
      } else {
        routeDimensionCol(tablePrefix, colName, outputAlias)
      }
      continue
    }

    // Fallback: extract any referenced columns inside scalar expression (e.g. COALESCE(col, 'Unknown'))
    const fallbackRefs = collectColumnRefs(trimmedExpr)
    if (fallbackRefs.length > 0) {
      routeDimensionCol(fallbackRefs[0].table, fallbackRefs[0].col, outputAlias)
      warnings.push(`Extracted source column '${fallbackRefs[0].col}' from SQL expression '${rawStr}'.`)
    } else {
      warnings.push(`Skipped unsupported SQL expression '${rawStr}'.`)
    }
  }

  return {
    factTable,
    factAlias,
    joins,
    measures,
    degenerateCols,
    colLineage,
    warnings,
  }
}

/**
 * Parse a SQL `SELECT ...` analytical query (supporting `WITH` CTEs, derived
 * subqueries, `JOIN ... ON (... AND ...)`, `CASE`, arithmetic/ratio measures,
 * and `DATE_TRUNC`/`EXTRACT` time functions) into a `WizardCubeDraft`.
 */
export function parseSqlSelectToDraft(
  sql: string,
  defaults: { datasource?: string; name?: string } = {},
): SqlImportResult {
  const allTokens = tokenizeSql(sql)
  // Drop trailing semicolons
  while (allTokens.length > 0 && allTokens[allTokens.length - 1].value === ';') {
    allTokens.pop()
  }
  if (allTokens.length === 0) {
    throw new Error('Expected a SQL SELECT statement containing SELECT ... FROM <table>')
  }

  const warnings: string[] = []
  const ctes = new Map<string, ParsedSqlSelectModel>()
  let mainTokens = allTokens

  // Handle leading `WITH [RECURSIVE] name [(cols)] AS (...), ...`
  if (allTokens[0]?.type === 'word' && allTokens[0].upper === 'WITH') {
    let idx = 1
    if (allTokens[idx]?.type === 'word' && allTokens[idx].upper === 'RECURSIVE') idx += 1

    while (idx < allTokens.length) {
      const cteNameTok = allTokens[idx]
      if (!cteNameTok || (cteNameTok.type !== 'word' && cteNameTok.type !== 'quoted')) break
      const cteName = cteNameTok.value
      idx += 1

      // Optional CTE column alias list: `cte_name(c1, c2)`
      if (allTokens[idx]?.value === '(') {
        idx = findMatchingParen(allTokens, idx) + 1
      }

      if (allTokens[idx]?.type !== 'word' || allTokens[idx].upper !== 'AS') {
        throw new Error(`Expected AS after CTE name '${cteName}'`)
      }
      idx += 1
      if (allTokens[idx]?.value !== '(') {
        throw new Error(`Expected parenthesized SELECT body for CTE '${cteName}'`)
      }
      const closeBodyIdx = findMatchingParen(allTokens, idx)
      const bodyTokens = allTokens.slice(idx + 1, closeBodyIdx)
      const cteWarnings: string[] = []
      const parsedCte = parseSqlSelectBlock(bodyTokens, ctes, cteWarnings, `cte_${cteName.toLowerCase()}`)
      ctes.set(cteName.toLowerCase(), parsedCte)
      idx = closeBodyIdx + 1

      if (allTokens[idx]?.value === ',') {
        idx += 1
        continue
      }
      mainTokens = allTokens.slice(idx)
      break
    }
  }

  const parsed = parseSqlSelectBlock(mainTokens, ctes, warnings, 'sql')

  const dimensions: WizardDimensionDraft[] = []
  const usedDimNames = new Set<string>()
  const uniqueDimName = (raw: string): string => {
    let candidate = raw
    let suffix = 2
    while (usedDimNames.has(candidate.toLowerCase())) {
      candidate = `${raw} ${suffix}`
      suffix += 1
    }
    usedDimNames.add(candidate.toLowerCase())
    return candidate
  }

  let dimIdx = 0
  for (const j of parsed.joins) {
    dimIdx += 1
    const baseName = humanizeIdentifier(j.table)
    const dimName = uniqueDimName(baseName)
    const levels: WizardLevelDraft[] =
      j.cols.length > 0
        ? j.cols.map((c, li) => ({
            id: `sql_lvl_${dimIdx}_${li}`,
            name: humanizeIdentifier(c.alias || c.col),
            column: c.col,
            timePart: c.timePart || inferTimePart(c.col, ''),
          }))
        : [
            {
              id: `sql_lvl_${dimIdx}_0`,
              name: humanizeIdentifier(j.dimCol),
              column: j.dimCol,
              timePart: '',
            },
          ]
    const isCalendar = levels.some((l) => Boolean(l.timePart)) || /(?:date|time|calendar)/i.test(dimName)
    dimensions.push({
      id: `sql_dim_${dimIdx}`,
      name: dimName,
      table: j.table,
      degenerate: false,
      factColumn: j.factCol,
      dimColumn: j.dimCol,
      relationship: 'many_to_one',
      hierarchyName: dimName,
      levels,
      isCalendar,
    })
  }

  if (parsed.degenerateCols.length > 0) {
    const timeCols = parsed.degenerateCols.filter(
      (c) => Boolean(c.timePart) || inferTimePart(c.col, '') !== '',
    )
    const attrCols = parsed.degenerateCols.filter(
      (c) => !c.timePart && inferTimePart(c.col, '') === '',
    )
    if (attrCols.length > 0) {
      const attrName = uniqueDimName(
        attrCols.length === 1 ? humanizeIdentifier(attrCols[0].alias || attrCols[0].col) : 'Attributes',
      )
      dimensions.push({
        id: 'sql_deg_attrs',
        name: attrName,
        table: '',
        degenerate: true,
        factColumn: '',
        dimColumn: '',
        relationship: 'many_to_one',
        hierarchyName: attrName,
        levels: attrCols.map((c, li) => ({
          id: `sql_dlvl_${li}`,
          name: humanizeIdentifier(c.alias || c.col),
          column: c.col,
          timePart: '',
        })),
      })
    }
    if (timeCols.length > 0) {
      const timeName = uniqueDimName('Time')
      dimensions.push({
        id: 'sql_deg_time',
        name: timeName,
        table: '',
        degenerate: true,
        factColumn: '',
        dimColumn: '',
        relationship: 'many_to_one',
        hierarchyName: 'Calendar',
        isCalendar: true,
        levels: timeCols.map((c, li) => ({
          id: `sql_tlvl_${li}`,
          name: humanizeIdentifier(c.alias || c.col),
          column: c.col,
          timePart: c.timePart || inferTimePart(c.col, ''),
        })),
      })
    }
  }

  const cubeName = defaults.name?.trim() || suggestCubeName(parsed.factTable)
  const draft: WizardCubeDraft = {
    name: cubeName,
    description: `Generated from SQL SELECT over ${parsed.factTable}`,
    datasource: defaults.datasource?.trim() || 'default',
    factTable: parsed.factTable,
    grain: `one row per ${humanizeIdentifier(parsed.factTable).toLowerCase()} record`,
    defaultMeasure: parsed.measures[0]?.name ?? '',
    filePath: suggestSchemaFilePath(cubeName),
    measures: parsed.measures,
    dimensions,
  }

  if (parsed.measures.length === 0) {
    warnings.push('No aggregate measures found in SELECT; add at least one measure in Step 2.')
  }

  return { draft, warnings: Array.from(new Set(warnings)) }
}
