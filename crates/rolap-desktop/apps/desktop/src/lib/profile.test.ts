import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  buildProfile,
  isAvailable,
  unavailableWhen,
  measureAvailable,
  availableMeasureCount,
  availableDimensionCount,
  UNAVAILABLE,
} from './profile.ts'

const graph = {
  cubes: [
    {
      name: 'Sales',
      fact_table: 'schema.fact_sales',
      grain: 'one row per transaction',
      measures: [
        { name: 'Unit Sales', column: 'unit_sales', aggregation: 'sum', expression: null },
        { name: '', column: 'calc', aggregation: 'calculated', expression: 'a + b' }, // no name -> unavailable
      ],
      dimensions: [
        {
          name: 'Product',
          table: 'schema.dim_product',
          hierarchies: [
            {
              name: 'Brand',
              levels: [
                { name: 'Brand Name', column: 'brand' },
                { name: '', column: 'cat' }, // no name -> unavailable
              ],
            },
          ],
        },
        { name: '', table: null, hierarchies: [] }, // no name -> unavailable
      ],
    },
    { name: '', fact_table: null, grain: null, measures: [], dimensions: [] }, // no name -> unavailable
  ],
}

test('isAvailable', () => {
  assert.ok(isAvailable('foo'))
  assert.ok(!isAvailable(''))
  assert.ok(!isAvailable(null))
  assert.ok(!isAvailable(undefined))
})

test('unavailableWhen', () => {
  assert.equal(unavailableWhen('foo'), 'foo')
  assert.equal(unavailableWhen(null), UNAVAILABLE)
  assert.equal(unavailableWhen('', '--'), '--')
})

test('measureAvailable', () => {
  assert.ok(measureAvailable({ name: 'm' }))
  assert.ok(!measureAvailable({ name: '' }))
  assert.ok(measureAvailable({ name: 'm' })) // only name matters
})

test('buildProfile maps cube graph and marks unavailable', () => {
  const cubes = buildProfile(graph)
  assert.equal(cubes.length, 2)

  const sales = cubes[0]
  assert.equal(sales.name, 'Sales')
  assert.equal(sales.factTable, 'schema.fact_sales')
  assert.equal(sales.grain, 'one row per transaction')
  assert.ok(sales.available)

  // measure with name available; empty-name measure unavailable
  assert.equal(sales.measures.length, 2)
  assert.ok(sales.measures[0].available)
  assert.equal(sales.measures[0].aggregation, 'sum')
  assert.ok(!sales.measures[1].available)

  // dimension table unavailable -> placeholder
  assert.equal(sales.dimensions.length, 2)
  assert.ok(sales.dimensions[0].available)
  assert.equal(sales.dimensions[0].table, 'schema.dim_product')
  assert.ok(!sales.dimensions[1].available)

  // levels
  const brand = sales.dimensions[0].hierarchies[0]
  assert.equal(brand.name, 'Brand')
  assert.equal(brand.levels.length, 2)
  assert.ok(brand.levels[0].available)
  assert.equal(brand.levels[0].column, 'brand')
  assert.ok(!brand.levels[1].available)

  // second cube has no name -> unavailable cube
  const empty = cubes[1]
  assert.ok(!empty.available)
  assert.equal(empty.factTable, null)
})

test('availableMeasureCount', () => {
  const cubes = buildProfile(graph)
  assert.equal(availableMeasureCount(cubes), 1) // only Unit Sales has a name
})

test('availableDimensionCount', () => {
  const cubes = buildProfile(graph)
  assert.equal(availableDimensionCount(cubes), 1) // only Product has a name
})

test('measureAvailable used for ProfileMeasure type', () => {
  assert.ok(measureAvailable({ name: 'x' }))
})
