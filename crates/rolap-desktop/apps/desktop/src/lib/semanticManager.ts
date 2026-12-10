import type {
  CubeAggregateTableMeta,
  CubeDimensionMeta,
  CubeHierarchyMeta,
  CubeLevelMeta,
  CubeMeasureMeta,
  CubeMeta,
} from './mdxLanguage.ts'

export interface SemanticMeasureInput {
  name: string
  column?: string | null
  aggregation?: string | null
  calculated?: boolean
  expression?: string | null
  format_string?: string | null
  folder?: string | null
  hidden?: boolean
  offset?: string | null
  offset_key?: string | null
  semi_additive?: string | null
}

export interface SemanticLevelInput {
  name: string
  column: string
  time_part?: string | null
}

export interface SemanticDimensionInput {
  name: string
  table?: string | null
  degenerate?: boolean
  parent_dimension?: string | null
  fact_column?: string | null
  dim_column?: string | null
  relationship?: 'many_to_one' | 'one_to_one' | string | null
  is_calendar?: boolean
  hierarchy_name?: string | null
  levels?: SemanticLevelInput[]
  bridge?: {
    bridge_table: string
    bridge_fact_column: string
    bridge_dim_column: string
    dim_column: string
    weight_column?: string | null
  } | null
}

export interface SemanticCubeInput {
  name: string
  description?: string | null
  datasource?: string | null
  fact_table?: string | null
  grain?: string | null
  default_measure?: string | null
  final_required?: boolean
}

export interface SemanticLineTarget {
  kind: 'cube' | 'measure' | 'dimension' | 'level'
  name: string
  cubeName?: string
  parentDimension?: string
}

