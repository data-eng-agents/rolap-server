import { expect, test, type Page } from '@playwright/test'

import { fails, invokedCommands, lastInvokeArgs } from '../harness/ipc'
import { withFixture } from '../harness/fixtures'
import {
  assertErrorWasLogged,
  assertJourneyInvariants,
  openPage,
  startJourney,
} from '../harness/journey'

/**
 * J9 - the server-side query log.
 *
 * The App-log journey (J8) covers `app.log`, which is this client process's own
 * log. A query issued by Excel or Power Query runs inside `rolap-server` and
 * never appears there, so "what did the client send, what SQL did it become,
 * why did it fail" needs the durable `query_log` table.
 *
 * Like J8, these assert the *request the page sends* and how it renders the
 * answer. The Rust side parses and validates the query string; a static mock
 * cannot prove that, so the tests do not pretend to.
 */

const FIRST = {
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
}

const FAILED = {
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
}

function pageOf(overrides: Record<string, unknown> = {}) {
  return {
    entries: [FIRST, FAILED],
    total: 2,
    page: 0,
    page_size: 50,
    has_next: false,
    has_prev: false,
    ...overrides,
  }
}

/** The filter the page last sent, as the Rust command receives it. */
async function sentFilter(page: Page) {
  const args = await lastInvokeArgs(page, 'query_history')
  return (args?.filter ?? {}) as {
    search?: string
    status?: string
    page?: number
    page_size?: number
  }
}

async function openQueries(page: Page, overrides: Record<string, unknown> = {}) {
  await startJourney(
    page,
    withFixture('populated', { query_history: pageOf(), ...overrides }),
  )
  await openPage(page, '/#/logs', 'read_logs')
  await page.getByRole('tab', { name: 'Queries', exact: true }).click()
  // Wait on the invoke, not a timeout: the table is a server round trip.
  await page.waitForFunction(() => {
    const ipc = (window as unknown as { __E2E_IPC__?: { calls: Array<{ command: string }> } })
      .__E2E_IPC__
    return ipc?.calls.some((call) => call.command === 'query_history') ?? false
  })
}

test.describe('J9 server query log', () => {
  test('J9.1 recorded executions render and open to reveal the generated SQL', async ({ page }) => {
    await openQueries(page)

    for (const header of ['Started', 'Status', 'Duration', 'Rows', 'Cube', 'MDX']) {
      await expect(page.getByRole('columnheader', { name: header, exact: true })).toBeVisible()
    }

    await expect(
      page.getByText('SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]', { exact: true }),
    ).toBeVisible()
    await expect(page.getByText('12 ms')).toBeVisible()
    await expect(page.getByText('40', { exact: true })).toBeVisible()
    await expect(page.getByText('Page 1 of 1 · 2 queries')).toBeVisible()

    // The first page is requested with the page size the UI actually shows.
    const filter = await sentFilter(page)
    expect(filter.page).toBe(0)
    expect(filter.page_size).toBe(50)

    await page
      .getByText('SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]', { exact: true })
      .click()
    await expect(page.getByText('Generated SQL')).toBeVisible()
    await expect(page.getByText('SELECT sum(unit_sales) FROM sales_fact')).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J9.2 search re-queries after the debounce', async ({ page }) => {
    await openQueries(page)

    await page.getByLabel('Search queries').fill('brand')

    await expect.poll(async () => (await sentFilter(page)).search).toBe('brand')
    // A filter change must not leave the user on page 7 of the old result.
    expect((await sentFilter(page)).page).toBe(0)

    await assertJourneyInvariants(page)
  })

  test('J9.3 the status filter sends the API spelling and returns to page 0', async ({ page }) => {
    await openQueries(page, { query_history: pageOf({ total: 120, has_next: true }) })

    await page.getByTitle('Next query page').click()
    await expect.poll(async () => (await sentFilter(page)).page).toBe(1)

    await page.getByLabel('Status').selectOption('governor_rejected')

    await expect.poll(async () => (await sentFilter(page)).status).toBe('governor_rejected')
    expect((await sentFilter(page)).page).toBe(0)

    await assertJourneyInvariants(page)
  })

  test('J9.4 a query that never compiled says so and shows the error', async ({ page }) => {
    await openQueries(page)

    await page
      .getByText('SELECT [Measures].[Units] ON COLUMNS FROM [Inventory]', { exact: true })
      .click()

    await expect(page.getByText('No SQL generated')).toBeVisible()
    await expect(page.getByText("unknown member 'Nope'")).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J9.5 purge asks first, cancelling sends nothing, confirming deletes once', async ({ page }) => {
    await openQueries(page)

    const purge = page.getByTitle('Purge queries')
    await expect(purge).toBeEnabled()

    await purge.click()
    const dialog = page.getByRole('dialog', { name: 'Purge queries' })
    await expect(dialog).toBeVisible()
    for (const choice of ['Older than 30 days', 'Older than 90 days', 'Everything']) {
      await expect(dialog.getByLabel(choice)).toBeVisible()
    }

    await dialog.getByRole('button', { name: 'Cancel' }).click()
    await expect(dialog).toBeHidden()
    expect(
      await lastInvokeArgs(page, 'purge_query_history'),
      'cancelling the dialog must not delete anything',
    ).toBeNull()

    await purge.click()
    await page.getByRole('dialog').getByLabel('Everything').check()
    await page.getByRole('dialog').getByRole('button', { name: 'Confirm purge' }).click()

    await expect(page.getByText('Deleted 2 queries')).toBeVisible()
    const deletes = (await invokedCommands(page)).filter((c) => c === 'purge_query_history')
    expect(deletes, 'exactly one delete is sent').toHaveLength(1)
    expect(((await lastInvokeArgs(page, 'purge_query_history'))?.request as any)?.all).toBe(true)

    // ... and the table reloads from the first page.
    await expect.poll(async () => (await sentFilter(page)).page).toBe(0)

    await assertJourneyInvariants(page)
  })

  test('J9.6 an unreachable server is stated, not rendered as "no queries"', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        query_history: fails('control plane is disabled: missing ROLAP_USERNAME'),
      }),
    )
    await openPage(page, '/#/logs', 'read_logs')
    await page.getByRole('tab', { name: 'Queries', exact: true }).click()

    await expect(page.getByText(/Could not load query history/)).toBeVisible()
    await expect(page.getByText('No queries recorded yet.')).toBeHidden()

    await assertErrorWasLogged(page, {
      command: 'query_history',
      messageFragment: 'control plane is disabled',
    })
    await assertJourneyInvariants(page)
  })

  test('J9.7 an empty log says so and disables cleanup', async ({ page }) => {
    await openQueries(page, {
      query_history: pageOf({ entries: [], total: 0 }),
    })

    await expect(page.getByText('No queries recorded yet.')).toBeVisible()
    await expect(page.getByTitle('Purge queries')).toBeDisabled()

    await assertJourneyInvariants(page)
  })
})
