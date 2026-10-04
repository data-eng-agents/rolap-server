import { expect, test, type Page } from '@playwright/test'

import { assertJourneyInvariants, openPage, startJourney } from '../harness/journey'
import { invokedCommands, lastInvokeArgs, fails } from '../harness/ipc'
import { withFixture } from '../harness/fixtures'

/**
 * J13 — the Connections page is backed by `OlapAssist.yaml`.
 *
 * This page used to keep its own copy of the database list in `localStorage`
 * under `olapassist_connections`, keyed by a generated `id`, while the server
 * config kept a separate list keyed by `name`. Nothing synchronised them, so:
 *
 *   - a database added here never reached the server
 *   - the dashboard, which reads `list_databases` / `get_active_database`, could
 *     name a different active database than the badge on this page
 *   - the four commands that manage the list (`add_database`, `update_database`,
 *     `remove_database`, `set_active_database`) had no reachable caller at all
 *
 * The tests below pin the boundary: what crosses it, and what must not.
 */

const NEW_DB = {
  name: 'E2E Warehouse',
  host: '10.1.2.3',
  port: 9000,
  user: 'e2e-user',
  password: 'e2e-dummy-password-01',
  database: 'foodmart',
  schemaFile: 'foodmart_cube.yaml',
}

async function openConnections(page: Page) {
  await openPage(page, '/#/connections', 'read_logs')
}

async function fillForm(page: Page, db = NEW_DB) {
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Name').fill(db.name)
  await dialog.getByLabel('Type').selectOption('clickhouse')
  await dialog.getByLabel('Host').fill(db.host)
  await dialog.getByLabel('Port').fill(String(db.port))
  await dialog.getByLabel('User').fill(db.user)
  await dialog.getByLabel('Password').fill(db.password)
  await dialog.getByLabel('Database').fill(db.database)
  await dialog.getByLabel('Schema file').fill(db.schemaFile)
}

async function addConnection(page: Page, db = NEW_DB) {
  await page.getByRole('main').getByRole('button', { name: 'Add Connection' }).click()
  await fillForm(page, db)
  await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click()
}

