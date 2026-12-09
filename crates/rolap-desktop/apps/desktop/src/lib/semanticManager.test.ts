import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  deleteDimensionFromYaml,
  deleteLevelFromYaml,
  deleteMeasureFromYaml,
  findSemanticNodeLine,
  parseCubeYamlToMeta,
  updateCubeMetadataInYaml,
  upsertDimensionInYaml,
  upsertLevelInYaml,
  upsertMeasureInYaml,
} from './semanticManager.ts'

const SAMPLE_YAML = `# Header comment preserved
cube:
  name: Sales
  description: "Order-line-level sales facts."
  datasource: clickhouse_prod
  fact_table: sales.fact_order_lines
  grain: "one row per order line"

  measures:
    - name: Sales Amount
      column: net_amount
      aggregation: sum
    - name: Order Count
      column: order_id
      aggregation: count_distinct

  dimensions:
    - name: Product
      table: sales.dim_product
      join:
        fact_column: product_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Product
          levels:
            - name: Category
              column: category
            - name: Brand
              column: brand

  roles:
    - name: RegionalManager
      row_security:
        dimension: Product
        predicate: "true"
`

test('parseCubeYamlToMeta extracts cube, measures, dimensions, joins, and levels', () => {
  const cubes = parseCubeYamlToMeta(SAMPLE_YAML, 'schemas/examples/sales_cube.yaml')
  assert.equal(cubes.length, 1)
  const c = cubes[0]
  assert.equal(c.name, 'Sales')
  assert.equal(c.datasource, 'clickhouse_prod')
  assert.equal(c.fact_table, 'sales.fact_order_lines')
  assert.equal(c.measures.length, 2)
  assert.equal(c.measures[0].name, 'Sales Amount')
  assert.equal(c.dimensions.length, 1)
  assert.equal(c.dimensions[0].join?.fact_column, 'product_id')
  assert.equal(c.dimensions[0].hierarchies[0].levels.length, 2)
})

test('measure upsert & delete mutate measures block while preserving top comment, dimensions, and roles', () => {
  const added = upsertMeasureInYaml(SAMPLE_YAML, {
    name: 'Average Order Value',
    calculated: true,
    expression: '[Measures].[Sales Amount] / [Measures].[Order Count]',
    format_string: '$#,##0.00',
    folder: 'KPIs',
  })
  assert.equal(added.error, undefined)
  assert.ok(added.yaml.includes('# Header comment preserved'))
  assert.ok(added.yaml.includes('roles:\n    - name: RegionalManager'))

  const parsed = parseCubeYamlToMeta(added.yaml)
  assert.equal(parsed[0].measures.length, 3)
  assert.equal(parsed[0].measures[2].folder, 'KPIs')

  const renamed = upsertMeasureInYaml(
    added.yaml,
    {
      name: 'Avg Order Value',
      calculated: true,
      expression: '[Measures].[Sales Amount] / [Measures].[Order Count]',
    },
    'Average Order Value',
  )
  assert.equal(parseCubeYamlToMeta(renamed.yaml)[0].measures[2].name, 'Avg Order Value')

  const removed = deleteMeasureFromYaml(renamed.yaml, 'Avg Order Value')
  assert.equal(parseCubeYamlToMeta(removed.yaml)[0].measures.length, 2)
})

test('dimension & level mutations work on both populated and empty YAML files', () => {
  const withDim = upsertDimensionInYaml(SAMPLE_YAML, {
    name: 'OrderDate',
    degenerate: true,
    is_calendar: true,
    levels: [{ name: 'Year', column: 'order_ts', time_part: 'year' }],
  })
  assert.equal(withDim.error, undefined)
  let dims = parseCubeYamlToMeta(withDim.yaml)[0].dimensions
  assert.equal(dims.length, 2)
  assert.equal(dims[1].is_calendar, true)
  assert.equal(dims[1].hierarchies[0].levels[0].time_part, 'year')

  const withLvl = upsertLevelInYaml(withDim.yaml, 'OrderDate', {
    name: 'Month',
    column: 'order_ts',
    time_part: 'month',
  })
  dims = parseCubeYamlToMeta(withLvl.yaml)[0].dimensions
  assert.equal(dims[1].hierarchies[0].levels.length, 2)

  const afterDelLvl = deleteLevelFromYaml(withLvl.yaml, 'OrderDate', 'Month')
  dims = parseCubeYamlToMeta(afterDelLvl.yaml)[0].dimensions
  assert.equal(dims[1].hierarchies[0].levels.length, 1)

  const afterDelDim = deleteDimensionFromYaml(afterDelLvl.yaml, 'OrderDate')
  assert.equal(parseCubeYamlToMeta(afterDelDim.yaml)[0].dimensions.length, 1)

  // Empty scaffold YAML (measures: [] / dimensions: [])
  const scaffold = `cube:\n  name: Blank\n  fact_table: db.fact\n  measures: []\n  dimensions: []\n  roles: []\n`
  const m1 = upsertMeasureInYaml(scaffold, { name: 'Rev', column: 'amount', aggregation: 'sum' })
  assert.equal(parseCubeYamlToMeta(m1.yaml)[0].measures.length, 1)
})

test('updateCubeMetadataInYaml edits scalar cube metadata and findSemanticNodeLine locates lines', () => {
  const updated = updateCubeMetadataInYaml(SAMPLE_YAML, {
    name: 'RetailSales',
    datasource: 'starrocks_prod',
    fact_table: 'sales.fact_orders',
    grain: 'one row per invoice item',
    description: 'Updated description',
  })
  const parsed = parseCubeYamlToMeta(updated.yaml)
  assert.equal(parsed[0].name, 'RetailSales')
  assert.equal(parsed[0].datasource, 'starrocks_prod')
  assert.equal(parsed[0].grain, 'one row per invoice item')

  const cubeLine = findSemanticNodeLine(SAMPLE_YAML, { kind: 'cube', name: 'Sales' })
  const mLine = findSemanticNodeLine(SAMPLE_YAML, { kind: 'measure', name: 'Order Count' })
  const dLine = findSemanticNodeLine(SAMPLE_YAML, { kind: 'dimension', name: 'Product' })
  const lLine = findSemanticNodeLine(SAMPLE_YAML, {
    kind: 'level',
    name: 'Brand',
    parentDimension: 'Product',
  })
  assert.ok(cubeLine > 1 && cubeLine < mLine)
  assert.ok(mLine < dLine)
  assert.ok(dLine < lLine)
})
