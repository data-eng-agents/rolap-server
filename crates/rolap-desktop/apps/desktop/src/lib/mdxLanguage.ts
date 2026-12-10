/**
 * Pure MDX language helpers, snippet builders, syntax formatter/linter,
 * semantic autocompletion, and hover metadata specifications. Kept dependency-
 * free of `@/` aliases so `node --test` executes natively, while
 * `QueryEditor.vue` binds it to Monaco.
 */

export interface CubeLevelMeta {
  name: string
  column?: string | null
  time_part?: string | null
}

export interface CubeHierarchyMeta {
  name: string
  levels: CubeLevelMeta[]
}

export interface CubeBridgeJoinMeta {
  bridge_table: string
  bridge_fact_column: string
  bridge_dim_column: string
  dim_column: string
  weight_column?: string | null
}

export interface CubeAggregateTableMeta {
  table: string
  grain_dimensions: string[]
  measures: string[]
  measure_columns?: Record<string, string>
}

export interface CubeDimensionMeta {
  name: string
  table?: string | null
  ref?: string | null
  parent_dimension?: string | null
  is_calendar?: boolean
  py_day_column?: string | null
  join?: { fact_column?: string; dim_column?: string; relationship?: string } | null
  bridge?: CubeBridgeJoinMeta | null
  hierarchies: CubeHierarchyMeta[]
}

export interface CubeMeasureMeta {
  name: string
  column?: string | null
  aggregation?: string | null
  expression?: string | null
  format_string?: string | null
  folder?: string | null
  hidden?: boolean
  offset?: string | null
  offset_key?: string | null
  exclude_dimensions?: string[]
  semi_additive?: string | null
}

export interface CubeMeta {
  name: string
  description?: string | null
  datasource?: string | null
  fact_table?: string | null
  grain?: string | null
  final_required?: boolean
  aggregate_tables?: CubeAggregateTableMeta[]
  source_file?: string | null
  measures: CubeMeasureMeta[]
  dimensions: CubeDimensionMeta[]
}

export const MDX_KEYWORDS = [
  'SELECT',
  'DRILLTHROUGH',
  'MAXROWS',
  'FROM',
  'WHERE',
  'ON',
  'COLUMNS',
  'ROWS',
  'PAGES',
  'CHAPTERS',
  'SECTIONS',
  'NON',
  'EMPTY',
  'WITH',
  'MEMBER',
  'SET',
  'AS',
  'FORMAT_STRING',
  'SOLVE_ORDER',
  'DIMENSION',
  'PROPERTIES',
  'CELL',
  'ASC',
  'DESC',
  'BASC',
  'BDESC',
  'AND',
  'OR',
  'NOT',
  'NULL',
] as const

export const MDX_MEMBER_PROPERTIES = [
  'Members',
  'AllMembers',
  'Children',
  'CurrentMember',
  'PrevMember',
  'NextMember',
  'Parent',
  'FirstChild',
  'LastChild',
  'DefaultMember',
] as const

export const MDX_FUNCTIONS = [
  { name: 'CrossJoin', snippet: 'CrossJoin(${1:set1}, ${2:set2})', detail: 'Cartesian product of two sets' },
  { name: 'Filter', snippet: 'Filter(${1:set}, ${2:predicate})', detail: 'Filter set by comparison predicate' },
  { name: 'Order', snippet: 'Order(${1:set}, ${2:measure}, ${3:DESC})', detail: 'Sort tuples by measure' },
  { name: 'TopCount', snippet: 'TopCount(${1:set}, ${2:10}, ${3:measure})', detail: 'Return top N tuples by measure' },
  { name: 'BottomCount', snippet: 'BottomCount(${1:set}, ${2:10}, ${3:measure})', detail: 'Return bottom N tuples by measure' },
  { name: 'DrilldownLevel', snippet: 'DrilldownLevel(${1:set})', detail: 'Drill one level below each member' },
  { name: 'Hierarchize', snippet: 'Hierarchize(${1:set})', detail: 'Order members hierarchically' },
  { name: 'AddCalculatedMembers', snippet: 'AddCalculatedMembers(${1:set})', detail: 'Include calculated members' },
  { name: 'NonEmpty', snippet: 'NonEmpty(${1:set}, ${2:measure})', detail: 'Filter out empty cells' },
  { name: 'Ytd', snippet: 'Ytd(${1:[Time].[Calendar].CurrentMember})', detail: 'Year-to-date sibling member set' },
  { name: 'ParallelPeriod', snippet: 'ParallelPeriod(${1:[Time].[Calendar].[Year]}, ${2:1}, ${3:[Time].[Calendar].CurrentMember})', detail: 'Prior period member at same relative position' },
  { name: 'Descendants', snippet: 'Descendants(${1:member}, ${2:level})', detail: 'Descendants at a target level' },
  { name: 'Union', snippet: 'Union(${1:set1}, ${2:set2})', detail: 'Union of two MDX sets' },
  { name: 'Except', snippet: 'Except(${1:set1}, ${2:set2})', detail: 'Set difference (set1 minus set2)' },
  { name: 'Intersect', snippet: 'Intersect(${1:set1}, ${2:set2})', detail: 'Intersection of two MDX sets' },
  { name: 'Head', snippet: 'Head(${1:set}, ${2:10})', detail: 'First N tuples from a set' },
  { name: 'Tail', snippet: 'Tail(${1:set}, ${2:10})', detail: 'Last N tuples from a set' },
  { name: 'IIf', snippet: 'IIf(${1:condition}, ${2:true_expr}, ${3:false_expr})', detail: 'Conditional scalar expression' },
  { name: 'IsEmpty', snippet: 'IsEmpty(${1:expr})', detail: 'True when tuple cell value is null' },
  { name: 'CoalesceEmpty', snippet: 'CoalesceEmpty(${1:expr}, ${2:0})', detail: 'Replace empty numeric cell with fallback' },
] as const

