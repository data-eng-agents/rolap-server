import { expect, test } from '@playwright/test'

import { fails } from '../harness/ipc'
import { withFixture } from '../harness/fixtures'
import {
  assertJourneyInvariants,
  assertNoSecretLeaked,
  openPage,
  startJourney,
} from '../harness/journey'

/**
 * J14 — Excel connection details.
 *
 * Excel needs the rolap-server XMLA endpoint, not a warehouse row from the
 * Connections page. Those rows describe ClickHouse databases; this panel shows
 * the saved server endpoint, authentication state, and a credential-free
 * provider string.
 */

const SERVER_PASSWORD = 'e2e-excel-server-password-01'

async function openSettings(page: import('@playwright/test').Page) {
  await openPage(page, '/#/settings', 'get_server_settings')
}

test.describe('J14 Excel connection details', () => {
  test('J14.1 the panel shows the saved endpoint, provider string, and active database', async ({
    page,
  }) => {
    await startJourney(page)
    await openSettings(page)

    await expect(page.getByRole('heading', { name: 'Excel connection' })).toBeVisible()
    const panel = page.getByTestId('excel-connection')
    await expect(panel.getByTestId('excel-endpoint')).toHaveText(
      'http://127.0.0.1:8081/xmla',
    )
    await expect(panel.getByTestId('excel-connection-string')).toHaveText(
      'Provider=MSOLAP;Data Source=http://127.0.0.1:8081/xmla;Persist Security Info=False',
    )
    await expect(panel.getByText('Server credentials')).toBeVisible()
    await expect(panel.getByText('Configured', { exact: true })).toBeVisible()
    await expect(panel.getByText('Active database', { exact: true })).toBeVisible()
    await expect(panel.getByText('foodmart', { exact: true })).toBeVisible()
    await expect(panel.getByText('Ready for Excel')).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J14.2 copied values contain the endpoint but no server password', async ({ page }) => {
    await startJourney(page)
    await openSettings(page)
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])

    // Enter a server password, then copy both values. Either copied value
    // containing it would put the credential in an Excel workbook, screenshot,
    // or bug report.
    await page.getByLabel('Server password').fill(SERVER_PASSWORD)
    await page.getByRole('button', { name: 'Save & Test' }).first().click()
    await expect(page.getByText('Ready for Excel')).toBeVisible()

    await page.getByRole('button', { name: 'Copy endpoint' }).click()
    await expect(page.getByText('XMLA endpoint copied')).toBeVisible()
    const endpoint = await page.evaluate(() => navigator.clipboard.readText())
    expect(endpoint).toBe('http://127.0.0.1:8081/xmla')
    expect(endpoint).not.toContain(SERVER_PASSWORD)

    await page.getByRole('button', { name: 'Copy connection string' }).click()
    await expect(page.getByText('Provider connection string copied')).toBeVisible()
    const connectionString = await page.evaluate(() => navigator.clipboard.readText())
    expect(connectionString).toBe(
      'Provider=MSOLAP;Data Source=http://127.0.0.1:8081/xmla;Persist Security Info=False',
    )
    expect(connectionString).not.toContain(SERVER_PASSWORD)
    expect(connectionString).not.toMatch(/password|passwd|pwd|secret|token/i)

    await assertNoSecretLeaked(page, [SERVER_PASSWORD])
    await assertJourneyInvariants(page)
  })

  test('J14.3 rejected credentials explain that Excel needs the server password', async ({
    page,
  }) => {
    await startJourney(
      page,
      withFixture('populated', {
        get_server_info: fails('control plane rejected the credentials (bad password)'),
      }),
    )
    await openSettings(page)

    await expect(page.getByText('Server credentials required')).toBeVisible()
    await expect(
      page.getByText(/Enter the matching server username and password above/),
    ).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J14.4 a server without authentication says so instead of looking broken', async ({
    page,
  }) => {
    await startJourney(
      page,
      withFixture('populated', {
        get_server_info: fails('control plane is disabled: server is disabled'),
      }),
    )
    await openSettings(page)

    await expect(page.getByText('Server authentication disabled')).toBeVisible()
    await expect(page.getByText(/ROLAP_USERNAME\/ROLAP_PASSWORD/)).toBeVisible()

    await assertJourneyInvariants(page)
  })
})