test.describe('J13 databases come from OlapAssist.yaml', () => {
  test('J13.1 the list is read from the shell, not from local storage', async ({ page }) => {
    // The old store seeded two demo rows on first run and the page showed
    // something else entirely. Nothing about the list may come from the browser.
    await page.addInitScript(() => {
      localStorage.setItem(
        'olapassist_connections',
        JSON.stringify([
          { id: 'ghost', name: 'Should Not Appear', type: 'clickhouse', host: 'x', port: 1, active: true },
        ]),
      )
    })
    await startJourney(page)
    await openConnections(page)

    await expect(page.getByRole('heading', { name: 'ClickHouse Local' })).toBeVisible()
    await expect(page.getByText('Should Not Appear')).toHaveCount(0)

    const commands = await invokedCommands(page)
    expect(commands).toContain('list_databases')
    expect(commands).toContain('get_active_database')

    await assertJourneyInvariants(page)
  })

  test('J13.2 the active database is the one the config names', async ({ page }) => {
    await startJourney(page)
    await openConnections(page)

    // `get_active_database` says ClickHouse Dev. The YAML has no per-row flag, so
    // the badge has to be derived from that - which is exactly the disagreement
    // this page used to be able to have with the dashboard.
    await expect(page.getByText('3 configured')).toBeVisible()
    await expect(page.getByText('ClickHouse Dev active')).toBeVisible()

    // Only the named entry is badged. `exact` matters: a bare `getByText('Active')`
    // also matches the "ClickHouse Dev active" subtitle, so the count would be 2
    // for a correctly rendered page.
    await expect(page.getByRole('heading', { name: 'ClickHouse Dev' })).toBeVisible()
    await expect(page.getByText('Active', { exact: true })).toHaveCount(1)

    await assertJourneyInvariants(page)
  })

  test('J13.3 adding a database writes to the config and the row reappears', async ({ page }) => {
    await startJourney(page)
    await openConnections(page)
    await addConnection(page)

    await expect(page.getByRole('heading', { name: NEW_DB.name })).toBeVisible()
    await expect(page.getByText('4 configured')).toBeVisible()

    // The re-read is the proof the write landed: the list is not local state that
    // merely happened to update itself.
    const commands = await invokedCommands(page)
    expect(commands).toContain('add_database')
    expect(commands.lastIndexOf('list_databases')).toBeGreaterThan(
      commands.indexOf('add_database'),
    )

    await assertJourneyInvariants(page)
  })

  test('J13.4 schema_file crosses the boundary as schema, and the password is sent on create', async ({ page }) => {
    await startJourney(page)
    await openConnections(page)
    await addConnection(page)

    const args = await lastInvokeArgs(page, 'add_database')
    const database = args?.database as Record<string, unknown>

    // The wire name is `schema`, not `schema_file`. Sending the TypeScript name
    // would deserialize to null and silently drop the schema reference.
    expect(database.schema).toBe(NEW_DB.schemaFile)
    expect(database.schema_file).toBeUndefined()

    // `type`, not `db_type` - `DatabaseConfig` renames the field, and sending the
    // Rust name would deserialize to an empty type and fail validation with a
    // message about the type rather than about the field.
    expect(database.type).toBe('clickhouse')
    expect(database.db_type).toBeUndefined()

    // On create the password is a real value.
    expect(database.password).toBe(NEW_DB.password)

    await assertJourneyInvariants(page)
  })

  test('J13.5 an edit with an untouched password sends it blank, meaning unchanged', async ({ page }) => {
    await startJourney(page)
    await openConnections(page)

    await page.getByRole('button', { name: 'Edit connection' }).first().click()
    const dialog = page.getByRole('dialog')
    await expect(dialog).toBeVisible()

    // The field is blank because `list_databases` does not return the credential -
    // and it says so, rather than looking like a forgotten value.
    await expect(dialog.getByLabel('Password')).toHaveValue('')
    await expect(dialog.getByText('Leave blank to keep the stored password.')).toBeVisible()

    // Change something unrelated to the credential.
    await dialog.getByLabel('Host').fill('10.9.9.9')
    await dialog.getByRole('button', { name: 'Save' }).click()

    await expect(dialog).toHaveCount(0)
    await expect(page.getByText('10.9.9.9')).toBeVisible()

    const args = await lastInvokeArgs(page, 'update_database')
    const database = args?.database as Record<string, unknown>
    // Blank, not the old secret and not a fresh empty one: the shell reads that
    // as "keep what is stored". Sending the real password here would have meant
    // handing it to the WebView on every edit.
    expect(database.password).toBe('')
    expect(args?.previousName).toBe('ClickHouse Local')

    await assertJourneyInvariants(page)
  })

  test('J13.6 activating writes through and moves the badge', async ({ page }) => {
    await startJourney(page)
    await openConnections(page)

    // Rows render in config order (Local, Dev, Prod), so the last "Use" button
    // belongs to Prod. Addressing the row by position matches how J5.3 does it and
    // avoids a locator that has to guess at the card's internal markup.
    await page.getByRole('button', { name: 'Use connection' }).last().click()

    await expect(page.getByText('ClickHouse Prod active')).toBeVisible()
    expect(await invokedCommands(page)).toContain('set_active_database')
    expect((await lastInvokeArgs(page, 'set_active_database'))?.name).toBe('ClickHouse Prod')

    await assertJourneyInvariants(page)
  })

  test('J13.7 a duplicate name is reported and nothing changes', async ({ page }) => {
    await startJourney(page)
    await openConnections(page)

    // Same name as an existing entry. The command rejects it, and the dialog must
    // stay open saying why rather than closing over a config that was not applied.
    await addConnection(page, { ...NEW_DB, name: 'ClickHouse Dev' })

    await expect(page.getByText(/already exists/).first()).toBeVisible()
    await expect(page.getByRole('dialog')).toBeVisible()
    await expect(page.getByText('3 configured')).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J13.8 deleting asks first, and cancelling changes nothing', async ({ page }) => {
    await startJourney(page)
    await openConnections(page)

    await page.getByRole('button', { name: 'Delete connection' }).last().click()
    const confirm = page.getByRole('dialog')
    await expect(confirm).toBeVisible()

    // It says what is being removed, including the credentials, because that is
    // what is actually being removed.
    await expect(confirm.getByText(/stored credentials/)).toBeVisible()

    await confirm.getByRole('button', { name: 'Cancel' }).click()
    await expect(confirm).toHaveCount(0)
    await expect(page.getByText('3 configured')).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J13.9 a probe names the database and sends no credentials', async ({ page }) => {
    await startJourney(page)
    await openConnections(page)

    await page.getByRole('button', { name: 'Test connection' }).first().click()
    await expect(page.getByText('Server reachable').first()).toBeVisible()

    const args = await lastInvokeArgs(page, 'probe_database')
    expect(args?.name).toBe('ClickHouse Local')
    // The credential stays in the shell. A test asserting it is *absent* is the
    // only thing that keeps it there.
    expect(args?.password).toBeUndefined()
    expect(args?.user).toBeUndefined()

    await assertJourneyInvariants(page)
  })

  test('J13.10 the last database cannot be removed', async ({ page }) => {
    // `AssistConfig::validate` rejects an empty list, so the command refuses. The
    // UI has to show that refusal, not silently do nothing or clear `active`.
    await startJourney(
      page,
      withFixture('populated', {
        list_databases: {
          databases: [
            { name: 'Only One', type: 'clickhouse', host: '127.0.0.1', port: 9000, user: 'rolap', database: 'foodmart', schema: null },
          ],
        },
        get_active_database: { name: 'Only One' },
      }),
    )
    await openConnections(page)

    await page.getByRole('button', { name: 'Delete connection' }).click()
    await page.getByRole('dialog').getByRole('button', { name: 'Delete' }).click()

    await expect(page.getByText(/at least one database/).first()).toBeVisible()
    // Scoped to the heading: the same name also appears in the sidebar, the header
    // picker and inside the toast text.
    await expect(page.getByRole('heading', { name: 'Only One' })).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J13.11 the schema panel shows what the server loaded, not [object Object]', async ({ page }) => {
    // `list_schemas` was the fifth unreachable command. Its panel rendered
    // `{{ s }}` where `s` is `{path, cubes, cube_count}`, so mounting it unchanged
    // would have printed "[object Object]" instead of the schema.
    await startJourney(page)
    await openPage(page, '/#/schema', 'read_logs')

    await expect(page.getByText('Loaded on server')).toBeVisible()
    await expect(page.getByText('schemas/examples/foodmart_cube.yaml')).toBeVisible()
    // Singular, because there is exactly one cube - a naive plural reads "1 cubes".
    await expect(page.getByText('1 cube · FoodMartSales')).toBeVisible()
    await expect(page.getByText('[object Object]')).toHaveCount(0)

    await assertJourneyInvariants(page)
  })

  test('J13.12 an unreadable server schema is reported, not swallowed', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        list_schemas: fails('control plane unavailable: 503'),
      }),
    )
    await openPage(page, '/#/schema', 'read_logs')

    await expect(page.getByText('Loaded on server')).toBeVisible()
    // `String(e)` on a Tauri rejection is "[object Object]", which is what this
    // used to render instead of the reason. It appears twice on purpose - inline in
    // the panel and in the toast - because a failure must never be visible only as
    // a toast.
    await expect(page.getByText('control plane unavailable: 503').first()).toBeVisible()
    await expect(page.getByText('[object Object]')).toHaveCount(0)

    await assertJourneyInvariants(page)
  })
})