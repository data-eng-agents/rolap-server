import { expect, test, type Page } from '@playwright/test'

import { fails, invokeArgs, invokedCommands, lastInvokeArgs } from '../harness/ipc'
import { withFixture } from '../harness/fixtures'
import {
  assertErrorWasLogged,
  assertJourneyInvariants,
  openPage,
  startJourney,
} from '../harness/journey'

/**
 * J8 — Errors & Logs: diagnosis.
 *
 * The log is the product's answer to "why did that just happen?", so a journey
 * here is worth more than one for a settings toggle: AGENTS.md requires every
 * user-visible failure to be diagnosable from here.
 *
 * The split of responsibility matters for what is asserted. Reading and filtering
 * `app.log.*` is Rust's job and is tested there; the page's job is to send the
 * right query and render what comes back. So these journeys assert the *query the
 * page sends* - level, page, search - rather than pretending to re-test the
 * backend's filter through a static mock, which would only prove the mock works.
 */

const ENTRY = {
  id: 'app.log.2026-10-03#0',
  timestamp: '2026-10-03T09:15:00.000Z',
  level: 'error',
  target: 'command',
  message: 'command failed',
  extra: 'command=execute_mdx error=unknown member',
  raw: '{"level":"ERROR","fields":{"command":"execute_mdx"}}',
}

const PAGE_OF_ENTRIES = {
  entries: [ENTRY],
  total: 120,
  page: 0,
  page_size: 50,
  has_next: true,
  has_prev: false,
  error_count: 3,
  warn_count: 2,
  log_dir: 'C:/Users/test/OlapAssistant/logs',
  files: ['app.log.2026-10-03', 'app.log.2026-10-02'],
}

/** The query the page sends, as the backend would receive it. */
async function logQuery(page: Page) {
  const args = await lastInvokeArgs(page, 'read_logs')
  return (args?.query ?? {}) as { level?: string; page?: number; page_size?: number; search?: string }
}

async function openLogs(page: Page) {
  await startJourney(page, withFixture('populated', { read_logs: PAGE_OF_ENTRIES }))
  await openPage(page, '/#/logs', 'read_logs')
}

