import { test } from 'node:test'
import assert from 'node:assert/strict'
import { toFlowGraph, starLayout, hasOverlap } from './cube-graph-adapter.ts'

// Mirrors the CubeGraph JSON produced by rolap-desktop `get_cube_graph`
// (golden-tested in commands/schema.rs::cube_graph_golden_shape).
const SALES_GRAPH = {
  cubes: [
    {
      name: 'Sales',
      description: 'Order-line-level sales facts.',
      datasource: 'clickhouse_prod',
      fact_table: 'sales.fact_order_lines',
      grain: 'one row per order line',
      source_file: 'schemas/examples/sales_cube.yaml',
      measures: [
        { name: 'Sales Amount', column: 'net_amount', aggregation: 'sum', expression: null },
        { name: 'Order Count', column: 'order_id', aggregation: 'count_distinct', expression: null },
        {
          name: 'Average Order Value',
          column: null,
          aggregation: 'calculated',
          expression: '[Measures].[Sales Amount] / [Measures].[Order Count]',
        },
      ],
      dimensions: [
        {
          name: 'Product',
          table: 'sales.dim_product',
          ref: null,
          join: { fact_column: 'product_id', dim_column: 'id', relationship: 'many_to_one' },
          hierarchies: [
            { name: 'Product', levels: [{ name: 'Category', column: 'category' }] },
          ],
        },
        {
          name: 'Time',
          table: 'sales.dim_date',
          ref: null,
          join: { fact_column: 'order_date_id', dim_column: 'id', relationship: 'many_to_one' },
          hierarchies: [
            {
              name: 'Calendar',
              levels: [
                { name: 'Year', column: 'year' },
                { name: 'Quarter', column: 'quarter' },
              ],
            },
          ],
        },
      ],
      roles: [{ name: 'RegionalManager', description: null, row_security: { dimension: 'Product', predicate: 'true' } }],
    },
  ],
  notes: [],
}

test('one cube with two dimensions yields 3 nodes and 2 edges', () => {
  const g = toFlowGraph(SALES_GRAPH as never)
  assert.equal(g.nodes.length, 3, '1 fact + 2 dimensions')
  assert.equal(g.edges.length, 2, 'one join edge per dimension')

  const facts = g.nodes.filter((n) => n.type === 'fact')
  const dims = g.nodes.filter((n) => n.type === 'dimension')
  assert.equal(facts.length, 1)
  assert.equal(dims.length, 2)
})

test('fact node carries the cube name, fact table and measures', () => {
  const g = toFlowGraph(SALES_GRAPH as never)
  const fact = g.nodes.find((n) => n.type === 'fact')!
  assert.equal(fact.id, 'cube:Sales')
  assert.equal(fact.data.label, 'Sales')
  assert.equal(fact.data.factTable, 'sales.fact_order_lines')
  assert.equal(fact.data.measures?.length, 3)
  assert.equal(fact.data.grain, 'one row per order line')
})

test('calculated measure is flagged so the card can render it distinctly', () => {
  const g = toFlowGraph(SALES_GRAPH as never)
  const fact = g.nodes.find((n) => n.type === 'fact')!
  const calc = fact.data.measures!.find((m) => m.name === 'Average Order Value')!
  assert.equal(calc.calculated, true)
  assert.match(calc.expression ?? '', /Measures/)
})

test('dimension node carries table, join and hierarchy levels', () => {
  const g = toFlowGraph(SALES_GRAPH as never)
  // Dimension ids are cube-scoped: two cubes may both declare "Product".
  const dim = g.nodes.find((n) => n.id === 'dim:Sales.Product')!
  assert.ok(dim, 'expected cube-scoped dimension id dim:Sales.Product')
  assert.equal(dim.data.label, 'Product')
  assert.equal(dim.data.table, 'sales.dim_product')
  assert.equal(dim.data.join?.factColumn, 'product_id')
  assert.equal(dim.data.join?.dimColumn, 'id')
  assert.equal(dim.data.join?.relationship, 'many_to_one')
  assert.equal(dim.data.levels?.length, 1, 'one hierarchy, one level')
  assert.equal(dim.data.levels?.[0].name, 'Category')
})

