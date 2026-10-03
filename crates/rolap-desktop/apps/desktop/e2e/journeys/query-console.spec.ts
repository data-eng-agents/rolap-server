import { expect, test, type Page } from '@playwright/test'

import { slow } from '../harness/ipc'
import { withFixture } from '../harness/fixtures'
import {
  assertJourneyInvariants,
  openPage,
  startJourney,
} from '../harness/journey'

/**
 * J7 — Query Console: tabs, cancellation, results, saved queries, history.
 *
 * J4 covers the examples and the success/failure paths. This covers the rest of
 * what a data engineer actually does with the console:
 *
 *   - working across several independent statements at once
 *   - cancelling a long query, and being told the late result was thrown away
 *   - getting a large result out as CSV
 *   - being *told* when a result is truncated rather than silently showing less
 *   - keeping, naming, pinning and deleting a saved query
 *   - finding and re-running something from history, then clearing it
 *
 * Cancellation needed a new harness primitive: the Cancel button is only
 * rendered while `execute_mdx` is outstanding, so with an instant response there
 * is no window in which to press it. `slow()` supplies one.
 */

const RESULT = {
  columns: [{ name: 'Brand', type: 'string' }, { name: 'Unit Sales', type: 'number' }],
  rows: [
    ['Buchanan', 286],
    ['Flair', 152],
  ],
  row_count: 2,
  elapsed_ms: 12,
}

/** A result large enough to trip the console's 500-row render limit. */
function largeResult(total: number) {
  const rows = Array.from({ length: total }, (_, i) => [`Brand ${i}`, i])
  return {
    columns: RESULT.columns,
    rows,
    row_count: total,
    elapsed_ms: 40,
  }
}

async function openQuery(page: Page) {
  await startJourney(page)
  await openPage(page, '/#/query', 'read_logs')
}

const runButton = (page: Page) => page.getByRole('button', { name: 'Run', exact: true }).first()

