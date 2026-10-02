import { expect, type Page } from '@playwright/test'

import { fixtures, withFixture, type FixtureName } from './fixtures'
import { capturedLogs, consoleErrors, installTauriMock, invokedCommands } from './ipc'

export { invokedCommands }

/**
 * Shared journey setup.
 *
 * Each spec installs the IPC layer with a named backend state, then asserts
 * only what belongs to its own journey. A test therefore reads as a situation
 * rather than as a page of fixture data, and a failure names the journey that
 * broke.
 */
export async function startJourney(
  page: Page,
  fixture: FixtureName | Record<string, unknown> = 'populated',
): Promise<void> {
  const responses = typeof fixture === 'string' ? fixtures[fixture] : fixture
  await installTauriMock(page, responses)
}

export { withFixture }

/**
 * Navigates and waits until the app has issued at least one command.
 *
 * Waiting on a real invoke rather than a timeout is what makes a journey
 * deterministic: without it, assertions race the app's first data load and
 * pass or fail depending on machine speed. Pass `settleCommand` when the
 * specific call matters.
 *
 * Routes in this app are hash-based (`/#/connections`), so callers pass the
 * full hash path.
 */
export async function openPage(page: Page, path: string, settleCommand?: string): Promise<void> {
  await page.goto(path)
  await page.waitForFunction(
    ({ command }: { command: string | null }) => {
      const ipc = (window as unknown as { __E2E_IPC__?: { calls: Array<{ command: string }> } })
        .__E2E_IPC__
      if (!ipc) return false
      if (command) return ipc.calls.some((call) => call.command === command)
      return ipc.calls.length > 0
    },
    { command: settleCommand ?? null },
    { timeout: 15_000 },
  )
}

/**
 * Asserts the invariants that hold for every journey.
 *
 * Called at the end of each journey so a regression in error handling is
 * attributed to the journey that surfaced it, rather than only to a dedicated
 * invariants spec that runs last.
 */
export async function assertJourneyInvariants(page: Page): Promise<void> {
  // An unexpected console error or unhandled rejection is a defect, even when
  // the UI happened to recover from it.
  expect(await consoleErrors(page), 'unexpected console errors or unhandled rejections').toEqual([])

  // A freeze looks like an idle process, not a busy one, so the only reliable
  // signal is whether the page can still run a task.
  await expectResponsive(page)
}

async function expectResponsive(page: Page): Promise<void> {
  await page.evaluate(() => 1).catch(() => {
    throw new Error(
      'page main thread did not respond within the timeout - the renderer is wedged (freeze)',
    )
  })
}

/**
 * Asserts that a user-visible failure was also written to the log, and that no
 * credential leaked into any log line.
 */
export async function assertErrorWasLogged(
  page: Page,
  expected: { command: string; messageFragment: string },
): Promise<void> {
  await page.waitForFunction(
    ({ command, fragment }: { command: string; fragment: string }) => {
      const ipc = (
        window as unknown as {
          __E2E_IPC__?: { logs: Array<{ message: unknown; context: unknown }> }
        }
      ).__E2E_IPC__
      return (ipc?.logs ?? []).some((log) => {
        const context = log.context as { command?: unknown } | string | null
        const contextCommand = typeof context === 'string' ? context : context?.command
        return (
          (typeof log.message === 'string' && log.message.includes(fragment)) ||
          contextCommand === command
        )
      })
    },
    { command: expected.command, fragment: expected.messageFragment },
    { timeout: 10_000 },
  )

  const logs = await capturedLogs(page)
  const match = logs.find((log) => {
    const context = log.context as { command?: unknown } | string | null
    const contextCommand = typeof context === 'string' ? context : context?.command
    return log.message.includes(expected.messageFragment) || contextCommand === expected.command
  })
  expect(match, `no log entry for ${expected.command}; a visible error must reach the log`).toBeTruthy()

  await assertNoSecretLeaked(page)
}

/**
 * Asserts that no password-shaped value reached the log.
 *
 * A username is fine and is expected; a credential is not. This is checked
 * against the log rather than trusted, because a connection string carrying a
 * password is the easiest leak in this product to reintroduce.
 */
export async function assertNoSecretLeaked(page: Page, secrets: string[] = []): Promise<void> {
  const logs = await capturedLogs(page)
  const serialized = JSON.stringify(logs)
  expect(serialized, 'a password must never be logged').not.toMatch(
    /"(?:password|passwd|secret|token)"\s*:\s*"[^"]+"/i,
  )
  expect(serialized, 'a connection string with credentials must never be logged').not.toMatch(
    /:\/\/[^/\s:@"]+:[^/\s@"]+@/,
  )
  for (const secret of secrets) {
    expect(serialized, 'a test credential must never be logged').not.toContain(secret)
  }
}
