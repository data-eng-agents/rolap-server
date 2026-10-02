import { expect, test, type Page } from '@playwright/test'

import { fails } from '../harness/ipc'
import { withFixture } from '../harness/fixtures'
import {
  assertErrorWasLogged,
  assertJourneyInvariants,
  assertNoSecretLeaked,
  invokedCommands,
  openPage,
  startJourney,
} from '../harness/journey'

/**
 * J5 — Connections and credentials.
 *
 * Connections are the app's only credential-bearing objects: a row holds a
 * username and password alongside its host, database, and schema file. This
 * journey therefore guards three things at once: the lifecycle works, failures
 * are explained and logged, and a credential is never rendered or logged.
 *
 * The password below is a dummy value used only for this test. The point being
 * asserted is that it stays in the form control and the local draft, and never
 * appears in the page text or the captured log calls.
 */
const CONNECTION = {
  name: 'E2E ClickHouse',
  host: '127.0.0.1',
  port: '9000',
  user: 'e2e-user',
  password: 'e2e-dummy-password-01',
  database: 'foodmart',
  schemaFile: 'foodmart.yaml',
}

async function openConnections(page: Page) {
  await startJourney(page)
  await openPage(page, '/#/connections', 'read_logs')
}

async function fillConnectionForm(page: Page) {
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Name').fill(CONNECTION.name)
  await dialog.getByLabel('Type').selectOption('clickhouse')
  await dialog.getByLabel('Host').fill(CONNECTION.host)
  await dialog.getByLabel('Port').fill(CONNECTION.port)
  await dialog.getByLabel('User').fill(CONNECTION.user)
  await dialog.getByLabel('Password').fill(CONNECTION.password)
  await dialog.getByLabel('Database').fill(CONNECTION.database)
  await dialog.getByLabel('Schema file').fill(CONNECTION.schemaFile)
}

async function createConnection(page: Page) {
  await openConnections(page)
  await page.getByRole('main').getByRole('button', { name: 'Add Connection' }).click()

  const dialog = page.getByRole('dialog')
  await expect(dialog).toBeVisible()
  await fillConnectionForm(page)
  await dialog.getByRole('button', { name: 'Save' }).click()

  await expect(page.getByRole('heading', { name: CONNECTION.name })).toBeVisible()
  await expect(page.getByText(`${CONNECTION.host}:${CONNECTION.port} / ${CONNECTION.database}`)).toBeVisible()
}

test.describe('J5 connections and credentials', () => {
  test('J5.1 a password can be entered without being rendered', async ({ page }) => {
    await createConnection(page)

    // The password field itself must be masked.
    await page.getByRole('main').getByRole('button', { name: 'Add Connection' }).click()
    const dialog = page.getByRole('dialog')
    await expect(dialog.getByLabel('Password')).toHaveAttribute('type', 'password')
    await dialog.getByRole('button', { name: 'Cancel' }).click()

    // The saved password must never appear as page text.
    await expect(page.locator('main').getByText(CONNECTION.password)).toHaveCount(0)
    await assertJourneyInvariants(page)
  })

  test('J5.2 saving is blocked until the required fields are entered', async ({ page }) => {
    await openConnections(page)
    await page.getByRole('main').getByRole('button', { name: 'Add Connection' }).click()

    const dialog = page.getByRole('dialog')
    await dialog.getByRole('button', { name: 'Save' }).click()

    // An empty submit must explain itself and stay in the dialog rather than
    // writing an incomplete connection.
    await expect(page.getByText('Name, host, and database are required').first()).toBeVisible()
    await expect(dialog).toBeVisible()
    await expect(page.getByText('No connections configured.').first()).toBeVisible()
    await assertJourneyInvariants(page)
  })

  test('J5.3 a connection can be activated and deleted', async ({ page }) => {
    await createConnection(page)

    await page.getByRole('button', { name: 'Use connection' }).click()
    await expect(page.getByText('Active').first()).toBeVisible()
    await expect(page.getByText('Set as active').first()).toBeVisible()

    await page.getByRole('button', { name: 'Delete connection' }).click()
    await expect(page.getByRole('heading', { name: CONNECTION.name })).toHaveCount(0)
    await expect(page.getByText('No connections configured.').first()).toBeVisible()
    await assertJourneyInvariants(page)
  })

  test('J5.4 a working probe reports reachability', async ({ page }) => {
    await createConnection(page)

    await page.getByRole('button', { name: 'Test connection' }).click()
    await expect(page.getByText('Server reachable').first()).toBeVisible()

    // The page must probe live state, not render a canned verdict.
    expect(await invokedCommands(page)).toContain('xmla_discover')
    await assertJourneyInvariants(page)
  })

  test('J5.5 a failed probe is explained, logged, and never leaks the password', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        xmla_discover: fails('xmla: request to http://127.0.0.1:8081/xmla failed: connection refused'),
      }),
    )
    await openPage(page, '/#/connections', 'read_logs')
    await page.getByRole('main').getByRole('button', { name: 'Add Connection' }).click()
    await fillConnectionForm(page)
    await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click()

    await page.getByRole('button', { name: 'Test connection' }).click()
    await expect(page.getByText('Connection failed').first()).toBeVisible()

    await assertErrorWasLogged(page, {
      command: 'xmla_discover',
      messageFragment: 'connection refused',
    })
    await assertNoSecretLeaked(page, [CONNECTION.password])
    await assertJourneyInvariants(page)
  })
})