test.describe('J8 errors and logs', () => {
  test('J8.1 entries render with their level, module and message', async ({ page }) => {
    await openLogs(page)

    await expect(page.getByRole('heading', { name: 'Errors & Logs' })).toBeVisible()
    await expect(page.getByText('command failed')).toBeVisible()
    await expect(page.getByText('command', { exact: true })).toBeVisible()

    // Counters and the folder are the first things read when something went
    // wrong, so they have to come from the response rather than being hardcoded.
    await expect(page.getByText('3 errors · 2 warnings')).toBeVisible()
    await expect(page.getByText(/app\.log\.2026-10-02/)).toBeVisible()

    // The default view is problems only - errors and warnings.
    expect((await logQuery(page)).level).toBe('problems')

    await assertJourneyInvariants(page)
  })

  test('J8.2 the level filter re-queries from the first page', async ({ page }) => {
    await openLogs(page)

    await page.locator('#level-filter').selectOption('error')

    await expect.poll(async () => (await logQuery(page)).level).toBe('error')
    // Changing the filter must not leave the user on page 7 of the old result.
    expect((await logQuery(page)).page).toBe(0)

    await assertJourneyInvariants(page)
  })

  test('J8.3 free-text search is sent as the search term', async ({ page }) => {
    await openLogs(page)

    await page.getByPlaceholder('message, module or field').fill('execute_mdx')

    await expect.poll(async () => (await logQuery(page)).search).toBe('execute_mdx')
    expect((await logQuery(page)).page).toBe(0)

    await assertJourneyInvariants(page)
  })

  test('J8.4 a row expands to show its raw JSON and collapses again', async ({ page }) => {
    await openLogs(page)

    await expect(page.getByText('command=execute_mdx')).toBeVisible()

    await page.getByText('command failed').click()
    await expect(page.getByText(/"fields"/)).toBeVisible()

    await page.getByText('command failed').click()
    await expect(page.getByText(/"fields"/)).toHaveCount(0)

    await assertJourneyInvariants(page)
  })

  test('J8.5 an entry can be copied as raw JSON for a bug report', async ({ page }) => {
    await openLogs(page)
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])

    await page.getByTitle('Copy raw JSON').first().click()

    // A toast would not prove the payload is copyable, so read it back: the
    // point of this control is pasting something usable into an issue.
    const copied = await page.evaluate(() => navigator.clipboard.readText())
    expect(copied).toContain('execute_mdx')

    await assertJourneyInvariants(page)
  })

  test('J8.6 Next requests the following page', async ({ page }) => {
    await openLogs(page)

    // Both button states come from the response's has_next/has_prev, so a stale
    // local counter cannot pass this.
    await expect(page.getByTitle('Previous page')).toBeDisabled()
    await expect(page.getByTitle('Next page')).toBeEnabled()
    // The footer string includes the entry count, so it is unambiguous. The
    // breadcrumb also shows "Page 1 of 3" now that navigation has a trail.
    await expect(page.getByText(/Page 1 of 3 . 120 entries/)).toBeVisible()

    await page.getByTitle('Next page').click()
    await expect.poll(async () => (await logQuery(page)).page).toBe(1)

    await assertJourneyInvariants(page)
  })

  test('J8.7 the last page disables Next and enables Previous', async ({ page }) => {
    // A separate test rather than a second journey started mid-test: the harness
    // installs its mock with addInitScript, and layering two on one page makes
    // which fixture is live depend on registration order.
    await startJourney(page, withFixture('populated', {
      read_logs: { ...PAGE_OF_ENTRIES, page: 2, has_prev: true, has_next: false },
    }))
    await openPage(page, '/#/logs', 'read_logs')

    await expect(page.getByTitle('Next page')).toBeDisabled()
    await expect(page.getByTitle('Previous page')).toBeEnabled()
    await expect(page.getByText(/Page 3 of 3 . 120 entries/)).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J8.8 the log folder can be changed and the change is reported', async ({ page }) => {
    // The command echoes the directory it was told to use, so the fixture must
    // too - a fixed value would report the old folder back and prove nothing.
    await startJourney(
      page,
      withFixture('populated', { read_logs: PAGE_OF_ENTRIES, set_log_dir: { dir: 'D:/custom/logs' } }),
    )
    await openPage(page, '/#/logs', 'read_logs')

    const dir = page.getByPlaceholder('<project>\\logs')
    await dir.fill('D:/custom/logs')
    await page.getByRole('button', { name: 'Save', exact: true }).click()

    await expect(page.getByText(/Logs now written to D:\/custom\/logs/)).toBeVisible()
    expect(await invokeArgs(page, 'set_log_dir')).toMatchObject({ dir: 'D:/custom/logs' })

    await assertJourneyInvariants(page)
  })

  test('J8.9 the folder shortcuts offer the project and TEMP locations', async ({ page }) => {
    await openLogs(page)
    const dir = page.getByPlaceholder('<project>\\logs')

    await page.getByTitle('Use the project folder (logs/)').click()
    await expect(dir).toHaveValue('C:/Users/test/OlapAssistant/logs')

    await page.getByTitle(/Use the .* fallback/).click()
    await expect(dir).toHaveValue('C:/Temp/olap-assist')

    await assertJourneyInvariants(page)
  })

  test('J8.10 an empty result says so rather than showing a blank table', async ({ page }) => {
    await startJourney(page, withFixture('populated', {
      read_logs: { ...PAGE_OF_ENTRIES, entries: [], total: 0, has_next: false, has_prev: false, error_count: 0, warn_count: 0 },
    }))
    await openPage(page, '/#/logs', 'read_logs')

    await expect(page.getByText('No entries match the current filter.')).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J8.11 a failing log read is explained and logged', async ({ page }) => {
    await startJourney(page, withFixture('populated', {
      read_logs: fails('read_logs failed: the log directory is not readable'),
    }))
    await openPage(page, '/#/logs', 'read_logs')

    await expect(page.getByText(/not readable/).first()).toBeVisible()
    await assertErrorWasLogged(page, {
      command: 'read_logs',
      messageFragment: 'not readable',
    })
    await assertJourneyInvariants(page)
  })

  // --- J8.12-J8.15: the server's own log (SPEC §4/§5) ----------------------

  /** The filter the page sent to the server, as the shell would receive it. */
  async function serverFilter(page: Page) {
    const args = await lastInvokeArgs(page, 'read_server_logs')
    return (args?.filter ?? {}) as {
      file?: string
      levels?: string
      search?: string
      page?: number
      page_size?: number
    }
  }

  /**
   * A fragment of the *local* fixture's line (`read_logs`). Both directions
   * matter: the server view must not show it, and the local view must still show
   * it after a capability gap. A shared fragment that neither fixture contains
   * would make both assertions vacuous.
   */
  const LOCAL_LINE = "Cannot read properties of undefined (reading 'length')"

  test('J8.12 the server source shows that server\'s lines and filters them server-side', async ({ page }) => {
    await openLogs(page)
    const localReads = (await invokedCommands(page)).filter((c) => c === 'read_logs').length

    await page.getByRole('button', { name: '127.0.0.1:8081' }).click()

    // The server's line, and *not* the local one: identical fixtures would let a
    // page that never left the local log pass.
    await expect(page.getByText('clickhouse refused the members query')).toBeVisible()
    await expect(page.getByText(LOCAL_LINE)).toHaveCount(0)

    const filter = await serverFilter(page)
    expect(filter.file).toBe('rolap-server.log.2026-11-10')
    // SPEC §5.4: the default view is one server-side level set, not two reads
    // merged in the client.
    expect(filter.levels).toBe('ERROR,WARN')
    expect(filter.page).toBe(0)

    // §5.1: the active source is in the page header, not only in the control.
    await expect(
      page.getByText('127.0.0.1:8081 · /var/log/rolap · rolap-server.log.2026-11-10'),
    ).toBeVisible()
    // §5.3: the rows themselves carry the profile tag.
    await expect(page.locator('td').filter({ hasText: '127.0.0.1:8081' })).toHaveCount(1)

    // §5.9: remote logs are HTTP only. The local filesystem reader ran for the
    // initial local page and not once after the switch — a fallback to `read_logs`
    // here would mean the "remote" table was really this machine's file.
    const commands = await invokedCommands(page)
    expect(commands.filter((c) => c === 'read_server_logs').length).toBeGreaterThan(0)
    expect(commands.filter((c) => c === 'read_logs').length).toBe(localReads)

    await assertJourneyInvariants(page)
  })

  test('J8.13 a server without logs.app offers no remote source and says why', async ({ page }) => {
    await startJourney(page, withFixture('server-without-app-logs', {}))
    await openPage(page, '/#/logs', 'read_logs')

    // §5.5: one inline sentence, no dialog, and the remote entry is absent.
    await expect(
      page.getByText(/server 0\.0\.9 does not provide application logs/),
    ).toBeVisible()
    await expect(page.getByRole('button', { name: '127.0.0.1:8081' })).toHaveCount(0)

    // The local source keeps working: a capability gap must not break diagnosis.
    await expect(page.getByText(LOCAL_LINE)).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J8.14 a failed remote read shows the status and a working Retry', async ({ page }) => {
    await startJourney(page, withFixture('populated', {
      read_server_logs: fails('control plane returned 502: bad gateway'),
    }))
    await openPage(page, '/#/logs', 'read_logs')

    await page.getByRole('button', { name: '127.0.0.1:8081' }).click()

    // §5.6: an inline error with the status, never an empty table that reads
    // as "this server has no log lines".
    await expect(page.getByText(/Could not read the log: .*502/)).toBeVisible()
    await expect(page.getByText('No entries match the current filter.')).toHaveCount(0)

    await page.getByRole('button', { name: 'Retry' }).click()
    await expect
      .poll(
        async () => (await invokedCommands(page)).filter((c) => c === 'read_server_logs').length,
      )
      .toBe(2)

    await assertErrorWasLogged(page, {
      command: 'read_server_logs',
      messageFragment: '502',
    })
    await assertJourneyInvariants(page)
  })

  test('J8.15 Live re-reads the log while it is on, and stops when switched off', async ({ page }) => {
    await openLogs(page)
    const reads = async () => (await invokedCommands(page)).filter((c) => c === 'read_logs').length
    const before = await reads()

    await page.getByRole('button', { name: 'Live' }).click()
    await expect.poll(reads, { timeout: 10_000 }).toBeGreaterThan(before)

    await page.getByRole('button', { name: 'Live' }).click()
    // One in-flight tick may land after the toggle; after that the count freezes.
    await page.waitForTimeout(2500)
    const stopped = await reads()
    await page.waitForTimeout(2500)
    expect(await reads()).toBe(stopped)

    await assertJourneyInvariants(page)
  })

  test('J8.16 System events tab filters by event_type and shows Studio client events', async ({ page }) => {
    await startJourney(page, withFixture('populated', {}))
    await openPage(page, '/#/logs', 'read_logs')

    await page.getByRole('tab', { name: 'System events' }).click()
    await expect(page.getByRole('cell', { name: 'server started' })).toBeVisible()

    // Filter by an explicit Event type (e.g. mcp_tool_called) and confirm the backend filter arg updates.
    await page.locator('#event-type').selectOption('mcp_tool_called')
    await expect
      .poll(async () => {
        const args = await lastInvokeArgs(page, 'list_system_events')
        return (args?.filter as { eventType?: string } | undefined)?.eventType ?? ''
      })
      .toBe('mcp_tool_called')

    await assertJourneyInvariants(page)
  })
})