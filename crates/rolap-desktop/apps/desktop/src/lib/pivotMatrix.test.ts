import assert from 'node:assert/strict'
import { describe, it } from 'node:test'

import {
  buildCompressedXlsxBytes,
  buildCrossTabMatrix,
  buildDrillthroughCsv,
  buildDrillthroughMdx,
  buildMemberLookupMdx,
  buildOdcDocument,
  buildPbidsDocument,
  buildPivotCsv,
  buildPivotMdx,
  buildPowerQueryMAuthNotes,
  buildPowerQueryMDocument,
  buildXlsxBytes,
  decodePivotShareState,
  encodePivotShareState,
  formatFilterMemberLabel,
  parseMemberLookupRows,
  sliceDrillthroughPage,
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

  it('deduplicates repeated labels in xl/sharedStrings.xml and compresses XLSX entries with DEFLATE method 8', async () => {
    const rows = Array.from({ length: 12 }, (_, idx) => [
      idx % 2 === 0 ? 'North America Enterprise' : 'Europe Retail',
      idx % 3 === 0 ? '2025' : '2026',
      (idx + 1) * 100,
    ])
    const matrix = buildCrossTabMatrix(
      [
        { name: 'Store_Region', type: 'string' },
        { name: 'Time_Year', type: 'string' },
        { name: 'Revenue', type: 'number' },
      ],
      rows,
      {
        cube: 'Sales',
        rows: [{ dimension: 'Store', level: 'Region' }],
        columns: [{ dimension: 'Time', level: 'Year' }],
        values: ['Revenue'],
        filters: [],
      },
    )

    const uncompressed = buildXlsxBytes({ sheetName: 'Sales', matrix })
    const uncompressedText = new TextDecoder().decode(uncompressed)
    assert.ok(uncompressedText.includes('xl/sharedStrings.xml'))
    assert.ok(uncompressedText.includes('spreadsheetml.sheet.main+xml'))
    assert.ok(uncompressedText.includes('sharedStrings+xml'))
    assert.ok(uncompressedText.includes('t="s"'))

    const compressed = await buildCompressedXlsxBytes({ sheetName: 'Sales', matrix })
    assert.ok(compressed.length < uncompressed.length)

    // Parse local ZIP file headers and round-trip decompress method=8 entries via DecompressionStream('deflate-raw').
    const view = new DataView(compressed.buffer, compressed.byteOffset, compressed.byteLength)
    let cursor = 0
    const files = new Map<string, { method: number; text: string }>()
    while (cursor + 30 <= compressed.length && view.getUint32(cursor, true) === 0x04034b50) {
      const method = view.getUint16(cursor + 8, true)
      const compSize = view.getUint32(cursor + 18, true)
      const nameLen = view.getUint16(cursor + 26, true)
      const extraLen = view.getUint16(cursor + 28, true)
      const name = new TextDecoder().decode(compressed.subarray(cursor + 30, cursor + 30 + nameLen))
      const payload = compressed.subarray(cursor + 30 + nameLen + extraLen, cursor + 30 + nameLen + extraLen + compSize)
      let rawBytes = payload
      if (method === 8) {
        const ds = new DecompressionStream('deflate-raw')
        const writer = ds.writable.getWriter()
        const copy = new Uint8Array(payload.byteLength)
        copy.set(payload)
        void writer.write(copy)
        void writer.close()
        rawBytes = new Uint8Array(await new Response(ds.readable).arrayBuffer())
      }
      files.set(name, { method, text: new TextDecoder().decode(rawBytes) })
      cursor += 30 + nameLen + extraLen + compSize
    }

    assert.ok(files.has('xl/sharedStrings.xml'))
    assert.ok(files.has('xl/worksheets/sheet1.xml'))
    assert.equal(files.get('xl/worksheets/sheet1.xml')?.method, 8)
    assert.ok(files.get('xl/sharedStrings.xml')!.text.includes('North America Enterprise'))
    assert.ok(files.get('xl/sharedStrings.xml')!.text.includes('uniqueCount='))
    assert.ok(files.get('[Content_Types].xml')!.text.includes('spreadsheetml.sheet.main+xml'))
  })

  it('builds metadata member lookup MDX, parses deduplicated options, and formats compact filter labels', () => {
    const mdx = buildMemberLookupMdx(
      'Sales',
      { dimension: 'Store', level: 'Country' },
      'Unit Sales',
    )
    assert.equal(
      mdx,
      'SELECT {[Measures].[Unit Sales]} ON COLUMNS, NON EMPTY [Store].[Country].Members ON ROWS FROM [Sales]',
    )

    const options = parseMemberLookupRows(
      [
        { name: 'Store_Country', type: 'string' },
        { name: 'Unit Sales', type: 'number' },
      ],
      [
        ['USA', 100],
        ['Canada', 50],
        ['USA', 25],
        [null, 10],
        ['Mexico', 40],
      ],
      { dimension: 'Store', level: 'Country' },
    )
    assert.deepEqual(options, [
      { label: 'Canada', member: '[Store].[Country].[Canada]' },
      { label: 'Mexico', member: '[Store].[Country].[Mexico]' },
      { label: 'USA', member: '[Store].[Country].[USA]' },
    ])
    assert.equal(formatFilterMemberLabel('[Store].[Country].[USA]'), 'Store · Country = USA')
  })

  it('paginates drillthrough rows cleanly and escapes CSV drillthrough cells', () => {
    const rows = Array.from({ length: 53 }, (_, i) => [i + 1, i === 0 ? '=CMD()' : `SKU-${i + 1}`, (i + 1) * 2.5])
    const page2 = sliceDrillthroughPage(rows, 2, 25)
    assert.equal(page2.page, 2)
    assert.equal(page2.pageCount, 3)
    assert.equal(page2.total, 53)
    assert.equal(page2.startRow, 26)
    assert.equal(page2.endRow, 50)
    assert.equal(page2.items.length, 25)
    assert.equal(page2.items[0]?.[0], 26)

    const clamped = sliceDrillthroughPage(rows, 99, 25)
    assert.equal(clamped.page, 3)
    assert.equal(clamped.startRow, 51)
    assert.equal(clamped.endRow, 53)
    assert.equal(clamped.items.length, 3)

    const csv = buildDrillthroughCsv(['id', 'sku', 'amount'], rows.slice(0, 2))
    assert.equal(csv, "id,sku,amount\r\n1,'=CMD(),2.5\r\n2,SKU-2,5")
  })

  it('emits a zero-secret Power BI .pbids bundle targeting PG-Wire or Arrow Flight SQL', () => {
    const raw = buildPbidsDocument({ host: '10.0.0.12', port: 5433, catalog: 'RetailDW' })
    const parsed = JSON.parse(raw) as {
      version: string
      connections: {
        details: { protocol: string; address: { server: string; database: string } }
        options: Record<string, unknown>
        mode: string
      }[]
    }
    assert.equal(parsed.version, '0.1')
    assert.equal(parsed.connections[0]?.details.protocol, 'postgresql')
    assert.equal(parsed.connections[0]?.details.address.server, '10.0.0.12:5433')
    assert.equal(parsed.connections[0]?.details.address.database, 'RetailDW')
    assert.equal(parsed.connections[0]?.mode, 'DirectQuery')
    assert.ok(!raw.toLowerCase().includes('password'))

    const flightRaw = buildPbidsDocument({
      host: '10.0.0.12',
      catalog: 'RetailDW',
      protocol: 'flightsql',
    })
    const flightParsed = JSON.parse(flightRaw) as typeof parsed
    assert.equal(flightParsed.connections[0]?.details.protocol, 'arrow-flight-sql')
    assert.equal(flightParsed.connections[0]?.details.address.server, '10.0.0.12:8815')
    assert.equal(flightParsed.connections[0]?.options.connector, 'OlapAssist.Connector')
    assert.ok(!flightRaw.toLowerCase().includes('password'))
  })

  it('emits a zero-secret Power Query M (.pq) script with authMode hints and UX notes', () => {
    const pq = buildPowerQueryMDocument({
      serverUrl: 'http://127.0.0.1:8081/',
      catalog: 'RetailDW',
      cube: 'Sales',
      rows: [{ dimension: 'Store', level: 'Country' }],
      columns: [{ dimension: 'Time', hierarchy: 'Calendar', level: 'Year' }],
      values: ['Unit Sales', 'Store Sales'],
      filters: [{ member: '[Store].[Country].[USA]' }],
      limit: 500,
      authMode: 'oauth',
    })
    assert.ok(pq.includes('Organizational account / Bearer token'))
    assert.ok(pq.includes('Url = "http://127.0.0.1:8081/semantic/query"'))
    assert.ok(pq.includes('Web.Contents(Url'))
    assert.ok(pq.includes('RetailDW'))
    assert.ok(pq.includes('Unit Sales'))
    assert.ok(pq.includes('[Store].[Country].[USA]'))
    assert.ok(!pq.toLowerCase().includes('password'))

    const notes = buildPowerQueryMAuthNotes()
    assert.equal(notes.length, 3)
    assert.ok(notes.some((n) => n.mode === 'oauth' && n.serverRequirement.includes('ROLAP_OIDC_ISSUER')))
  })
})

