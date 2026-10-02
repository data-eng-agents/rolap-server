import { expect, test } from '@playwright/test'
import { installTauriMock, watchForErrors, SCHEMA_FILE } from './fixtures/tauri-mock'

/**
 * One test per bug the centralized log actually caught. Each of these was
 * invisible to `npm test` and `cargo test` because both run the code without a
 * DOM, and all three were found by reading
 * ~/OlapAssistant/logs/app.log.<date> after the user reported them.
 */

test.beforeEach(async ({ page }) => {
  await installTauriMock(page)
})

// The router is hash-based (links are "#/xmla"), so paths must be given as
// /#/xmla. Plain /xmla serves the SPA shell with no route, which silently
// renders the dashboard instead.
test('XMLA page renders its schema picker and does not wedge the scheduler', async ({ page }) => {
  const problems = watchForErrors(page)

  await page.goto('/#/xmla')

  // The bug: components/ui/select.vue nested reka-ui's SelectTrigger inside
  // itself and called an undefined `h`, so the render threw, the vdom was left
  // pointing at a detached subtree, and every later flush re-threw on
  // `parentNode` in a loop - a hard freeze with a blank window.
  await expect(page.getByRole('heading', { name: 'XMLA Studio' })).toBeVisible()
  // The tab strip is plain buttons, not ARIA tabs.
  await expect(page.getByRole('button', { name: 'Discover' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Cube Graph' })).toBeVisible()

  // The file picker is a Select over the loaded schema files, so it only exists
  // if list_schema_files resolved and the component rendered.
  const trigger = page.locator('[role="combobox"]').first()
  await expect(trigger).toBeVisible()

  // And it must actually open, which exercises the component's internals.
  await trigger.click()
  await expect(page.getByRole('option', { name: 'sales_cube.yaml' })).toBeVisible()

  expect(problems, `console/page errors:\n${problems.join('\n')}`).toEqual([])
})

test('Settings page renders server details without reading absent fields', async ({ page }) => {
  const problems = watchForErrors(page)

  await page.goto('/#/settings')

  // The bug: get_server_settings returned only { url }, the page assigned
  // `databases.value = res.databases` (undefined), and the template's
  // `databases.length` threw mid-render - taking out every card around it.
  await expect(page.getByText('Databases')).toBeVisible()
  await expect(page.getByText('foodmart')).toBeVisible()
  await expect(page.getByText('sales')).toBeVisible()

  // version/backend come from get_server_info; a dead server must degrade to
  // "unknown" rather than crash the panel. Scoped to main, because the sidebar
  // footer also renders the app version.
  await expect(page.locator('main').getByText('0.1.0')).toBeVisible()

  expect(problems, `console/page errors:\n${problems.join('\n')}`).toEqual([])
})

test('Schema page preloads the current schema instead of opening empty', async ({ page }) => {
  // Schema Studio mounts the Monaco editor. Against the Vite dev server the
  // first visit has to transform Monaco's whole module graph on the fly, which
  // takes longer than the suite default on a cold cache.
  // Monaco is stubbed for E2E (src/monaco.e2e-stub.ts), so this should be quick;
  // the generous budget only covers a cold Vite transform on first run.
  test.setTimeout(120_000)

  const problems = watchForErrors(page)

  // Also do not wait for `load`: Monaco's workers keep the page from settling
  // on that event. Wait for the content we actually care about instead.
  await page.goto('/#/schema', { waitUntil: 'domcontentloaded' })

  // The bug: onMounted listed the files but never selected one, so the page sat
  // on "Select a schema file on the left" with an empty editor and an empty
  // Current schema strip - which reads as broken rather than empty.
  await expect(page.getByText('Current schema')).toBeVisible()
  await expect(page.getByText('sales_cube.yaml').first()).toBeVisible()
  await expect(page.getByText('1 cube(s)')).toBeVisible()
  await expect(page.getByText('1 dimension(s)')).toBeVisible()
  await expect(page.getByText('1 join(s)')).toBeVisible()

  // The model summary is fed by get_cube_graph, so the fact table appearing
  // proves the active file was actually loaded and parsed.
  await expect(page.getByText('sales_fact')).toBeVisible()

  // And the file must be marked active in the list.
  await expect(page.getByRole('button', { name: /sales_cube\.yaml/ })).toBeVisible()

  expect(problems, `console/page errors:\n${problems.join('\n')}`).toEqual([])
})

test('bug icon opens the error log and paging/counts survive the wire format', async ({ page }) => {
  const problems = watchForErrors(page)

  await page.goto('/#/logs')

  // The header bug icon carries an error-count badge.
  await expect(page.getByRole('button', { name: 'Open logs' })).toBeVisible()
  await expect(page.getByRole('heading', { name: /Errors & Logs/i })).toBeVisible()

  // The row the command returned must render with its module and message.
  await expect(page.getByText('Cannot read properties of undefined')).toBeVisible()
  await expect(page.getByText('frontend')).toBeVisible()

  // The bug this pins down: read_logs returns snake_case, the store typed the
  // response as camelCase and assigned it straight through. Every count and
  // flag therefore came out undefined - the badge read "0 errors" with an
  // error on screen, and "Page 1 of NaN" because pageSize was undefined.
  await expect(page.getByText('1 errors · 0 warnings')).toBeVisible()
  await expect(page.getByText('Page 1 of 1 · 1 entries')).toBeVisible()

  // With a single entry there is no second page, so both buttons are disabled.
  // They are icon-only with a title, hence the title as the accessible name.
  await expect(page.getByTitle('Next page')).toBeDisabled()
  await expect(page.getByTitle('Previous page')).toBeDisabled()

  // The log-folder controls read get_logging_settings, which is snake_case too;
  // they rendered blank until the mapping was added.
  await expect(page.getByTitle(/fallback/)).toBeVisible()
  await expect(page.getByText('Project folder:')).toBeVisible()

  expect(problems, `console/page errors:\n${problems.join('\n')}`).toEqual([])
})