export interface MdxSnippetTemplate {
  id: string
  label: string
  description: string
  mdx: string
}

export const MDX_SNIPPETS: MdxSnippetTemplate[] = [
  {
    id: 'with-member',
    label: 'Calculated Member (WITH)',
    description: 'Define an ad-hoc ratio or variance measure in query scope',
    mdx: `WITH\n  MEMBER [Measures].[Custom Ratio] AS '[Measures].[Unit Sales] / 100', FORMAT_STRING = '0.00%'\nSELECT\n  {[Measures].[Unit Sales], [Measures].[Custom Ratio]} ON COLUMNS,\n  NON EMPTY {[Product].[Brand].Members} ON ROWS\nFROM [Sales]`,
  },
  {
    id: 'top-count',
    label: 'Top 10 Ranking',
    description: 'Rank top 10 members by measure using TopCount',
    mdx: `SELECT\n  {[Measures].[Unit Sales]} ON COLUMNS,\n  NON EMPTY TopCount({[Product].[Brand].Members}, 10, [Measures].[Unit Sales]) ON ROWS\nFROM [Sales]`,
  },
  {
    id: 'filter-predicate',
    label: 'Filtered Tuple Set',
    description: 'Push numeric threshold filter down via Filter()',
    mdx: `SELECT\n  {[Measures].[Unit Sales], [Measures].[Store Sales]} ON COLUMNS,\n  NON EMPTY Filter({[Product].[Brand].Members}, [Measures].[Unit Sales] > 100) ON ROWS\nFROM [Sales]`,
  },
  {
    id: 'crossjoin-2d',
    label: 'CrossJoin Matrix',
    description: 'Nest two hierarchy levels on rows with NON EMPTY',
    mdx: `SELECT\n  {[Measures].[Unit Sales]} ON COLUMNS,\n  NON EMPTY CrossJoin({[Product].[Brand].Members}, {[Time].[Year].Members}) ON ROWS\nFROM [Sales]`,
  },
  {
    id: 'drillthrough',
    label: 'Governed DRILLTHROUGH',
    description: 'Inspect underlying fact rows bounded by MAXROWS',
    mdx: `DRILLTHROUGH MAXROWS 250\nSELECT\n  {[Measures].[Unit Sales]} ON COLUMNS\nFROM [Sales]`,
  },
]

export interface SemanticCompletionItem {
  label: string
  insertText: string
  detail: string
  kind: 'keyword' | 'function' | 'cube' | 'measure' | 'level'
}

export interface MdxDiagnostic {
  severity: 'error' | 'warning'
  message: string
  startLine: number
  startCol: number
  endLine: number
  endCol: number
}

export function escapeMdxBracket(raw: string): string {
  return `[${raw.replace(/\]/g, ']]')}]`
}

export function formatMeasureMdx(measureName: string): string {
  return `[Measures].${escapeMdxBracket(measureName)}`
}

export function formatDimensionLevelMdx(
  dimensionName: string,
  hierarchyName: string | undefined,
  levelName: string,
): string {
  const dim = escapeMdxBracket(dimensionName)
  const level = escapeMdxBracket(levelName)
  if (
    hierarchyName &&
    hierarchyName.trim() !== '' &&
    hierarchyName.trim().toLowerCase() !== dimensionName.trim().toLowerCase()
  ) {
    return `${dim}.${escapeMdxBracket(hierarchyName)}.${level}.Members`
  }
  return `${dim}.${level}.Members`
}

export function formatCubeMdx(cubeName: string): string {
  return escapeMdxBracket(cubeName)
}

/** Generate a runnable starter MDX statement from a semantic cube definition. */
export function buildStarterMdxForCube(cube: CubeMeta): string {
  const measures = (cube.measures ?? [])
    .filter((m) => !m.hidden)
    .slice(0, 2)
    .map((m) => formatMeasureMdx(m.name))
  const fallbackMeasures =
    measures.length > 0 ? measures : (cube.measures ?? []).slice(0, 2).map((m) => formatMeasureMdx(m.name))
  const colExpr = fallbackMeasures.length > 0 ? `{${fallbackMeasures.join(', ')}}` : '{}'

  const firstDim = cube.dimensions?.[0]
  const firstHier = firstDim?.hierarchies?.[0]
  const firstLevel = firstHier?.levels?.[0]

  const cubeRef = formatCubeMdx(cube.name)
  if (firstDim && firstLevel) {
    const rowExpr = formatDimensionLevelMdx(firstDim.name, firstHier?.name, firstLevel.name)
    return [
      'SELECT',
      `  ${colExpr} ON COLUMNS,`,
      `  NON EMPTY {${rowExpr}} ON ROWS`,
      `FROM ${cubeRef}`,
    ].join('\n')
  }

  return ['SELECT', `  ${colExpr} ON COLUMNS`, `FROM ${cubeRef}`].join('\n')
}

