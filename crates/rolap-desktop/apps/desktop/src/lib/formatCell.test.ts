import { test } from 'node:test'
import assert from 'node:assert/strict'
import { formatCell, type CellFormat } from './formatCell.ts'

function fmt(value: unknown, type?: string | null): CellFormat {
  return formatCell(value, type ?? null)
}

// T-UNIT-05: formatCell cases (DataVu 04 §6)
// null, "", "   ", 0, 1e21, "0.1+0.2" string, 9007199254740993 (string),
// true/false, date/timestamp strings, 100 KB string, list/struct/map, blob

test('NULL renders as italic "null" in fg-tertiary, distinct from empty string', () => {
  const n = fmt(null, 'INT32')
  assert.equal(n.text, 'null')
  assert.ok(n.isNull)
  assert.ok(n.className.includes('italic'))
  assert.ok(n.className.includes('text-fg-tertiary'))

  const e = fmt('', 'VARCHAR')
  assert.equal(e.text, '""')
  assert.ok(e.isEmptyString)
  assert.ok(!e.isNull)
  assert.notEqual(n.text, e.text)
})

test('whitespace-only string renders with visible quotes', () => {
  const w = fmt('   ', 'VARCHAR')
  assert.equal(w.text, '"   "')
  assert.ok(w.className.includes('text-fg-tertiary'))
})

test('numbers render exactly, right-aligned, tabular-nums, no rounding', () => {
  assert.equal(fmt(0, 'INT32').text, '0')
  assert.equal(fmt(1e21, 'FLOAT64').text, String(1e21))
  const c = fmt(12345, 'INT32')
  assert.ok(c.className.includes('text-right'))
  assert.ok(c.className.includes('tabular-nums'))
})

test('BIGINT above 2^53 keeps exact digits as string (G-22)', () => {
  assert.equal(fmt('9007199254740993', 'INT64').text, '9007199254740993')
  assert.equal(fmt('9223372036854775807', 'INT64').text, '9223372036854775807')
})

test('boolean: true foreground, false secondary', () => {
  assert.equal(fmt(true, 'BOOLEAN').text, 'true')
  assert.ok(fmt(true, 'BOOLEAN').className.includes('text-foreground'))
  assert.equal(fmt(false, 'BOOLEAN').text, 'false')
  assert.ok(fmt(false, 'BOOLEAN').className.includes('text-fg-secondary'))
})

test('dates/timestamps render as returned', () => {
  assert.equal(fmt('2026-11-06', 'DATE').text, '2026-11-06')
  assert.equal(fmt('2026-11-06 10:15:30', 'DATETIME').text, '2026-11-06 10:15:30')
})

test('long string truncates display to 500 chars, keeps full in title', () => {
  const long = 'x'.repeat(1000)
  const f = fmt(long, 'VARCHAR')
  assert.equal(f.text.length, 501) // 500 + …
  assert.ok(f.text.endsWith('…'))
  assert.equal(f.title, long)
})

test('complex types summarized with title holding raw value', () => {
  const list = fmt('[1, 2, 3]', 'ARRAY(INT32)')
  assert.ok(list.isComplex)
  assert.equal(list.title, '[1, 2, 3]')

  const map = fmt('{a: 1, b: "x"}', 'MAP(VARCHAR, INT32)')
  assert.ok(map.isComplex)
})

test('blob renders as <blob N KB>', () => {
  const b = fmt('deadbeef', 'BLOB')
  assert.ok(b.text.startsWith('<blob'))
  assert.ok(b.text.endsWith('KB>') || b.text.endsWith('bytes>'))
})
