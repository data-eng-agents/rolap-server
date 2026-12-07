import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  CAPABILITY_GROUPS,
  MAX_DROPPED_SCHEMA_BYTES,
  STUDIO_SHORTCUTS,
  VALUE_PILLARS,
  validateDroppedSchemaFile,
} from './landingCatalog.ts'

test('landingCatalog exposes complete capability matrix, 3 value pillars, and shortcuts', () => {
  assert.equal(CAPABILITY_GROUPS.length, 4)
  for (const group of CAPABILITY_GROUPS) {
    assert.ok(group.title.length > 0)
    assert.ok(group.items.length >= 4, `group ${group.id} should list concrete capabilities`)
  }
  assert.equal(VALUE_PILLARS.length, 3)
  assert.ok(STUDIO_SHORTCUTS.some((s) => s.triggerCommandPalette === true))
})

test('validateDroppedSchemaFile accepts valid .yaml and .yml cube definitions', () => {
  const validYaml = 'cubes:\n  - name: Sales\n    fact_table: sales.orders\n'
  const res1 = validateDroppedSchemaFile('sales_cube.yaml', validYaml)
  assert.deepEqual(res1, {
    ok: true,
    fileName: 'sales_cube.yaml',
    targetPath: 'schemas/sales_cube.yaml',
  })

  const res2 = validateDroppedSchemaFile('  inventory-v2.YML ', 'model:\n  name: Inventory\n')
  assert.deepEqual(res2, {
    ok: true,
    fileName: 'inventory-v2.YML',
    targetPath: 'schemas/inventory-v2.YML',
  })
})

test('validateDroppedSchemaFile rejects non-YAML files, path traversal, HTML, and oversized payloads', () => {
  const traversal = validateDroppedSchemaFile('../secrets.yaml', 'cubes:\n  - name: X\n')
  assert.equal(traversal.ok, false)

  const slash = validateDroppedSchemaFile('dir/cube.yaml', 'cubes:\n  - name: X\n')
  assert.equal(slash.ok, false)

  const wrongExt = validateDroppedSchemaFile('orders.csv', 'a,b\n1,2\n')
  assert.equal(wrongExt.ok, false)

  const empty = validateDroppedSchemaFile('empty.yaml', '   \n\t  ')
  assert.equal(empty.ok, false)

  const html = validateDroppedSchemaFile('fake.yaml', '<!DOCTYPE html><html><body>hi: 1</body></html>')
  assert.equal(html.ok, false)

  const plainText = validateDroppedSchemaFile('notes.yaml', 'just some plain text without mappings')
  assert.equal(plainText.ok, false)

  const huge = validateDroppedSchemaFile(
    'huge.yaml',
    'cube: x\n' + 'a'.repeat(MAX_DROPPED_SCHEMA_BYTES + 16),
  )
  assert.equal(huge.ok, false)
})