/** Gather autocomplete entries for Monaco from active semantic cubes. */
export function buildSemanticCompletionItems(
  cubes: CubeMeta[],
  options: { includeHidden?: boolean } = {},
): SemanticCompletionItem[] {
  const includeHidden = options.includeHidden === true
  const items: SemanticCompletionItem[] = []
  const seen = new Set<string>()

  const pushUnique = (item: SemanticCompletionItem) => {
    const key = `${item.kind}:${item.insertText}`
    if (seen.has(key)) return
    seen.add(key)
    items.push(item)
  }

  for (const kw of MDX_KEYWORDS) {
    pushUnique({
      label: kw,
      insertText: kw,
      detail: 'MDX keyword',
      kind: 'keyword',
    })
  }

  for (const fn of MDX_FUNCTIONS) {
    pushUnique({
      label: fn.name,
      insertText: fn.snippet,
      detail: fn.detail,
      kind: 'function',
    })
  }

  for (const prop of MDX_MEMBER_PROPERTIES) {
    pushUnique({
      label: `.${prop}`,
      insertText: `.${prop}`,
      detail: 'MDX member / set property',
      kind: 'keyword',
    })
  }

  for (const cube of cubes) {
    pushUnique({
      label: formatCubeMdx(cube.name),
      insertText: formatCubeMdx(cube.name),
      detail: cube.fact_table ? `Cube · ${cube.fact_table}` : 'Cube',
      kind: 'cube',
    })

    for (const measure of cube.measures ?? []) {
      if (measure.hidden && !includeHidden) continue
      const ref = formatMeasureMdx(measure.name)
      const agg = measure.aggregation ? `${measure.aggregation}` : 'measure'
      const col = measure.column ? ` · ${measure.column}` : ''
      const folder = measure.folder ? ` · ${measure.folder}` : ''
      pushUnique({
        label: ref,
        insertText: ref,
        detail: `${cube.name} · ${agg}${col}${folder}`,
        kind: 'measure',
      })
    }

    for (const dim of cube.dimensions ?? []) {
      for (const hier of dim.hierarchies ?? []) {
        for (const level of hier.levels ?? []) {
          const ref = formatDimensionLevelMdx(dim.name, hier.name, level.name)
          const part = level.time_part ? ` (${level.time_part})` : ''
          pushUnique({
            label: ref,
            insertText: ref,
            detail: `${cube.name} · ${dim.name}${part}`,
            kind: 'level',
          })
        }
      }
    }
  }

  return items
}

interface MdxLexToken {
  type: 'comment' | 'bracket' | 'string' | 'word' | 'number' | 'punct' | 'op' | 'ws'
  value: string
  upper: string
  line: number
  col: number
}

const KEYWORD_SET = new Set<string>(MDX_KEYWORDS)
const FUNCTION_CASE_MAP = new Map<string, string>(
  MDX_FUNCTIONS.map((f) => [f.name.toUpperCase(), f.name]),
)

