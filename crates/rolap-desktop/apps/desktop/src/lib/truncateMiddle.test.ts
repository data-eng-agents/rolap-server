import { test } from 'node:test'
import assert from 'node:assert/strict'
import { truncateMiddle } from './truncateMiddle.ts'

test('short text is returned unchanged', () => {
  assert.equal(truncateMiddle('hello', 10), 'hello')
  assert.equal(truncateMiddle('', 10), '')
})

test('long text is truncated in the middle with ellipsis', () => {
  const out = truncateMiddle('C:/Users/Darya-PC/foodmart.yaml', 20)
  assert.ok(out.startsWith('C:/Us'))
  assert.ok(out.endsWith('mart.yaml'))
  assert.ok(out.includes('…'))
  assert.equal(out.length, 20)
})

test('maxLen exactly equals text length returns unchanged', () => {
  const t = 'abc'
  assert.equal(truncateMiddle(t, 3), 'abc')
})

test('maxLen of 3 returns just the ellipsis with one char each side when possible', () => {
  assert.equal(truncateMiddle('abcdef', 3), 'a…f')
})

test('maxLen below 3 truncates the raw prefix', () => {
  assert.equal(truncateMiddle('abcdef', 2), 'ab')
  assert.equal(truncateMiddle('abcdef', 1), 'a')
})
