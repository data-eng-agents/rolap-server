import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  buildCubeExplorerTree,
  collectExpandableCubeIds,
  defaultExpandedCubeIds,
  filterCubeTree,
} from './cubeExplorer.ts'
import type { CubeMeta } from './mdxLanguage.ts'

const CUBES: CubeMeta[] = [
  {
    name: 'Sales',
    datasource: 'starrocks_prod',
    fact_table: 'rolap_sales.fact_orders',
    measures: [
      { name: 'Revenue', column: 'net_amount', aggregation: 'sum' },
      { name: 'Orders', column: 'order_id', aggregation: 'count_distinct' },
    ],
    dimensions: [
      {
        name: 'OrderChannel',
        table: null,
        join: null,
        hierarchies: [
          {
            name: 'OrderChannel',
            levels: [{ name: 'Channel', column: 'sales_channel' }],
          },
        ],
      },
      {
        name: 'Time',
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
  },
]

test('buildCubeExplorerTree builds hierarchical Cube -> Measures & Dimensions -> Hierarchies -> Levels', () => {
  const tree = buildCubeExplorerTree(CUBES)
  assert.equal(tree.length, 1)
  const cube = tree[0]
  assert.equal(cube.kind, 'cube')
  assert.equal(cube.label, 'Sales')
  assert.equal(cube.subtitle, 'starrocks_prod · rolap_sales.fact_orders')
  assert.ok(cube.starterMdx?.includes('FROM [Sales]'))
  assert.equal(cube.meta?.measureCount, 2)
  assert.equal(cube.meta?.dimensionCount, 2)

  const [measuresSec, dimsSec] = cube.children
  assert.equal(measuresSec.label, 'Measures')
  assert.equal(measuresSec.subtitle, '2')
  assert.equal(measuresSec.children[0].mdxSnippet, '[Measures].[Revenue]')
  assert.equal(measuresSec.children[0].subtitle, 'sum · net_amount')
  assert.equal(measuresSec.children[0].meta?.aggregation, 'sum')

  assert.equal(dimsSec.label, 'Dimensions')
  assert.equal(dimsSec.subtitle, '2')
  const channelDim = dimsSec.children[0]
  assert.equal(channelDim.subtitle, 'degenerate')
  const level = channelDim.children[0].children[0]
  assert.equal(level.label, 'Channel')
  assert.equal(level.mdxSnippet, '[OrderChannel].[Channel].Members')
  assert.equal(level.meta?.parentDimension, 'OrderChannel')

  const timeLevel = dimsSec.children[1].children[0].children[0]
  assert.equal(timeLevel.subtitle, 'order_ts · year')
  assert.equal(timeLevel.mdxSnippet, '[Time].[Calendar].[Year].Members')
})

test('filterCubeTree preserves ancestor path for deep level match, empties on miss, and supports kindFilter', () => {
  const tree = buildCubeExplorerTree(CUBES)
  const match = filterCubeTree(tree, 'sales_channel')
  assert.equal(match.length, 1)
  assert.equal(match[0].label, 'Sales')
  assert.equal(match[0].children.length, 1)
  assert.equal(match[0].children[0].label, 'Dimensions')
  assert.equal(match[0].children[0].children[0].label, 'OrderChannel')

  const measuresOnly = filterCubeTree(tree, '', 'measures')
  assert.equal(measuresOnly[0].children.length, 1)
  assert.equal(measuresOnly[0].children[0].label, 'Measures')

  const dimsOnly = filterCubeTree(tree, '', 'dimensions')
  assert.equal(dimsOnly[0].children.length, 1)
  assert.equal(dimsOnly[0].children[0].label, 'Dimensions')

  assert.deepEqual(filterCubeTree(tree, 'does-not-exist'), [])
})

test('defaultExpandedCubeIds and collectExpandableCubeIds cover default and expand-all scopes', () => {
  const tree = buildCubeExplorerTree(CUBES)
  const ids = defaultExpandedCubeIds(tree)
  assert.equal(ids.has(tree[0].id), true)
  assert.equal(ids.has(tree[0].children[0].id), true)
  assert.equal(ids.has(tree[0].children[1].id), true)

  const allIds = collectExpandableCubeIds(tree)
  assert.ok(allIds.size >= 5)
})

test('buildCubeExplorerTree groups measures into folders and respects includeHidden option', () => {
  const foldered: CubeMeta[] = [
    {
      name: 'Finance',
      datasource: 'clickhouse_prod',
      fact_table: 'fin.gl',
      measures: [
        { name: 'Net Sales', column: 'sales', aggregation: 'sum', folder: 'Revenue' },
        { name: 'Base CostHelper', column: 'cost', aggregation: 'sum', folder: 'Costs', hidden: true },
        { name: 'Gross Margin', column: 'margin', aggregation: 'sum', offset: '-1 year', semi_additive: 'last_non_empty' },
      ],
      dimensions: [],
    },
  ]

  const hiddenOmitted = buildCubeExplorerTree(foldered)
  const measuresSec = hiddenOmitted[0].children[0]
  assert.equal(measuresSec.subtitle, '2 (+1 hidden)')
  assert.equal(measuresSec.children[0].kind, 'section')
  assert.equal(measuresSec.children[0].label, 'Revenue')
  assert.equal(measuresSec.children[0].children[0].label, 'Net Sales')
  assert.equal(measuresSec.children[1].label, 'Gross Margin')

  const withHidden = buildCubeExplorerTree(foldered, { includeHidden: true })
  const measuresAll = withHidden[0].children[0]
  assert.equal(measuresAll.subtitle, '3')
  const costsFolder = measuresAll.children.find((n) => n.label === 'Costs')
  assert.ok(costsFolder)
  assert.equal(costsFolder.children[0].label, 'Base CostHelper')
  assert.ok(costsFolder.children[0].subtitle?.includes('hidden'))
})