function lexMdx(input: string): {
  tokens: MdxLexToken[]
  diagnostics: MdxDiagnostic[]
} {
  const tokens: MdxLexToken[] = []
  const diagnostics: MdxDiagnostic[] = []
  let i = 0
  let line = 1
  let col = 1

  const advance = (ch: string) => {
    if (ch === '\n') {
      line += 1
      col = 1
    } else {
      col += 1
    }
  }

  while (i < input.length) {
    const ch = input[i]
    const next = input[i + 1]

    if (/\s/.test(ch)) {
      const startLine = line
      const startCol = col
      let ws = ''
      while (i < input.length && /\s/.test(input[i])) {
        ws += input[i]
        advance(input[i])
        i += 1
      }
      tokens.push({ type: 'ws', value: ws, upper: ws, line: startLine, col: startCol })
      continue
    }

    // Line comments -- or //
    if ((ch === '-' && next === '-') || (ch === '/' && next === '/')) {
      const startLine = line
      const startCol = col
      let text = ''
      while (i < input.length && input[i] !== '\n') {
        text += input[i]
        advance(input[i])
        i += 1
      }
      tokens.push({ type: 'comment', value: text, upper: text, line: startLine, col: startCol })
      continue
    }

    // Block comment /* ... */
    if (ch === '/' && next === '*') {
      const startLine = line
      const startCol = col
      let text = '/*'
      advance('/')
      advance('*')
      i += 2
      let closed = false
      while (i < input.length) {
        if (input[i] === '*' && input[i + 1] === '/') {
          text += '*/'
          advance('*')
          advance('/')
          i += 2
          closed = true
          break
        }
        text += input[i]
        advance(input[i])
        i += 1
      }
      if (!closed) {
        diagnostics.push({
          severity: 'error',
          message: 'Unclosed block comment /* ... */',
          startLine,
          startCol,
          endLine: line,
          endCol: col,
        })
      }
      tokens.push({ type: 'comment', value: text, upper: text, line: startLine, col: startCol })
      continue
    }

    // Bracketed identifier [Measures].[Unit Sales] (handles escaped ]])
    if (ch === '[') {
      const startLine = line
      const startCol = col
      let text = '['
      advance('[')
      i += 1
      let closed = false
      while (i < input.length) {
        const cur = input[i]
        if (cur === '\n' || cur === '[') {
          break
        }
        if (cur === ']' && input[i + 1] === ']') {
          text += ']]'
          advance(']')
          advance(']')
          i += 2
          continue
        }
        text += cur
        advance(cur)
        i += 1
        if (cur === ']') {
          closed = true
          break
        }
      }
      if (!closed) {
        diagnostics.push({
          severity: 'error',
          message: `Unclosed MDX bracket identifier starting at line ${startLine}:${startCol}`,
          startLine,
          startCol,
          endLine: line,
          endCol: col,
        })
      }
      tokens.push({ type: 'bracket', value: text, upper: text.toUpperCase(), line: startLine, col: startCol })
      continue
    }

    // Stray closing bracket
    if (ch === ']') {
      const startLine = line
      const startCol = col
      advance(']')
      i += 1
      diagnostics.push({
        severity: 'error',
        message: 'Unexpected closing bracket ]',
        startLine,
        startCol,
        endLine: line,
        endCol: col,
      })
      tokens.push({ type: 'punct', value: ']', upper: ']', line: startLine, col: startCol })
      continue
    }

    // String literals '...' or "..."
    if (ch === "'" || ch === '"') {
      const quote = ch
      const startLine = line
      const startCol = col
      let text = quote
      advance(quote)
      i += 1
      let closed = false
      while (i < input.length) {
        const cur = input[i]
        if (cur === quote && input[i + 1] === quote) {
          text += cur + cur
          advance(cur)
          advance(cur)
          i += 2
          continue
        }
        text += cur
        advance(cur)
        i += 1
        if (cur === quote) {
          closed = true
          break
        }
      }
      if (!closed) {
        diagnostics.push({
          severity: 'error',
          message: `Unclosed string literal (${quote})`,
          startLine,
          startCol,
          endLine: line,
          endCol: col,
        })
      }
      tokens.push({ type: 'string', value: text, upper: text, line: startLine, col: startCol })
      continue
    }

    // Numeric literal
    if (/\d/.test(ch)) {
      const startLine = line
      const startCol = col
      let num = ''
      while (i < input.length && /[\d.]/.test(input[i])) {
        num += input[i]
        advance(input[i])
        i += 1
      }
      tokens.push({ type: 'number', value: num, upper: num, line: startLine, col: startCol })
      continue
    }

    // Identifier / keyword
    if (/[a-zA-Z_]/.test(ch)) {
      const startLine = line
      const startCol = col
      let word = ''
      while (i < input.length && /[a-zA-Z0-9_]/.test(input[i])) {
        word += input[i]
        advance(input[i])
        i += 1
      }
      tokens.push({ type: 'word', value: word, upper: word.toUpperCase(), line: startLine, col: startCol })
      continue
    }

    // Multi-char operators
    if ((ch === '<' && (next === '>' || next === '=')) || (ch === '>' && next === '=')) {
      const startLine = line
      const startCol = col
      const op = ch + next
      advance(ch)
      advance(next)
      i += 2
      tokens.push({ type: 'op', value: op, upper: op, line: startLine, col: startCol })
      continue
    }

    if ('{}(),.;:'.includes(ch)) {
      const startLine = line
      const startCol = col
      advance(ch)
      i += 1
      tokens.push({ type: 'punct', value: ch, upper: ch, line: startLine, col: startCol })
      continue
    }

    const startLine = line
    const startCol = col
    advance(ch)
    i += 1
    tokens.push({ type: 'op', value: ch, upper: ch, line: startLine, col: startCol })
  }

  return { tokens, diagnostics }
}

/**
 * Deterministic MDX formatter for the Query Console toolbar (`Format MDX` / Ctrl+Shift+F).
 * Uppercases canonical MDX keywords, normalizes whitespace, and indents SELECT axes.
 */
