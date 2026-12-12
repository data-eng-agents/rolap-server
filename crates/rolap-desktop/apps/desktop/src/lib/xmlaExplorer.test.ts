import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  buildXmlaCatalogsFromCubes,
  buildXmlaCatalogsFromRowsets,
  buildXmlaNodeMdxPreview,
  buildXmlaTreeNodes,
  filterXmlaTreeNodes,
  parseXmlaRowsetRows,
} from './xmlaExplorer.ts'
import type { CubeMeta } from './mdxLanguage.ts'

const SAMPLE_CUBES_XML = `<?xml version="1.0" encoding="utf-8"?>
<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">
  <soap:Body>
    <DiscoverResponse xmlns="urn:schemas-microsoft-com:xml-analysis">
      <return>
        <root xmlns="urn:schemas-microsoft-com:xml-analysis:rowset">
          <row>
            <CATALOG_NAME>FoodMart</CATALOG_NAME>
            <CUBE_NAME>Sales</CUBE_NAME>
            <CUBE_TYPE>CUBE</CUBE_TYPE>
            <DESCRIPTION>Retail fact sales &amp; margin</DESCRIPTION>
            <IS_DRILLTHROUGH_ENABLED>true</IS_DRILLTHROUGH_ENABLED>
            <CUBE_CAPTION>Sales</CUBE_CAPTION>
          </row>
        </root>
      </return>
    </DiscoverResponse>
  </soap:Body>
</soap:Envelope>`

const SAMPLE_MEASURES_XML = `<root>
  <row>
    <CATALOG_NAME>FoodMart</CATALOG_NAME>
    <CUBE_NAME>Sales</CUBE_NAME>
    <MEASURE_NAME>Unit Sales</MEASURE_NAME>
    <MEASURE_UNIQUE_NAME>[Measures].[Unit Sales]</MEASURE_UNIQUE_NAME>
    <MEASURE_AGGREGATOR>1</MEASURE_AGGREGATOR>
    <MEASURE_DISPLAY_FOLDER>Volume</MEASURE_DISPLAY_FOLDER>
    <DEFAULT_FORMAT_STRING>#,##0</DEFAULT_FORMAT_STRING>
    <MEASURE_IS_VISIBLE>true</MEASURE_IS_VISIBLE>
  </row>
  <row>
    <CATALOG_NAME>FoodMart</CATALOG_NAME>
    <CUBE_NAME>Sales</CUBE_NAME>
    <MEASURE_NAME>Unique Customers</MEASURE_NAME>
    <MEASURE_UNIQUE_NAME>[Measures].[Unique Customers]</MEASURE_UNIQUE_NAME>
    <MEASURE_AGGREGATOR>0</MEASURE_AGGREGATOR>
    <MEASURE_IS_VISIBLE>false</MEASURE_IS_VISIBLE>
  </row>
</root>`

const SAMPLE_DIMS_XML = `<root>
  <row>
    <CATALOG_NAME>FoodMart</CATALOG_NAME>
    <CUBE_NAME>Sales</CUBE_NAME>
    <DIMENSION_NAME>Measures</DIMENSION_NAME>
    <DIMENSION_UNIQUE_NAME>[Measures]</DIMENSION_UNIQUE_NAME>
    <DIMENSION_TYPE>2</DIMENSION_TYPE>
    <DIMENSION_ORDINAL>0</DIMENSION_ORDINAL>
  </row>
  <row>
    <CATALOG_NAME>FoodMart</CATALOG_NAME>
    <CUBE_NAME>Sales</CUBE_NAME>
    <DIMENSION_NAME>Product</DIMENSION_NAME>
    <DIMENSION_UNIQUE_NAME>[Product]</DIMENSION_UNIQUE_NAME>
    <DIMENSION_TYPE>3</DIMENSION_TYPE>
    <DIMENSION_ORDINAL>1</DIMENSION_ORDINAL>
    <DIMENSION_CARDINALITY>3</DIMENSION_CARDINALITY>
  </row>
</root>`

const SAMPLE_HIERS_XML = `<root>
  <row>
    <CATALOG_NAME>FoodMart</CATALOG_NAME>
    <CUBE_NAME>Sales</CUBE_NAME>
    <DIMENSION_UNIQUE_NAME>[Product]</DIMENSION_UNIQUE_NAME>
    <HIERARCHY_NAME>Product</HIERARCHY_NAME>
    <HIERARCHY_UNIQUE_NAME>[Product]</HIERARCHY_UNIQUE_NAME>
    <HIERARCHY_ORDINAL>1</HIERARCHY_ORDINAL>
    <ALL_MEMBER>[Product].[All Products]</ALL_MEMBER>
  </row>
</root>`

