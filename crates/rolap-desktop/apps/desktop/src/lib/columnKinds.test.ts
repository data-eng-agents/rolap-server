import { test } from 'node:test'
import assert from 'node:assert/strict'
import { kindOf, kindColor, type ColumnKindInfo } from './columnKinds.ts'

function expectKind(type: string, kind: ColumnKindInfo['kind'], sub?: string) {
  const info = kindOf(type)
  assert.equal(info.kind, kind, `kindOf('${type}').kind`)
  if (sub !== undefined) assert.equal(info.sub, sub, `kindOf('${type}').sub`)
  assert.ok(info.icon, `kindOf('${type}') has an icon`)
  assert.ok(info.width > 0, `kindOf('${type}') has a positive width`)
}

// T-UNIT-03 equivalent: ClickHouse column kind classification

test('numeric types', () => {
  expectKind('INT32', 'numeric')
  expectKind('INT64', 'numeric')
  expectKind('UINT8', 'numeric')
  expectKind('FLOAT64', 'numeric')
  expectKind('DECIMAL(10,2)', 'numeric')
  expectKind('DECIMAL32(9)', 'numeric')
  expectKind('TINYINT', 'numeric')
  expectKind('BIGINT', 'numeric')
  expectKind('REAL', 'numeric')
  expectKind('DOUBLE', 'numeric')
})

test('text types', () => {
  expectKind('STRING', 'text')
  expectKind('VARCHAR', 'text')
  expectKind('FIXEDSTRING(10)', 'text')
  expectKind('UUID', 'text', 'uuid')
  expectKind('LOWCARDINALITY(STRING)', 'text', 'lowcardinality')
  expectKind('ENUM8(\'a\',\'b\')', 'text', 'enum')
})

test('temporal types', () => {
  expectKind('DATE', 'temporal', 'date')
  expectKind('DATE32', 'temporal', 'date')
  expectKind('DATETIME', 'temporal', 'datetime')
  expectKind('DATETIME64(3)', 'temporal', 'datetime')
  expectKind('TIMESTAMP', 'temporal', 'datetime')
  expectKind('TIMESTAMPTZ', 'temporal', 'datetime')
  expectKind('INTERVAL', 'temporal', 'interval')
})

test('boolean type', () => {
  expectKind('BOOLEAN', 'boolean')
})

test('complex types', () => {
  expectKind('ARRAY(INT32)', 'complex', 'array')
  expectKind('MAP(VARCHAR, INT32)', 'complex', 'map')
  expectKind('TUPLE(INT32, VARCHAR)', 'complex', 'tuple')
  expectKind('NESTED', 'complex', 'nested')
})

test('binary type', () => {
  expectKind('BLOB', 'binary')
})

test('unknown types fall back to other', () => {
  expectKind('UNKNOWN_TYPE', 'other')
  expectKind('', 'other')
  expectKind('SomeCustomType', 'other')
})

test('kindColor returns a CSS var token per kind', () => {
  const info = kindOf('INT32')
  assert.equal(kindColor(info.kind), 'var(--kind-numeric)')
  assert.equal(kindColor(kindOf('DATE').kind), 'var(--kind-temporal)')
  assert.equal(kindColor(kindOf('BOOLEAN').kind), 'var(--kind-boolean)')
})
