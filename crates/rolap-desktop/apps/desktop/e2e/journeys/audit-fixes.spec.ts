import { expect, test } from '@playwright/test'

import { startJourney } from '../harness/journey'
import { assertJourneyInvariants, openPage } from '../harness/journey'

/**
 * J12 — the audit fixes.
 *
 * Each test here pins a defect found by reading pages against the commands they
 * call. They are grouped because they share a theme: none of them threw an error,
 * and all of them made the app *lie* — which is the failure mode that costs the
 * most trust, because nothing looks broken.
 */

/**
 * J12.1 used to seed `localStorage` here and assert the page and header agreed.
 * Both halves of that are now true by construction - the page and the header read
 * the same Pinia store, which is backed by `OlapAssist.yaml` rather than a second
 * copy in `localStorage` - so there is nothing left to poke and nothing left to
 * disagree about. J13 covers the YAML-backed surface itself.
 */

test.describe('J12 audit fixes', () => {
  test('J12.1 the connections page and the header show the same connections', async ({ page }) => {
    await startJourney(page)
    await openPage(page, '/#/connections', 'read_logs')

    // The bug: the page read localStorage directly and showed nothing, while the
    // store seeded two rows and the header named one as active. Both now come from
    // the `list_databases` fixture via one owner.
    await expect(page.getByRole('heading', { name: 'ClickHouse Local' })).toBeVisible()
    await expect(page.getByRole('heading', { name: 'ClickHouse Dev' })).toBeVisible()

    // And the header agrees, because there is now one owner for the list. It names
    // the *same* entry the page marks Active, which is read from
    // `get_active_database` - the YAML, not a per-row flag.
    await expect(page.getByRole('button', { name: /ClickHouse Dev/ }).first()).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J12.2 the subtitle reports the real state', async ({ page }) => {
    await startJourney(page)
    await openPage(page, '/#/connections', 'read_logs')

    // It used to be hardcoded to "No connections configured." above a populated
    // list, on every render. The numbers come from the command, so they track the
    // fixture: three databases, and whichever one `get_active_database` names.
    const subtitle = page.locator('h1', { hasText: 'Connections' }).locator('..')
    await expect(subtitle).toContainText('3 configured')
    await expect(subtitle).toContainText('ClickHouse Dev active')
    await expect(subtitle).not.toContainText('No connections configured')

    await assertJourneyInvariants(page)
  })

  test('J12.3 an unreadable config is not reported as an empty one', async ({ page }) => {
    // The store used to treat an empty array as "no data" and re-seed, and a
    // *failed* read rendered as "No connections configured." Either way a broken
    // OlapAssist.yaml looked like a deliberate configuration, and the page
    // invited the user to start adding databases to a file that would not parse.
    await startJourney(page, 'database-list-unreadable')
    await openPage(page, '/#/connections', 'read_logs')

    await expect(page.getByText('Could not read OlapAssist.yaml')).toBeVisible()
    await expect(page.getByText('No connections configured.')).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Retry' })).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J12.4 dialogs are named', async ({ page }) => {
    await startJourney(page)
    await openPage(page, '/#/query', 'read_logs')

    await page.getByTitle(/Save query with a name/).click()

    // The `title` prop used to fall through to DialogRoot and never render, so
    // the dialog had no accessible name at all.
    const dialog = page.getByRole('dialog')
    await expect(dialog).toBeVisible()
    await expect(dialog).toHaveAccessibleName('Save query')

    await assertJourneyInvariants(page)
  })

  test('J12.5 an unknown route explains itself instead of rendering a blank shell', async ({ page }) => {
    await startJourney(page)
    await openPage(page, '/#/no-such-page', 'read_logs')

    // Before the catch-all, this rendered the chrome around an empty RouterView:
    // working navigation and no content, which reads as a crash.
    await expect(page.getByRole('heading', { name: 'No such page' })).toBeVisible()
    // Echoed back without the `#/` prefix: under hash history `fullPath` is
    // `/no-such-page`. Scoped to main because the breadcrumb names it too.
    await expect(page.getByRole('main').getByText('/no-such-page')).toBeVisible()

    await page.getByRole('button', { name: 'Back to Dashboard' }).click()
    await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J12.6 Settings reads the history the query console actually keeps', async ({ page }) => {
    // The Query console persists to `olapassist_query_workspace`; Settings read
    // `olapassist_query_history`, which nothing has ever written. So the count
    // was permanently 0 and "Clear History" cleared nothing.
    await page.addInitScript(() => {
      localStorage.setItem(
        'olapassist_query_workspace',
        JSON.stringify({
          tabs: [],
          activeTabId: null,
          savedQueries: [],
          history: [
            { id: 'a', mdx: 'SELECT 1', executedAt: 1, rowCount: 1, executionTimeMs: 1, success: true },
            { id: 'b', mdx: 'SELECT 2', executedAt: 2, rowCount: 1, executionTimeMs: 1, success: true },
          ],
        }),
      )
    })
    await startJourney(page)
    await openPage(page, '/#/settings', 'read_logs')

    const savedTile = page.locator('div').filter({ hasText: /^Saved queries/ }).last()
    await expect(savedTile).toContainText('2')

    // And clearing must actually clear it, and say how much it removed.
    await page.getByRole('button', { name: /Clear Query History/ }).click()
    await expect(page.getByText(/Cleared 2 history entries/)).toBeVisible()

    await assertJourneyInvariants(page)
  })
})