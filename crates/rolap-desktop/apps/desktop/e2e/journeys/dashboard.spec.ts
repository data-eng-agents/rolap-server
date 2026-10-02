import { expect, test, type Page } from '@playwright/test'

import { fails } from '../harness/ipc'
import { withFixture } from '../harness/fixtures'
import {
  assertErrorWasLogged,
  assertJourneyInvariants,
  invokedCommands,
  openPage,
  startJourney,
} from '../harness/journey'

/**
 * J1 — the dashboard.
 *
 * The dashboard reported four figures: connection state, database count,
 * queries executed, active database. It used to invent all four. It called
 * `xmla_discover` with request type `DISCOVER_DATASOURCES`, which is a
 * legitimate DSO request that this server does not implement, so the call
 * rejected; the catch block then reported Offline while the try block, on the
 * rare paths that succeeded, hardcoded `databases: ['foodmart']` and
 * `queries_executed: 0`.
 *
 * So the dashboard could show "Online, 1 database, 0 queries" for a server it
 * had never reached, and would keep showing 1 after you configured a second
 * database. These tests pin it to the real commands.
 */

/**
 * The value rendered in a dashboard tile, located by its label.
 *
 * `getByText('Connection')` also matches the sidebar's "Connections" nav item,
 * so the label is matched exactly and the value is taken as its next sibling.
 * The tiles are `<p>label</p><p>value</p>` pairs inside a Card.
 */
function tileValue(page: Page, label: string) {
  return page
    .getByRole('main')
    .locator('p')
    .filter({ hasText: new RegExp(`^${label}$`) })
    .locator('xpath=following-sibling::p[1]')
}

async function openDashboard(page: Page) {
  await startJourney(page)
  await openPage(page, '/#/', 'get_server_info')
}

test.describe('J1 dashboard', () => {
  test('J1.1 the figures come from the real config, not hardcoded values', async ({ page }) => {
    await openDashboard(page)

    // Three databases are configured in the fixture. A hardcoded count would
    // render 1 here, which is the bug this journey exists for.
    await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible()
    await expect(tileValue(page, 'Databases')).toHaveText('3')

    // The active database is named, not synthesised from a static string.
    await expect(tileValue(page, 'Active DB')).toHaveText('ClickHouse Dev')
    await expect(tileValue(page, 'Connection')).toHaveText('Online')

    // The dashboard must ask the control plane, not guess.
    const commands = await invokedCommands(page)
    expect(commands).toContain('get_server_info')
    expect(commands).toContain('list_databases')
    expect(commands).toContain('get_active_database')

    await assertJourneyInvariants(page)
  })

  test('J1.2 no Discover request type the server does not implement', async ({ page }) => {
    await startJourney(page)
    await openPage(page, '/#/', 'get_server_info')

    // `DISCOVER_DATASOURCES` is what the server rejected with
    // "unknown Discover request type 'DISCOVER_DATASOURCES'". The Discover
    // panel offers it as a choice, so nothing may send it as a side effect of
    // loading a page.
    const discoveries = await page.evaluate(() => {
      const calls = (window as any).__E2E_IPC__?.calls ?? []
      return calls
        .filter((c: any) => c.command === 'xmla_discover')
        .map((c: any) => c.args?.requestType)
    })
    expect(discoveries.filter(Boolean)).not.toContain('DISCOVER_DATASOURCES')
    await assertJourneyInvariants(page)
  })

  test('J1.3 an unreachable server shows Offline and is logged', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        get_server_info: fails('request to http://127.0.0.1:8081/server/info failed: connection refused'),
      }),
    )
    await openPage(page, '/#/', 'get_server_info')

    await expect(tileValue(page, 'Connection')).toHaveText('Offline')

    // Offline must not be silent: it is a failed command, and a failed command
    // has to reach the log (AGENTS.md, "Check the log for every user-reported
    // error").
    await assertErrorWasLogged(page, {
      command: 'get_server_info',
      messageFragment: 'connection refused',
    })
    await assertJourneyInvariants(page)
  })
})