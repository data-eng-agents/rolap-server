import { test } from 'node:test'
import assert from 'node:assert/strict'

import { buildCsv, csvEscape } from './csv.ts'

// J7.5 regression: `result.columns` is `{ name, type }[]`; the copy button used
// `columns.join(',')` and exported "[object Object]" as the header row.

test('the header row uses column names, not stringified objects', () => {
  const csv = buildCsv(
    [
      { name: 'Brand' },
      { name: 'Unit Sales' },
    ],
    [
      ['Buchanan', 286],
      ['Flair', 152],
    ],
  )

  const [header, firstRow] = csv.split('\n')
  assert.equal(header, '"Brand","Unit Sales"')
  assert.equal(firstRow, '"Buchanan","286"')
  assert.ok(!csv.includes('[object Object]'))
})

test('an empty result still produces a header row', () => {
  assert.equal(buildCsv([{ name: 'Brand' }], []), '"Brand"')
})

test('a column with no rows is not confused with a missing header', () => {
  assert.equal(buildCsv([], []), '')
})

test('quotes inside a value are doubled, so the CSV stays parseable', () => {
  assert.equal(csvEscape('say "hi"'), '"say ""hi"""')
  assert.equal(buildCsv([{ name: 'A' }], [['x,y']]), '"A"\n"x,y"')
})

test('null and empty string stay distinguishable in the export', () => {
  assert.equal(buildCsv([{ name: 'A' }], [[null], ['']]), '"A"\n"null"\n""')
})

test('neutralizes spreadsheet formula triggers while keeping negative numbers numeric', () => {
  assert.equal(csvEscape('=SUM(A1:A5)'), '"\'=SUM(A1:A5)"')
  assert.equal(csvEscape('+cmd|calc'), '"\'+cmd|calc"')
  assert.equal(csvEscape('-10+20'), '"\'-10+20"')
  assert.equal(csvEscape('@import'), '"\'@import"')
  assert.equal(csvEscape(-42.5), '"-42.5"')
})

