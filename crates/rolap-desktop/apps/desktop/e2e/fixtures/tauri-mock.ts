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

  // --- query ----------------------------------------------------------------
  /**
   * The Query page's examples target the default cube, FoodMartSales, grouped
   * by `[Product].[Brand]`, so the mock answers with that shape.
   *
   * `execute_mdx` resolves here so a journey can assert the success path
   * (result grid, row count). The rejection path is per-journey behaviour and
   * lives in the test, via `fails(...)` - see e2e/journeys/query.spec.ts.
   */
  execute_mdx: {
    columns: [
      { name: 'Brand', type: 'string' },
      { name: 'Unit Sales', type: 'number' },
    ],
    // QueryResultJson.rows is Vec<Vec<Value>>, so a row is a positional array -
    // not an object with named cells. Query.vue maps the snake_case wire shape
    // to its camelCase result, which is why rowCount/executionTimeMs work.
    rows: [
      ['Buchanan', 286],
      ['Flair', 152],
    ],
    row_count: 2,
    elapsed_ms: 12,
  },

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

  // --- dashboard -------------------------------------------------------------
  // The wire shape of GET /server/info in crates/rolap-server/src/control.rs.
  // The dashboard used to call `xmla_discover` and then hardcode
  // `databases: ['foodmart']` / `queries_executed: 0`, so these three commands
  // are what it must actually ask.
  get_server_info: {
    version: '0.1.0',
    backend: 'clickhouse',
    uptime: '42s',
    schema_path: 'schemas/examples/foodmart_cube.yaml',
    cube_count: 1,
  },

  // Shape of the `list_databases` Tauri command: { databases: [...] } with the
  // per-connection fields it projects out of OlapAssist.yaml. Three entries, so
  // a hardcoded count of 1 fails J1.1.
  list_databases: {
    databases: [
      { name: 'ClickHouse Local', type: 'clickhouse', host: '127.0.0.1', port: 9000, database: 'default' },
      { name: 'ClickHouse Dev', type: 'clickhouse', host: '127.0.0.1', port: 9000, database: 'foodmart' },
      { name: 'ClickHouse Prod', type: 'clickhouse', host: 'ch.internal', port: 9000, database: 'foodmart' },
    ],
  },

  // Shape of the `get_active_database` command. Note `schema` is present but
  // `password` is not: the command deliberately never returns the credential.
  get_active_database: {
    name: 'ClickHouse Dev',
    type: 'clickhouse',
    host: '127.0.0.1',
    port: 9000,
    user: 'rolap',
    database: 'foodmart',
    schema: 'schemas/examples/foodmart_cube.yaml',
  },

  // Recorded even though no test asserts on its value: the logging wrapper
  // calls this command for every IPC failure, and journey tests assert on the
  // resulting call rather than on a returned payload.
  log_frontend_event: null,
}

/** Commands that succeed without a meaningful fixture payload. */
const NULL_COMMANDS = ['load_config', 'set_server_settings', 'save_config']

export async function installTauriMock(page: Page) {
  await page.addInitScript(
    ({ responses, passthrough }: { responses: Record<string, unknown>; passthrough: string[] }) => {
      const ignore = new Set(passthrough)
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
    { responses: RESPONSES, passthrough: NULL_COMMANDS },
  )
}

/** Commands the page actually invoked, in order, for assertions and debugging. */
export function mockedCommands(page: Page) {
  return page.evaluate(
    () => (window as unknown as { __MOCKED_CMDS__: string[] }).__MOCKED_CMDS__ ?? [],
  )
}

/**
 * Make one command reject, mirroring how Tauri surfaces a command failure.
 *
 * `execute_mdx` is the case that matters: the Query page catches the rejection
 * and renders it, so nothing reaches the global handlers and no pageerror fires.
 * That is precisely why a failing query left no trace in the log and the page
 * could wedge with nothing to read - so the test has to drive the failure
 * explicitly instead of relying on an uncaught error.
 */
export async function installFailingCommand(page: Page, cmd: string, message: string) {
  await page.addInitScript(
    ({ cmd: name, msg }: { cmd: string; msg: string }) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__?: { invoke: (c: string, a?: unknown) => Promise<unknown> }
        __FAILING__?: Record<string, string>
      }
      w.__FAILING__ = { ...(w.__FAILING__ ?? {}), [name]: msg }
      const inner = w.__TAURI_INTERNALS__?.invoke
      if (!inner) return
      w.__TAURI_INTERNALS__ = {
        invoke: async (c: string, a?: unknown) => {
          const failure = w.__FAILING__?.[c]
          if (failure) throw new Error(failure)
          return inner(c, a)
        },
      }
    },
    { cmd, msg: message },
  )
}

/**
 * Wait until Monaco is genuinely interactive, then prove the page still answers.
 *
 * Monaco's first layout can be expensive and synchronous. Interacting before it
 * is ready makes the main-thread behavior timing-dependent, so tests gate on
 * the editor's own readiness signal rather than a sleep. QueryEditor sets
 * data-monaco-ready once the editor exists and has painted.
 *
 * Pages with no editor are ready as soon as they paint, so this is safe to call
 * anywhere; it just returns immediately when there is nothing to wait for.
 */
export async function waitForEditorReady(page: Page) {
  await page
    .waitForFunction(
      () => {
        const el = document.querySelector('[data-monaco-ready]')
        // No editor on this page, or the editor is ready.
        return !el || el.getAttribute('data-monaco-ready') === 'true'
      },
      undefined,
      { timeout: 30_000 },
    )
    .catch(() => {
      throw new Error(
        'Monaco never became ready - the editor never finished its first layout, ' +
          'so any interaction would block the main thread',
      )
    })
  await expectResponsive(page)
}

/**
 * Resolve as soon as the main thread answers, or throw if it does not.
 *
 * A freeze in this app looks like an idle process, not a busy one, so CPU-based
 * checks are useless. The only reliable signal is whether the page can still
 * run a task: a wedged renderer never resolves the evaluate. Use it after any
 * action that is supposed to be quick.
 */
export async function expectResponsive(page: Page, timeout = 5_000) {
  await page.evaluate(() => 1, undefined, { timeout }).catch(() => {
    throw new Error(
      'page main thread did not respond within the timeout - the renderer is wedged (freeze)',
    )
  })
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
