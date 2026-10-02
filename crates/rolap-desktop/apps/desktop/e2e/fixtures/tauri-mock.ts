import type { Page } from '@playwright/test'

/**
 * A stand-in for the Tauri IPC bridge.
 *
 * Tauri v2's `invoke()` calls `window.__TAURI_INTERNALS__.invoke(cmd, args)`,
 * which only exists inside the real shell. Defining it before any app code runs
 * lets the real Vue app boot in a plain browser, so these tests exercise the
 * actual components, router and stores rather than a stubbed-out copy.
 *
 * That is what makes them able to catch the class of bug we actually hit: a
 * component throwing during render, a page reading a field the command never
 * returned, and state that should preload but does not.
 *
 * NOTE: the payloads are plain JSON, not functions. `page.addInitScript`
 * serializes its argument, and functions do not survive that - a handler map
 * silently arrives as an empty object and every command then rejects. Keep this
 * table as data; do not reintroduce callbacks.
 *
 * Every payload mirrors the JSON the corresponding Rust command returns (see
 * crates/rolap-desktop/src/commands/*.rs). A response missing a field is
 * exactly how the Settings page bug happened, so these are written out in full.
 */

const SCHEMA_FILE = 'schemas/examples/sales_cube.yaml'

const SALES_CUBE_YAML = `cube: sales
grain: store_id
factTable: sales_fact
measures:
  - name: sales_amount
    aggregation: sum
    column: amount
dimensions:
  - name: store
    table: store_dim
    levels:
      - name: store_name
        column: store_name
`

export const RESPONSES: Record<string, unknown> = {
  // --- logs -----------------------------------------------------------------
  read_logs: {
    entries: [
      {
        id: 'app.log.2026-10-01#0',
        timestamp: '2026-10-01T12:00:00.000Z',
        level: 'error',
        target: 'frontend',
        message: "Cannot read properties of undefined (reading 'length')",
        extra: '',
        raw: '{"level":"ERROR"}',
      },
    ],
    total: 1,
    page: 0,
    page_size: 50,
    has_next: false,
    has_prev: false,
    error_count: 1,
    warn_count: 0,
    log_dir: 'C:/Users/test/OlapAssistant/logs',
    files: ['app.log.2026-10-01'],
  },
  get_logging_settings: {
    dir: 'C:/Users/test/OlapAssistant/logs',
    configured_dir: 'C:/Users/test/OlapAssistant/logs',
    project_root: 'C:/Users/test/OlapAssistant',
    project_log_dir: 'C:/Users/test/OlapAssistant/logs',
    temp_dir: 'C:/Temp/olap-assist',
    temp_dir_source: 'TEMP',
    retention_days: 30,
    file_prefix: 'app.log',
  },
  set_log_dir: { dir: 'C:/Users/test/OlapAssistant/logs' },

  // --- schema ---------------------------------------------------------------
  list_schema_files: {
    files: [
      { path: SCHEMA_FILE, name: 'sales_cube.yaml', kind: 'yaml' },
      { path: 'schemas/examples/foodmart_cube.yaml', name: 'foodmart_cube.yaml', kind: 'yaml' },
    ],
  },
  read_schema_file: {
    path: SCHEMA_FILE,
    name: 'sales_cube.yaml',
    content: SALES_CUBE_YAML,
  },
  get_cube_graph: {
    cubes: [
      {
        id: 'sales',
        name: 'sales',
        factTable: 'sales_fact',
        grain: 'store_id',
        measures: [{ name: 'sales_amount', aggregation: 'sum' }],
      },
    ],
    dimensions: [{ id: 'store', name: 'store', table: 'store_dim' }],
    edges: [{ source: 'sales', target: 'store' }],
    notes: [],
  },
  validate_local: { ok: true, checks: [], degraded: false },
  list_schema_archive: { archives: [] },

  // --- xmla -----------------------------------------------------------------
  xmla_discover: '<?xml version="1.0"?><root><DataSource name="foodmart"/></root>',

  // --- settings / server ----------------------------------------------------
  // The shape get_server_settings actually returns. The Settings page used to
  // read version/backend/queries_executed from here, which it never returned,
  // and crashed on `databases.length`; keeping this faithful is the regression
  // guard for that.
  get_server_settings: {
    url: 'http://127.0.0.1:8081',
    databases: ['foodmart', 'sales'],
    active_db: 'foodmart',
  },
  get_server_info: { version: '0.1.0', backend: 'clickhouse' },
}

/** Commands the shell may call whose result these tests do not care about. */
const SILENT = ['log_frontend_event', 'load_config', 'set_server_settings', 'save_config']

export async function installTauriMock(page: Page) {
  await page.addInitScript(
    ({ responses, silent }: { responses: Record<string, unknown>; silent: string[] }) => {
      const ignore = new Set(silent)
      const w = window as unknown as {
        __TAURI_INTERNALS__?: { invoke: (cmd: string, args?: unknown) => Promise<unknown> }
        __MOCKED_CMDS__?: string[]
      }
      w.__MOCKED_CMDS__ = []
      w.__TAURI_INTERNALS__ = {
        async invoke(cmd: string) {
          w.__MOCKED_CMDS__!.push(cmd)
          if (ignore.has(cmd)) return null
          if (!(cmd in responses)) {
            // Mirror the real shell: an unknown command rejects, so a missing
            // fixture surfaces as a test failure rather than an empty screen.
            throw new Error(`unmocked Tauri command: ${cmd}`)
          }
          return responses[cmd]
        },
      }
    },
    { responses: RESPONSES, silent: SILENT },
  )
}

/** Commands the page actually invoked, in order, for assertions and debugging. */
export function mockedCommands(page: Page) {
  return page.evaluate(
    () => (window as unknown as { __MOCKED_CMDS__: string[] }).__MOCKED_CMDS__ ?? [],
  )
}

/**
 * Collects uncaught errors and console errors.
 *
 * A component that throws while rendering is exactly the failure these tests
 * exist to catch: the page goes blank, or the whole scheduler wedges. Asserting
 * the console stayed clean turns that into a readable failure instead of a
 * timeout. Unmocked-command rejections are filtered out, since those indicate a
 * gap in the fixtures rather than a product bug.
 */
export function watchForErrors(page: Page) {
  const problems: string[] = []
  page.on('pageerror', (err) => {
    if (!/unmocked Tauri command/.test(err.message)) problems.push(`pageerror: ${err.message}`)
  })
  page.on('console', (msg) => {
    if (msg.type() !== 'error') return
    const text = msg.text()
    // 404s are favicon/dev-server noise; unmocked commands are fixture gaps.
    if (/favicon|404 \(Not Found\)|unmocked Tauri command/.test(text)) return
    problems.push(`console.error: ${text}`)
  })
  return problems
}

export { SCHEMA_FILE }