export function formatMdx(mdx: string): string {
  if (!mdx.trim()) return mdx
  const { tokens } = lexMdx(mdx)
  const sig = tokens.filter((t) => t.type !== 'ws')
  if (sig.length === 0) return ''

  const out: string[] = []
  let braceDepth = 0
  let parenDepth = 0
  let inSelectAxes = false

  const emitNewline = (indentSpaces = 0) => {
    while (out.length > 0 && out[out.length - 1] === ' ') out.pop()
    if (out.length > 0 && !out[out.length - 1].endsWith('\n')) {
      out.push('\n')
    }
    if (indentSpaces > 0) out.push(' '.repeat(indentSpaces))
  }

  const pushSpace = () => {
    if (out.length === 0) return
    const last = out[out.length - 1]
    if (/\s$/.test(last) || last === '(' || last === '{' || last === '.') return
    out.push(' ')
  }

  for (let idx = 0; idx < sig.length; idx++) {
    const t = sig[idx]
    const prev = sig[idx - 1]
    const next = sig[idx + 1]

    if (t.type === 'comment') {
      if (prev && prev.line === t.line) pushSpace()
      else if (prev) emitNewline(inSelectAxes && parenDepth === 0 ? 2 : 0)
      out.push(t.value)
      emitNewline(inSelectAxes && parenDepth === 0 ? 2 : 0)
      continue
    }

    if (t.type === 'punct') {
      if (t.value === '{') {
        if (prev && prev.type !== 'punct') pushSpace()
        out.push('{')
        braceDepth += 1
        continue
      }
      if (t.value === '}') {
        braceDepth = Math.max(0, braceDepth - 1)
        out.push('}')
        continue
      }
      if (t.value === '(') {
        if (
          prev &&
          (prev.type !== 'word' || KEYWORD_SET.has(prev.upper)) &&
          prev.value !== '(' &&
          prev.value !== '.'
        ) {
          pushSpace()
        }
        out.push('(')
        parenDepth += 1
        continue
      }
      if (t.value === ')') {
        parenDepth = Math.max(0, parenDepth - 1)
        out.push(')')
        continue
      }
      if (t.value === '.') {
        out.push('.')
        continue
      }
      if (t.value === ',') {
        out.push(',')
        if (inSelectAxes && parenDepth === 0 && braceDepth === 0) {
          emitNewline(2)
        } else {
          out.push(' ')
        }
        continue
      }
      out.push(t.value)
      continue
    }

    // Clause breaks at depth 0
    if (parenDepth === 0 && braceDepth === 0 && t.type === 'word') {
      if (t.upper === 'WITH') {
        emitNewline(0)
        out.push('WITH')
        inSelectAxes = false
        continue
      }
      if (t.upper === 'MEMBER' || t.upper === 'SET') {
        emitNewline(2)
        out.push(t.upper)
        continue
      }
      if (t.upper === 'DRILLTHROUGH') {
        emitNewline(0)
        out.push('DRILLTHROUGH')
        inSelectAxes = false
        continue
      }
      if (t.upper === 'SELECT') {
        emitNewline(0)
        out.push('SELECT')
        inSelectAxes = true
        emitNewline(2)
        continue
      }
      if (t.upper === 'FROM') {
        inSelectAxes = false
        emitNewline(0)
        out.push('FROM')
        continue
      }
      if (t.upper === 'WHERE') {
        inSelectAxes = false
        emitNewline(0)
        out.push('WHERE')
        continue
      }
    }

    pushSpace()

    if (t.type === 'word') {
      if (prev?.value === '.') {
        const matchProp = MDX_MEMBER_PROPERTIES.find((p) => p.toUpperCase() === t.upper)
        out.push(matchProp ?? t.value)
      } else if (next?.value === '(' && FUNCTION_CASE_MAP.has(t.upper)) {
        out.push(FUNCTION_CASE_MAP.get(t.upper)!)
      } else if (KEYWORD_SET.has(t.upper)) {
        out.push(t.upper)
      } else {
        out.push(t.value)
      }
    } else {
      out.push(t.value)
    }
  }

  return out
    .join('')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim()
}

/**
 * Lightweight client-side syntax and semantic pre-flight checker for MDX
 * statements, producing Monaco markers + diagnostics list items.
 */
