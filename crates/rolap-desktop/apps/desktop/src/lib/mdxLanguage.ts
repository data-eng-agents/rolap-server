/**
 * Pure MDX language helpers, snippet builders, and semantic autocompletion
 * specifications. Kept dependency-free of `@/` aliases so `node --test` can
 * test it directly, while `QueryEditor.vue` binds it to Monaco.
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

export interface CubeDimensionMeta {
  name: string
  table?: string | null
  ref?: string | null
  is_calendar?: boolean
  py_day_column?: string | null
  join?: { fact_column?: string; dim_column?: string; relationship?: string } | null
  hierarchies: CubeHierarchyMeta[]
}

export interface CubeMeasureMeta {
  name: string
  column?: string | null
  aggregation?: string | null
  expression?: string | null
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
] as const

export const MDX_FUNCTIONS = [
  { name: 'CrossJoin', snippet: 'CrossJoin(${1:set1}, ${2:set2})', detail: 'Cartesian product of two sets' },
  { name: 'Filter', snippet: 'Filter(${1:set}, ${2:predicate})', detail: 'Filter set by comparison predicate' },
  { name: 'Order', snippet: 'Order(${1:set}, ${2:measure}, ${3:DESC})', detail: 'Sort tuples by measure' },
  { name: 'TopCount', snippet: 'TopCount(${1:set}, ${2:10}, ${3:measure})', detail: 'Return top N tuples by measure' },
  { name: 'DrilldownLevel', snippet: 'DrilldownLevel(${1:set})', detail: 'Drill one level below each member' },
  { name: 'Hierarchize', snippet: 'Hierarchize(${1:set})', detail: 'Order members hierarchically' },
  { name: 'AddCalculatedMembers', snippet: 'AddCalculatedMembers(${1:set})', detail: 'Include calculated members' },
  { name: 'NonEmpty', snippet: 'NonEmpty(${1:set}, ${2:measure})', detail: 'Filter out empty cells' },
] as const

export interface SemanticCompletionItem {
  label: string
  insertText: string
  detail: string
  kind: 'keyword' | 'function' | 'cube' | 'measure' | 'level'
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
  const measures = (cube.measures ?? []).slice(0, 2).map((m) => formatMeasureMdx(m.name))
  const colExpr = measures.length > 0 ? `{${measures.join(', ')}}` : '{}'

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

let mdxRegistered = false
let cubesProvider: () => CubeMeta[] = () => []

/**
 * Register the `mdx` Monarch grammar, bracket configuration, and semantic
 * autocompletion once per Monaco runtime.
 */
export function registerMdxLanguage(
  monacoApi: typeof import('monaco-editor/editor/editor.api'),
  getCubes: () => CubeMeta[],
): void {
  cubesProvider = getCubes
  if (mdxRegistered) return
  mdxRegistered = true

  monacoApi.languages.register({ id: 'mdx' })

  monacoApi.languages.setLanguageConfiguration('mdx', {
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

  monacoApi.languages.setMonarchTokensProvider('mdx', {
    ignoreCase: true,
    keywords: [...MDX_KEYWORDS],
    functions: MDX_FUNCTIONS.map((f) => f.name.toUpperCase()),
    tokenizer: {
      root: [
        [/--.*$/, 'comment'],
        [/\/\/.*$/, 'comment'],
        [/\/\*/, 'comment', '@comment'],
        [/\[(?:[^\]]|\]\])*\]/, 'type.identifier'],
        [/'([^']|'')*'/, 'string'],
        [/"([^"]|"")*"/, 'string'],
        [/\d+(\.\d+)?/, 'number'],
        [/\.[a-zA-Z_][\w]*/, 'keyword'],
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

  monacoApi.languages.registerCompletionItemProvider('mdx', {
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
}
