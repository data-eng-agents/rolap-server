import { expect, test, type Page } from '@playwright/test'

import { withFixture } from '../harness/fixtures'
import { assertJourneyInvariants, openPage, startJourney } from '../harness/journey'

/**
 * J10 — the generated SQL behind a result.
 *
 * The MDX says what was asked for; the SQL says what actually ran against the
 * warehouse. Without the second, a wrong number has no explanation - the query
 * "looks" right. This was the largest blind spot in the product: the SQL was
 * compiled, handed to the connector, and then dropped, and it was not even logged
 * (only its length was).
 *
 * It now travels in the `x-rolap-generated-sql` response header rather than the
 * SOAP body, because Excel and Power BI parse that body against the XMLA schema
 * and ignore unknown headers - so this must stay invisible to them.
 */

const SQL = `SELECT "brand_name", sum("unit_sales") AS "unit_sales"
FROM "foodmart"."sales_fact_1997"
GROUP BY "brand_name"`

async function runAndOpenSql(page: Page) {
  await page.getByRole('button', { name: 'Run', exact: true }).first().click()
  await expect(page.getByRole('cell', { name: 'Buchanan' })).toBeVisible()
  await page.getByTestId('toggle-sql').click()
}

test.describe('J10 generated SQL', () => {
  test('J10.1 the SQL the MDX compiled to is shown next to the result', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        execute_mdx: {
          columns: [{ name: 'Brand', type: 'string' }],
          rows: [['Buchanan']],
          row_count: 1,
          elapsed_ms: 5,
          sql: SQL,
        },
      }),
    )
    await openPage(page, '/#/query', 'read_logs')

    // Before running there is nothing to show, so the toggle must not exist.
    await expect(page.getByTestId('toggle-sql')).toHaveCount(0)

    await runAndOpenSql(page)

    const panel = page.getByTestId('generated-sql')
    await expect(panel).toBeVisible()
    // Newlines and quotes must survive intact - a mangled statement is worse than
    // none, because it looks authoritative.
    await expect(panel).toContainText('sum("unit_sales")')
    await expect(panel).toContainText('GROUP BY "brand_name"')

    // The grid is hidden while the SQL is shown: showing both would invite
    // reading a number against the wrong statement.
    await expect(page.getByRole('cell', { name: 'Buchanan' })).toHaveCount(0)

    await assertJourneyInvariants(page)
  })

  test('J10.2 toggling back returns to the grid', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        execute_mdx: {
          columns: [{ name: 'Brand', type: 'string' }],
          rows: [['Buchanan']],
          row_count: 1,
          elapsed_ms: 5,
          sql: SQL,
        },
      }),
    )
    await openPage(page, '/#/query', 'read_logs')
    await runAndOpenSql(page)

    await expect(page.getByTestId('toggle-sql')).toHaveText('Grid')
    await page.getByTestId('toggle-sql').click()

    await expect(page.getByTestId('toggle-sql')).toHaveText('SQL')
    await expect(page.getByRole('cell', { name: 'Buchanan' })).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J10.3 an older server that sends no SQL says so, rather than showing nothing', async ({ page }) => {
    // No `sql` key at all, which is what a server predating the header returns.
    await startJourney(
      page,
      withFixture('populated', {
        execute_mdx: {
          columns: [{ name: 'Brand', type: 'string' }],
          rows: [['Buchanan']],
          row_count: 1,
          elapsed_ms: 5,
        },
      }),
    )
    await openPage(page, '/#/query', 'read_logs')
    await runAndOpenSql(page)

    // An empty panel would read as "this query generated no SQL", which is a very
    // different claim from "this server does not report it".
    await expect(page.getByText(/did not report the generated SQL/i)).toBeVisible()
    await expect(page.getByTestId('generated-sql')).toHaveCount(0)
    await expect(page.getByTitle('Copy SQL')).toHaveCount(0)

    await assertJourneyInvariants(page)
  })

  test('J10.4 switching tabs does not leave one tab’s SQL over another’s numbers', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        execute_mdx: {
          columns: [{ name: 'Brand', type: 'string' }],
          rows: [['Buchanan']],
          row_count: 1,
          elapsed_ms: 5,
          sql: SQL,
        },
      }),
    )
    await openPage(page, '/#/query', 'read_logs')
    await runAndOpenSql(page)
    await expect(page.getByTestId('generated-sql')).toBeVisible()

    await page.getByTitle('New query tab').click()

    // The panel must close rather than persisting into an unrelated tab.
    await expect(page.getByTestId('generated-sql')).toHaveCount(0)
    await expect(page.getByText('Execute a query to see results')).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J10.5 the SQL can be copied for a bug report', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        execute_mdx: {
          columns: [{ name: 'Brand', type: 'string' }],
          rows: [['Buchanan']],
          row_count: 1,
          elapsed_ms: 5,
          sql: SQL,
        },
      }),
    )
    await openPage(page, '/#/query', 'read_logs')
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
    await runAndOpenSql(page)

    await page.getByTitle('Copy SQL').click()
    await expect(page.getByText('SQL copied')).toBeVisible()

    // Read it back rather than trusting the toast: the point is a pasteable
    // statement, newlines and all.
    const copied = await page.evaluate(() => navigator.clipboard.readText())
    expect(copied).toContain('GROUP BY "brand_name"')
    expect(copied.split('\n').length).toBeGreaterThan(1)

    await assertJourneyInvariants(page)
  })
})