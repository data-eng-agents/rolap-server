import { test, expect, type Page } from '@playwright/test'

import { withFixture } from '../harness/fixtures'
import { startJourney } from '../harness/journey'

/**
 * M7 performance numbers for the results grid (DESKTOP-UI-PLAN §M7, task 5).
 *
 * Budgets come from DESKTOP-UI-SPEC §3.5: the grid is virtualized (TanStack
 * Table v8 + Vue Virtual), rows are `shallowRef` arrays and there are no
 * per-cell component instances - so opening, sorting and scrolling must stay
 * comfortably inside a frame budget or two.
 *
 * The numbers are printed so the M7 report can quote them; the assertions are
 * deliberately loose (they catch a regression of an order of magnitude, not a
 * few milliseconds of machine noise).
 */
const SQL = `select "brand_name", sum("unit_sales") as "unit_sales" from "sales" group by "brand_name"`

const rows = (n: number) =>
  Array.from({ length: n }, (_, i) => [`Brand ${i}`, String((i * 37) % 1000)])

const result = (n: number) => ({
  columns: [
    { name: 'Brand', type: 'string' },
    { name: 'Unit Sales', type: 'number' },
  ],
  rows: rows(n),
  row_count: n,
  elapsed_ms: 5,
  sql: SQL,
})

/** Clicks Run and resolves at the first painted result cell. */
async function runAndWaitForGrid(page: Page, firstCell: string): Promise<void> {
  await startJourney(
    page,
    withFixture('populated', { execute_mdx: result(500) }),
  )
  await page.goto('/#/query')
  await page.waitForSelector('[data-testid="app-shell"]', { state: 'visible' })
  await page.getByRole('button', { name: 'Run', exact: true }).first().click()
  await expect(page.getByRole('cell', { name: firstCell })).toBeVisible()
}

/** Clicks a grid header in-page and measures the next two animation frames. */
async function clickHeaderAndMeasure(page: Page, label: string): Promise<number> {
  return page.evaluate(async (text) => {
    const el = Array.from(document.querySelectorAll('[role="columnheader"]')).find((node) =>
      node.textContent?.includes(text),
    )
    if (!el) throw new Error(`column header "${text}" not found`)
    const start = performance.now()
    ;(el as HTMLElement).click()
    await new Promise<void>((resolve) =>
      requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
    )
    return performance.now() - start
  }, label)
}

test('T-PERF-01 run to painted grid', async ({ page }) => {
  await startJourney(page, withFixture('populated', { execute_mdx: result(500) }))
  await page.goto('/#/query')
  await page.waitForSelector('[data-testid="app-shell"]', { state: 'visible' })

  const started = Date.now()
  await page.getByRole('button', { name: 'Run', exact: true }).first().click()
  await expect(page.getByRole('cell', { name: 'Brand 0' })).toBeVisible()
  const ms = Date.now() - started

  // eslint-disable-next-line no-console
  console.log(`T-PERF-01 run → painted grid (500 rows): ${ms} ms`)
  expect(ms).toBeLessThan(2000)
})

test('T-PERF-02 header sort commits a frame', async ({ page }) => {
  await runAndWaitForGrid(page, 'Brand 0')

  const header = page.getByRole('columnheader', { name: 'Unit Sales' })
  await expect(header).toHaveAttribute('aria-sort', 'none')

  const ms = await clickHeaderAndMeasure(page, 'Unit Sales')

  await expect(header).toHaveAttribute('aria-sort', 'ascending')
  // eslint-disable-next-line no-console
  console.log(`T-PERF-02 sort 500 rows (commit): ${ms.toFixed(1)} ms`)
  expect(ms).toBeLessThan(500)
})

test('T-PERF-03 scroll stays virtualized', async ({ page }) => {
  await runAndWaitForGrid(page, 'Brand 0')

  const { frameMs, rendered } = await page.evaluate(async () => {
    const scroller = document.querySelector('[role="table"]') as HTMLElement | null
    if (!scroller) throw new Error('results grid not found')
    const start = performance.now()
    // Walk the whole 500-row body the way a drag of the scrollbar would.
    for (let y = 0; y <= scroller.scrollHeight; y += 400) {
      scroller.scrollTop = y
      await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()))
    }
    const frameMs = performance.now() - start
    return {
      frameMs,
      rendered: document.querySelectorAll('[role="rowgroup"] [role="row"]').length,
    }
  })

  // eslint-disable-next-line no-console
  console.log(`T-PERF-03 scroll 500 rows: ${frameMs.toFixed(1)} ms total, ${rendered} rows in DOM`)
  // Virtualization: only the visible window plus overscan, never all 500.
  expect(rendered).toBeLessThan(60)
  expect(frameMs).toBeLessThan(2000)
})

test('T-PERF-04 JS heap after a large result', async ({ page }) => {
  await runAndWaitForGrid(page, 'Brand 0')

  const heap = await page.evaluate(() => {
    const memory = (performance as unknown as { memory?: { usedJSHeapSize: number } }).memory
    return memory ? memory.usedJSHeapSize : null
  })

  if (heap === null) {
    test.skip(true, 'Chromium JS heap metrics unavailable')
    return
  }
  // eslint-disable-next-line no-console
  console.log(`T-PERF-04 JS heap with 500-row result: ${(heap / 1_048_576).toFixed(1)} MB`)
  expect(heap).toBeLessThan(150 * 1_048_576)
})
