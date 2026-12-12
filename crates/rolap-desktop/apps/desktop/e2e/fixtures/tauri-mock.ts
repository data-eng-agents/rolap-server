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

  // --- the server's own application log (SPEC §4) ---------------------------
  // `GET /logs/app/files`: newest first, only files this server wrote.
  list_server_log_files: {
    dir: '/var/log/rolap',
    prefix: 'rolap-server.log',
    max_bytes: 104857600,
    files: [
      { name: 'rolap-server.log.2026-11-10', size: 4096, modified: '2026-11-10T13:07:58Z' },
      { name: 'rolap-server.log.2026-11-09', size: 2048, modified: '2026-11-09T23:59:00Z' },
    ],
  },
  // `GET /logs/app`: the same shape as `/logs/queries` but with log lines.
  // Deliberately a different level/target/message from `read_logs` above, so a
  // journey that renders the local fixture while claiming to show the server
  // fails instead of passing on identical data.
  read_server_logs: {
    items: [
      {
        ts: '2026-11-10T13:07:58.964Z',
        level: 'ERROR',
        target: 'rolap_server::control',
        message: 'clickhouse refused the members query',
        fields: { backend: 'clickhouse', rows: 7 },
        raw: '{"timestamp":"2026-11-10T13:07:58.964Z","level":"ERROR","target":"rolap_server::control","fields":{"message":"clickhouse refused the members query","rows":7}}',
      },
    ],
    total: 1,
    page: 0,
    page_size: 50,
    file: 'rolap-server.log.2026-11-10',
    truncated: false,
    has_next: false,
    has_prev: false,
  },

  // --- server query history -------------------------------------------------
  // What `GET /logs/queries` returns for the Queries tab. Two rows so a journey
  // can assert both the successful path (SQL present) and the failed one
  // ("No SQL generated", error text).
  query_history: {
    entries: [
      {
        request_id: '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b',
        user_id: '11111111-2222-3333-4444-555555555555',
        tenant_id: null,
        cube: 'Sales',
        mdx_text: 'SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]',
        compiled_sql: 'SELECT sum(unit_sales) FROM sales_fact',
        backend: 'clickhouse',
        started_at: '2026-11-09T09:00:00+00:00',
        duration_ms: 12,
        row_count: 40,
        status: 'success',
        error_message: null,
      },
      {
        request_id: '9a7d3b62-7a0f-4c2e-8b1c-2d3e4f5a6b7c',
        user_id: '11111111-2222-3333-4444-555555555555',
        tenant_id: null,
        cube: 'Inventory',
        mdx_text: 'SELECT [Measures].[Units] ON COLUMNS FROM [Inventory]',
        compiled_sql: null,
        backend: null,
        started_at: '2026-11-09T09:01:00+00:00',
        duration_ms: 3,
        row_count: null,
        status: 'error',
        error_message: "unknown member 'Nope'",
      },
    ],
    total: 2,
    page: 0,
    page_size: 50,
    has_next: false,
    has_prev: false,
  },
  purge_query_history: { deleted: 2 },
  list_system_events: {
    entries: [
      {
        event_id: 'evt-1',
        event_type: 'server_started',
        actor: 'system',
        target: 'rolap-server',
        status: 'ok',
        detail: 'backend=clickhouse',
        request_id: null,
        created_at: '2026-11-09T08:59:00+00:00',
      },
    ],
    total: 1,
    page: 0,
    page_size: 50,
    has_next: false,
    has_prev: false,
  },
  purge_system_events: { deleted: 1 },
  get_audit_summary: {
    audit: {
      total_queries: 2,
      success_queries: 1,
      error_queries: 1,
      cancelled_queries: 0,
      governor_rejected_queries: 0,
      total_events: 1,
      error_events: 0,
      avg_duration_ms: 7.5,
    },
    active_queries: 0,
    cache: {
      l0_schemas: { entries: 1, weighted_bytes: 1, hits: 1, misses: 0, hit_rate: 1.0 },
      l1_members: { entries: 2, weighted_bytes: 2, hits: 3, misses: 1, hit_rate: 0.75 },
      l2_plans: { entries: 2, weighted_bytes: 2, hits: 2, misses: 1, hit_rate: 0.67 },
      l3_results: { entries: 1, weighted_bytes: 512, hits: 1, misses: 1, hit_rate: 0.5 },
      total_hits: 7,
      total_misses: 3,
      overall_hit_rate: 0.7,
    },
  },
  list_active_queries: { active: [], count: 0 },
  cancel_running_query: { cancelled: true, request_id: '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b' },
  get_cache_stats: {
    l0_schemas: { entries: 1, weighted_bytes: 1, hits: 1, misses: 0, hit_rate: 1.0 },
    l1_members: { entries: 2, weighted_bytes: 2, hits: 3, misses: 1, hit_rate: 0.75 },
    l2_plans: { entries: 2, weighted_bytes: 2, hits: 2, misses: 1, hit_rate: 0.67 },
    l3_results: { entries: 1, weighted_bytes: 512, hits: 1, misses: 1, hit_rate: 0.5 },
    total_hits: 7,
    total_misses: 3,
    overall_hit_rate: 0.7,
  },
  invalidate_cache: { invalidated: true, scope: 'all', removed: 0 },
  export_query_logs: {
    filename: 'rolap-query-log.csv',
    contentType: 'text/csv; charset=utf-8',
    content: 'request_id,user_id,tenant_id,cube,status\n8f6c2a51,11111111,,Sales,success\n',
  },
  export_system_events: {
    filename: 'rolap-system-events.jsonl',
    contentType: 'application/x-ndjson; charset=utf-8',
    content: '{"event_id":"evt-1","event_type":"server_started","status":"ok"}\n',
  },
  list_tasks: {
    entries: [
      {
        task_id: 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee',
        task_type: 'iceberg_compact_data_files',
        status: 'succeeded',
        idempotency_key: 'iceberg:duckdb_iceberg:rustfs_catalog.sales.sales_fact:compact_data_files',
        request_id: '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b',
        actor: 'admin',
        target: 'duckdb_iceberg:rustfs_catalog.sales.sales_fact',
        progress_pct: 100,
        checkpoint_json: '{"action":"compact_data_files","step":"completed"}',
        error_message: null,
        created_at: '2026-12-10T01:00:00Z',
        updated_at: '2026-12-10T01:00:12Z',
        lease_expires_at: null,
      },
    ],
    total: 1,
    page: 0,
    page_size: 50,
    has_next: false,
    has_prev: false,
  },
  cancel_task: {
    cancelled: true,
    task_id: 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee',
  },
  list_iceberg_tables: {
    datasource: 'duckdb_iceberg',
    engine: 'duckdb',
    datasources: [
      { name: 'duckdb_iceberg', dialect: 'duckdb', database: 'rustfs_catalog.sales', is_lakehouse: true },
    ],
    tables: [
      {
        schema: 'rustfs_catalog.sales',
        name: 'sales_fact',
        full_name: 'rustfs_catalog.sales.sales_fact',
        estimated_rows: 86837,
      },
    ],
  },
  list_iceberg_snapshots: {
    datasource: 'duckdb_iceberg',
    table: 'rustfs_catalog.sales.sales_fact',
    columns: ['sequence_number', 'snapshot_id', 'timestamp_ms', 'manifest_list'],
    count: 2,
    snapshots: [
      {
        sequence_number: 2,
        snapshot_id: '90210002',
        timestamp_ms: 1_733_800_600_000,
        manifest_list: 's3://iceberg/metadata/snap-2.avro',
      },
      {
        sequence_number: 1,
        snapshot_id: '90210001',
        timestamp_ms: 1_733_790_000_000,
        manifest_list: 's3://iceberg/metadata/snap-1.avro',
      },
    ],
  },
  run_iceberg_maintenance: {
    dry_run: true,
    queued: false,
    action: 'compact_data_files',
    datasource: 'duckdb_iceberg',
    table: 'rustfs_catalog.sales.sales_fact',
    safeguard_ok: true,
    plan_sql: [
      "CALL iceberg_rewrite_data_files(table => 'rustfs_catalog.sales.sales_fact', target_file_size_bytes => 268435456)",
    ],
    warnings: [],
  },

  // --- server endpoint ------------------------------------------------------
  // Persists the URL and, when supplied, the control-plane credentials. Note it
  // echoes no password back: the command returns only `{ success }`, so nothing
  // can leak into the DOM through a response.
  set_server_settings: { success: true },

  // ADR-0014: the settings page asks whether this machine can store a password
  // in the OS keychain. The fixture says yes, which is the shipped default; a
  // journey that needs the warning overrides it with
  // `keychain_status: { available: false, ... }`.
  keychain_status: { available: true },

  // The explicit opt-in for config-file storage, reachable only from the
  // warning above.
  allow_config_password: { success: true },

  // R5 P4c: what the server presents, for out-of-band confirmation. `https` is
  // false here because every other journey points at a plaintext endpoint; the
  // pin journey overrides it with a fingerprint.
  server_certificate: {
    https: false,
    fingerprint: null,
    pinned_fingerprint: null,
    matches_pin: null,
  },

  // Storing and clearing a pin. Both echo the profile they touched and nothing
  // else: a fingerprint is public, a credential is not.
  pin_server_certificate: { success: true, profile: 'default', pinned_fingerprint: null },
  clear_server_pin: { success: true, profile: 'default' },

  // R5 P4d: the connect sequence's verdict. This is the *connected* shape; the
  // journeys override it with `degraded` (an old api_version) or `failed` states
  // to exercise the banner and the status bar's failure colour.
  server_status: {
    state: 'connected',
    profile: 'default',
    url: 'http://localhost:8081',
    version: '0.1.0',
    api_version: 1,
    capabilities: ['server.info', 'logs.app'],
    label: 'server 0.1.0 · api 1 · default',
    fault: null,
    checked_at_unix: 1_732_000_000,
  },

  // Per-database liveness probe. It is addressed by configured database name, so
  // the production command can look the stored credential up in the shell instead
  // of receiving it from the WebView.
  probe_database: { ok: true },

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

  /**
   * L1 (shape) and L2 (YAML) only - `validate_local` never touches the network.
   *
   * The L2 check carries a real line/column so the journey that clicks a
   * validation error and expects the editor to jump there has something to jump
   * to. A fixture whose checks are all empty would let that feature rot
   * silently, because "no errors" renders the same whether the jump works or not.
   */
  validate_local: {
    ok: false,
    degraded: false,
    checks: [
      {
        level: 'L1',
        origin: 'local',
        name: 'model shape',
        passed: true,
        errors: [],
      },
      {
        level: 'L2',
        origin: 'local',
        name: 'YAML parses',
        passed: false,
        errors: [
          {
            line: 7,
            col: 3,
            severity: 'error',
            message: "cube 'Sales' is missing a grain",
          },
          {
            line: 14,
            col: 5,
            severity: 'warning',
            message: "dimension 'Region' is not referenced by any cube",
          },
        ],
      },
    ],
  },

  /** L3/L3b/L4 from the control plane. Clean, so the happy path stays readable. */
  validate_schema_remote: {
    ok: true,
    degraded: false,
    checks: [
      { level: 'L3', origin: 'server', name: 'cubes and measures resolve', passed: true, errors: [] },
      { level: 'L3b', origin: 'server', name: 'referenced schemas are loaded', passed: true, errors: [] },
      { level: 'L4', origin: 'server', name: 'tables exist in ClickHouse', passed: true, errors: [] },
    ],
  },

  /**
   * The optimistic-concurrency save path. `expected_disk` is echoed back by the
   * real command only when it still matches, so a fixture that always succeeded
   * would hide the 409 guard entirely.
   */
  save_schema_file_archived: {
    success: true,
    noop: false,
    archive_path: 'schemas/.archive/sales_cube.2026-10-01T120000.bak',
    meta_path: 'schemas/.archive/sales_cube.2026-10-01T120000.meta.json',
    physical_check: {
      ok: true,
      degraded: false,
      checks: [
        { level: 'L1', origin: 'local', name: 'model shape', passed: true, errors: [] },
        { level: 'L2', origin: 'local', name: 'YAML parses', passed: true, errors: [] },
        { level: 'L4', origin: 'server', name: 'tables exist in ClickHouse', passed: true, errors: [] },
      ],
    },
  },

  list_schema_archive: {
    archives: [
      {
        timestamp: '2026-10-01T12:00:00Z',
        bakPath: 'schemas/.archive/sales_cube.2026-10-01T120000.bak',
        metaPath: 'schemas/.archive/sales_cube.2026-10-01T120000.meta.json',
        author: 'schema-studio',
        diffSummary: '+2 -1 lines',
        validationPassed: true,
      },
      {
        timestamp: '2026-09-30T09:14:00Z',
        bakPath: 'schemas/.archive/sales_cube.2026-09-30T091400.bak',
        metaPath: 'schemas/.archive/sales_cube.2026-09-30T091400.meta.json',
        author: 'schema-studio',
        diffSummary: '+8 -4 lines',
        validationPassed: false,
      },
    ],
  },

  /** Restoring is non-destructive: the command re-archives the current content first. */
  restore_schema_archive: { success: true, archivedCurrent: true },

  reload_schema: { reloaded: true },
  /**
   * The real `get_cube_graph` wire shape: snake_case, dimensions nested inside
   * the cube, and joins on each dimension. The mock previously returned
   * camelCase `factTable` plus top-level `dimensions`/`edges`, which no command
   * produces - so Schema Studio's summary read zeros against the real server
   * while the test passed against the mock.
   */
  get_cube_graph: {
    cubes: [
      {
        name: 'sales',
        description: null,
        datasource: 'clickhouse_prod',
        fact_table: 'sales_fact',
        grain: 'one row per order line',
        source_file: SCHEMA_FILE,
        measures: [
          { name: 'sales_amount', column: 'net_amount', aggregation: 'sum', expression: null },
          { name: 'freight_cost', column: 'freight', aggregation: 'sum', expression: null },
        ],
        dimensions: [
          {
            name: 'store',
            table: 'store_dim',
            ref: null,
            join: { fact_column: 'store_id', dim_column: 'store_id', relationship: 'many_to_one' },
            hierarchies: [{ name: 'Store', levels: [{ name: 'Store Name', column: 'store_name' }] }],
          },
        ],
        roles: [],
      },
    ],
    notes: [],
  },

  // --- xmla -----------------------------------------------------------------
  xmla_discover: '<?xml version="1.0"?><root><DataSource name="foodmart"/></root>',

  // --- query ----------------------------------------------------------------
  /**
   * The Query page's examples target the default cube, Sales, grouped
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
  explain_mdx: {
    ok: true,
    catalog: 'FoodMart',
    cube: 'Sales',
    backend: 'clickhouse',
    fact_table: 'sales_fact_1997',
    effective_table: 'sales_fact_1997',
    used_aggregate_table: false,
    has_rls: false,
    role: null,
    mdx: 'SELECT {[Measures].[Unit Sales]} ON COLUMNS, {[Product].[Brand].Members} ON ROWS FROM [Sales]',
    sql: 'SELECT "product"."brand_name", SUM("sales_fact_1997"."unit_sales") AS "Unit Sales" FROM "sales_fact_1997" GROUP BY "product"."brand_name"',
    stages: [
      { id: 'mdx_ast', title: '1. MDX AST', summary: 'Parsed 2 axis/axes, 0 WITH member(s), drillthrough=false', detail: 'cube=Sales | axes=2 | measures=Unit Sales' },
      { id: 'olap_ir', title: '2. OLAP IR & ADR-0001 RLS', summary: 'No active row-security filter for principal', detail: 'catalog=FoodMart | security_injected=false' },
      { id: 'rel_plan', title: '3. Relational Plan & Aggregate Routing', summary: "Scanning base fact table 'sales_fact_1997'", detail: 'effective_table=sales_fact_1997 | used_aggregate_table=false' },
      { id: 'dialect_sql', title: '4. Dialect SQL & Capabilities', summary: "Compiled for 'clickhouse' dialect", detail: 'SELECT ...' },
    ],
  },
  sync_live_catalog: {
    registered: true,
    name: 'sales',
    cubes: ['sales'],
  },
  semantic_drillthrough: {
    cube: 'sales',
    columns: ['product_id', 'store_id', 'unit_sales', 'net_amount'],
    rows: [
      [101, 2, 4, 14.2],
      [204, 2, 2, 7.5],
    ],
    row_count: 2,
    truncated: false,
    mdx: 'DRILLTHROUGH MAXROWS 1000 SELECT FROM [sales] WHERE ([store].[Store Name].[Buchanan])',
    sql: 'SELECT product_id, store_id, unit_sales, net_amount FROM sales_fact LIMIT 1000',
  },
  create_pivot_report: {
    id: '77777777-8888-9999-aaaa-bbbbbbbbbbbb',
    name: 'sales pivot',
    created_at: '2026-12-05T12:00:00Z',
    config: {
      cube: 'sales',
      rows: [{ dimension: 'store', hierarchy: 'Store', level: 'Store Name' }],
      columns: [],
      values: ['sales_amount'],
      filters: [],
    },
  },
  get_pivot_report: {
    id: '77777777-8888-9999-aaaa-bbbbbbbbbbbb',
    name: 'sales pivot',
    created_at: '2026-12-05T12:00:00Z',
    config: {
      cube: 'sales',
      rows: [{ dimension: 'store', hierarchy: 'Store', level: 'Store Name' }],
      columns: [],
      values: ['sales_amount'],
      filters: [],
    },
  },
  list_pivot_reports: {
    reports: [],
    count: 0,
  },

  // --- settings / server ----------------------------------------------------
  // The shape get_server_settings actually returns. The Settings page used to
  // read version/backend/queries_executed from here, which it never returned,
  // and crashed on `databases.length`; keeping this faithful is the regression
  // guard for that.
get_server_settings: {
    url: 'http://127.0.0.1:8081',
    // Control-plane credentials are deliberately absent from this response. The
    // command returns only whether they are configured, and the password must
    // never be echoed back into the UI.
    has_credentials: true,
    databases: ['foodmart', 'sales'],
    active_db: 'foodmart',
    // R5: the profile list. `fingerprint` is the pin (null = system trust store),
    // and it is per profile because two servers do not share a certificate.
    active_profile: 'default',
    profiles: [
      {
        name: 'default',
        url: 'http://127.0.0.1:8081',
        has_credentials: true,
        password_in_config: false,
        credential_ref: 'default',
        pinned: false,
        fingerprint: null,
      },
    ],
  },

  // --- dashboard -------------------------------------------------------------
  // The wire shape of GET /server/info in crates/rolap-server/src/control.rs.
  // The dashboard used to call `xmla_discover` and then hardcode
  // `databases: ['foodmart']` / `queries_executed: 0`, so these three commands
  // are what it must actually ask.
  get_server_info: {
    version: '0.1.0',
    // R0: the wire contract the manager gates UI on. `logs.app` is what makes
    // the Logs page offer the server as a source (SPEC §5.1/§5.5), so a fixture
    // that omits it would make every remote-log journey unreachable.
    api_version: 1,
    capabilities: [
      'server.info',
      'xmla.discover',
      'xmla.execute',
      'schema.validate',
      'schema.reload',
      'schema.list',
      'logs.queries',
      'logs.app',
      'logs.events',
      'logs.events.recent',
      'logs.export',
      'logs.summary',
      'queries.manage',
      'tasks.manage',
      'cache.manage',
      'catalogs.list',
      'datasources.list',
      'catalog.introspect',
      'semantic.query',
      'semantic.drillthrough',
      'mdx.explain',
      'pivot.reports',
      'lakehouse.iceberg',
      'mcp.tools',
      'pgwire.sql',
      'flight.sql',
      'flight.diagnostics',
      'license.manage',
    ],
    backend: 'clickhouse',
    uptime: '42s',
    schema_path: 'schemas/examples/foodmart_cube.yaml',
    cube_count: 1,
  },

  // R0: what `get_server_capabilities` returns (the reduced contract fields).
  // Kept in step with `get_server_info` above; a fixture that answered an empty
  // list would remove the server log source from every journey.
  get_server_capabilities: {
    api_version: 1,
    version: '0.1.0',
    capabilities: [
      'server.info',
      'xmla.discover',
      'xmla.execute',
      'schema.validate',
      'schema.reload',
      'schema.list',
      'logs.queries',
      'logs.app',
      'logs.events',
      'logs.events.recent',
      'logs.export',
      'logs.summary',
      'queries.manage',
      'tasks.manage',
      'cache.manage',
      'catalogs.list',
      'datasources.list',
      'catalog.introspect',
      'semantic.query',
      'semantic.drillthrough',
      'mdx.explain',
      'pivot.reports',
      'lakehouse.iceberg',
      'mcp.tools',
      'pgwire.sql',
      'flight.sql',
      'flight.diagnostics',
      'license.manage',
    ],
  },

  // Shape of the `list_databases` Tauri command: { databases: [...] } with the
  // per-connection fields it projects out of OlapAssist.yaml. Three entries, so
  // a hardcoded count of 1 fails J1.1.
  //
  // `user` and `schema` are present because the command returns them: the edit
  // form is prefilled from this list. `password` is deliberately absent - a
  // fixture that grows one is asserting a shape the command cannot produce.
  list_databases: {
    databases: [
      { name: 'ClickHouse Local', type: 'clickhouse', host: '127.0.0.1', port: 9000, user: 'rolap', database: 'default', schema: 'foodmart_cube.yaml' },
      { name: 'ClickHouse Dev', type: 'clickhouse', host: '127.0.0.1', port: 9000, user: 'rolap', database: 'foodmart', schema: 'schemas/examples/foodmart_cube.yaml' },
      { name: 'ClickHouse Prod', type: 'clickhouse', host: 'ch.internal', port: 9000, user: 'rolap', database: 'foodmart', schema: null },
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

  // Probes a configured database by name. The password stays in the shell, so
  // this takes a name and nothing else - a fixture asserting on host/port here
  // would be asserting a call shape the UI no longer makes.
  probe_database: { ok: true },

  // GET /schema/list: what the *server* has loaded, which is not the same as the
  // schema files on disk. SchemaPanel renders this.
  list_schemas: {
    schemas: [
      {
        path: 'schemas/examples/foodmart_cube.yaml',
        cubes: ['Sales'],
        cube_count: 1,
      },
    ],
  },

  // --- raw catalog introspection (Cube Wizard) ------------------------------
  list_datasources: {
    datasources: [
      { name: 'clickhouse_prod', dialect: 'clickhouse', database: 'foodmart', is_lakehouse: false },
      { name: 'duckdb_iceberg', dialect: 'duckdb', database: 'rustfs_catalog.sales', is_lakehouse: true },
    ],
    count: 2,
  },
  introspect_source_tables: {
    source: 'ClickHouse Dev',
    engine: 'clickhouse',
    schemas: ['foodmart'],
    tables: [
      { schema: 'foodmart', name: 'sales_fact_1997', full_name: 'foodmart.sales_fact_1997', table_type: 'MergeTree', row_count: 86837 },
      { schema: 'foodmart', name: 'product', full_name: 'foodmart.product', table_type: 'MergeTree', row_count: 1560 },
      { schema: 'foodmart', name: 'store', full_name: 'foodmart.store', table_type: 'MergeTree', row_count: 24 },
      { schema: 'foodmart', name: 'time_by_day', full_name: 'foodmart.time_by_day', table_type: 'MergeTree', row_count: 730 },
    ],
  },
  introspect_table_columns: {
    source: 'ClickHouse Dev',
    schema: 'foodmart',
    table: 'sales_fact_1997',
    full_name: 'foodmart.sales_fact_1997',
    columns: [
      { name: 'product_id', data_type: 'Int32', nullable: false, is_key: true },
      { name: 'time_id', data_type: 'Int32', nullable: false, is_key: true },
      { name: 'store_id', data_type: 'Int32', nullable: false, is_key: true },
      { name: 'store_sales', data_type: 'Decimal(10, 4)', nullable: false, is_key: false },
      { name: 'store_cost', data_type: 'Decimal(10, 4)', nullable: false, is_key: false },
      { name: 'unit_sales', data_type: 'Decimal(10, 4)', nullable: false, is_key: false },
    ],
  },
  preview_source_table: {
    source: 'ClickHouse Dev',
    schema: 'foodmart',
    table: 'sales_fact_1997',
    full_name: 'foodmart.sales_fact_1997',
    columns: [
      { name: 'product_id', type: 'Int32' },
      { name: 'time_id', type: 'Int32' },
      { name: 'store_id', type: 'Int32' },
      { name: 'store_sales', type: 'Decimal(10, 4)' },
      { name: 'unit_sales', type: 'Decimal(10, 4)' },
    ],
    rows: [
      [337, 371, 2, 14.2, 4],
      [1512, 371, 2, 6.45, 3],
    ],
    row_count: 2,
  },

  // --- licensing ------------------------------------------------------------
  get_license_status: {
    license: {
      edition: 'community',
      edition_label: 'Community',
      tier: 'community',
      status: 'community_free',
      licensed_to: null,
      seats: 1,
      is_trial: false,
      trial_days_remaining: null,
      trial_eligible: true,
      trial_claimed_at: null,
      trial_blocked_reason: null,
      expires_at: null,
      grace_active: false,
      masked_key: null,
      unlocked_engines: ['clickhouse'],
      unlocked_features: [
        'clickhouse',
        'server_dashboard',
        'xmla_mdx',
        'excel_odc',
        'visual_cube_designer',
        'browser_pivot',
        'csv_xlsx_export',
      ],
      clickhouse_free_forever: true,
      fingerprint_prefix: 'e2e-mock',
      reason: null,
    },
  },
  activate_license_key: {
    license: {
      edition: 'pro',
      edition_label: 'Pro',
      tier: 'professional',
      status: 'valid',
      licensed_to: 'E2E Workspace',
      seats: 5,
      is_trial: false,
      trial_days_remaining: null,
      trial_eligible: true,
      trial_claimed_at: null,
      trial_blocked_reason: null,
      expires_at: null,
      grace_active: false,
      masked_key: 'OLAP-PRO-****',
      unlocked_engines: ['clickhouse', 'doris', 'starrocks', 'duckdb', 'delta', 'parquet_s3', 'ducklake'],
      unlocked_features: ['clickhouse', 'doris', 'starrocks', 'duckdb_federation', 'powerbi_directquery_flightsql'],
      clickhouse_free_forever: true,
      fingerprint_prefix: 'e2e-mock',
      reason: null,
    },
  },
  start_trial_license: {
    license: {
      edition: 'pro',
      edition_label: '14-Day Trial (Pro + Lakehouse)',
      tier: 'server_eval',
      status: 'valid',
      licensed_to: '14-Day Trial (user@example.com)',
      seats: 5,
      is_trial: true,
      trial_days_remaining: 14,
      trial_eligible: false,
      trial_claimed_at: 1733800000,
      trial_blocked_reason: 'Active 14-day trial already running on this machine.',
      expires_at: 1735009600,
      grace_active: false,
      masked_key: 'TRIAL-14D-ACTIVE',
      unlocked_engines: ['clickhouse', 'doris', 'starrocks', 'duckdb', 'iceberg_rest', 'delta', 'parquet_s3', 'ducklake'],
      unlocked_features: ['clickhouse', 'doris', 'starrocks', 'duckdb_federation', 'iceberg_rest', 'powerbi_directquery_flightsql'],
      clickhouse_free_forever: true,
      fingerprint_prefix: 'e2e-mock',
      reason: null,
    },
  },
  deactivate_license: {
    license: {
      edition: 'community',
      edition_label: 'Community',
      tier: 'community',
      status: 'community_free',
      licensed_to: null,
      seats: 1,
      is_trial: false,
      trial_days_remaining: null,
      trial_eligible: false,
      trial_claimed_at: 1733800000,
      trial_blocked_reason: '14-day free trial was already claimed on this installation.',
      expires_at: null,
      grace_active: false,
      masked_key: null,
      unlocked_engines: ['clickhouse'],
      unlocked_features: ['clickhouse', 'server_dashboard', 'xmla_mdx', 'excel_odc', 'visual_cube_designer', 'browser_pivot', 'csv_xlsx_export'],
      clickhouse_free_forever: true,
      fingerprint_prefix: 'e2e-mock',
      reason: null,
    },
  },

  // Recorded even though no test asserts on its value: the logging wrapper
  // calls this command for every IPC failure, and journey tests assert on the
  // resulting call rather than on a returned payload.
  log_frontend_event: null,

  get_flight_diagnostics: {
    enabled: true,
    listener_active: true,
    bind: '127.0.0.1:8815',
    endpoint_uri: 'grpc://127.0.0.1:8815',
    tls_enabled: false,
    active_sessions: 2,
    statement_handles: 3,
    total_streams: 2,
    error_streams: 0,
    total_handshakes: 2,
    total_rows: 1240,
    total_ipc_bytes: 98304,
    p50_ms: 11.4,
    p95_ms: 19.8,
    p99_ms: 19.8,
    avg_ms: 15.6,
    min_ms: 11.4,
    max_ms: 19.8,
    avg_ttfb_ms: 12.1,
    avg_throughput_mb_s: 42.5,
    stage_averages: {
      auth_ms: 0.45,
      plan_ms: 1.85,
      exec_ms: 9.8,
      encode_ms: 3.5,
    },
    recent_streams: [
      {
        id: 'fl-sample-1',
        operation: 'do_get_statement',
        protocol: 'arrow_flight_sql',
        request_id: '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b',
        actor: 'rolap',
        catalog: 'FoodMart',
        cube: 'Sales',
        sql_preview: 'SELECT "Year", "Unit Sales" FROM "Sales" LIMIT 50',
        status: 'ok',
        error_message: null,
        started_at: '2026-12-12T08:00:00Z',
        auth_ms: 0.4,
        plan_ms: 1.9,
        exec_ms: 13.5,
        encode_ms: 4.0,
        ttfb_ms: 15.8,
        total_ms: 19.8,
        rows: 1000,
        batches: 2,
        ipc_bytes: 81920,
        throughput_mb_s: 48.2,
      },
      {
        id: 'fl-sample-2',
        operation: 'stream_probe',
        protocol: 'arrow_flight_sql',
        request_id: null,
        actor: 'probe:rolap',
        catalog: 'FoodMart',
        cube: 'Sales',
        sql_preview: 'SELECT 1',
        status: 'ok',
        error_message: null,
        started_at: '2026-12-12T07:59:30Z',
        auth_ms: 0.5,
        plan_ms: 1.8,
        exec_ms: 6.1,
        encode_ms: 3.0,
        ttfb_ms: 8.4,
        total_ms: 11.4,
        rows: 240,
        batches: 2,
        ipc_bytes: 16384,
        throughput_mb_s: 36.8,
      },
    ],
  },
  run_flight_stream_probe: {
    ok: true,
    sample: {
      id: 'fl-probe-new',
      operation: 'stream_probe',
      protocol: 'arrow_flight_sql',
      request_id: '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b',
      actor: 'probe:rolap',
      catalog: 'FoodMart',
      cube: 'Sales',
      sql_preview: 'SELECT "Year", "Unit Sales" FROM "Sales" LIMIT 50',
      status: 'ok',
      error_message: null,
      started_at: '2026-12-12T08:05:00Z',
      auth_ms: 0.3,
      plan_ms: 1.4,
      exec_ms: 8.2,
      encode_ms: 2.6,
      ttfb_ms: 9.9,
      total_ms: 12.5,
      rows: 50,
      batches: 2,
      ipc_bytes: 12288,
      throughput_mb_s: 45.0,
    },
    diagnostics: {
      enabled: true,
      listener_active: true,
      bind: '127.0.0.1:8815',
      endpoint_uri: 'grpc://127.0.0.1:8815',
      tls_enabled: false,
      active_sessions: 2,
      statement_handles: 3,
      total_streams: 3,
      error_streams: 0,
      total_handshakes: 2,
      total_rows: 1290,
      total_ipc_bytes: 110592,
      p50_ms: 12.5,
      p95_ms: 19.8,
      p99_ms: 19.8,
      avg_ms: 14.57,
      min_ms: 11.4,
      max_ms: 19.8,
      avg_ttfb_ms: 11.37,
      avg_throughput_mb_s: 43.33,
      stage_averages: {
        auth_ms: 0.4,
        plan_ms: 1.7,
        exec_ms: 9.27,
        encode_ms: 3.2,
      },
      recent_streams: [
        {
          id: 'fl-probe-new',
          operation: 'stream_probe',
          protocol: 'arrow_flight_sql',
          request_id: '8f6c2a51-6f0e-4b1d-9f0a-1c2d3e4f5a6b',
          actor: 'probe:rolap',
          catalog: 'FoodMart',
          cube: 'Sales',
          sql_preview: 'SELECT "Year", "Unit Sales" FROM "Sales" LIMIT 50',
          status: 'ok',
          error_message: null,
          started_at: '2026-12-12T08:05:00Z',
          auth_ms: 0.3,
          plan_ms: 1.4,
          exec_ms: 8.2,
          encode_ms: 2.6,
          ttfb_ms: 9.9,
          total_ms: 12.5,
          rows: 50,
          batches: 2,
          ipc_bytes: 12288,
          throughput_mb_s: 45.0,
        },
      ],
    },
  },
}

/**
 * The IPC bridge lives exclusively in `../harness/ipc.ts`. An older bridge used
 * to live here too, and implementing database behavior in the wrong copy is how
 * its fixtures drifted. Keep fixture data here; keep bridge behavior there.
 */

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
