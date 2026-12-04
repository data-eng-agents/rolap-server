import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import {
  classifyRawColumn,
  generateCubeYaml,
  humanizeIdentifier,
  inferTimePart,
  parseManualColumns,
  suggestCubeName,
  suggestJoinColumns,
  suggestLevelsFromColumns,
  suggestMeasureFromColumn,
  suggestSchemaFilePath,
  validateWizardDraft,
  type RawColumnInfo,
  type WizardCubeDraft,
} from './cubeWizard.ts'

describe('cubeWizard helpers', () => {
  it('humanizes table and column identifiers cleanly', () => {
    assert.equal(humanizeIdentifier('foodmart.sales_fact_1997'), 'Sales Fact 1997')
    assert.equal(humanizeIdentifier('dim_customer'), 'Customer')
    assert.equal(humanizeIdentifier('customer_id'), 'Customer ID')
    assert.equal(suggestCubeName('foodmart.sales_fact_1997'), 'Sales')
    assert.equal(suggestCubeName('sales.fact_order_lines'), 'Order')
    assert.equal(suggestSchemaFilePath('RetailSales'), 'schemas/retail_sales_cube.yaml')
  })

  it('classifies ClickHouse, Iceberg, and StarRocks types including Nullable wrappers', () => {
    assert.equal(
      classifyRawColumn({ name: 'store_sales', data_type: 'Nullable(Decimal(10, 4))', nullable: true, is_key: false }),
      'numeric',
    )
    assert.equal(
      classifyRawColumn({ name: 'order_ts', data_type: 'timestamp', nullable: false, is_key: false }),
      'time',
    )
    assert.equal(
      classifyRawColumn({ name: 'product_id', data_type: 'Int64', nullable: false, is_key: true }),
      'id',
    )
    assert.equal(
      classifyRawColumn({ name: 'is_active', data_type: 'boolean', nullable: false, is_key: false }),
      'boolean',
    )
    assert.equal(
      classifyRawColumn({ name: 'brand_name', data_type: 'LowCardinality(String)', nullable: false, is_key: false }),
      'text',
    )
  })

  it('suggests sensible measures for numeric, integer, and ID columns', () => {
    const amount = suggestMeasureFromColumn({
      name: 'store_sales',
      data_type: 'Decimal(10, 4)',
      nullable: false,
      is_key: false,
    })
    assert.equal(amount.name, 'Store Sales')
    assert.equal(amount.aggregation, 'sum')
    assert.equal(amount.formatString, '#,###.00')

    const countDistinct = suggestMeasureFromColumn({
      name: 'order_id',
      data_type: 'BIGINT',
      nullable: false,
      is_key: true,
    })
    assert.equal(countDistinct.name, 'Order Count')
    assert.equal(countDistinct.aggregation, 'count_distinct')
    assert.equal(countDistinct.formatString, '#,###')
  })

  it('detects join columns between fact and dimension tables across naming conventions', () => {
    const factCols: RawColumnInfo[] = [
      { name: 'order_id', data_type: 'BIGINT', nullable: false, is_key: true },
      { name: 'product_id', data_type: 'BIGINT', nullable: false, is_key: false },
      { name: 'store_id', data_type: 'INT', nullable: false, is_key: false },
      { name: 'net_amount', data_type: 'DECIMAL(12,2)', nullable: false, is_key: false },
    ]
    const productCols: RawColumnInfo[] = [
      { name: 'id', data_type: 'BIGINT', nullable: false, is_key: true },
      { name: 'category', data_type: 'VARCHAR', nullable: false, is_key: false },
      { name: 'product_name', data_type: 'VARCHAR', nullable: false, is_key: false },
    ]
    const storeCols: RawColumnInfo[] = [
      { name: 'store_id', data_type: 'INT', nullable: false, is_key: true },
      { name: 'store_country', data_type: 'VARCHAR', nullable: false, is_key: false },
      { name: 'store_city', data_type: 'VARCHAR', nullable: false, is_key: false },
    ]

    assert.deepEqual(suggestJoinColumns(factCols, productCols, 'sales.dim_product'), {
      factColumn: 'product_id',
      dimColumn: 'id',
    })
    assert.deepEqual(suggestJoinColumns(factCols, storeCols, 'foodmart.store'), {
      factColumn: 'store_id',
      dimColumn: 'store_id',
    })
  })

  it('orders suggested hierarchy levels from coarse to fine and infers time parts', () => {
    const storeCols: RawColumnInfo[] = [
      { name: 'store_id', data_type: 'INT', nullable: false, is_key: true },
      { name: 'store_name', data_type: 'VARCHAR', nullable: false, is_key: false },
      { name: 'store_city', data_type: 'VARCHAR', nullable: false, is_key: false },
      { name: 'store_country', data_type: 'VARCHAR', nullable: false, is_key: false },
      { name: 'updated_at', data_type: 'TIMESTAMP', nullable: false, is_key: false },
    ]
    const levels = suggestLevelsFromColumns(storeCols, 'store_id')
    assert.deepEqual(
      levels.map((l) => l.column),
      ['store_country', 'store_city', 'store_name'],
    )
    assert.equal(inferTimePart('the_year', 'Int32'), 'year')
    assert.equal(inferTimePart('order_date', 'Date'), 'day')
  })

  it('parses manual column specs while preserving commas inside Decimal(p,s)', () => {
    const parsed = parseManualColumns(
      'order_id:Int64, net_amount:Decimal(12,2); order_date Date\nstatus:VARCHAR',
    )
    assert.equal(parsed.length, 4)
    assert.deepEqual(
      parsed.map((c) => [c.name, c.data_type, c.is_key]),
      [
        ['order_id', 'Int64', true],
        ['net_amount', 'Decimal(12,2)', false],
        ['order_date', 'Date', false],
        ['status', 'VARCHAR', false],
      ],
    )
  })

  it('validates draft rules and emits compliant cube YAML', () => {
    const draft: WizardCubeDraft = {
      name: 'Sales',
      description: 'Order facts',
      datasource: 'duckdb_iceberg',
      factTable: 'sales.orders',
      grain: 'one row per order line',
      defaultMeasure: 'Line Total',
      filePath: 'schemas/sales_cube.yaml',
      measures: [
        {
          id: 'm1',
          name: 'Line Total',
          column: 'line_total',
          aggregation: 'sum',
          formatString: '#,###.00',
          calculated: false,
          expression: '',
        },
        {
          id: 'm2',
          name: 'Avg Ticket',
          column: '',
          aggregation: 'sum',
          formatString: '#,###.00',
          calculated: true,
          expression: '[Measures].[Line Total] / 2',
        },
      ],
      dimensions: [
        {
          id: 'd1',
          name: 'Customer',
          table: 'sales.customers',
          degenerate: false,
          factColumn: 'customer_id',
          dimColumn: 'customer_id',
          relationship: 'many_to_one',
          hierarchyName: 'Customer',
          levels: [
            { id: 'l1', name: 'Country', column: 'country', timePart: '' },
            { id: 'l2', name: 'City', column: 'city', timePart: '' },
          ],
        },
        {
          id: 'd2',
          name: 'Channel',
          table: '',
          degenerate: true,
          factColumn: '',
          dimColumn: '',
          relationship: 'many_to_one',
          hierarchyName: 'Channel',
          levels: [{ id: 'l3', name: 'Channel', column: 'channel', timePart: '' }],
        },
      ],
    }

    const validation = validateWizardDraft(draft)
    assert.equal(validation.valid, true)
    assert.equal(validation.errors.length, 0)

    const yaml = generateCubeYaml(draft)
    assert.match(yaml, /^cube:\n\s+name: Sales/m)
    assert.match(yaml, /datasource: duckdb_iceberg/)
    assert.match(yaml, /fact_table: sales\.orders/)
    assert.match(yaml, /default_measure: Line Total/)
    assert.match(yaml, /aggregation: sum/)
    assert.match(yaml, /calculated: true/)
    assert.match(yaml, /fact_column: customer_id/)
    assert.match(yaml, /- name: Channel\n\s+hierarchies:/)
    assert.match(yaml, /roles: \[\]/)
  })
})