test.describe('J7 query console', () => {
  test('J7.1 several tabs are independent and the trail names the active one', async ({ page }) => {
    await openQuery(page)

    // A cold visit still gets an editor - it is pre-filled with an example
    // rather than empty, so there is never a blank editor on arrival.
    await expect(page.getByText('Unit Sales by Brand').first()).toBeVisible()

    await page.getByTitle('New query tab').click()
    // Scoped to the rail: the breadcrumb names the tab too, so an unscoped
    // lookup matches both and cannot tell you the rail updated.
    await expect(page.locator('.overflow-y-auto').getByText('Query 2').first()).toBeVisible()

    // The rail and the breadcrumb must agree, or there is no way to tell which
    // statement is on screen.
    const crumbs = await page.evaluate(() =>
      Array.from(document.querySelectorAll('[data-slot="breadcrumb-item"]')).map((e) =>
        (e.textContent ?? '').trim(),
      ),
    )
    expect(crumbs[0]).toContain('Query Console')
    expect(crumbs.join(' ')).toContain('Query 2')

    await assertJourneyInvariants(page)
  })

  test('J7.2 a tab can be closed and the rail empties', async ({ page }) => {
    await openQuery(page)

    const closeButtons = page.getByTitle('Close tab')
    const before = await closeButtons.count()
    expect(before).toBeGreaterThan(0)

    await closeButtons.first().click()

    await expect
      .poll(() => page.getByTitle('Close tab').count())
      .toBeLessThan(before)

    // Closing the only tab must leave an explicit empty state, not a blank pane.
    await page.getByTitle('New query tab').click()
    await page.getByTitle('Close tab').first().click()
    await expect(page.getByText('No queries yet')).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J7.3 cancelling a running query discards the late result', async ({ page }) => {
    await startJourney(page, withFixture('populated', { execute_mdx: slow(RESULT, 4000) }))
    await openPage(page, '/#/query', 'read_logs')

    await runButton(page).click()

    // Cancel only exists while the command is outstanding.
    const cancel = page.getByRole('button', { name: 'Cancel', exact: true })
    await expect(cancel).toBeVisible()
    await expect(page.getByText('Running...')).toBeVisible()

    await cancel.click()
    await expect(page.getByText(/late results were discarded/i)).toBeVisible()

    // The critical assertion: after the command finally resolves, the result must
    // NOT appear. Accepting it would leave the console showing data the user
    // explicitly cancelled.
    await page.waitForTimeout(4_500)
    await expect(page.getByRole('cell', { name: 'Buchanan' })).toHaveCount(0)

    // And it must be retryable rather than stuck.
    await expect(page.getByRole('button', { name: 'Run again' })).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J7.4 a large result is truncated with an explicit notice', async ({ page }) => {
    await startJourney(page, withFixture('populated', { execute_mdx: largeResult(640) }))
    await openPage(page, '/#/query', 'read_logs')

    await runButton(page).click()

    // The point of this journey: the console renders 500 rows, and must say so.
    // A silent truncation is how someone exports a wrong spreadsheet.
    await expect(page.getByText(/Showing first 500 of 640 rows/i)).toBeVisible()

    // The footer count must still be the true total, not the rendered subset.
    // Matched exactly: the truncation banner also contains "640 rows" but reads
    // "Showing first 500 of 640 rows", and the status badge repeats the total.
    await expect(page.getByText('640 rows', { exact: true }).first()).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J7.5 results can be copied as CSV', async ({ page }) => {
    await openQuery(page)
    await runButton(page).click()
    await expect(page.getByRole('cell', { name: 'Buchanan' })).toBeVisible()

    // Clipboard access needs permission in a browser context; grant it and read
    // the result back, because "a toast appeared" would not prove the CSV is
    // usable.
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])

    await page.getByTitle('Copy CSV').click()
    await expect(page.getByText(/Copied as CSV/)).toBeVisible()

    const csv = await page.evaluate(() => navigator.clipboard.readText())
    expect(csv).toContain('Brand')
    expect(csv).toContain('Buchanan')

    await assertJourneyInvariants(page)
  })

  test('J7.6 a query can be saved, and the saved list reports the count', async ({ page }) => {
    await openQuery(page)

    await page.getByTitle(/Save query with a name/).click()
    const dialog = page.getByRole('dialog')

    // An empty name is refused by disabling Save rather than by a toast, so the
    // button's state is the contract to assert.
    const save = dialog.getByRole('button', { name: 'Save', exact: true })
    await expect(save).toBeDisabled()

    await dialog.getByLabel('Name').fill('Monthly brand sales')
    await expect(save).toBeEnabled()
    await save.click()

    await expect(page.getByText(/Saved as "Monthly brand sales"/)).toBeVisible()
    await expect(page.getByText('Saved (1)', { exact: true })).toBeVisible()

    // The row is a clickable <div> holding a span, not a button, so the name is
    // asserted as text. Clicking it must open the query in a new tab.
    const row = page.locator('div').filter({ hasText: 'Monthly brand sales' }).last()
    await expect(row.getByText('Monthly brand sales', { exact: true })).toBeVisible()
    await row.click()
    await expect(page.getByText(/Opened "Monthly brand sales" in a new tab/)).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J7.7 a saved query can be pinned and deleted', async ({ page }) => {
    await openQuery(page)
    await page.getByTitle(/Save query with a name/).click()
    await page.getByRole('dialog').getByLabel(/name/i).fill('Pinnable query')
    await page.getByRole('dialog').getByRole('button', { name: 'Save', exact: true }).click()
    await expect(page.getByText('Saved (1)')).toBeVisible()

    await page.getByTitle('Pin').click()
    await expect(page.getByTitle('Unpin')).toBeVisible()

    await page.getByTitle('Delete saved query').click()
    await expect(page.getByText('Saved (0)')).toBeVisible()
    await expect(page.getByText(/No saved queries yet/)).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J7.8 history can be searched, re-run and cleared', async ({ page }) => {
    // Seeded *before* the app boots, not by writing localStorage afterwards. The
    // store persists on a 500ms debounce, so a cold visit creates a tab and then
    // writes the whole workspace back - silently wiping anything seeded a moment
    // earlier. Seeding after load, then reloading, loses the race.
    await page.addInitScript((workspace) => {
      localStorage.setItem('olapassist_query_workspace', JSON.stringify(workspace))
    }, {
      tabs: [],
      activeTabId: null,
      savedQueries: [],
      history: [
        {
          id: 'h1',
          mdx: 'SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [FoodMartSales]',
          executedAt: 1_700_000_000_000,
          rowCount: 7,
          executionTimeMs: 5,
          success: true,
        },
        {
          id: 'h2',
          mdx: 'SELECT {[Measures].[Store Sales]} ON COLUMNS FROM [FoodMartSales]',
          executedAt: 1_700_000_001_000,
          rowCount: 3,
          executionTimeMs: 4,
          success: true,
        },
      ],
    })

    await startJourney(page)
    await openPage(page, '/#/query', 'read_logs')

    await expect(page.getByRole('button', { name: 'History', exact: true })).toBeVisible()

    // Search filters on the MDX, so both entries must be there before filtering.
    await expect(page.getByText(/\[Measures\]\.\[Unit Sales\]/)).toBeVisible()
    await expect(page.getByText(/\[Measures\]\.\[Store Sales\]/)).toBeVisible()

    await page.getByPlaceholder('Search history...').fill('Store Sales')
    await expect(page.getByText(/\[Measures\]\.\[Store Sales\]/)).toBeVisible()
    await expect(page.getByText(/\[Measures\]\.\[Unit Sales\]/)).toHaveCount(0)

    // Re-running a history entry has to actually run it.
    await page.getByText(/\[Measures\]\.\[Store Sales\]/).first().click()
    await expect(page.getByRole('cell', { name: 'Buchanan' })).toBeVisible()

    await page.getByTitle('Clear history').click()
    await expect(page.getByText(/No history yet/)).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J7.9 Ctrl+Enter runs the active query', async ({ page }) => {
    await openQuery(page)

    await page.locator('[data-monaco-ready]').click()
    await page.keyboard.press('Control+Enter')

    await expect(page.getByRole('cell', { name: 'Buchanan' })).toBeVisible()

    await assertJourneyInvariants(page)
  })
})