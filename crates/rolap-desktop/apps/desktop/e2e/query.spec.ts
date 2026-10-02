import { expect, test } from '@playwright/test'
import {
  installTauriMock,
  installFailingCommand,
  expectResponsive,
  waitForEditorReady,
  watchForErrors,
} from './fixtures/tauri-mock'

/**
 * Query console regressions.
 *
 * The reported symptom was: clicking the second example freezes the window, and
 * running the examples shows
 *
 *   Failed to resolve: unknown member '[Measures].[Unit Sales]'
 *
 * with nothing in the log. Both halves matter, so both are asserted here:
 *
 *   - The MDX failure is real: the examples reference `[Unit Sales]` and
 *     `[Store Sales]`, which the loaded cube does not define. Tauri surfaces a
 *     command failure as a rejected promise that the page catches and renders,
 *     so it never reaches the global handlers - which is why it was invisible in
 *     the log until cmd_err was added to the server side.
 *   - A rejected command must not wedge the renderer. The freeze is the
 *     serious part; expectResponsive is what actually detects it, because a
 *     wedged page shows an idle process and looks fine from the outside.
 */

const MDX_FAILURE =
  "Failed to resolve: unknown member '[Measures].[Unit Sales]' at Span { start: 10, end: 33, line: 0, column: 0 }"

const EXAMPLES = [
  'Unit Sales by Product Family (Q1 1997)',
  'Unit Sales by Product Category & Store (Q1-Q2 1997)',
  'Store Sales by Region',
]

test.beforeEach(async ({ page }) => {
  await installTauriMock(page)
})

test('clicking each example loads its MDX without freezing the page', async ({ page }) => {
  const problems = watchForErrors(page)
  await page.goto('/#/query', { waitUntil: 'domcontentloaded' })
  await waitForEditorReady(page)

  // The page has no h1, so readiness is the Run button being actionable.
  await expect(page.getByRole('button', { name: /^Run$/ })).toBeVisible()

  for (const name of EXAMPLES) {
    const button = page.getByRole('button', { name })
    await expect(button).toBeVisible()
    await button.click()

    // The freeze happened here. If the renderer wedges, this never resolves.
    await expectResponsive(page)

    // loadExample opens a new tab titled with the example name, so this proves
    // the click did something. The editor itself renders as a bare <div> and
    // Monaco is stubbed, so its contents are not in the DOM to assert on.
    await expect(page.getByText(name, { exact: true }).first()).toBeVisible()
  }

  expect(problems, `console/page errors:\n${problems.join('\n')}`).toEqual([])
})

test('a rejected MDX command surfaces the error and leaves the page usable', async ({ page }) => {
  const problems = watchForErrors(page)
  await installFailingCommand(page, 'execute_mdx', MDX_FAILURE)

  await page.goto('/#/query', { waitUntil: 'domcontentloaded' })
  await waitForEditorReady(page)

  await page.getByRole('button', { name: EXAMPLES[1] }).click()
  await expectResponsive(page)

  await page.getByRole('button', { name: /^Run$/ }).click()

  // The rejection is caught by the page and rendered, so no pageerror fires -
  // which is exactly why this was invisible before. Scoped to main because the
  // toast shows the same text.
  await expect(page.locator('main').getByText(/Failed to resolve: unknown member/)).toBeVisible()

  // And the console is still responsive afterwards: the error path must not
  // leave the renderer wedged.
  await expectResponsive(page)

  // The user can retry without reloading. Note the label is "Retry" here; the
  // "Run again" button belongs to the cancelled branch.
  await expect(page.getByRole('button', { name: /^Retry$/ })).toBeVisible()

  expect(problems, `console/page errors:\n${problems.join('\n')}`).toEqual([])
})

test('a successful MDX run renders the result grid', async ({ page }) => {
  const problems = watchForErrors(page)
  await page.goto('/#/query', { waitUntil: 'domcontentloaded' })
  await waitForEditorReady(page)

  await page.getByRole('button', { name: EXAMPLES[0] }).click()
  await page.getByRole('button', { name: /^Run$/ }).click()

  await expect(page.getByText('Produce')).toBeVisible()
  await expect(page.getByText('286')).toBeVisible()
  await expectResponsive(page)

  expect(problems, `console/page errors:\n${problems.join('\n')}`).toEqual([])
})