import { expect, test } from '@playwright/test'
import { withFixture } from '../harness/fixtures'
import { invokeArgs, invokedCommands } from '../harness/ipc'
import { assertJourneyInvariants, openPage, startJourney } from '../harness/journey'

test.describe('J9 OLAP shorthands, Browser Pivot, Drillthrough & MCP/PG-Wire snippets', () => {
  test('J9.1 Schema Cube Wizard imports SQL SELECT and emits OLAP shorthands in YAML', async ({ page }) => {
    await startJourney(page, withFixture('populated', {}))
    await openPage(page, '/#/schema', 'list_schema_files')

    await page.getByTestId('open-cube-wizard').click()
    await expect(page.getByTestId('cube-wizard')).toBeVisible()

    await page.getByRole('button', { name: 'Import SQL SELECT' }).click()
    const sqlBox = page.getByTestId('sql-import-textarea')
    await sqlBox.fill(
      'SELECT d.year, SUM(f.net_amount) AS Net_Sales FROM sales_fact f JOIN dim_date d ON f.date_id = d.date_id GROUP BY d.year',
    )
    await page.getByTestId('run-sql-import').click()

    // Lands in Step 2 (Measures) with imported measure Net Sales.
    await expect(page.getByRole('textbox', { name: 'Measure display name' })).toHaveValue('Net Sales')

    // Fill OLAP shorthand metadata on the measure.
    await page.getByPlaceholder('e.g. Revenue').first().fill('Sales KPIs')
    await page.getByPlaceholder('-1 year').first().fill('-1 year')
    await page.getByText('Hidden helper').first().click()

    // Jump to Step 4 (Review & Save YAML) and confirm shorthands + calendar metadata emit cleanly.
    await page.getByRole('button', { name: /4\.\s*Review/i }).click()
    const yamlPreview = await page.locator('pre').last().innerText()
    expect(yamlPreview).toContain('folder: Sales KPIs')
    expect(yamlPreview).toContain('offset: -1 year')
    expect(yamlPreview).toContain('hidden: true')
    expect(yamlPreview).toContain('is_calendar: true')

    await assertJourneyInvariants(page)
  })

  test('J9.2 Pivot Builder cross-tab runs MDX, opens DRILLTHROUGH drawer, exports OOXML/.odc/CSV, and shares RLS link', async ({ page }) => {
    await startJourney(page, withFixture('populated', {}))
    await openPage(page, '/#/query', 'read_logs')

    await page.getByTestId('mode-pivot').click()
    await expect(page.getByTestId('run-pivot')).toBeVisible()

    await page.getByTestId('run-pivot').click()
    await expect(page.getByTestId('pivot-crosstab-table')).toBeVisible()

    // Click first pivot data cell -> opens governed DRILLTHROUGH drawer.
    await page.getByTestId('pivot-cell').first().click()
    await expect(page.getByTestId('drillthrough-drawer')).toBeVisible()
    await expect(page.getByRole('columnheader', { name: 'product_id' })).toBeVisible()
    await expect(page.getByText('14.2')).toBeVisible()
    await expect(page.getByTestId('drillthrough-page-size')).toBeVisible()
    const [dtCsvDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('export-drillthrough-csv').click(),
    ])
    expect(dtCsvDownload.suggestedFilename()).toMatch(/-drillthrough\.csv$/)
    const drillArgs = await invokeArgs(page, 'semantic_drillthrough')
    expect(drillArgs?.payload).toBeTruthy()
    await page.getByTestId('close-drillthrough').click()
    await expect(page.getByTestId('drillthrough-drawer')).toHaveCount(0)

    // Metadata member picker populates filter options from execute_mdx.
    await page.getByTestId('pivot-fetch-members').click()
    await expect(page.getByTestId('pivot-member-picker-list')).toBeVisible()

    // Verify clean OOXML .xlsx download.
    const [xlsxDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('export-pivot-xlsx').click(),
    ])
    expect(xlsxDownload.suggestedFilename()).toMatch(/\.xlsx$/)

    // Verify live Excel .odc download.
    const [odcDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('export-pivot-odc').click(),
    ])
    expect(odcDownload.suggestedFilename()).toMatch(/\.odc$/)

    // Verify Power BI .pbids download.
    const [pbidsDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('export-pivot-pbids').click(),
    ])
    expect(pbidsDownload.suggestedFilename()).toMatch(/\.pbids$/)

    // Verify CSV download.
    const [csvDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('export-pivot-csv').click(),
    ])
    expect(csvDownload.suggestedFilename()).toMatch(/\.csv$/)

    // Verify RLS-governed Share Link generation (definition only).
    await page.getByTestId('share-pivot-link').click()
    await expect(page.getByTestId('pivot-share-url')).toBeVisible()
    const cmds = await invokedCommands(page)
    expect(cmds).toContain('create_pivot_report')

    await assertJourneyInvariants(page)
  })

  test('J9.3 XMLA Studio MCP & PG-Wire tab renders copyable agent & SQL BI snippets', async ({ page }) => {
    await startJourney(page, withFixture('populated', {}))
    await openPage(page, '/#/xmla', 'xmla_discover')

    await page.getByRole('button', { name: 'MCP & PG-Wire' }).click()
    await expect(page.getByText('Governed MCP Server (Claude Desktop / Cursor)')).toBeVisible()
    await expect(page.getByText('PostgreSQL Wire v3 BI (DBeaver / Grafana / Metabase / psql)')).toBeVisible()
    await expect(page.getByText(/"mcpServers"/)).toBeVisible()
    await expect(page.getByTestId('pgwire-uri-code')).toContainText('postgresql://rolap@127.0.0.1:5433/FoodMart')

    await assertJourneyInvariants(page)
  })
})