function unquoteYaml(raw: string): string {
  const withoutComment = stripInlineComment(raw).trim()
  if (
    (withoutComment.startsWith('"') && withoutComment.endsWith('"')) ||
    (withoutComment.startsWith("'") && withoutComment.endsWith("'"))
  ) {
    const inner = withoutComment.slice(1, -1)
    return withoutComment.startsWith('"')
      ? inner.replace(/\\"/g, '"').replace(/\\\\/g, '\\')
      : inner.replace(/''/g, "'")
  }
  return withoutComment
}

function stripInlineComment(raw: string): string {
  let quote: '"' | "'" | null = null
  for (let i = 0; i < raw.length; i++) {
    const ch = raw[i]
    if (quote) {
      if (quote === '"' && ch === '\\') {
        i += 1
        continue
      }
      if (ch === quote) quote = null
      continue
    }
    if (ch === '"' || ch === "'") {
      quote = ch
      continue
    }
    if (ch === '#' && (i === 0 || /\s/.test(raw[i - 1]))) {
      return raw.slice(0, i)
    }
  }
  return raw
}

function formatYamlScalar(value: string): string {
  const trimmed = value.trim()
  if (
    trimmed === '' ||
    /[:#\[\]{}&*!|>'",@`?]|^\s|\s$/.test(trimmed) ||
    /^(?:true|false|null|yes|no|\d+(\.\d+)?)$/i.test(trimmed)
  ) {
    return `"${trimmed.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"`
  }
  return trimmed
}

function indentOf(line: string): number {
  let count = 0
  while (count < line.length && line[count] === ' ') count += 1
  return count
}

interface KeySpan {
  key: string
  startLine: number
  endLine: number // exclusive
  indent: number
  inlineValue: string
}

/** Locate child sections inside a `cube:` YAML document cleanly. */
function findCubeLayout(lines: string[]): {
  cubeHeaderLine: number
  cubeBodyIndent: number
  cubeEndLine: number
  sections: KeySpan[]
} | null {
  let cubeHeaderLine = -1
  let cubeIndent = 0

  for (let i = 0; i < lines.length; i++) {
    const trimmed = lines[i].trim()
    if (!trimmed || trimmed.startsWith('#')) continue
    if (/^cube\s*:/.test(trimmed)) {
      cubeHeaderLine = i
      cubeIndent = indentOf(lines[i])
      break
    }
  }
  if (cubeHeaderLine === -1) return null

  let cubeEndLine = lines.length
  let cubeBodyIndent = -1
  for (let i = cubeHeaderLine + 1; i < lines.length; i++) {
    const trimmed = lines[i].trim()
    if (!trimmed || trimmed.startsWith('#')) continue
    const ind = indentOf(lines[i])
    if (ind <= cubeIndent) {
      cubeEndLine = i
      break
    }
    if (cubeBodyIndent === -1) cubeBodyIndent = ind
  }
  if (cubeBodyIndent === -1) cubeBodyIndent = cubeIndent + 2

  const sections: KeySpan[] = []
  for (let i = cubeHeaderLine + 1; i < cubeEndLine; i++) {
    const raw = lines[i]
    const trimmed = raw.trim()
    if (!trimmed || trimmed.startsWith('#')) continue
    if (indentOf(raw) !== cubeBodyIndent) continue
    const kv = /^([a-zA-Z0-9_]+)\s*:(.*)$/.exec(trimmed)
    if (!kv) continue
    if (sections.length > 0) {
      sections[sections.length - 1].endLine = i
    }
    sections.push({
      key: kv[1],
      startLine: i,
      endLine: cubeEndLine,
      indent: cubeBodyIndent,
      inlineValue: kv[2].trim(),
    })
  }

  return { cubeHeaderLine, cubeBodyIndent, cubeEndLine, sections }
}

/**
 * Lightweight client-side YAML parser producing `CubeMeta[]` for live schema preview
 * and Semantic Layer Tree synchronization while editing unsaved YAML in Schema Studio.
 */
export function parseCubeYamlToMeta(yamlText: string, sourceFile?: string): CubeMeta[] {
  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const layout = findCubeLayout(lines)
  if (!layout) return []

  const getScalar = (key: string): string | undefined => {
    const span = layout.sections.find((s) => s.key === key)
    if (!span || !span.inlineValue) return undefined
    const v = unquoteYaml(span.inlineValue)
    return v === '' || v === 'null' ? undefined : v
  }

  const cubeName = getScalar('name')
  if (!cubeName) return []

  const measures: CubeMeasureMeta[] = []
  const measuresSpan = layout.sections.find((s) => s.key === 'measures')
  if (measuresSpan && measuresSpan.inlineValue !== '[]') {
    let cur: CubeMeasureMeta | null = null
    let itemIndent = -1
    let inExcludeList = false
    for (let i = measuresSpan.startLine + 1; i < measuresSpan.endLine; i++) {
      const raw = lines[i]
      const trimmed = stripInlineComment(raw).trim()
      if (!trimmed) continue
      const ind = indentOf(raw)
      if (trimmed.startsWith('- ')) {
        if (itemIndent === -1 || ind <= itemIndent) {
          itemIndent = ind
          inExcludeList = false
          if (cur) measures.push(cur)
          cur = { name: '' }
          const rest = trimmed.slice(2).trim()
          const kv = /^([a-zA-Z0-9_]+)\s*:(.*)$/.exec(rest)
          if (kv) assignMeasureProp(cur, kv[1], kv[2])
          continue
        }
      }
      if (!cur) continue
      if (inExcludeList && trimmed.startsWith('- ')) {
        cur.exclude_dimensions = [...(cur.exclude_dimensions ?? []), unquoteYaml(trimmed.slice(2))]
        continue
      }
      const kv = /^([a-zA-Z0-9_]+)\s*:(.*)$/.exec(trimmed)
      if (!kv) continue
      inExcludeList = kv[1] === 'exclude_dimensions'
      assignMeasureProp(cur, kv[1], kv[2])
    }
    if (cur && cur.name) measures.push(cur)
    else if (cur && cur.name === '' && measures.length === 0) {
      // Skip nameless draft blocks
    }
  }

  const dimensions: CubeDimensionMeta[] = []
  const dimsSpan = layout.sections.find((s) => s.key === 'dimensions')
  if (dimsSpan && dimsSpan.inlineValue !== '[]') {
    let curDim: CubeDimensionMeta | null = null
    let dimIndent = -1
    let curHier: CubeHierarchyMeta | null = null
    let hierIndent = -1
    let curLevel: CubeLevelMeta | null = null
    let levelIndent = -1
    let context: 'root' | 'join' | 'bridge' | 'hierarchies' | 'levels' = 'root'

    const flushLevel = () => {
      if (curLevel && curLevel.name && curHier) {
        curHier.levels.push(curLevel)
      }
      curLevel = null
    }
    const flushHier = () => {
      flushLevel()
      if (curHier && curHier.name && curDim) {
        curDim.hierarchies.push(curHier)
      }
      curHier = null
    }
    const flushDim = () => {
      flushHier()
      if (curDim && curDim.name) {
        dimensions.push(curDim)
      }
      curDim = null
    }

    for (let i = dimsSpan.startLine + 1; i < dimsSpan.endLine; i++) {
      const raw = lines[i]
      const trimmed = stripInlineComment(raw).trim()
      if (!trimmed) continue
      const ind = indentOf(raw)

      if (trimmed.startsWith('- ') && (dimIndent === -1 || ind <= dimIndent)) {
        flushDim()
        dimIndent = ind
        context = 'root'
        hierIndent = -1
        levelIndent = -1
        curDim = { name: '', hierarchies: [] }
        const kv = /^([a-zA-Z0-9_]+)\s*:(.*)$/.exec(trimmed.slice(2).trim())
        if (kv) assignDimProp(curDim, kv[1], kv[2])
        continue
      }

      if (!curDim) continue

      if (trimmed.startsWith('- ') && context === 'levels' && (levelIndent === -1 || ind <= levelIndent)) {
        flushLevel()
        levelIndent = ind
        curLevel = { name: '' }
        const kv = /^([a-zA-Z0-9_]+)\s*:(.*)$/.exec(trimmed.slice(2).trim())
        if (kv) assignLevelProp(curLevel, kv[1], kv[2])
        continue
      }

      if (trimmed.startsWith('- ') && (context === 'hierarchies' || context === 'levels')) {
        if (hierIndent === -1 || ind <= hierIndent) {
          flushHier()
          hierIndent = ind
          context = 'hierarchies'
          levelIndent = -1
          curHier = { name: '', levels: [] }
          const kv = /^([a-zA-Z0-9_]+)\s*:(.*)$/.exec(trimmed.slice(2).trim())
          if (kv) assignHierProp(curHier, kv[1], kv[2])
          continue
        }
      }

      const kv = /^([a-zA-Z0-9_]+)\s*:(.*)$/.exec(trimmed)
      if (!kv) continue
      const [, key, rawVal] = kv
      const val = unquoteYaml(rawVal)

      if (key === 'join' && ind <= dimIndent + 4) {
        context = 'join'
        curDim.join = curDim.join ?? {}
        continue
      }
      if (key === 'bridge' && ind <= dimIndent + 4) {
        context = 'bridge'
        curDim.bridge = curDim.bridge ?? {
          bridge_table: '',
          bridge_fact_column: '',
          bridge_dim_column: '',
          dim_column: '',
        }
        continue
      }
      if (key === 'hierarchies' && ind <= dimIndent + 4) {
        context = 'hierarchies'
        continue
      }
      if (key === 'levels' && (context === 'hierarchies' || context === 'levels')) {
        context = 'levels'
        continue
      }

      if (context === 'levels' && curLevel && ind > levelIndent) {
        assignLevelProp(curLevel, key, rawVal)
      } else if (context === 'join' && curDim.join && ind > dimIndent + 2) {
        if (key === 'fact_column') curDim.join.fact_column = val
        else if (key === 'dim_column') curDim.join.dim_column = val
        else if (key === 'relationship') curDim.join.relationship = val
      } else if (context === 'bridge' && curDim.bridge && ind > dimIndent + 2) {
        if (key === 'bridge_table') curDim.bridge.bridge_table = val
        else if (key === 'bridge_fact_column') curDim.bridge.bridge_fact_column = val
        else if (key === 'bridge_dim_column') curDim.bridge.bridge_dim_column = val
        else if (key === 'dim_column') curDim.bridge.dim_column = val
        else if (key === 'weight_column') curDim.bridge.weight_column = val || null
      } else if (ind <= dimIndent + 4) {
        context = 'root'
        assignDimProp(curDim, key, rawVal)
      }
    }
    flushDim()
  }

  const aggregateTables: CubeAggregateTableMeta[] = []
  const aggSpan = layout.sections.find((s) => s.key === 'aggregate_tables')
  if (aggSpan && aggSpan.inlineValue !== '[]') {
    let curAgg: CubeAggregateTableMeta | null = null
    let itemIndent = -1
    let subCtx: 'none' | 'grain_dimensions' | 'measures' | 'measure_columns' = 'none'
    let mapIndent = -1
    for (let i = aggSpan.startLine + 1; i < aggSpan.endLine; i++) {
      const raw = lines[i]
      const trimmed = stripInlineComment(raw).trim()
      if (!trimmed) continue
      const ind = indentOf(raw)
      if (trimmed.startsWith('- ') && (itemIndent === -1 || ind <= itemIndent)) {
        itemIndent = ind
        subCtx = 'none'
        if (curAgg && curAgg.table) aggregateTables.push(curAgg)
        curAgg = { table: '', grain_dimensions: [], measures: [] }
        const kv = /^([a-zA-Z0-9_]+)\s*:(.*)$/.exec(trimmed.slice(2).trim())
        if (kv && kv[1] === 'table') curAgg.table = unquoteYaml(kv[2])
        continue
      }
      if (!curAgg) continue
      if (trimmed.startsWith('- ')) {
        const item = unquoteYaml(trimmed.slice(2))
        if (subCtx === 'grain_dimensions' && item) curAgg.grain_dimensions.push(item)
        else if (subCtx === 'measures' && item) curAgg.measures.push(item)
        continue
      }
      const kv = /^([a-zA-Z0-9_]+)\s*:(.*)$/.exec(trimmed)
      if (!kv) continue
      const [, key, rawVal] = kv
      if (subCtx === 'measure_columns' && ind > mapIndent) {
        curAgg.measure_columns = curAgg.measure_columns ?? {}
        curAgg.measure_columns[key] = unquoteYaml(rawVal)
        continue
      }
      if (key === 'table') {
        subCtx = 'none'
        curAgg.table = unquoteYaml(rawVal)
      } else if (key === 'grain_dimensions') {
        subCtx = 'grain_dimensions'
        if (rawVal.trim().startsWith('[') && rawVal.trim().endsWith(']')) {
          curAgg.grain_dimensions = rawVal
            .trim()
            .slice(1, -1)
            .split(',')
            .map(unquoteYaml)
            .filter(Boolean)
        }
      } else if (key === 'measures') {
        subCtx = 'measures'
        if (rawVal.trim().startsWith('[') && rawVal.trim().endsWith(']')) {
          curAgg.measures = rawVal
            .trim()
            .slice(1, -1)
            .split(',')
            .map(unquoteYaml)
            .filter(Boolean)
        }
      } else if (key === 'measure_columns') {
        subCtx = 'measure_columns'
        mapIndent = ind
        curAgg.measure_columns = curAgg.measure_columns ?? {}
      }
    }
    if (curAgg && curAgg.table) aggregateTables.push(curAgg)
  }

  return [
    {
      name: cubeName,
      description: getScalar('description') ?? null,
      datasource: getScalar('datasource') ?? null,
      fact_table: getScalar('fact_table') ?? null,
      grain: getScalar('grain') ?? null,
      final_required: getScalar('final_required')?.toLowerCase() === 'true',
      aggregate_tables: aggregateTables,
      source_file: sourceFile ?? null,
      measures,
      dimensions,
    },
  ]
}

function assignMeasureProp(m: CubeMeasureMeta, key: string, rawVal: string) {
  const val = unquoteYaml(rawVal)
  switch (key) {
    case 'name':
      m.name = val
      break
    case 'column':
      m.column = val || null
      break
    case 'aggregation':
      m.aggregation = val || null
      break
    case 'calculated':
      if (val.toLowerCase() === 'true' && !m.aggregation) m.aggregation = 'calculated'
      break
    case 'expression':
      m.expression = val || null
      if (!m.aggregation) m.aggregation = 'calculated'
      break
    case 'format_string':
      m.format_string = val || null
      break
    case 'folder':
      m.folder = val || null
      break
    case 'hidden':
      m.hidden = val.toLowerCase() === 'true'
      break
    case 'offset':
      m.offset = val || null
      break
    case 'offset_key':
      m.offset_key = val || null
      break
    case 'semi_additive':
      m.semi_additive = val || null
      break
  }
}

function assignDimProp(d: CubeDimensionMeta, key: string, rawVal: string) {
  const val = unquoteYaml(rawVal)
  switch (key) {
    case 'name':
      d.name = val
      break
    case 'table':
      d.table = val === 'null' || val === '' ? null : val
      break
    case 'ref':
      d.ref = val || null
      break
    case 'parent_dimension':
      d.parent_dimension = val || null
      break
    case 'is_calendar':
      d.is_calendar = val.toLowerCase() === 'true'
      break
    case 'py_day_column':
      d.py_day_column = val || null
      break
  }
}

function assignHierProp(h: CubeHierarchyMeta, key: string, rawVal: string) {
  if (key === 'name') h.name = unquoteYaml(rawVal)
}

function assignLevelProp(l: CubeLevelMeta, key: string, rawVal: string) {
  const val = unquoteYaml(rawVal)
  if (key === 'name') l.name = val
  else if (key === 'column') l.column = val || null
  else if (key === 'time_part') l.time_part = val || null
}

function serializeMeasuresSection(
  measures: CubeMeasureMeta[],
  bodyIndent: number,
): string[] {
  const pad = ' '.repeat(bodyIndent)
  const itemPad = ' '.repeat(bodyIndent + 2)
  const propPad = ' '.repeat(bodyIndent + 4)

  if (measures.length === 0) {
    return [`${pad}measures: []`]
  }

  const out: string[] = [`${pad}measures:`]
  for (const m of measures) {
    out.push(`${itemPad}- name: ${formatYamlScalar(m.name)}`)
    const isCalc = m.aggregation === 'calculated' || Boolean(m.expression && !m.column)
    if (isCalc) {
      out.push(`${propPad}calculated: true`)
      if (m.expression) out.push(`${propPad}expression: ${formatYamlScalar(m.expression)}`)
    } else {
      if (m.column) out.push(`${propPad}column: ${formatYamlScalar(m.column)}`)
      out.push(`${propPad}aggregation: ${m.aggregation || 'sum'}`)
    }
    if (m.format_string) out.push(`${propPad}format_string: ${formatYamlScalar(m.format_string)}`)
    if (m.folder) out.push(`${propPad}folder: ${formatYamlScalar(m.folder)}`)
    if (m.hidden) out.push(`${propPad}hidden: true`)
    if (m.offset) out.push(`${propPad}offset: ${formatYamlScalar(m.offset)}`)
    if (m.offset_key) out.push(`${propPad}offset_key: ${formatYamlScalar(m.offset_key)}`)
    if (m.semi_additive) out.push(`${propPad}semi_additive: ${formatYamlScalar(m.semi_additive)}`)
    if (m.exclude_dimensions && m.exclude_dimensions.length > 0) {
      out.push(`${propPad}exclude_dimensions:`)
      for (const dim of m.exclude_dimensions) {
        out.push(`${propPad}  - ${formatYamlScalar(dim)}`)
      }
    }
  }
  return out
}

function serializeDimensionsSection(
  dimensions: CubeDimensionMeta[],
  bodyIndent: number,
): string[] {
  const pad = ' '.repeat(bodyIndent)
  const itemPad = ' '.repeat(bodyIndent + 2)
  const propPad = ' '.repeat(bodyIndent + 4)
  const subPad = ' '.repeat(bodyIndent + 6)
  const hierPad = ' '.repeat(bodyIndent + 6)
  const hierPropPad = ' '.repeat(bodyIndent + 8)
  const lvlPad = ' '.repeat(bodyIndent + 10)
  const lvlPropPad = ' '.repeat(bodyIndent + 12)

  if (dimensions.length === 0) {
    return [`${pad}dimensions: []`]
  }

  const out: string[] = [`${pad}dimensions:`]
  for (const d of dimensions) {
    out.push(`${itemPad}- name: ${formatYamlScalar(d.name)}`)
    if (d.table) {
      out.push(`${propPad}table: ${formatYamlScalar(d.table)}`)
    }
    if (d.ref) {
      out.push(`${propPad}ref: ${formatYamlScalar(d.ref)}`)
    }
    if (d.parent_dimension) {
      out.push(`${propPad}parent_dimension: ${formatYamlScalar(d.parent_dimension)}`)
    }
    if (d.is_calendar) {
      out.push(`${propPad}is_calendar: true`)
    }
    if (d.py_day_column) {
      out.push(`${propPad}py_day_column: ${formatYamlScalar(d.py_day_column)}`)
    }
    if (d.join && (d.join.fact_column || d.join.dim_column)) {
      out.push(`${propPad}join:`)
      if (d.join.fact_column) out.push(`${subPad}fact_column: ${formatYamlScalar(d.join.fact_column)}`)
      if (d.join.dim_column) out.push(`${subPad}dim_column: ${formatYamlScalar(d.join.dim_column)}`)
      out.push(`${subPad}relationship: ${d.join.relationship || 'many_to_one'}`)
    }
    if (d.bridge && d.bridge.bridge_table) {
      out.push(`${propPad}bridge:`)
      out.push(`${subPad}bridge_table: ${formatYamlScalar(d.bridge.bridge_table)}`)
      out.push(`${subPad}bridge_fact_column: ${formatYamlScalar(d.bridge.bridge_fact_column)}`)
      out.push(`${subPad}bridge_dim_column: ${formatYamlScalar(d.bridge.bridge_dim_column)}`)
      out.push(`${subPad}dim_column: ${formatYamlScalar(d.bridge.dim_column)}`)
      if (d.bridge.weight_column) {
        out.push(`${subPad}weight_column: ${formatYamlScalar(d.bridge.weight_column)}`)
      }
    }
    const hierarchies = d.hierarchies ?? []
    if (hierarchies.length > 0) {
      out.push(`${propPad}hierarchies:`)
      for (const h of hierarchies) {
        out.push(`${hierPad}- name: ${formatYamlScalar(h.name)}`)
        if ((h.levels ?? []).length === 0) {
          out.push(`${hierPropPad}levels: []`)
        } else {
          out.push(`${hierPropPad}levels:`)
          for (const l of h.levels) {
            out.push(`${lvlPad}- name: ${formatYamlScalar(l.name)}`)
            if (l.column) out.push(`${lvlPropPad}column: ${formatYamlScalar(l.column)}`)
            if (l.time_part) out.push(`${lvlPropPad}time_part: ${formatYamlScalar(l.time_part)}`)
          }
        }
      }
    }
  }
  return out
}

export function serializeAggregateTablesSection(
  aggTables: CubeAggregateTableMeta[],
  bodyIndent: number,
): string[] {
  const pad = ' '.repeat(bodyIndent)
  const itemPad = ' '.repeat(bodyIndent + 2)
  const propPad = ' '.repeat(bodyIndent + 4)
  const subPad = ' '.repeat(bodyIndent + 6)
  if (aggTables.length === 0) return []
  const out: string[] = [`${pad}aggregate_tables:`]
  for (const agg of aggTables) {
    out.push(`${itemPad}- table: ${formatYamlScalar(agg.table)}`)
    if (agg.grain_dimensions.length > 0) {
      out.push(`${propPad}grain_dimensions:`)
      for (const gd of agg.grain_dimensions) {
        out.push(`${subPad}- ${formatYamlScalar(gd)}`)
      }
    } else {
      out.push(`${propPad}grain_dimensions: []`)
    }
    if (agg.measures.length > 0) {
      out.push(`${propPad}measures:`)
      for (const m of agg.measures) {
        out.push(`${subPad}- ${formatYamlScalar(m)}`)
      }
    } else {
      out.push(`${propPad}measures: []`)
    }
    const entries = Object.entries(agg.measure_columns ?? {})
    if (entries.length > 0) {
      out.push(`${propPad}measure_columns:`)
      for (const [k, v] of entries) {
        out.push(`${subPad}${formatYamlScalar(k)}: ${formatYamlScalar(v)}`)
      }
    }
  }
  return out
}

export function spliceSection(
  yamlText: string,
  sectionKey: 'measures' | 'dimensions' | 'aggregate_tables',
  replacementLines: string[],
): string {
  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const layout = findCubeLayout(lines)
  if (!layout) return yamlText

  const existing = layout.sections.find((s) => s.key === sectionKey)
  if (existing) {
    const next = [
      ...lines.slice(0, existing.startLine),
      ...replacementLines,
      ...lines.slice(existing.endLine),
    ]
    return next.join('\n')
  }

  // Insert before `roles` if present, otherwise at end of `cube:` block
  const rolesSpan = layout.sections.find((s) => s.key === 'roles')
  const insertAt = rolesSpan ? rolesSpan.startLine : layout.cubeEndLine
  const next = [
    ...lines.slice(0, insertAt),
    ...replacementLines,
    ...lines.slice(insertAt),
  ]
  return next.join('\n')
}

export function upsertMeasureInYaml(
  yamlText: string,
  input: SemanticMeasureInput,
  originalName?: string,
): { yaml: string; error?: string } {
  const name = input.name.trim()
  if (!name) return { yaml: yamlText, error: 'Measure name is required' }
  const cubes = parseCubeYamlToMeta(yamlText)
  if (cubes.length === 0) return { yaml: yamlText, error: 'No `cube:` section found in active YAML file' }

  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const layout = findCubeLayout(lines)!
  const list = [...cubes[0].measures]

  const isCalc = input.calculated === true || input.aggregation === 'calculated'
  const nextItem: CubeMeasureMeta = {
    name,
    column: isCalc ? null : input.column?.trim() || null,
    aggregation: isCalc ? 'calculated' : input.aggregation?.trim() || 'sum',
    expression: isCalc ? input.expression?.trim() || null : null,
    format_string: input.format_string?.trim() || null,
    folder: input.folder?.trim() || null,
    hidden: input.hidden === true,
    offset: input.offset?.trim() || null,
    offset_key: input.offset_key?.trim() || null,
    semi_additive: input.semi_additive?.trim() || null,
  }

  const lookupName = (originalName ?? name).trim().toLowerCase()
  const idx = list.findIndex((m) => m.name.toLowerCase() === lookupName)
  if (idx >= 0) {
    // Preserve unedited fields such as exclude_dimensions
    list[idx] = { ...list[idx], ...nextItem }
  } else {
    list.push(nextItem)
  }

  const block = serializeMeasuresSection(list, layout.cubeBodyIndent)
  return { yaml: spliceSection(yamlText, 'measures', block) }
}

export function deleteMeasureFromYaml(
  yamlText: string,
  measureName: string,
): { yaml: string; error?: string } {
  const cubes = parseCubeYamlToMeta(yamlText)
  if (cubes.length === 0) return { yaml: yamlText, error: 'No `cube:` section found' }
  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const layout = findCubeLayout(lines)!

  const nextList = cubes[0].measures.filter(
    (m) => m.name.toLowerCase() !== measureName.trim().toLowerCase(),
  )
  const block = serializeMeasuresSection(nextList, layout.cubeBodyIndent)
  return { yaml: spliceSection(yamlText, 'measures', block) }
}

export function upsertDimensionInYaml(
  yamlText: string,
  input: SemanticDimensionInput,
  originalName?: string,
): { yaml: string; error?: string } {
  const name = input.name.trim()
  if (!name) return { yaml: yamlText, error: 'Dimension name is required' }
  const cubes = parseCubeYamlToMeta(yamlText)
  if (cubes.length === 0) return { yaml: yamlText, error: 'No `cube:` section found' }

  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const layout = findCubeLayout(lines)!
  const list = [...cubes[0].dimensions]
  const lookup = (originalName ?? name).trim().toLowerCase()
  const existingIdx = list.findIndex((d) => d.name.toLowerCase() === lookup)
  const existing = existingIdx >= 0 ? list[existingIdx] : undefined

  const degenerate = input.degenerate === true || (!input.table?.trim() && !input.fact_column?.trim())
  const hierarchies: CubeHierarchyMeta[] =
    existing?.hierarchies && existing.hierarchies.length > 0
      ? existing.hierarchies
      : [
          {
            name: input.hierarchy_name?.trim() || name,
            levels: (input.levels ?? []).map((l) => ({
              name: l.name.trim(),
              column: l.column.trim(),
              time_part: l.time_part?.trim() || null,
            })),
          },
        ]

  const nextDim: CubeDimensionMeta = {
    ...existing,
    name,
    table: degenerate ? null : input.table?.trim() || null,
    parent_dimension: degenerate ? null : input.parent_dimension?.trim() || null,
    is_calendar: input.is_calendar === true,
    join: degenerate || input.bridge?.bridge_table
      ? null
      : {
          fact_column: input.fact_column?.trim() || existing?.join?.fact_column || '',
          dim_column: input.dim_column?.trim() || existing?.join?.dim_column || 'id',
          relationship: input.relationship?.trim() || existing?.join?.relationship || 'many_to_one',
        },
    bridge: input.bridge?.bridge_table
      ? {
          bridge_table: input.bridge.bridge_table.trim(),
          bridge_fact_column: input.bridge.bridge_fact_column.trim(),
          bridge_dim_column: input.bridge.bridge_dim_column.trim(),
          dim_column: input.bridge.dim_column.trim(),
          ...(input.bridge.weight_column?.trim()
            ? { weight_column: input.bridge.weight_column.trim() }
            : {}),
        }
      : existing?.bridge ?? null,
    hierarchies,
  }

  if (existingIdx >= 0) list[existingIdx] = nextDim
  else list.push(nextDim)

  const block = serializeDimensionsSection(list, layout.cubeBodyIndent)
  return { yaml: spliceSection(yamlText, 'dimensions', block) }
}

export function deleteDimensionFromYaml(
  yamlText: string,
  dimName: string,
): { yaml: string; error?: string } {
  const cubes = parseCubeYamlToMeta(yamlText)
  if (cubes.length === 0) return { yaml: yamlText, error: 'No `cube:` section found' }
  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const layout = findCubeLayout(lines)!

  const nextList = cubes[0].dimensions.filter(
    (d) => d.name.toLowerCase() !== dimName.trim().toLowerCase(),
  )
  const block = serializeDimensionsSection(nextList, layout.cubeBodyIndent)
  return { yaml: spliceSection(yamlText, 'dimensions', block) }
}

export function upsertLevelInYaml(
  yamlText: string,
  dimensionName: string,
  levelInput: SemanticLevelInput,
  originalLevelName?: string,
  hierarchyName?: string,
): { yaml: string; error?: string } {
  const levelName = levelInput.name.trim()
  const col = levelInput.column.trim()
  if (!levelName || !col) {
    return { yaml: yamlText, error: 'Level name and column are required' }
  }
  const cubes = parseCubeYamlToMeta(yamlText)
  if (cubes.length === 0) return { yaml: yamlText, error: 'No `cube:` section found' }
  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const layout = findCubeLayout(lines)!

  const dims = cubes[0].dimensions.map((d) => ({
    ...d,
    hierarchies: d.hierarchies.map((h) => ({ ...h, levels: [...h.levels] })),
  }))
  const dim = dims.find((d) => d.name.toLowerCase() === dimensionName.trim().toLowerCase())
  if (!dim) return { yaml: yamlText, error: `Dimension '${dimensionName}' not found` }

  if (dim.hierarchies.length === 0) {
    dim.hierarchies.push({ name: hierarchyName?.trim() || dim.name, levels: [] })
  }
  const targetHier = hierarchyName
    ? (dim.hierarchies.find((h) => h.name.toLowerCase() === hierarchyName.trim().toLowerCase()) ??
      dim.hierarchies[0])
    : dim.hierarchies[0]

  const nextLevel: CubeLevelMeta = {
    name: levelName,
    column: col,
    time_part: levelInput.time_part?.trim() || null,
  }
  const lookup = (originalLevelName ?? levelName).trim().toLowerCase()
  const idx = targetHier.levels.findIndex((l) => l.name.toLowerCase() === lookup)
  if (idx >= 0) targetHier.levels[idx] = nextLevel
  else targetHier.levels.push(nextLevel)

  const block = serializeDimensionsSection(dims, layout.cubeBodyIndent)
  return { yaml: spliceSection(yamlText, 'dimensions', block) }
}

export function deleteLevelFromYaml(
  yamlText: string,
  dimensionName: string,
  levelName: string,
  hierarchyName?: string,
): { yaml: string; error?: string } {
  const cubes = parseCubeYamlToMeta(yamlText)
  if (cubes.length === 0) return { yaml: yamlText, error: 'No `cube:` section found' }
  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const layout = findCubeLayout(lines)!

  const dims = cubes[0].dimensions.map((d) => ({
    ...d,
    hierarchies: d.hierarchies.map((h) => ({ ...h, levels: [...h.levels] })),
  }))
  const dim = dims.find((d) => d.name.toLowerCase() === dimensionName.trim().toLowerCase())
  if (!dim) return { yaml: yamlText, error: `Dimension '${dimensionName}' not found` }

  const targetHier = hierarchyName
    ? (dim.hierarchies.find((h) => h.name.toLowerCase() === hierarchyName.trim().toLowerCase()) ??
      dim.hierarchies[0])
    : dim.hierarchies[0]
  if (!targetHier) return { yaml: yamlText }

  targetHier.levels = targetHier.levels.filter(
    (l) => l.name.toLowerCase() !== levelName.trim().toLowerCase(),
  )

  const block = serializeDimensionsSection(dims, layout.cubeBodyIndent)
  return { yaml: spliceSection(yamlText, 'dimensions', block) }
}

export function updateCubeMetadataInYaml(
  yamlText: string,
  input: SemanticCubeInput,
): { yaml: string; error?: string } {
  const name = input.name.trim()
  if (!name) return { yaml: yamlText, error: 'Cube name is required' }

  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const layout = findCubeLayout(lines)
  if (!layout) return { yaml: yamlText, error: 'No `cube:` section found' }

  const pad = ' '.repeat(layout.cubeBodyIndent)
  const fields: Array<[string, string | null | undefined]> = [
    ['name', name],
    ['description', input.description?.trim() || null],
    ['datasource', input.datasource?.trim() || null],
    ['fact_table', input.fact_table?.trim() || null],
    ['grain', input.grain?.trim() || null],
    ['default_measure', input.default_measure?.trim() || null],
    ['final_required', input.final_required === true ? 'true' : null],
  ]

  const working = [...lines]
  // Update existing top-level cube fields in reverse index order, or insert before first collection section
  const firstCollection = layout.sections.find(
    (s) => s.key === 'measures' || s.key === 'dimensions' || s.key === 'roles',
  )
  let insertLine = firstCollection ? firstCollection.startLine : layout.cubeEndLine

  const toInsert: string[] = []
  for (const [key, val] of fields) {
    const existing = layout.sections.find((s) => s.key === key)
    if (existing) {
      if (val) {
        working[existing.startLine] = `${pad}${key}: ${formatYamlScalar(val)}`
      } else if (key !== 'name') {
        working[existing.startLine] = '__REMOVE_LINE__'
      }
    } else if (val) {
      toInsert.push(`${pad}${key}: ${formatYamlScalar(val)}`)
    }
  }

  if (toInsert.length > 0) {
    working.splice(insertLine, 0, ...toInsert)
  }

  return {
    yaml: working.filter((l) => l !== '__REMOVE_LINE__').join('\n'),
  }
}

/** Return the 1-based line number of a cube, measure, dimension, or level inside YAML. */
export function findSemanticNodeLine(yamlText: string, target: SemanticLineTarget): number {
  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const layout = findCubeLayout(lines)
  if (!layout) return 1

  if (target.kind === 'cube') {
    const nameSpan = layout.sections.find((s) => s.key === 'name')
    return (nameSpan ? nameSpan.startLine : layout.cubeHeaderLine) + 1
  }

  const targetLower = target.name.trim().toLowerCase()

  if (target.kind === 'measure') {
    const span = layout.sections.find((s) => s.key === 'measures')
    if (!span) return layout.cubeHeaderLine + 1
    for (let i = span.startLine + 1; i < span.endLine; i++) {
      const m = /^\s*-\s*name\s*:(.*)$/.exec(stripInlineComment(lines[i]))
      if (m && unquoteYaml(m[1]).toLowerCase() === targetLower) {
        return i + 1
      }
    }
    return span.startLine + 1
  }

  const dimsSpan = layout.sections.find((s) => s.key === 'dimensions')
  if (!dimsSpan) return layout.cubeHeaderLine + 1

  if (target.kind === 'dimension') {
    let dimIndent = -1
    for (let i = dimsSpan.startLine + 1; i < dimsSpan.endLine; i++) {
      const ind = indentOf(lines[i])
      const m = /^\s*-\s*name\s*:(.*)$/.exec(stripInlineComment(lines[i]))
      if (m) {
        if (dimIndent === -1 || ind <= dimIndent) {
          dimIndent = ind
          if (unquoteYaml(m[1]).toLowerCase() === targetLower) return i + 1
        }
      }
    }
    return dimsSpan.startLine + 1
  }

  // target.kind === 'level'
  const parentLower = target.parentDimension?.trim().toLowerCase()
  let dimIndent = -1
  let inParentDim = !parentLower
  for (let i = dimsSpan.startLine + 1; i < dimsSpan.endLine; i++) {
    const raw = lines[i]
    const trimmed = stripInlineComment(raw).trim()
    if (!trimmed) continue
    const ind = indentOf(raw)
    const m = /^-\s*name\s*:(.*)$/.exec(trimmed)
    if (m) {
      const foundName = unquoteYaml(m[1]).toLowerCase()
      if (dimIndent === -1 || ind <= dimIndent) {
        dimIndent = ind
        inParentDim = !parentLower || foundName === parentLower
        continue
      }
      if (inParentDim && foundName === targetLower) {
        return i + 1
      }
    }
  }

  return dimsSpan.startLine + 1
}