test('same-named dimensions in different cubes get distinct ids', () => {
  const cube = (name: string) => ({
    name,
    fact_table: `db.f_${name}`,
    grain: 'g',
    measures: [],
    dimensions: [
      {
        name: 'Product',
        table: `db.dim_${name}`,
        join: { fact_column: 'product_id', dim_column: 'id', relationship: 'many_to_one' },
        hierarchies: [],
      },
    ],
    roles: [],
  })
  const g = toFlowGraph({ cubes: [cube('Sales'), cube('Inventory')], notes: [] } as never)
  const ids = g.nodes.filter((n) => n.type === 'dimension').map((n) => n.id).sort()
  assert.deepEqual(ids, ['dim:Inventory.Product', 'dim:Sales.Product'])
})

test('edge label and payload describe the join, oriented fact -> dimension', () => {
  const g = toFlowGraph(SALES_GRAPH as never)
  const e = g.edges.find((x) => x.target === 'dim:Sales.Product')!
  assert.equal(e.source, 'cube:Sales')
  assert.equal(e.target, 'dim:Sales.Product')
  assert.equal(e.label, 'many_to_one')
  assert.equal(e.data.factColumn, 'product_id')
  assert.equal(e.data.dimColumn, 'id')
})

test('conformed dimension via ref is labelled as such and has no table', () => {
  const g = toFlowGraph({
    cubes: [
      {
        ...(SALES_GRAPH as never as { cubes: Record<string, unknown>[] }).cubes[0],
        dimensions: [
          {
            name: 'Geo',
            table: null,
            ref: 'shared/dimensions/geo.yaml',
            join: { fact_column: 'region_id', dim_column: 'id', relationship: 'many_to_one' },
            hierarchies: [],
          },
        ],
      },
    ],
    notes: [],
  } as never)
  const dim = g.nodes.find((n) => n.type === 'dimension')!
  assert.equal(dim.data.ref, 'shared/dimensions/geo.yaml')
  assert.equal(dim.data.table ?? null, null)
})

test('star layout centres the fact and rings the dimensions without overlap', () => {
  const g = toFlowGraph(SALES_GRAPH as never)
  const positions = starLayout(g.nodes, { radius: 260, center: { x: 0, y: 0 } })
  const fact = positions.get('cube:Sales')!
  assert.equal(fact.x, 0)
  assert.equal(fact.y, 0)

  const dims = [...positions.entries()].filter(([id]) => id.startsWith('dim:'))
  assert.equal(dims.length, 2)
  for (const [, p] of dims) {
    const dist = Math.hypot(p.x, p.y)
    assert.ok(Math.abs(dist - 260) < 1, `dimension should sit on the ring, got ${dist}`)
  }
  assert.equal(hasOverlap([...positions.entries()].map(([id, p]) => ({ id, ...p }))), false)
})

test('star layout spreads N dimensions evenly with no node collisions', () => {
  const dims = Array.from({ length: 7 }, (_, i) => ({
    id: `dim:D${i}`,
    type: 'dimension' as const,
    position: { x: 0, y: 0 },
    data: { label: `D${i}` },
  }))
  const g = {
    nodes: [
      { id: 'cube:C', type: 'fact' as const, position: { x: 0, y: 0 }, data: { label: 'C' } },
      ...dims,
    ],
    edges: [],
  }
  const positioned = [...starLayout(g.nodes, { radius: 300, center: { x: 0, y: 0 } }).entries()].map(
    ([id, p]) => ({ id, ...p }),
  )
  assert.equal(positioned.length, 8)
  assert.equal(hasOverlap(positioned), false)
})

test('empty graph is handled without throwing', () => {
  const g = toFlowGraph({ cubes: [], notes: [] } as never)
  assert.equal(g.nodes.length, 0)
  assert.equal(g.edges.length, 0)
  assert.equal(starLayout(g.nodes, { radius: 100, center: { x: 0, y: 0 } }).size, 0)
})
