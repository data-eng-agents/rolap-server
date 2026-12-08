import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  BLOCKED_SECRET_OPTION_KEYS,
  DB_TYPES,
  cleanConnectionOptions,
  defaultPortForType,
  fromWire,
  isKnownDefaultPort,
  templatePresetFor,
  toWire,
  type ConnectionDraft,
} from './connectionPresets.ts'

test('DB_TYPES includes ClickHouse, StarRocks, Doris, Iceberg REST, and DuckDB', () => {
  const values = DB_TYPES.map((item) => item.value)
  assert.deepEqual(values, ['clickhouse', 'starrocks', 'doris', 'iceberg_rest', 'duckdb'])
})

test('toWire omits blank options and preserves non-empty StarRocks/Iceberg options', () => {
  const draft: ConnectionDraft = {
    name: 'Iceberg Polaris',
    type: 'iceberg_rest',
    host: '127.0.0.1',
    port: 8181,
    user: 'root',
    password: 'secret-value',
    database: 'rustfs_catalog',
    schema_file: 'templates/connections/iceberg_cube.yaml',
    options: {
      catalog_uri: ' http://127.0.0.1:8181/api/catalog ',
      s3_region: 'us-east-1',
      empty_key: '   ',
    },
  }

  const wire = toWire(draft)
  assert.equal(wire.type, 'iceberg_rest')
  assert.equal(wire.schema, 'templates/connections/iceberg_cube.yaml')
  assert.deepEqual(wire.options, {
    catalog_uri: 'http://127.0.0.1:8181/api/catalog',
    s3_region: 'us-east-1',
  })

  // Plain ClickHouse connection with no options omits `options` completely.
  const chWire = toWire({
    ...draft,
    type: 'clickhouse',
    port: 9000,
    options: { ignored: '' },
  })
  assert.equal('options' in chWire, false)
})

test('fromWire round-trips options cleanly and never synthesizes password', () => {
  const conn = fromWire(
    {
      name: 'StarRocks Local',
      type: 'starrocks',
      host: '127.0.0.1',
      port: 8030,
      user: 'root',
      database: 'rolap_sales',
      schema: 'templates/connections/starrocks_cube.yaml',
      options: { catalog: 'default_catalog', empty: '' },
      has_password: true,
      credential_storage: 'keychain',
      password_in_config: false,
    },
    'StarRocks Local',
  )
  assert.equal(conn.active, true)
  assert.equal(conn.schema_file, 'templates/connections/starrocks_cube.yaml')
  assert.deepEqual(conn.options, { catalog: 'default_catalog' })
  assert.equal(conn.credential_storage, 'keychain')
  assert.equal(conn.password_in_config, false)
  assert.equal('password' in conn, false)
})

test('StarRocks and Iceberg REST presets carry valid defaults and no inline plaintext secrets', () => {
  for (const kind of ['starrocks', 'iceberg_rest'] as const) {
    const preset = templatePresetFor(kind)
    assert.equal(preset.password, '')
    assert.equal(preset.port, defaultPortForType(kind))
    assert.ok(isKnownDefaultPort(preset.port))
    for (const key of Object.keys(cleanConnectionOptions(preset.options))) {
      assert.equal(
        BLOCKED_SECRET_OPTION_KEYS.has(key.toLowerCase()),
        false,
        `preset ${kind} must not place secret key ${key} in options`,
      )
    }
  }
})
