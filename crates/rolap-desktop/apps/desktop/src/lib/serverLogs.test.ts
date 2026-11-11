import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  emptyServerPage,
  mapServerEntry,
  mapServerListing,
  mapServerPage,
  serverLevelParam,
  type ServerLogPageWire,
} from './serverLogs.ts'

/**
 * The remote log reaches the page over the wire the server documents in
 * `REMOTE-SERVER-SPEC §4`: snake_case, nullable timestamp and target, `items`
 * instead of `entries`. Everything the table needs must be produced here, or the
 * page renders `undefined` in a column and looks like an empty server.
 */

function wire(overrides: Partial<ServerLogPageWire> = {}): ServerLogPageWire {
  return {
    items: [
      {
        ts: '2026-11-10T13:07:58.964Z',
        level: 'ERROR',
        target: 'rolap_server::control',
        message: 'clickhouse refused',
        fields: { backend: 'clickhouse', rows: 7 },
        raw: '{"level":"ERROR","fields":{"message":"clickhouse refused"}}',
      },
    ],
    total: 4123,
    page: 0,
    page_size: 50,
    file: 'rolap-server.log.2026-11-10',
    truncated: false,
    has_next: true,
    has_prev: false,
    ...overrides,
  }
}

test('wire fields become the shape the shared table renders', () => {
  const page = mapServerPage(wire())
  const entry = page.entries[0]

  assert.equal(entry.timestamp, '2026-11-10T13:07:58.964Z')
  assert.equal(entry.level, 'error', 'lower-case, so the existing colour logic applies')
  assert.equal(entry.target, 'rolap_server::control')
  assert.equal(entry.message, 'clickhouse refused')
  assert.equal(entry.raw, '{"level":"ERROR","fields":{"message":"clickhouse refused"}}')
  assert.equal(page.total, 4123)
  assert.equal(page.pageSize, 50)
  assert.equal(page.hasNext, true)
  assert.equal(page.hasPrev, false)
  assert.equal(page.file, 'rolap-server.log.2026-11-10')
  assert.equal(page.truncated, false)
})

test('remaining fields are flattened for the collapsed row', () => {
  const entry = mapServerEntry(
    {
      ts: null,
      level: 'WARN',
      target: null,
      message: '',
      fields: { rows: 7, backend: 'clickhouse', nested: { a: 1 } },
      raw: 'x',
    },
    'rolap-server.log.2026-11-10',
    0,
  )
  assert.equal(entry.timestamp, '', 'a RAW line has no timestamp and must not become "null"')
  assert.equal(entry.target, '')
  assert.equal(entry.extra, 'rows=7  backend=clickhouse  nested={"a":1}')
  // `message` is lifted out of `fields` by the server already; it must not be
  // rendered twice.
  assert.ok(!entry.extra.includes('message='))
})

test('ids are unique across pages of the same file', () => {
  const first = mapServerPage(wire()).entries[0].id
  const second = mapServerPage(wire({ page: 1 })).entries[0].id
  assert.equal(first, 'rolap-server.log.2026-11-10#0')
  assert.equal(second, 'rolap-server.log.2026-11-10#50')
  assert.notEqual(first, second, 'row 1 of page 2 must not reuse page 1 row 1 key')
})

test('a null item list degrades to an empty page instead of throwing', () => {
  const page = mapServerPage(wire({ items: null, total: 0, has_next: false }))
  assert.deepEqual(page.entries, [])
  assert.equal(page.total, 0)
  assert.equal(page.errorCount, 0)
})

test('a truncated scan is reported, because the page must say what it saw', () => {
  const page = mapServerPage(wire({ truncated: true }))
  assert.equal(page.truncated, true)
})

test('page-local problem counts come from the lines actually returned', () => {
  const page = mapServerPage(
    wire({
      items: [
        { ts: null, level: 'ERROR', target: null, message: 'a', fields: {}, raw: 'a' },
        { ts: null, level: 'WARN', target: null, message: 'b', fields: {}, raw: 'b' },
        { ts: null, level: 'INFO', target: null, message: 'c', fields: {}, raw: 'c' },
      ],
    }),
  )
  assert.equal(page.errorCount, 1)
  assert.equal(page.warnCount, 1)
})

test('the default level view asks for one server-side set', () => {
  // SPEC §5.4: filtering is server-side, and "errors + warnings" is one request
  // so `total` and the pager describe one filter.
  assert.equal(serverLevelParam('problems'), 'ERROR,WARN')
  assert.equal(serverLevelParam('error'), 'ERROR')
  assert.equal(serverLevelParam('warn'), 'WARN')
  assert.equal(serverLevelParam('info'), 'INFO')
  assert.equal(serverLevelParam('debug'), 'DEBUG')
  assert.equal(serverLevelParam('all'), undefined, 'no level parameter at all')
  assert.equal(serverLevelParam(''), undefined)
})

test('an unknown level is passed through rather than silently widening the view', () => {
  // A typo must produce the server's 400 naming the level, not a view that
  // quietly shows everything while still looking filtered.
  assert.equal(serverLevelParam('spam'), 'SPAM')
})

test('a server with no log file yet is an empty page, not a failure', () => {
  const page = emptyServerPage(0, 50)
  assert.deepEqual(page.entries, [])
  assert.equal(page.total, 0)
  assert.equal(page.hasNext, false)
  assert.equal(page.hasPrev, false)
  assert.equal(page.pageSize, 50, 'the pager still describes the page it is on')
})

test('the listing exposes files newest-first with their sizes', () => {
  const listing = mapServerListing({
    dir: '/var/log/rolap',
    prefix: 'rolap-server.log',
    max_bytes: 104857600,
    files: [
      { name: 'rolap-server.log.2026-11-10.1', size: 2048, modified: '2026-11-10T13:07:58Z' },
      { name: 'rolap-server.log.2026-11-10', size: 1048576, modified: '2026-11-10T12:00:00Z' },
    ],
  })
  assert.equal(listing.dir, '/var/log/rolap')
  assert.equal(listing.maxBytes, 104857600)
  assert.deepEqual(
    listing.files.map((f) => f.name),
    ['rolap-server.log.2026-11-10.1', 'rolap-server.log.2026-11-10'],
  )
})

test('a null file list is an empty listing, not a crash', () => {
  const listing = mapServerListing({ dir: '', prefix: '', max_bytes: 0, files: null })
  assert.deepEqual(listing.files, [])
})
