import { test } from 'node:test'
import assert from 'node:assert/strict'
import { computeColumnWidths } from './computeColumnWidths.ts'

// Fake measureText: deterministic width = 7px per char at 13px font,
// scales linearly with font size. Enough to test clamping/floors/p95.
function fakeMeasure(text: string, fontPx: number): number {
  return text.length * 7 * (fontPx / 13)
}

test('short header and values clamp to min 70', () => {
  const out = computeColumnWidths(
    [{ column: 'a', type: 'INT32', header: 'a', sampleValues: [1, 2], fontPx: 13 }],
    fakeMeasure,
  )
  assert.equal(out['a'], 70) // header 7+56=63 < min 70
})

test('long header drives width', () => {
  const out = computeColumnWidths(
    [{ column: 'a', type: 'VARCHAR', header: 'a very long column header name', sampleValues: [], fontPx: 13 }],
    fakeMeasure,
  )
  // 30 chars * 7 = 210 + 56 = 266
  assert.equal(out['a'], 266)
})

test('one long value clamps to max 600', () => {
  const out = computeColumnWidths(
    [{ column: 'a', type: 'VARCHAR', header: 'a', sampleValues: ['x'.repeat(400)], fontPx: 13 }],
    fakeMeasure,
  )
  // 400*7=2800+24=2824 -> clamp 600
  assert.equal(out['a'], 600)
})

test('unicode/CJK values count as one char each in fake measure', () => {
  const out = computeColumnWidths(
    [{ column: 'a', type: 'VARCHAR', header: 'a', sampleValues: ['日本語テキスト'], fontPx: 13 }],
    fakeMeasure,
  )
  // "日本語テキスト" is 7 chars, fake measure = 7px/char → 49 + 24 = 73
  assert.equal(out['a'], 73)
})

test('empty sample: header only', () => {
  const out = computeColumnWidths(
    [{ column: 'a', type: 'INT32', header: 'hi', sampleValues: [], fontPx: 13 }],
    fakeMeasure,
  )
  // header 2*7=14+56=70 -> min 70
  assert.equal(out['a'], 70)
})

test('type floors: DATE never below 130, UUID never below 290; other kinds min 70', () => {
  const date = computeColumnWidths(
    [{ column: 'd', type: 'DATE', header: 'd', sampleValues: [], fontPx: 13 }],
    fakeMeasure,
  )
  assert.equal(date['d'], 130) // header 63 < floor 130

  const uuid = computeColumnWidths(
    [{ column: 'u', type: 'UUID', header: 'u', sampleValues: [], fontPx: 13 }],
    fakeMeasure,
  )
  assert.equal(uuid['u'], 290) // floor 290

  const bool = computeColumnWidths(
    [{ column: 'b', type: 'BOOLEAN', header: 'b', sampleValues: [], fontPx: 13 }],
    fakeMeasure,
  )
  assert.equal(bool['b'], 70) // BOOLEAN not floored; header 63 -> min 70
})

test('p95 of up to 200 sampled values ignores outliers beyond p95', () => {
  const values = ['short'].concat(Array(199).fill('x'.repeat(10)))
  const out = computeColumnWidths(
    [{ column: 'a', type: 'VARCHAR', header: 'a', sampleValues: values, fontPx: 13 }],
    fakeMeasure,
  )
  // p95 = 10 chars -> 70+24=94; header 63; clamp [70,600] -> 94
  assert.equal(out['a'], 94)
})

test('multiple columns computed independently', () => {
  const out = computeColumnWidths(
    [
      { column: 'a', type: 'INT32', header: 'a', sampleValues: [1], fontPx: 13 },
      { column: 'b', type: 'VARCHAR', header: 'b', sampleValues: ['hello world'], fontPx: 13 },
    ],
    fakeMeasure,
  )
  assert.equal(out['a'], 70) // header 63 < min 70; INT32 not a floored kind
  // b: header 63, value 11*7+24=101 -> max(63,101)=101, clamp [70,600]
  assert.equal(out['b'], 101)
})
