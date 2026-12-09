import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import {
  classifyRawColumn,
  generateCubeYaml,
  humanizeIdentifier,
  inferTimePart,
  parseManualColumns,
  parseSqlSelectToDraft,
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

  it('validates draft rules and emits compliant cube YAML including OLAP shorthands', () => {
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
          folder: 'Revenue',
          offset: '-1 year',
          offsetKey: 'py_date_id',
          excludeDimensions: ['Channel'],
          semiAdditive: 'last_non_empty',
        },
        {
          id: 'm2',
          name: 'Helper Cost',
          column: 'cost',
          aggregation: 'sum',
          formatString: '#,###.00',
          calculated: false,
          expression: '',
          folder: 'Costs',
          hidden: true,
        },
        {
          id: 'm3',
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
          isCalendar: true,
          pyDayColumn: 'py_date_id',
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
    assert.match(yaml, /folder: Revenue/)
    assert.match(yaml, /hidden: true/)
    assert.match(yaml, /offset: -1 year/)
    assert.match(yaml, /offset_key: py_date_id/)
    assert.match(yaml, /exclude_dimensions: \[Channel\]/)
    assert.match(yaml, /semi_additive: last_non_empty/)
    assert.match(yaml, /is_calendar: true/)
    assert.match(yaml, /py_day_column: py_date_id/)
    assert.match(yaml, /calculated: true/)
    assert.match(yaml, /fact_column: customer_id/)
    assert.match(yaml, /- name: Channel\n\s+hierarchies:/)
    assert.match(yaml, /roles: \[\]/)
  })

  it('rejects invalid offset syntax or unknown excluded dimensions in validateWizardDraft', () => {
    const bad = validateWizardDraft({
      name: 'Fin',
      description: '',
      datasource: 'ch',
      factTable: 'fin.gl',
      grain: 'row',
      defaultMeasure: 'Bal',
      filePath: 'schemas/fin_cube.yaml',
      measures: [
        {
          id: 'm1',
          name: 'Bal',
          column: 'bal',
          aggregation: 'sum',
          formatString: '#,###',
          calculated: false,
          expression: '',
          offset: 'last_year',
          excludeDimensions: ['Ghost.Level'],
          semiAdditive: 'last_non_empty',
        },
      ],
      dimensions: [],
    })
    assert.equal(bad.valid, false)
    assert.ok(bad.errors.some((e) => e.includes('offset')))
    assert.ok(bad.errors.some((e) => e.includes('semi_additive')))
    assert.ok(bad.errors.some((e) => e.includes('Ghost.Level')))
  })

  it('parses a SQL SELECT query with joins and aggregates into a Cube draft', () => {
    const sql = `
      -- Sample analytical query
      SELECT
        p.category AS ProductCategory,
        f.sales_channel,
        f.order_date,
        SUM(f.net_amount) AS net_revenue,
        COUNT(DISTINCT f.order_id) AS unique_orders
      FROM starrocks_db.fact_orders f
      LEFT JOIN starrocks_db.dim_product p ON f.product_id = p.id
      WHERE f.order_date >= '2025-01-01'
      GROUP BY p.category, f.sales_channel, f.order_date
    `
    const { draft, warnings } = parseSqlSelectToDraft(sql, { datasource: 'starrocks_prod' })
    assert.equal(draft.factTable, 'starrocks_db.fact_orders')
    assert.equal(draft.datasource, 'starrocks_prod')
    assert.equal(draft.measures.length, 2)
    assert.equal(draft.measures[0].name, 'Net Revenue')
    assert.equal(draft.measures[0].column, 'net_amount')
    assert.equal(draft.measures[0].aggregation, 'sum')
    assert.equal(draft.measures[1].name, 'Unique Orders')
    assert.equal(draft.measures[1].aggregation, 'count_distinct')

    assert.ok(draft.dimensions.some((d) => d.table === 'starrocks_db.dim_product' && d.factColumn === 'product_id' && d.dimColumn === 'id'))
    assert.ok(draft.dimensions.some((d) => d.degenerate && d.levels.some((l) => l.column === 'sales_channel')))
    assert.ok(draft.dimensions.some((d) => d.degenerate && d.isCalendar && d.levels.some((l) => l.timePart === 'day')))
    assert.ok(warnings.some((w) => w.includes('WHERE')))
  })

  it('parses WITH CTEs, multi-key JOINs, DATE_TRUNC, CASE WHEN, and ratio measures via SQL AST parser', () => {
    const complexSql = `
      WITH paid_orders AS (
        SELECT
          o.order_id,
          o.store_id,
          o.tenant_id,
          o.order_date,
          o.net_amount,
          o.gross_profit
        FROM analytics.fact_orders o
        WHERE o.status = 'paid'
      )
      SELECT
        s.region AS store_region,
        DATE_TRUNC('month', c.order_date) AS order_month,
        CASE WHEN c.net_amount > 500 THEN 'Enterprise' ELSE 'Standard' END AS deal_tier,
        SUM(CASE WHEN c.net_amount > 0 THEN c.net_amount ELSE 0 END) AS paid_revenue,
        SUM(c.gross_profit) / NULLIF(SUM(c.net_amount), 0) AS margin_ratio
      FROM paid_orders c
      INNER JOIN analytics.dim_store s
        ON (c.tenant_id = s.tenant_id AND c.store_id = s.store_id)
      GROUP BY 1, 2, 3
    `

    const { draft, warnings } = parseSqlSelectToDraft(complexSql, { datasource: 'ch_prod' })
    assert.equal(draft.factTable, 'analytics.fact_orders')
    assert.equal(draft.datasource, 'ch_prod')

    const validation = validateWizardDraft(draft)
    assert.equal(validation.valid, true, validation.errors.join('; '))

    // Base measures + calculated ratio measure
    assert.ok(draft.measures.some((m) => !m.calculated && m.name === 'Paid Revenue' && m.column === 'net_amount' && m.aggregation === 'sum'))
    assert.ok(draft.measures.some((m) => !m.calculated && m.column === 'gross_profit' && m.aggregation === 'sum'))
    const calc = draft.measures.find((m) => m.calculated && m.name === 'Margin Ratio')
    assert.ok(calc)
    assert.ok(calc.expression.includes('[Measures].'))
    assert.ok(calc.expression.includes('/'))

    // Multi-key JOIN dimension + DATE_TRUNC month calendar dimension + CASE tier dimension
    assert.ok(draft.dimensions.some((d) => d.table === 'analytics.dim_store' && d.factColumn === 'tenant_id' && d.dimColumn === 'tenant_id'))
    assert.ok(draft.dimensions.some((d) => d.isCalendar && d.levels.some((l) => l.column === 'order_date' && l.timePart === 'month')))
    assert.ok(draft.dimensions.some((d) => d.degenerate && d.levels.some((l) => l.column === 'net_amount' && l.name === 'Deal Tier')))

    assert.ok(warnings.some((w) => w.includes("Resolved CTE 'paid_orders'")))
    assert.ok(warnings.some((w) => w.includes('Multi-key JOIN')))
    assert.ok(warnings.some((w) => w.includes('Conditional CASE')))
  })

  it('unwraps derived FROM subqueries and arithmetic aggregates without failing draft validation', () => {
    const subSql = `
      SELECT
        EXTRACT(YEAR FROM sub.order_ts) AS order_year,
        SUM(sub.qty * sub.unit_price) AS gross_sales
      FROM (
        SELECT order_ts, qty, unit_price FROM ecommerce.order_lines
      ) sub
      GROUP BY 1
    `
    const { draft, warnings } = parseSqlSelectToDraft(subSql, { datasource: 'doris_prod', name: 'OrderLines' })
    assert.equal(draft.name, 'OrderLines')
    assert.equal(draft.factTable, 'ecommerce.order_lines')
    assert.equal(draft.measures[0].name, 'Gross Sales')
    assert.equal(draft.measures[0].aggregation, 'sum')
    assert.ok(draft.dimensions.some((d) => d.isCalendar && d.levels.some((l) => l.timePart === 'year')))
    assert.ok(warnings.some((w) => w.includes('Unwrapped derived subquery')))
    assert.ok(warnings.some((w) => w.includes('Arithmetic expression')))
    assert.equal(validateWizardDraft(draft).valid, true)
  })
})

