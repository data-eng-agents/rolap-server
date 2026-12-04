import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  buildSemanticCompletionItems,
  buildStarterMdxForCube,
  escapeMdxBracket,
  formatCubeMdx,
  formatDimensionLevelMdx,
  formatMeasureMdx,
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