export function validateMdxSyntax(mdx: string, cubes: CubeMeta[] = []): MdxDiagnostic[] {
  if (!mdx.trim()) return []
  const { tokens, diagnostics } = lexMdx(mdx)
  const sig = tokens.filter((t) => t.type !== 'ws' && t.type !== 'comment')
  if (sig.length === 0) return diagnostics

  // 1. Delimiter matching for {} and ()
  const stack: Array<{ ch: '{' | '('; line: number; col: number }> = []
  for (const t of sig) {
    if (t.type !== 'punct') continue
    if (t.value === '{' || t.value === '(') {
      stack.push({ ch: t.value, line: t.line, col: t.col })
    } else if (t.value === '}' || t.value === ')') {
      const expected = t.value === '}' ? '{' : '('
      const top = stack[stack.length - 1]
      if (!top || top.ch !== expected) {
        diagnostics.push({
          severity: 'error',
          message: `Unexpected closing delimiter '${t.value}'`,
          startLine: t.line,
          startCol: t.col,
          endLine: t.line,
          endCol: t.col + 1,
        })
      } else {
        stack.pop()
      }
    }
  }
  for (const unclosed of stack) {
    diagnostics.push({
      severity: 'error',
      message: `Unclosed '${unclosed.ch}' opened at line ${unclosed.line}:${unclosed.col}`,
      startLine: unclosed.line,
      startCol: unclosed.col,
      endLine: unclosed.line,
      endCol: unclosed.col + 1,
    })
  }

  // 2. Top-level clause structure
  const first = sig[0]
  if (
    first.type !== 'word' ||
    (first.upper !== 'SELECT' && first.upper !== 'WITH' && first.upper !== 'DRILLTHROUGH')
  ) {
    diagnostics.push({
      severity: 'error',
      message: `MDX statements must start with WITH, SELECT, or DRILLTHROUGH (found '${first.value}')`,
      startLine: first.line,
      startCol: first.col,
      endLine: first.line,
      endCol: first.col + first.value.length,
    })
  }

  let depth = 0
  let hasSelect = false
  let fromToken: MdxLexToken | null = null
  const axesSeen = new Map<string, MdxLexToken>()
  const withDeclaredMeasures = new Set<string>()

  for (let i = 0; i < sig.length; i++) {
    const t = sig[i]
    if (t.type === 'punct' && (t.value === '(' || t.value === '{')) depth += 1
    if (t.type === 'punct' && (t.value === ')' || t.value === '}')) depth = Math.max(0, depth - 1)

    if (depth === 0 && t.type === 'word') {
      if (t.upper === 'SELECT') hasSelect = true
      if (t.upper === 'FROM' && !fromToken) fromToken = t
      if (t.upper === 'MEMBER' && sig[i + 1]?.type === 'bracket' && sig[i + 1].upper === '[MEASURES]') {
        if (sig[i + 2]?.value === '.' && sig[i + 3]?.type === 'bracket') {
          withDeclaredMeasures.add(sig[i + 3].value.slice(1, -1).replace(/\]\]/g, ']').toLowerCase())
        }
      }
      if (t.upper === 'ON' && sig[i + 1]?.type === 'word') {
        const axisTok = sig[i + 1]
        const axisName =
          axisTok.upper === '0'
            ? 'COLUMNS'
            : axisTok.upper === '1'
              ? 'ROWS'
              : axisTok.upper
        if (axesSeen.has(axisName)) {
          diagnostics.push({
            severity: 'error',
            message: `Duplicate axis binding ON ${axisName}`,
            startLine: axisTok.line,
            startCol: axisTok.col,
            endLine: axisTok.line,
            endCol: axisTok.col + axisTok.value.length,
          })
        } else {
          axesSeen.set(axisName, axisTok)
        }
      }
    }
  }

  if (hasSelect && !fromToken) {
    diagnostics.push({
      severity: 'error',
      message: 'SELECT query is missing a FROM [Cube] clause',
      startLine: first.line,
      startCol: first.col,
      endLine: first.line,
      endCol: first.col + first.value.length,
    })
  }

  if (axesSeen.has('ROWS') && !axesSeen.has('COLUMNS')) {
    const rowTok = axesSeen.get('ROWS')!
    diagnostics.push({
      severity: 'error',
      message: 'ON ROWS cannot be used without ON COLUMNS in MDX queries',
      startLine: rowTok.line,
      startCol: rowTok.col,
      endLine: rowTok.line,
      endCol: rowTok.col + rowTok.value.length,
    })
  }

  // 3. Semantic cube & measure verification when schema metadata is loaded
  if (cubes.length > 0 && fromToken) {
    const fromIdx = sig.indexOf(fromToken)
    const cubeTok = sig[fromIdx + 1]
    let targetCube: CubeMeta | undefined
    if (cubeTok) {
      const rawCubeName =
        cubeTok.type === 'bracket'
          ? cubeTok.value.slice(1, -1).replace(/\]\]/g, ']')
          : cubeTok.value
      targetCube = cubes.find((c) => c.name.toLowerCase() === rawCubeName.toLowerCase())
      if (!targetCube) {
        diagnostics.push({
          severity: 'warning',
          message: `Cube '${rawCubeName}' is not in currently loaded schemas (${cubes.map((c) => c.name).join(', ')})`,
          startLine: cubeTok.line,
          startCol: cubeTok.col,
          endLine: cubeTok.line,
          endCol: cubeTok.col + cubeTok.value.length,
        })
      }
    }

    if (targetCube) {
      const knownMeasures = new Set(targetCube.measures.map((m) => m.name.toLowerCase()))
      for (let i = 0; i < sig.length - 2; i++) {
        if (
          sig[i].type === 'bracket' &&
          sig[i].upper === '[MEASURES]' &&
          sig[i + 1]?.value === '.' &&
          sig[i + 2]?.type === 'bracket'
        ) {
          const mTok = sig[i + 2]
          const measureName = mTok.value.slice(1, -1).replace(/\]\]/g, ']')
          const lower = measureName.toLowerCase()
          if (!knownMeasures.has(lower) && !withDeclaredMeasures.has(lower)) {
            diagnostics.push({
              severity: 'warning',
              message: `Unknown measure '[Measures].[${measureName}]' on cube '${targetCube.name}'`,
              startLine: mTok.line,
              startCol: mTok.col,
              endLine: mTok.line,
              endCol: mTok.col + mTok.value.length,
            })
          }
        }
      }
    }
  }

  return diagnostics
}

/**
 * Resolve rich Markdown metadata for Monaco hover tooltips when cursor rests on
 * `[Measures].[X]`, `[Dim].[Level]`, or `[Cube]`.
 */
