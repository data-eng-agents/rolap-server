import { test } from 'node:test'
import assert from 'node:assert/strict'
import { formatSql } from './sqlFormat.ts'

test('empty input returns empty', () => {
  assert.equal(formatSql(''), '')
  assert.equal(formatSql('   '), '')
})

test('select from where is formatted', () => {
  const out = formatSql('select a, b from t where x = 1')
  const lines = out.split('\n')
  assert.ok(lines.some((l) => l.includes('SELECT')))
  assert.ok(lines.some((l) => l.includes('FROM')))
  assert.ok(lines.some((l) => l.includes('WHERE')))
})

test('keywords are upper-cased', () => {
  assert.ok(formatSql('select * from t').includes('SELECT'))
  assert.ok(formatSql('select * from t').includes('FROM'))
})

test('comma-separated select list splits onto separate lines', () => {
  const out = formatSql('select a, b, c from t')
  const lines = out.split('\n').map((l) => l.trim())
  assert.ok(lines.some((l) => l.includes('SELECT')), 'has SELECT')
  assert.ok(lines.some((l) => l.includes('FROM')), 'has FROM')
  // a is on the SELECT line; b and c are their own lines
  assert.ok(lines.some((l) => l.includes('a,')), 'has a')
  assert.ok(lines.some((l) => l === 'b,'), 'has b')
  assert.ok(lines.some((l) => l === 'c'), 'has c')
})

test('deterministic: same input same output', () => {
  const sql = 'select a, b from t where x = 1 order by a'
  assert.equal(formatSql(sql), formatSql(sql))
})

test('quoted strings preserved', () => {
  const out = formatSql("select * from t where name = 'foo'")
  assert.ok(out.includes("'foo'"))
})
