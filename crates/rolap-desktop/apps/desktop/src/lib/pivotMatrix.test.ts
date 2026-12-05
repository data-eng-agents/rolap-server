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
})
