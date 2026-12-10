import assert from 'node:assert/strict'
import { describe, it } from 'node:test'

import { analyzeMdxOffline } from './explainMdx.ts'
import type { CubeMeta } from './mdxLanguage.ts'

describe('explainMdx', () => {
  const sampleCube: CubeMeta = {
    name: 'Sales',
    fact_table: 'sales.fact_orders',
    aggregate_tables: [
      {
        table: 'sales.agg_category_daily',
        grain_dimensions: ['Product'],
        measures: ['Unit Sales'],
      },
    ],
    measures: [{ name: 'Unit Sales', column: 'unit_sales', aggregation: 'sum' }],
    dimensions: [
      {
        name: 'Product',
        table: 'sales.dim_product',
        hierarchies: [{ name: 'Product', levels: [{ name: 'Category', column: 'category' }] }],
      },
    ],
  }

  it('detects matching aggregate table routing cleanly in offline preview', () => {
    const res = analyzeMdxOffline(
      'SELECT {[Measures].[Unit Sales]} ON COLUMNS, {[Product].[Category].Members} ON ROWS FROM [Sales]',
      [sampleCube],
    )
    assert.equal(res.used_aggregate_table, true)
    assert.equal(res.effective_table, 'sales.agg_category_daily')
    assert.equal(res.stages.length, 4)
  })

  it('falls back to base fact table when time window function disables pre-agg bypass', () => {
    const res = analyzeMdxOffline(
      'WITH MEMBER [Measures].[YTD Sales] AS YTD([Measures].[Unit Sales]) SELECT {[Measures].[YTD Sales]} ON COLUMNS, {[Product].[Category].Members} ON ROWS FROM [Sales]',
      [sampleCube],
    )
    assert.equal(res.used_aggregate_table, false)
    assert.equal(res.effective_table, 'sales.fact_orders')
  })
})
