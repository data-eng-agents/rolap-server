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

function splitTopLevelCommas(raw: string): string[] {
  const parts: string[] = []
  let current = ''
  let depth = 0
  let quote: "'" | '"' | null = null
  for (let i = 0; i < raw.length; i += 1) {
    const ch = raw[i]
    if (quote) {
      current += ch
      if (ch === quote && raw[i - 1] !== '\\') quote = null
      continue
    }
    if (ch === "'" || ch === '"') {
      quote = ch
      current += ch
      continue
    }
    if (ch === '(') depth += 1
    else if (ch === ')' && depth > 0) depth -= 1
    if (ch === ',' && depth === 0) {
      if (current.trim()) parts.push(current.trim())
      current = ''
    } else {
      current += ch
    }
  }
  if (current.trim()) parts.push(current.trim())
  return parts
}

function unquoteSqlIdent(raw: string): string {
  return raw.trim().replace(/^[`"\[]|[`"\]]$/g, '')
}

function stripSqlComments(sql: string): string {
  return sql
    .replace(/\/\*[\s\S]*?\*\//g, ' ')
    .replace(/--[^\n\r]*/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
}

/**
 * Parse a SQL `SELECT ... FROM fact [JOIN dim ON f.k = d.k ...]` analytical
 * query into a `WizardCubeDraft` for immediate editing and deployment.
 */
export function parseSqlSelectToDraft(
  sql: string,
  defaults: { datasource?: string; name?: string } = {},
): SqlImportResult {
  const normalized = stripSqlComments(sql).replace(/;+\s*$/, '')
  const selectMatch = /^SELECT\s+(?:DISTINCT\s+)?(.+?)\s+FROM\s+(.+)$/i.exec(normalized)
  if (!selectMatch) {
    throw new Error('Expected a SQL SELECT statement containing SELECT ... FROM <table>')
  }

  const selectClause = selectMatch[1].trim()
  const fromAndTail = selectMatch[2].trim()
  const warnings: string[] = []

  const tailClauseRe = /\b(WHERE|GROUP\s+BY|HAVING|ORDER\s+BY|LIMIT)\b/i
  const tailMatch = tailClauseRe.exec(fromAndTail)
  const fromAndJoins = tailMatch ? fromAndTail.slice(0, tailMatch.index).trim() : fromAndTail
  if (tailMatch && /\bWHERE\b/i.test(fromAndTail.slice(tailMatch.index))) {
    warnings.push('WHERE predicates in SQL are not imported automatically; add role security predicates in Schema Studio if needed.')
  }

  // Split FROM table and JOIN clauses
  const joinKeywordRe = /\b(?:(?:INNER|LEFT|RIGHT|FULL(?:\s+OUTER)?|CROSS)\s+)?JOIN\b/gi
  const joinSplits: Array<{ index: number; len: number }> = []
  let jm: RegExpExecArray | null
  while ((jm = joinKeywordRe.exec(fromAndJoins)) !== null) {
    joinSplits.push({ index: jm.index, len: jm[0].length })
  }

  const factSpec = (joinSplits.length > 0 ? fromAndJoins.slice(0, joinSplits[0].index) : fromAndJoins).trim()
  const factMatch = /^([^\s]+)(?:\s+(?:AS\s+)?([^\s]+))?$/i.exec(factSpec)
  if (!factMatch) {
    throw new Error(`Could not parse FROM table specification '${factSpec}'`)
  }
  const factTable = unquoteSqlIdent(factMatch[1])
  const factAlias = unquoteSqlIdent(factMatch[2] || factTable.split('.').pop() || factTable).toLowerCase()

  const aliasToTable = new Map<string, { table: string; alias: string; factCol: string; dimCol: string; cols: Array<{ col: string; alias?: string }> }>()
  const tableKeyToAlias = new Map<string, string>()

  for (let i = 0; i < joinSplits.length; i += 1) {
    const start = joinSplits[i].index + joinSplits[i].len
    const end = i + 1 < joinSplits.length ? joinSplits[i + 1].index : fromAndJoins.length
    const clause = fromAndJoins.slice(start, end).trim()
    const onMatch = /^([^\s]+)(?:\s+(?:AS\s+)?([^\s]+))?\s+ON\s+([^\s=]+)\s*=\s*([^\s=]+)$/i.exec(clause)
    if (!onMatch) {
      warnings.push(`Skipped complex JOIN clause '${clause}'; verify join keys manually.`)
      continue
    }
    const dimTable = unquoteSqlIdent(onMatch[1])
    const dimAlias = unquoteSqlIdent(onMatch[2] || dimTable.split('.').pop() || dimTable).toLowerCase()
    const lhs = onMatch[3].split('.').map(unquoteSqlIdent)
    const rhs = onMatch[4].split('.').map(unquoteSqlIdent)

    let factCol = lhs[lhs.length - 1] || 'id'
    let dimCol = rhs[rhs.length - 1] || 'id'
    if (lhs.length === 2 && lhs[0].toLowerCase() === dimAlias) {
      dimCol = lhs[1]
      factCol = rhs[rhs.length - 1] || dimCol
    } else if (rhs.length === 2 && rhs[0].toLowerCase() === factAlias) {
      factCol = rhs[1]
      dimCol = lhs[lhs.length - 1] || factCol
    }

    aliasToTable.set(dimAlias, {
      table: dimTable,
      alias: dimAlias,
      factCol,
      dimCol,
      cols: [],
    })
    tableKeyToAlias.set(dimTable.toLowerCase(), dimAlias)
  }

  const measures: WizardMeasureDraft[] = []
  const degenerateCols: Array<{ col: string; alias?: string }> = []
  const projections = splitTopLevelCommas(selectClause)

  for (let i = 0; i < projections.length; i += 1) {
    const exprRaw = projections[i].trim()
    if (exprRaw === '*') {
      warnings.push('Wildcard `*` was skipped; add concrete measures/levels from the table inspector.')
      continue
    }

    let exprBody = exprRaw
    let outputAlias: string | undefined
    const asMatch = /^(.+?)\s+AS\s+([`"\[]?[\w\s.\-]+[`"\]]?)$/i.exec(exprRaw)
    if (asMatch) {
      exprBody = asMatch[1].trim()
      outputAlias = unquoteSqlIdent(asMatch[2])
    } else {
      const trailingAlias = /^(.+\))\s+([a-zA-Z_][\w]*)$/.exec(exprRaw)
      if (trailingAlias) {
        exprBody = trailingAlias[1].trim()
        outputAlias = unquoteSqlIdent(trailingAlias[2])
      }
    }

    const aggMatch = /^(SUM|COUNT|AVG|MIN|MAX)\s*\(\s*(DISTINCT\s+)?(.+?)\s*\)$/i.exec(exprBody)
    if (aggMatch) {
      const fn = aggMatch[1].toUpperCase()
      const isDistinct = Boolean(aggMatch[2])
      const argRaw = aggMatch[3].trim()
      const argColRaw = argRaw === '*' ? 'id' : unquoteSqlIdent(argRaw.split('.').pop() || argRaw)
      const aggregation: MeasureAggregation =
        fn === 'SUM'
          ? 'sum'
          : fn === 'AVG'
            ? 'avg'
            : fn === 'MIN'
              ? 'min'
              : fn === 'MAX'
                ? 'max'
                : isDistinct
                  ? 'count_distinct'
                  : 'count'
      const label = outputAlias ? humanizeIdentifier(outputAlias) : humanizeIdentifier(argColRaw === 'id' ? 'Row Count' : argColRaw)
      measures.push({
        id: `sql_m_${i}`,
        name: label,
        column: argColRaw,
        aggregation,
        formatString: aggregation === 'count' || aggregation === 'count_distinct' ? '#,###' : '#,###.00',
        calculated: false,
        expression: '',
      })
      continue
    }

    // Non-aggregate projection -> level on matched joined dimension or degenerate fact dimension
    const qualMatch = /^([`"\[]?[\w.]+[`"\]]?)\.([`"\[]?[\w]+[`"\]]?)$/.exec(exprBody)
    if (qualMatch) {
      const tblPrefix = unquoteSqlIdent(qualMatch[1]).toLowerCase()
      const colName = unquoteSqlIdent(qualMatch[2])
      const joined = aliasToTable.get(tblPrefix) ?? (tableKeyToAlias.has(tblPrefix) ? aliasToTable.get(tableKeyToAlias.get(tblPrefix)!) : undefined)
      if (joined) {
        joined.cols.push({ col: colName, alias: outputAlias })
      } else {
        degenerateCols.push({ col: colName, alias: outputAlias })
      }
    } else {
      const colName = unquoteSqlIdent(exprBody.split('.').pop() || exprBody)
      if (/^[a-zA-Z_][\w]*$/.test(colName)) {
        degenerateCols.push({ col: colName, alias: outputAlias })
      } else {
        warnings.push(`Skipped unsupported SQL expression '${exprRaw}'.`)
      }
    }
  }

  const dimensions: WizardDimensionDraft[] = []
  let dimIdx = 0
  for (const [, j] of aliasToTable) {
    dimIdx += 1
    const dimName = humanizeIdentifier(j.table)
    const levels: WizardLevelDraft[] =
      j.cols.length > 0
        ? j.cols.map((c, li) => ({
            id: `sql_lvl_${dimIdx}_${li}`,
            name: humanizeIdentifier(c.alias || c.col),
            column: c.col,
            timePart: inferTimePart(c.col, ''),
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

  if (degenerateCols.length > 0) {
    const timeCols = degenerateCols.filter((c) => inferTimePart(c.col, '') !== '')
    const attrCols = degenerateCols.filter((c) => inferTimePart(c.col, '') === '')
    if (attrCols.length > 0) {
      dimensions.push({
        id: 'sql_deg_attrs',
        name: attrCols.length === 1 ? humanizeIdentifier(attrCols[0].alias || attrCols[0].col) : 'Attributes',
        table: '',
        degenerate: true,
        factColumn: '',
        dimColumn: '',
        relationship: 'many_to_one',
        hierarchyName: 'Attributes',
        levels: attrCols.map((c, li) => ({
          id: `sql_dlvl_${li}`,
          name: humanizeIdentifier(c.alias || c.col),
          column: c.col,
          timePart: '',
        })),
      })
    }
    if (timeCols.length > 0) {
      dimensions.push({
        id: 'sql_deg_time',
        name: 'Time',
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
          timePart: inferTimePart(c.col, ''),
        })),
      })
    }
  }

  const cubeName = defaults.name?.trim() || suggestCubeName(factTable)
  const draft: WizardCubeDraft = {
    name: cubeName,
    description: `Generated from SQL SELECT over ${factTable}`,
    datasource: defaults.datasource?.trim() || 'default',
    factTable,
    grain: `one row per ${humanizeIdentifier(factTable).toLowerCase()} record`,
    defaultMeasure: measures[0]?.name ?? '',
    filePath: suggestSchemaFilePath(cubeName),
    measures,
    dimensions,
  }

  if (measures.length === 0) {
    warnings.push('No aggregate measures found in SELECT; add at least one measure in Step 2.')
  }

  return { draft, warnings }
}
