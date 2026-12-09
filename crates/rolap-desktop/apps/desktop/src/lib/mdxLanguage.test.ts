import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  MDX_SNIPPETS,
  buildSemanticCompletionItems,
  buildStarterMdxForCube,
  escapeMdxBracket,
  formatCubeMdx,
  formatDimensionLevelMdx,
  formatMdx,
  formatMeasureMdx,
  getMdxHoverMarkdown,
  validateMdxSyntax,
  type CubeMeta,
} from './mdxLanguage.ts'

const SAMPLE_CUBE: CubeMeta = {
  name: 'Sales',
  datasource: 'starrocks_prod',
  fact_table: 'rolap_sales.fact_orders',
  measures: [
    { name: 'Unit Sales', column: 'qty', aggregation: 'sum' },
    { name: 'Net Margin', aggregation: 'calculated', expression: '[Measures].[Revenue] - [Measures].[Cost]' },
  ],
  dimensions: [
    {
      name: 'Product',
      table: 'rolap_sales.dim_product',
      join: { fact_column: 'product_id', dim_column: 'id', relationship: 'many_to_one' },
      hierarchies: [
        {
          name: 'Product',
          levels: [{ name: 'Brand', column: 'brand' }],
        },
        {
          name: 'CategoryTree',
          levels: [{ name: 'Category', column: 'category' }],
        },
      ],
    },
    {
      name: 'OrderDate',
      table: null,
      join: null,
      hierarchies: [
        {
          name: 'Calendar',
          levels: [{ name: 'Year', column: 'order_ts', time_part: 'year' }],
        },
      ],
    },
  ],
}

test('MDX bracket formatting escapes closing brackets cleanly', () => {
  assert.equal(escapeMdxBracket('Sales'), '[Sales]')
  assert.equal(escapeMdxBracket('A]B'), '[A]]B]')
  assert.equal(formatMeasureMdx('Unit Sales'), '[Measures].[Unit Sales]')
  assert.equal(formatCubeMdx('Sales'), '[Sales]')
})

test('formatDimensionLevelMdx omits redundant hierarchy name when identical to dimension', () => {
  assert.equal(
    formatDimensionLevelMdx('Product', 'Product', 'Brand'),
    '[Product].[Brand].Members',
  )
  assert.equal(
    formatDimensionLevelMdx('Product', 'CategoryTree', 'Category'),
    '[Product].[CategoryTree].[Category].Members',
  )
})

test('buildStarterMdxForCube produces runnable SELECT using first measures and first level', () => {
  const mdx = buildStarterMdxForCube(SAMPLE_CUBE)
  assert.match(mdx, /SELECT/)
  assert.match(mdx, /\{\[Measures\]\.\[Unit Sales\], \[Measures\]\.\[Net Margin\]\} ON COLUMNS/)
  assert.match(mdx, /NON EMPTY \{\[Product\]\.\[Brand\]\.Members\} ON ROWS/)
  assert.match(mdx, /FROM \[Sales\]/)
})

test('buildSemanticCompletionItems exposes keywords, functions, cubes, measures, and levels', () => {
  const items = buildSemanticCompletionItems([SAMPLE_CUBE])
  const labels = items.map((i) => i.label)
  assert.ok(labels.includes('SELECT'))
  assert.ok(labels.includes('CrossJoin'))
  assert.ok(labels.includes('[Sales]'))
  assert.ok(labels.includes('[Measures].[Unit Sales]'))
  assert.ok(labels.includes('[Measures].[Net Margin]'))
  assert.ok(labels.includes('[Product].[Brand].Members'))
  assert.ok(labels.includes('[OrderDate].[Calendar].[Year].Members'))
})

test('formatMdx uppercases keywords and indents SELECT axes while preserving bracket identifiers', () => {
  const formatted = formatMdx(
    'select {[Measures].[Unit Sales]} on columns, non empty topcount({[Product].[Brand].members}, 10, [Measures].[Unit Sales]) on rows from [Sales] where ([OrderDate].[Calendar].[Year].[2025])',
  )
  assert.equal(
    formatted,
    [
      'SELECT',
      '  {[Measures].[Unit Sales]} ON COLUMNS,',
      '  NON EMPTY TopCount({[Product].[Brand].Members}, 10, [Measures].[Unit Sales]) ON ROWS',
      'FROM [Sales]',
      'WHERE ([OrderDate].[Calendar].[Year].[2025])',
    ].join('\n'),
  )
})

test('validateMdxSyntax reports unclosed brackets, missing FROM, and unknown cube/measure names', () => {
  const ok = validateMdxSyntax(
    'SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]',
    [SAMPLE_CUBE],
  )
  assert.equal(ok.length, 0)

  const unclosed = validateMdxSyntax('SELECT {[Measures].[Unit Sales} ON COLUMNS FROM [Sales]')
  assert.ok(unclosed.some((d) => d.severity === 'error' && /Unclosed MDX bracket/i.test(d.message)))

  const noFrom = validateMdxSyntax('SELECT {[Measures].[Unit Sales]} ON COLUMNS')
  assert.ok(noFrom.some((d) => d.severity === 'error' && /missing a FROM/i.test(d.message)))

  const unknownMeasure = validateMdxSyntax(
    'WITH MEMBER [Measures].[TempRatio] AS 1 SELECT {[Measures].[TempRatio], [Measures].[Ghost]} ON COLUMNS FROM [Sales]',
    [SAMPLE_CUBE],
  )
  assert.equal(unknownMeasure.length, 1)
  assert.equal(unknownMeasure[0].severity, 'warning')
  assert.match(unknownMeasure[0].message, /\[Measures\]\.\[Ghost\]/)
})

test('getMdxHoverMarkdown resolves measure, cube, and dimension level details', () => {
  const line = 'SELECT {[Measures].[Unit Sales]} ON COLUMNS, {[Product].[Brand].Members} ON ROWS FROM [Sales]'
  const mHover = getMdxHoverMarkdown(line, line.indexOf('Unit Sales') + 2, [SAMPLE_CUBE])
  assert.ok(mHover?.includes('SUM(qty)'))

  const dHover = getMdxHoverMarkdown(line, line.indexOf('Brand') + 2, [SAMPLE_CUBE])
  assert.ok(dHover?.includes('product_id = id'))

  const cHover = getMdxHoverMarkdown(line, line.indexOf('[Sales]') + 2, [SAMPLE_CUBE])
  assert.ok(cHover?.includes('rolap_sales.fact_orders'))
  assert.ok(MDX_SNIPPETS.length >= 4)
})