export function getMdxHoverMarkdown(
  lineText: string,
  col1Based: number,
  cubes: CubeMeta[],
): string | null {
  if (!lineText || cubes.length === 0) return null
  const idx = Math.max(0, Math.min(lineText.length - 1, col1Based - 1))

  // Match connected `[...].[...]` chains (preserving spaces inside brackets)
  const chainRe = /\[(?:[^\]]|\]\])*\](?:\s*\.\s*(?:\[(?:[^\]]|\]\])*\]|[a-zA-Z_]\w*))*/g
  let fragment = ''
  for (const m of lineText.matchAll(chainRe)) {
    const start = m.index ?? 0
    const end = start + m[0].length
    if (idx >= start && idx <= end) {
      fragment = m[0]
      break
    }
  }
  if (!fragment) return null
  const segments = Array.from(fragment.matchAll(/\[((?:[^\]]|\]\])*)\]/g)).map((m) =>
    m[1].replace(/\]\]/g, ']'),
  )
  if (segments.length === 0) return null

  // Case 1: Measure `[Measures].[Name]`
  if (segments[0].toLowerCase() === 'measures' && segments[1]) {
    const targetName = segments[1].toLowerCase()
    for (const cube of cubes) {
      const m = cube.measures.find((item) => item.name.toLowerCase() === targetName)
      if (!m) continue
      const details: string[] = [`**Measure:** \`[Measures].[${m.name}]\` (${cube.name})`]
      if (m.expression) details.push(`Expression: \`${m.expression}\``)
      else if (m.aggregation || m.column) {
        details.push(`Mapping: \`${(m.aggregation || 'sum').toUpperCase()}(${m.column || '?'})\``)
      }
      const meta: string[] = []
      if (m.folder) meta.push(`Folder: ${m.folder}`)
      if (m.format_string) meta.push(`Format: ${m.format_string}`)
      if (m.offset) meta.push(`Offset: ${m.offset}`)
      if (m.semi_additive) meta.push(`Semi-additive: ${m.semi_additive}`)
      if (m.hidden) meta.push('Hidden helper')
      if (meta.length > 0) details.push(meta.join(' · '))
      return details.join('\n\n')
    }
  }

  // Case 2: Cube `[Sales]`
  if (segments.length === 1) {
    const cube = cubes.find((c) => c.name.toLowerCase() === segments[0].toLowerCase())
    if (cube) {
      const parts = [`**Cube:** \`[${cube.name}]\``]
      const meta: string[] = []
      if (cube.fact_table) meta.push(`Fact: \`${cube.fact_table}\``)
      if (cube.datasource) meta.push(`Datasource: \`${cube.datasource}\``)
      meta.push(`${cube.measures.length} measures · ${cube.dimensions.length} dimensions`)
      parts.push(meta.join(' · '))
      if (cube.grain) parts.push(`Grain: ${cube.grain}`)
      return parts.join('\n\n')
    }
  }

  // Case 3: Dimension / Level `[Dim].[Level]` or `[Dim].[Hier].[Level]`
  const dimName = segments[0].toLowerCase()
  const levelTarget = (segments.length >= 3 ? segments[2] : segments[1] ?? '').toLowerCase()
  for (const cube of cubes) {
    const dim = cube.dimensions.find((d) => d.name.toLowerCase() === dimName)
    if (!dim) continue
    for (const hier of dim.hierarchies) {
      const lvl = hier.levels.find((l) => l.name.toLowerCase() === levelTarget)
      if (lvl) {
        const lines = [`**Level:** \`[${dim.name}].[${lvl.name}]\` (${cube.name})`]
        const info: string[] = []
        if (lvl.column) info.push(`Column: \`${lvl.column}\``)
        if (lvl.time_part) info.push(`Time part: \`${lvl.time_part}\``)
        if (dim.table) info.push(`Table: \`${dim.table}\``)
        else info.push('Degenerate on fact')
        if (dim.join?.fact_column && dim.join?.dim_column) {
          info.push(`Join: \`${dim.join.fact_column} = ${dim.join.dim_column}\``)
        }
        lines.push(info.join(' · '))
        return lines.join('\n\n')
      }
    }
  }

  return null
}

let mdxRegistered = false
let cubesProvider: () => CubeMeta[] = () => []

/**
 * Register the `mdx` Monarch grammar, bracket configuration, semantic themes,
 * autocompletion, and hover tooltips once per Monaco runtime.
 */
