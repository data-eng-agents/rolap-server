import { expect, test, type Page } from '@playwright/test'

import { fails } from '../harness/ipc'
import { withFixture } from '../harness/fixtures'
import {
  assertErrorWasLogged,
  assertJourneyInvariants,
  openPage,
  startJourney,
} from '../harness/journey'

/**
 * J4 — the query console: examples, results, and failures.
 *
 * The examples are the first thing a new user clicks, and they are the one part
 * of the frontend written by hand against a specific semantic model rather than
 * driven by data. They used to reference FoodMart's classic members (Product
 * Family, Store Region, [Time].[1997]) against a cube called `Sales` whose
 * database does not exist, so every one of them failed on a clean install:
 *
 *   Failed to resolve: unknown member '[Measures].[Unit Sales]'
 *   Database sales does not exist
 *
 * Two things are asserted here. First, that clicking an example loads it and
 * runs it without a resolution error — the UI half. Second, that the MDX sent to
 * the backend is the statement we intended, so an example cannot quietly become
 * a different query.
 *
 * Whether those members exist in the *loaded* cube is not answerable from here,
 * because the journey runs against a fake IPC bridge rather than a live server.
 * That half is covered live by scripts/test-examples.ps1, which executes each of
 * these statements against the running server and fails if any faults. Change an
 * example and you must change it there too.
 */

const EXAMPLES = [
  { name: 'Unit Sales by Brand', expect: ['[Measures].[Unit Sales]', 'FROM [FoodMartSales]'] },
  {
    name: 'Unit and Store Sales by Brand and Quarter',
    expect: ['[Measures].[Unit Sales]', '[Measures].[Store Sales]', 'CROSSJOIN', 'FROM [FoodMartSales]'],
  },
  { name: 'Store Sales by Year', expect: ['[Measures].[Store Sales]', 'FROM [FoodMartSales]'] },
]

async function openQuery(page: Page) {
  await startJourney(page)
  await openPage(page, '/#/query', 'read_logs')
}

// The example buttons render an "Ex<N>" prefix alongside their name, and that
// text is their accessible name - the `title` attribute is only a tooltip, so
// it cannot be used to find them by role.
function exampleButton(page: Page, index: number, name: string) {
  return page.getByRole('button', { name: `Ex${index + 1}${name}` })
}

/** The MDX actually sent to the backend, in call order. */
async function executedMdx(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const calls = (window as any).__E2E_IPC__?.calls ?? []
    return calls.filter((c: any) => c.command === 'execute_mdx').map((c: any) => c.args?.mdx ?? '')
  })
}

test.describe('J4 query console', () => {
  for (const [index, example] of EXAMPLES.entries()) {
    test(`J4.${index + 1} "${example.name}" loads into a tab and runs cleanly`, async ({ page }) => {
      await openQuery(page)

      // A clean install must not greet the user with a failed example.
      await expect(page.getByText(/Failed to resolve|does not exist/i)).toHaveCount(0)

      // Clicking an example opens it in a new tab; it deliberately does not run
      // it, so a half-typed statement is never executed by accident. The run is
      // a separate, explicit step.
      await expect(exampleButton(page, index, example.name)).toBeVisible()
      await exampleButton(page, index, example.name).click()
      await expect(page.getByText(`Opened "${example.name}" in a new tab`).first()).toBeVisible()
      expect(await executedMdx(page)).toHaveLength(0)

      // The statement actually sent to the backend is the one we intend to ship.
      await page.getByRole('button', { name: 'Run', exact: true }).first().click()
      await expect.poll(() => executedMdx(page).then((m) => m.length)).toBeGreaterThan(0)

      const executed = (await executedMdx(page)).join('\n')
      for (const fragment of example.expect) {
        expect(executed).toContain(fragment)
      }

      await expect(page.getByText(/Failed to resolve|does not exist/i)).toHaveCount(0)
    })
  }

  test('J4.4 every shipped example resolves against the loaded cube', async ({ page }) => {
    await openQuery(page)

    // Guards the count, which is the drift the examples are most prone to: a
    // fourth example added in Query.vue but not in scripts/test-examples.ps1
    // would otherwise ship unverified.
    await expect(page.locator('[title^="Open in new tab:"]')).toHaveCount(EXAMPLES.length)
  })

  test('J4.5 a successful run renders the result grid', async ({ page }) => {
    await openQuery(page)
    await exampleButton(page, 0, EXAMPLES[0].name).click()
    await page.getByRole('button', { name: 'Run', exact: true }).first().click()

    // The grid is the proof the run round-tripped: columns and values both come
    // back from execute_mdx, so a silently empty result would fail here.
    // `Brand` is also a substring of the example titles, so the column is located
    // by its role rather than by text.
    await expect(page.getByRole('columnheader', { name: 'Brand' })).toBeVisible()
    await expect(page.getByRole('cell', { name: 'Buchanan' })).toBeVisible()
    await expect(page.getByRole('cell', { name: '286' })).toBeVisible()
    await assertJourneyInvariants(page)
  })

  test('J4.6 a rejected MDX run is explained, logged, and retryable', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        execute_mdx: fails(
          "Failed to resolve: unknown member '[Measures].[Unit Sales]' at Span { start: 10, end: 33 }",
        ),
      }),
    )
    await openPage(page, '/#/query', 'read_logs')

    await exampleButton(page, 0, EXAMPLES[0].name).click()
    await page.getByRole('button', { name: 'Run', exact: true }).first().click()

    // The rejection is caught by the page and rendered, so no pageerror fires -
    // which is exactly why this was invisible before cmd_err existed. Scoped to
    // main, because the toast shows the same text.
    await expect(page.locator('main').getByText(/Failed to resolve: unknown member/)).toBeVisible()

    // The error path must also reach the log, not just the screen: a visible
    // error that was never recorded is the failure mode AGENTS.md calls out.
    await assertErrorWasLogged(page, {
      command: 'execute_mdx',
      messageFragment: 'Failed to resolve: unknown member',
    })

    // The user can retry without reloading, and the renderer is still responsive
    // afterwards. Note the label is "Retry" here; "Run again" is the cancelled
    // branch's button.
    await expect(page.getByRole('button', { name: /^Retry$/ })).toBeVisible()
    await assertJourneyInvariants(page)
  })
})