const SAMPLE_LEVELS_XML = `<root>
  <row>
    <CATALOG_NAME>FoodMart</CATALOG_NAME>
    <CUBE_NAME>Sales</CUBE_NAME>
    <DIMENSION_UNIQUE_NAME>[Product]</DIMENSION_UNIQUE_NAME>
    <HIERARCHY_UNIQUE_NAME>[Product]</HIERARCHY_UNIQUE_NAME>
    <LEVEL_NAME>(All)</LEVEL_NAME>
    <LEVEL_UNIQUE_NAME>[Product].[(All)]</LEVEL_UNIQUE_NAME>
    <LEVEL_NUMBER>0</LEVEL_NUMBER>
    <LEVEL_TYPE>1</LEVEL_TYPE>
  </row>
  <row>
    <CATALOG_NAME>FoodMart</CATALOG_NAME>
    <CUBE_NAME>Sales</CUBE_NAME>
    <DIMENSION_UNIQUE_NAME>[Product]</DIMENSION_UNIQUE_NAME>
    <HIERARCHY_UNIQUE_NAME>[Product]</HIERARCHY_UNIQUE_NAME>
    <LEVEL_NAME>Category</LEVEL_NAME>
    <LEVEL_UNIQUE_NAME>[Product].[Category]</LEVEL_UNIQUE_NAME>
    <LEVEL_NUMBER>1</LEVEL_NUMBER>
    <LEVEL_TYPE>0</LEVEL_TYPE>
  </row>
  <row>
    <CATALOG_NAME>FoodMart</CATALOG_NAME>
    <CUBE_NAME>Sales</CUBE_NAME>
    <DIMENSION_UNIQUE_NAME>[Product]</DIMENSION_UNIQUE_NAME>
    <HIERARCHY_UNIQUE_NAME>[Product]</HIERARCHY_UNIQUE_NAME>
    <LEVEL_NAME>Brand</LEVEL_NAME>
    <LEVEL_UNIQUE_NAME>[Product].[Brand]</LEVEL_UNIQUE_NAME>
    <LEVEL_NUMBER>2</LEVEL_NUMBER>
    <LEVEL_TYPE>0</LEVEL_TYPE>
  </row>
</root>`

test('parseXmlaRowsetRows decodes entities and extracts row fields', () => {
  const rows = parseXmlaRowsetRows(SAMPLE_CUBES_XML)
  assert.equal(rows.length, 1)
  assert.equal(rows[0].CATALOG_NAME, 'FoodMart')
  assert.equal(rows[0].CUBE_NAME, 'Sales')
  assert.equal(rows[0].DESCRIPTION, 'Retail fact sales & margin')
})

test('buildXmlaCatalogsFromRowsets correlates cubes, measures, dimensions, hierarchies, and levels', () => {
  const catalogs = buildXmlaCatalogsFromRowsets({
    cubesXml: SAMPLE_CUBES_XML,
    measuresXml: SAMPLE_MEASURES_XML,
    dimensionsXml: SAMPLE_DIMS_XML,
    hierarchiesXml: SAMPLE_HIERS_XML,
    levelsXml: SAMPLE_LEVELS_XML,
  })
  assert.equal(catalogs.length, 1)
  assert.equal(catalogs[0].name, 'FoodMart')
  const sales = catalogs[0].cubes[0]
  assert.equal(sales.name, 'Sales')
  assert.equal(sales.measures.length, 2)
  assert.equal(sales.measures[0].aggregator, 'sum')
  assert.equal(sales.measures[0].displayFolder, 'Volume')
  assert.equal(sales.measures[1].aggregator, 'distinct_count')
  assert.equal(sales.measures[1].visible, false)
  // Pseudo [Measures] dimension excluded from dimensions array
  assert.equal(sales.dimensions.length, 1)
  assert.equal(sales.dimensions[0].name, 'Product')
  assert.deepEqual(
    sales.dimensions[0].hierarchies[0].levels.map((l) => l.name),
    ['Category', 'Brand'],
  )
})

test('buildXmlaCatalogsFromCubes, tree builder, filtering, and MDX preview generation work cleanly', () => {
  const cubes: CubeMeta[] = [
    {
      name: 'Orders',
      datasource: 'clickhouse_local',
      fact_table: 'dw.fact_orders',
      measures: [
        { name: 'Revenue', column: 'amount', aggregation: 'sum', folder: 'Finance' },
        { name: 'HelperCount', column: 'id', aggregation: 'count', hidden: true },
      ],
      dimensions: [
        {
          name: 'Customer',
          table: 'dw.dim_customer',
          join: { fact_column: 'customer_id', dim_column: 'id', relationship: 'many_to_one' },
          hierarchies: [
            { name: 'Customer', levels: [{ name: 'Segment', column: 'segment' }] },
          ],
        },
      ],
    },
  ]

  const catalogs = buildXmlaCatalogsFromCubes(cubes, 'LocalSchema')
  const treeDefault = buildXmlaTreeNodes(catalogs, { includeHidden: false })
  const ordersNode = treeDefault[0].children[0]
  assert.equal(ordersNode.subtitle, '1M · 1D')

  const filteredMeasures = filterXmlaTreeNodes(treeDefault, 'revenue', 'measures')
  const secMeasures = filteredMeasures[0].children[0].children[0]
  assert.equal(secMeasures.label, 'Measures')
  assert.equal(secMeasures.children[0].label, 'Finance')
  assert.equal(secMeasures.children[0].children[0].label, 'Revenue')

  const mdx = buildXmlaNodeMdxPreview(secMeasures.children[0].children[0])
  assert.match(mdx ?? '', /\[Measures\]\.\[Revenue\]/)
  assert.match(mdx ?? '', /\[Customer\]\.\[Segment\]\.Members/)
  assert.match(mdx ?? '', /FROM \[Orders\]/)
})