export function registerMdxLanguage(
  monacoApi: typeof import('monaco-editor/editor/editor.api'),
  getCubes: () => CubeMeta[],
): void {
  cubesProvider = getCubes
  if (mdxRegistered) return
  mdxRegistered = true

  // Guard optional Monaco methods so lightweight E2E stubs don't throw.
  monacoApi.editor?.defineTheme?.('olap-mdx-light', {
    base: 'vs',
    inherit: true,
    rules: [
      { token: 'keyword', foreground: '1D4ED8', fontStyle: 'bold' },
      { token: 'predefined', foreground: '0F766E', fontStyle: 'bold' },
      { token: 'type.identifier', foreground: '7C2D12' },
      { token: 'attribute.name', foreground: '0369A1' },
      { token: 'number', foreground: 'B45309' },
      { token: 'string', foreground: '15803D' },
      { token: 'comment', foreground: '64748B', fontStyle: 'italic' },
      { token: 'operator', foreground: '475569' },
    ],
    colors: {},
  })

  monacoApi.editor?.defineTheme?.('olap-mdx-dark', {
    base: 'vs-dark',
    inherit: true,
    rules: [
      { token: 'keyword', foreground: '60A5FA', fontStyle: 'bold' },
      { token: 'predefined', foreground: '2DD4BF', fontStyle: 'bold' },
      { token: 'type.identifier', foreground: 'FDBA74' },
      { token: 'attribute.name', foreground: '38BDF8' },
      { token: 'number', foreground: 'FCD34D' },
      { token: 'string', foreground: '4ADE80' },
      { token: 'comment', foreground: '94A3B8', fontStyle: 'italic' },
      { token: 'operator', foreground: 'CBD5E1' },
    ],
    colors: {},
  })

  monacoApi.languages?.register?.({ id: 'mdx' })

  monacoApi.languages?.setLanguageConfiguration?.('mdx', {
    comments: {
      lineComment: '--',
      blockComment: ['/*', '*/'],
    },
    brackets: [
      ['[', ']'],
      ['{', '}'],
      ['(', ')'],
    ],
    autoClosingPairs: [
      { open: '[', close: ']' },
      { open: '{', close: '}' },
      { open: '(', close: ')' },
      { open: "'", close: "'", notIn: ['string'] },
      { open: '"', close: '"', notIn: ['string'] },
    ],
    surroundingPairs: [
      { open: '[', close: ']' },
      { open: '{', close: '}' },
      { open: '(', close: ')' },
      { open: "'", close: "'" },
      { open: '"', close: '"' },
    ],
  })

  monacoApi.languages?.setMonarchTokensProvider?.('mdx', {
    ignoreCase: true,
    keywords: [...MDX_KEYWORDS],
    functions: MDX_FUNCTIONS.map((f) => f.name.toUpperCase()),
    properties: MDX_MEMBER_PROPERTIES.map((p) => p.toUpperCase()),
    tokenizer: {
      root: [
        [/--.*$/, 'comment'],
        [/\/\/.*$/, 'comment'],
        [/\/\*/, 'comment', '@comment'],
        [/\[(?:[^\]]|\]\])*\]/, 'type.identifier'],
        [/'([^']|'')*'/, 'string'],
        [/"([^"]|"")*"/, 'string'],
        [/\d+(\.\d+)?/, 'number'],
        [/\.[a-zA-Z_][\w]*/, 'attribute.name'],
        [
          /[a-zA-Z_][\w]*/,
          {
            cases: {
              '@keywords': 'keyword',
              '@functions': 'predefined',
              '@default': 'identifier',
            },
          },
        ],
        [/[{}()]/, '@brackets'],
        [/[<>]=?|<>|[=+\-*/,]/, 'operator'],
      ],
      comment: [
        [/[^/*]+/, 'comment'],
        [/\*\//, 'comment', '@pop'],
        [/[/*]/, 'comment'],
      ],
    },
  })

  monacoApi.languages?.registerCompletionItemProvider?.('mdx', {
    triggerCharacters: ['[', '.', ' '],
    provideCompletionItems(model, position) {
      const word = model.getWordUntilPosition(position)
      const range = {
        startLineNumber: position.lineNumber,
        endLineNumber: position.lineNumber,
        startColumn: word.startColumn,
        endColumn: word.endColumn,
      }
      const linePrefix = model.getLineContent(position.lineNumber).slice(0, position.column - 1)
      const replaceStart = linePrefix.endsWith('[') ? Math.max(1, position.column - 1) : word.startColumn
      const bracketRange = {
        startLineNumber: position.lineNumber,
        endLineNumber: position.lineNumber,
        startColumn: replaceStart,
        endColumn: position.column,
      }

      const specs = buildSemanticCompletionItems(cubesProvider())
      const suggestions = specs.map((spec) => {
        const isBracketed = spec.insertText.startsWith('[')
        const kind =
          spec.kind === 'keyword'
            ? monacoApi.languages.CompletionItemKind.Keyword
            : spec.kind === 'function'
              ? monacoApi.languages.CompletionItemKind.Function
              : spec.kind === 'measure'
                ? monacoApi.languages.CompletionItemKind.Value
                : spec.kind === 'level'
                  ? monacoApi.languages.CompletionItemKind.Field
                  : monacoApi.languages.CompletionItemKind.Struct

        return {
          label: spec.label,
          kind,
          detail: spec.detail,
          insertText: spec.insertText,
          insertTextRules:
            spec.kind === 'function'
              ? monacoApi.languages.CompletionItemInsertTextRule.InsertAsSnippet
              : undefined,
          range: isBracketed ? bracketRange : range,
        }
      })

      return { suggestions }
    },
  })

  monacoApi.languages?.registerHoverProvider?.('mdx', {
    provideHover(model, position) {
      const lineText = model.getLineContent(position.lineNumber)
      const md = getMdxHoverMarkdown(lineText, position.column, cubesProvider())
      if (!md) return null
      return {
        contents: [{ value: md }],
      }
    },
  })
}
