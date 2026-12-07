import assert from 'node:assert/strict'
import { describe, it } from 'node:test'

import {
  buildCrossTabMatrix,
  buildDrillthroughMdx,
  buildOdcDocument,
  buildPivotCsv,
  buildPivotMdx,
  buildXlsxBytes,
  decodePivotShareState,
  encodePivotShareState,
  type PivotZoneConfig,
} from './pivotMatrix.ts'

describe('pivotMatrix', () => {
  const sampleConfig: PivotZoneConfig = {
    catalog: 'FoodMart',
    cube: 'Sales',
    rows: [{ dimension: 'Store', level: 'Country' }],
    columns: [{ dimension: 'Time', level: 'Year' }],
    values: ['Unit Sales'],
    filters: [{ member: '[Product].[Brand].[Acme]' }],
  }

  it('builds valid Pivot MDX with NON EMPTY CrossJoin and slicer filters', () => {
    const mdx = buildPivotMdx(sampleConfig)
    assert.equal(
      mdx,
      'SELECT NON EMPTY CrossJoin({[Measures].[Unit Sales]}, [Time].[Year].Members) ON COLUMNS, NON EMPTY [Store].[Country].Members ON ROWS FROM [Sales] WHERE [Product].[Brand].[Acme]',
    )
  })

  it('builds governed DRILLTHROUGH MDX anchored to clicked coordinates and filters', () => {
    const dt = buildDrillthroughMdx(
      sampleConfig,
      ['[Store].[Country].[USA]', '[Time].[Year].[1997]'],
      500,
    )
    assert.equal(
      dt,
      'DRILLTHROUGH MAXROWS 500 SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales] WHERE ([Product].[Brand].[Acme], [Store].[Country].[USA], [Time].[Year].[1997])',
    )
  })

  it('reshapes flat tabular output into a 2D cross-tab matrix with totals', () => {
    const matrix = buildCrossTabMatrix(
      [
        { name: 'Store_Country', type: 'string' },
        { name: 'Time_Year', type: 'string' },
        { name: 'Unit_Sales', type: 'number' },
      ],
      [
        ['USA', '1997', 120],
        ['USA', '1998', 80],
        ['Canada', '1997', 45],
      ],
      sampleConfig,
    )

    assert.equal(matrix.rowHeaders.length, 2)
    assert.equal(matrix.colHeaders.length, 2)
    assert.deepEqual(matrix.rowHeaders.map((r) => r.labels[0]), ['USA', 'Canada'])
    assert.deepEqual(matrix.colHeaders.map((c) => c.displayLabel), ['1997', '1998'])
    assert.deepEqual(matrix.cells, [
      [120, 80],
      [45, null],
    ])
    assert.deepEqual(matrix.rowTotals, [200, 45])
    assert.deepEqual(matrix.colTotals, [165, 80])
    assert.equal(matrix.grandTotal, 245)
  })

  it('exports RFC 4180 CSV with totals row and column', () => {
    const matrix = buildCrossTabMatrix(
      [
        { name: 'Brand', type: 'string' },
        { name: 'Unit Sales', type: 'number' },
      ],
      [
        ['Buchanan', 286],
        ['Flair, Inc.', 152],
      ],
      {
        cube: 'Sales',
        rows: [{ dimension: 'Product', level: 'Brand' }],
        columns: [],
        values: ['Unit Sales'],
        filters: [],
      },
    )

    const csv = buildPivotCsv(matrix)
    assert.equal(
      csv,
      'Brand,Unit Sales\r\nBuchanan,286\r\n"Flair, Inc.",152\r\nTotal,438',
    )
  })

  it('emits an MSOLAP .odc document targeting the /xmla endpoint', () => {
    const odc = buildOdcDocument({
      serverUrl: 'http://127.0.0.1:8081/',
      catalog: 'FoodMart',
      cube: 'Sales',
    })
    assert.ok(odc.includes('Provider=MSOLAP'))
    assert.ok(odc.includes('Data Source=http://127.0.0.1:8081/xmla'))
    assert.ok(odc.includes('Initial Catalog=FoodMart'))
    assert.ok(odc.includes('<odc:CommandText>Sales</odc:CommandText>'))
  })

  it('builds a binary OOXML .xlsx zip archive containing numeric worksheet cells', () => {
    const matrix = buildCrossTabMatrix(
      [
        { name: 'Brand', type: 'string' },
        { name: 'Unit Sales', type: 'number' },
      ],
      [
        ['Buchanan', 286],
        ['Flair', 152],
      ],
      {
        cube: 'Sales',
        rows: [{ dimension: 'Product', level: 'Brand' }],
        columns: [],
        values: ['Unit Sales'],
        filters: [],
      },
    )

    const bytes = buildXlsxBytes({ sheetName: 'Sales Pivot', matrix })
    // Starts with PK\x03\x04 local file header signature.
    assert.equal(bytes[0], 0x50)
    assert.equal(bytes[1], 0x4b)
    assert.equal(bytes[2], 0x03)
    assert.equal(bytes[3], 0x04)

    // Contains EOCD signature near tail.
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
    assert.equal(view.getUint32(bytes.length - 22, true), 0x06054b50)

    const ascii = new TextDecoder().decode(bytes)
    assert.ok(ascii.includes('[Content_Types].xml'))
    assert.ok(ascii.includes('xl/worksheets/sheet1.xml'))
    assert.ok(ascii.includes('<v>286</v>'))
    assert.ok(ascii.includes('<v>438</v>'))
  })

  it('round-trips UTF-8 share state without caching data rows', () => {
    const cfg: PivotZoneConfig = {
      catalog: 'Café',
      cube: 'Sales',
      rows: [{ dimension: 'Store', level: 'Country' }],
      columns: [],
      values: ['Unit Sales'],
      filters: [{ member: '[Store].[Country].[Côte d’Ivoire]' }],
    }
    const encoded = encodePivotShareState(cfg)
    assert.ok(!encoded.includes('=') && !encoded.includes('+'))
    const decoded = decodePivotShareState(encoded)
    assert.deepEqual(decoded, cfg)
  })

  it('omits row, column, and grand totals for non-additive and calculated ratio measures', () => {
    const measures = [
      { name: 'Unit Sales', aggregation: 'sum' },
      { name: 'Avg Price', aggregation: 'avg' },
      { name: 'Customer Count', aggregation: 'count_distinct' },
      { name: 'Min Price', aggregation: 'min' },
      { name: 'Max Price', aggregation: 'max' },
      { name: 'Closing Stock', aggregation: 'sum', semi_additive: 'last_non_empty' },
      { name: 'Margin Ratio', calculated: true, expression: '[Measures].[Profit] / [Measures].[Sales]' },
    ]

    for (const m of measures.slice(1)) {
      const matrix = buildCrossTabMatrix(
        [
          { name: 'Store_Country', type: 'string' },
          { name: 'Time_Year', type: 'string' },
          { name: m.name, type: 'number' },
        ],
        [
          ['USA', '1997', 12],
          ['USA', '1998', 18],
          ['Canada', '1997', 9],
        ],
        {
          cube: 'Sales',
          rows: [{ dimension: 'Store', level: 'Country' }],
          columns: [{ dimension: 'Time', level: 'Year' }],
          values: [m.name],
          filters: [],
        },
        measures,
      )

      assert.equal(matrix.hasNonAdditiveMeasures, true, m.name)
      assert.deepEqual(matrix.rowTotals, [null, null], `${m.name} rowTotals`)
      assert.deepEqual(matrix.colTotals, [null, null], `${m.name} colTotals`)
      assert.equal(matrix.grandTotal, null, `${m.name} grandTotal`)

      const csv = buildPivotCsv(matrix)
      assert.equal(
        csv,
        'Country,1997,1998\r\nUSA,12,18\r\nCanada,9,\r\nTotal,,',
        `${m.name} CSV must not emit bogus totals`,
      )

      const xlsxAscii = new TextDecoder().decode(buildXlsxBytes({ sheetName: 'Pivot', matrix }))
      assert.ok(!xlsxAscii.includes('<v>30</v>'), `${m.name} XLSX must not sum 12+18`)
      assert.ok(!xlsxAscii.includes('<v>39</v>'), `${m.name} XLSX must not sum 12+18+9`)
    }
  })

  it('nulls non-reaggregatable collapsed cells for avg/count_distinct/ratios while keeping min/max exact', () => {
    const measures = [
      { name: 'Unit Sales', aggregation: 'sum' },
      { name: 'Avg Price', aggregation: 'avg' },
      { name: 'Customer Count', aggregation: 'count_distinct' },
      { name: 'Min Price', aggregation: 'min' },
      { name: 'Max Price', aggregation: 'max' },
      { name: 'Closing Stock', aggregation: 'sum', semi_additive: 'last_non_empty' },
      { name: 'Margin Ratio', calculated: true, expression: '[Measures].[Profit]/[Measures].[Sales]' },
    ]

    const matrix = buildCrossTabMatrix(
      [
        { name: 'Store_Country', type: 'string' },
        { name: 'Unit Sales', type: 'number' },
        { name: 'Avg Price', type: 'number' },
        { name: 'Customer Count', type: 'number' },
        { name: 'Min Price', type: 'number' },
        { name: 'Max Price', type: 'number' },
        { name: 'Closing Stock', type: 'number' },
        { name: 'Margin Ratio', type: 'number' },
      ],
      [
        ['USA', 100, 10, 5, 4, 20, 30, 0.25],
        ['USA', 50, 20, 7, 2, 25, 40, 0.5],
        ['Canada', 30, 15, 3, 6, 15, 12, 0.3],
      ],
      {
        cube: 'Sales',
        rows: [{ dimension: 'Store', level: 'Country' }],
        columns: [],
        values: measures.map((m) => m.name),
        filters: [],
      },
      measures,
    )

    // USA has 2 collapsed tuples: sum -> 150, avg/count_distinct/semi_additive/ratio -> null, min -> 2, max -> 25
    assert.deepEqual(matrix.cells[0], [150, null, null, 2, 25, null, null])
    // Canada has 1 tuple: exact values preserved
    assert.deepEqual(matrix.cells[1], [30, 15, 3, 6, 15, 12, 0.3])
    // Multi-measure horizontal rowTotals and non-additive colTotals must be null
    assert.deepEqual(matrix.rowTotals, [null, null])
    assert.equal(matrix.grandTotal, null)
    // Additive column (Unit Sales) still keeps its vertical column total (150 + 30 = 180)
    assert.deepEqual(matrix.colTotals, [180, null, null, null, null, null, null])
  })

  it('neutralizes formula injection in CSV and XLSX text cells while keeping negative numbers numeric', () => {
    const matrix = buildCrossTabMatrix(
      [
        { name: 'Brand', type: 'string' },
        { name: 'Unit Sales', type: 'number' },
      ],
      [
        ['=CMD()', -25],
        ['+HYPERLINK()', 50],
      ],
      {
        cube: 'Sales',
        rows: [{ dimension: 'Product', level: 'Brand' }],
        columns: [],
        values: ['Unit Sales'],
        filters: [],
      },
    )

    const csv = buildPivotCsv(matrix)
    assert.equal(csv, "Brand,Unit Sales\r\n'=CMD(),-25\r\n'+HYPERLINK(),50\r\nTotal,25")

    const xlsxAscii = new TextDecoder().decode(buildXlsxBytes({ sheetName: 'Pivot', matrix }))
    assert.ok(xlsxAscii.includes('&apos;=CMD()'))
    assert.ok(xlsxAscii.includes('&apos;+HYPERLINK()'))
    assert.ok(xlsxAscii.includes('<v>-25</v>'))
  })
})

