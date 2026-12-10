import assert from 'node:assert/strict'
import { describe, it } from 'node:test'

import { parseCubeYamlToMeta } from './semanticManager.ts'
import {
  buildDesignerGraph,
  deleteAggregateTableInYaml,
  setCubeFinalRequiredInYaml,
  updateDimensionJoinInYaml,
  upsertAggregateTableInYaml,
  validateDesignerTopology,
} from './visualDesigner.ts'

const SNOWFLAKE_BRIDGE_YAML = `cube:
  name: RetailSales
  datasource: clickhouse_prod
  fact_table: retail.fact_sales
  grain: "one row per receipt line"
  final_required: true
  measures:
    - name: Net Revenue
      column: net_amount
      aggregation: sum
  dimensions:
    - name: Category
      table: retail.dim_category
      join:
        fact_column: category_id
        dim_column: id
        relationship: many_to_one
    - name: Brand
      table: retail.dim_brand
      parent_dimension: Category
      join:
        fact_column: category_id
        dim_column: id
        relationship: many_to_one
    - name: Tag
      table: retail.dim_tag
      bridge:
        bridge_table: retail.bridge_sale_tags
        bridge_fact_column: sale_id
        bridge_dim_column: tag_id
        dim_column: id
        weight_column: weight_factor
  aggregate_tables:
    - table: retail.agg_category_daily
      grain_dimensions:
        - Category
      measures:
        - Net Revenue
`

describe('visualDesigner', () => {
  it('parses snowflake parent_dimension, bridge M:M join, final_required, and aggregate_tables cleanly', () => {
    const cubes = parseCubeYamlToMeta(SNOWFLAKE_BRIDGE_YAML)
    assert.equal(cubes.length, 1)
    const c = cubes[0]
    assert.equal(c.final_required, true)
    assert.equal(c.dimensions[1].parent_dimension, 'Category')
    assert.equal(c.dimensions[2].bridge?.bridge_table, 'retail.bridge_sale_tags')
    assert.equal(c.dimensions[2].bridge?.weight_column, 'weight_factor')
    assert.equal(c.aggregate_tables?.length, 1)
    assert.equal(c.aggregate_tables?.[0].table, 'retail.agg_category_daily')

    const graph = buildDesignerGraph(cubes)
    assert.equal(graph.issues.length, 0)
    assert.ok(graph.nodes.some((n) => n.kind === 'fact' && n.finalRequired === true))
    assert.ok(graph.nodes.some((n) => n.kind === 'snowflake' && n.label === 'Brand'))
    assert.ok(graph.nodes.some((n) => n.kind === 'aggregate' && n.label === 'retail.agg_category_daily'))
    assert.ok(graph.edges.some((e) => e.kind === 'bridge' && e.label.includes('weight_factor')))
    assert.ok(graph.edges.some((e) => e.kind === 'snowflake' && e.source === 'dim::Category'))
  })

  it('detects snowflake parent_dimension cycles', () => {
    const issues = validateDesignerTopology({
      name: 'Cyclic',
      fact_table: 'fact',
      measures: [],
      dimensions: [
        { name: 'A', parent_dimension: 'B', hierarchies: [] },
        { name: 'B', parent_dimension: 'A', hierarchies: [] },
      ],
    })
    assert.ok(issues.some((i) => i.severity === 'error' && i.message.includes('Cycle detected')))
  })

  it('round-trips final_required, aggregate_tables, and bridge mutations in YAML', () => {
    const toggled = setCubeFinalRequiredInYaml(SNOWFLAKE_BRIDGE_YAML, false)
    assert.equal(parseCubeYamlToMeta(toggled.yaml)[0].final_required, false)

    const addedAgg = upsertAggregateTableInYaml(toggled.yaml, {
      table: 'retail.agg_brand_monthly',
      grain_dimensions: ['Brand'],
      measures: ['Net Revenue'],
    })
    assert.equal(parseCubeYamlToMeta(addedAgg.yaml)[0].aggregate_tables?.length, 2)

    const delAgg = deleteAggregateTableInYaml(addedAgg.yaml, 'retail.agg_category_daily')
    assert.equal(parseCubeYamlToMeta(delAgg.yaml)[0].aggregate_tables?.length, 1)
    assert.equal(parseCubeYamlToMeta(delAgg.yaml)[0].aggregate_tables?.[0].table, 'retail.agg_brand_monthly')

    const updatedBridge = updateDimensionJoinInYaml(delAgg.yaml, 'Tag', {
      bridge: {
        bridge_table: 'retail.bridge_receipt_tags',
        bridge_fact_column: 'receipt_id',
        bridge_dim_column: 'tag_id',
        dim_column: 'id',
        weight_column: 'alloc_pct',
      },
    })
    const reloadedTag = parseCubeYamlToMeta(updatedBridge.yaml)[0].dimensions.find((d) => d.name === 'Tag')
    assert.equal(reloadedTag?.bridge?.bridge_table, 'retail.bridge_receipt_tags')
    assert.equal(reloadedTag?.bridge?.weight_column, 'alloc_pct')
  })
})
