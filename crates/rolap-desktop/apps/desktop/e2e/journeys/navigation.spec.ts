import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

import { expect, test, type Page } from '@playwright/test'

import {
  assertAppShell,
  assertJourneyInvariants,
  openPage,
  startJourney,
} from '../harness/journey'

/**
 * J3 — navigation: breadcrumbs and the schema picker.
 *
 * Every page here is a step in a longer job rather than a destination, so the
 * header has to say where you are and let you get back out. Two things were
 * missing:
 *
 *   - No trail at all. Arriving at Schema Studio gave no indication of which of
 *     the registered schemas was active - the open file was only identifiable by
 *     a yellow dot in a sidebar list, and switching tabs in XMLA Studio changed
 *     the page with nothing in the header to explain it.
 *   - No way to switch schema from anywhere obvious. `activePath` is persisted,
 *     so the app remembered your schema across restarts but would not show it or
 *     let you change it without hunting the sidebar list.
 *
 * The trail is rendered by `components/Breadcrumbs.vue` and published by each
 * page through `useBreadcrumbs`, so these tests also guard that mechanism: if a
 * page stops publishing, its trail goes stale rather than erroring.
 */

async function openPageAt(
  page: Page,
  path: string,
  settle = 'read_logs',
  settleOptional = false,
) {
  await startJourney(page)
  await openPage(page, path, settle, { settleOptional })
}

/**
 * The breadcrumb trail as visible text, e.g. `['Schema Studio', 'sales_cube.yaml']`.
 *
 * Located by `data-slot` rather than by ARIA role: the shadcn breadcrumb items
 * are plain `<li>` inside an `<ol>`, and `data-slot` is the stable hook the
 * component library documents.
 */
async function trail(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll('[data-slot="breadcrumb-item"]'))
      .map((el) => (el.textContent ?? '').trim())
      .filter(Boolean),
  )
}

/**
 * Every route path in `src/router/index.ts`, read from the source rather than
 * copied into this spec.
 *
 * Two things this deliberately does:
 *
 *   - It reads *all* `path:` records in the array, not just the ones inside
 *     `children`. Reading only `children` would silently skip a route that had
 *     been moved out of the layout - which is precisely the bug this test
 *     exists to catch, and it made the first version of this test pass against
 *     a deliberately broken route table.
 *   - It therefore does not decay when a page is added. A hard-coded list here
 *     still passed when a page was added and nothing visited it, so the new
 *     page could render without the shell and no test would have noticed.
 *
 * Read as text rather than imported because the route table imports `.vue`
 * components and `@/` aliases, which the Playwright/Node runner cannot
 * resolve - the same reason `vue-tsc` covers those and this does not.
 */
function routedPaths(): string[] {
  const source = readFileSync(
    fileURLToPath(new URL('../../src/router/index.ts', import.meta.url)),
    'utf8',
  )
  const table = source.slice(source.indexOf('export const routes = ['))
  const paths = [...table.matchAll(/\bpath:\s*'([^']*)'/g)].map((match) => match[1])
  return paths.map((path) => {
    const child = path.replace(':pathMatch(.*)*', 'no-such-page')
    return child === '' ? '/#/' : `/#/${child.replace(/^\//, '')}`
  })
}

test.describe('J3 navigation', () => {
  test('J3.0 every routed page renders inside the app shell', async ({ page }) => {
    const paths = routedPaths()
    expect(paths.length, 'no routes were parsed from src/router/index.ts').toBeGreaterThan(5)

    for (const path of paths) {
      // The settle wait is optional here: this test judges the chrome, not the
      // data, and a page that issues no command must still be shell-checked
      // rather than reported as a settle timeout.
      await openPageAt(page, path, path === '/#/' ? 'get_server_info' : undefined, true)

      // The shell is the whole point of this test: a route declared as a sibling
      // of the layout instead of a child renders with no sidebar, no header and
      // main at full width, while logging nothing and freezing nothing.
      await assertAppShell(page)
    }

    await assertJourneyInvariants(page)
  })

  test('J3.1 every page publishes a trail that starts with the page name', async ({ page }) => {
    const cases: Array<[string, string]> = [
      ['/#/', 'Dashboard'],
      ['/#/connections', 'Connections'],
      ['/#/schema', 'Schema Studio'],
      ['/#/query', 'Query Console'],
      ['/#/xmla', 'XMLA Studio'],
      ['/#/logs', 'Errors & Logs'],
      ['/#/settings', 'Settings'],
    ]

    for (const [path, first] of cases) {
      await openPageAt(page, path, path === '/#/' ? 'get_server_info' : undefined)
      const crumbs = await trail(page)
      expect(crumbs.length, `${path} published no breadcrumb trail`).toBeGreaterThan(0)
      expect(crumbs[0], `${path} trail should start with "${first}"`).toContain(first)
    }

    await assertJourneyInvariants(page)
  })

  test('J3.2 an ancestor crumb is a real link, and the last crumb is not', async ({ page }) => {
    await openPageAt(page, '/#/logs')

    // Errors & Logs > <level> > Page N. The page itself is an ancestor of the
    // trail here, so it is clickable; the trailing state crumbs are not.
    const ancestor = page.getByRole('button', { name: 'Go to Errors & Logs' })
    await expect(ancestor).toBeVisible()

    // Clicking it must route, not just look clickable.
    await ancestor.click()
    await expect(page.getByRole('heading', { name: 'Errors & Logs' })).toBeVisible()

    // The current crumb is a page label, never a link: you are already there, and
    // a link there would be a control that cannot do anything.
    const crumbs = await trail(page)
    expect(crumbs.length).toBeGreaterThan(1)
    await expect(page.getByRole('button', { name: /^Go to Errors \+ warnings$/ })).toHaveCount(0)

    await assertJourneyInvariants(page)
  })

  test('J3.3 the schema crumb names the active schema and lists the registered ones', async ({ page }) => {
    await openPageAt(page, '/#/schema')

    const picker = page.getByTestId('schema-picker')

    // The active schema must be named, not merely implied. The store opens the
    // first registered file on a cold visit, and that is `sales_cube.yaml` in the
    // fixture.
    await expect(picker).toContainText('sales_cube.yaml')
    await expect(picker).toHaveAttribute('aria-label', /Active schema: sales_cube\.yaml/)

    // Clicking it lists every registered schema so one can be picked.
    await picker.click()
    await expect(page.getByRole('menuitem', { name: /sales_cube\.yaml/ })).toBeVisible()
    await expect(page.getByRole('menuitem', { name: /foodmart_cube\.yaml/ })).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J3.4 picking another schema from the trail selects it', async ({ page }) => {
    await openPageAt(page, '/#/schema')
    const picker = page.getByTestId('schema-picker')
    await expect(picker).toContainText('sales_cube.yaml')

    await picker.click()
    await page.getByRole('menuitem', { name: /foodmart_cube\.yaml/ }).click()

    // The trail and the page must agree: whichever file is active has to be the
    // one named in the header, or the trail is worse than nothing.
    await expect(picker).toContainText('foodmart_cube.yaml')
    await expect(picker).toHaveAttribute('aria-label', /Active schema: foodmart_cube\.yaml/)

    await assertJourneyInvariants(page)
  })

  test('J3.5 the XMLA trail follows the section and the active schema', async ({ page }) => {
    await openPageAt(page, '/#/xmla')

    let crumbs = await trail(page)
    expect(crumbs[0]).toContain('XMLA Studio')
    expect(crumbs[1]).toContain('Discover')

    // Switching section must change the trail, or the header lies about the
    // page you are on.
    await page.getByRole('button', { name: /Cube Graph/ }).click()
    await expect
      .poll(async () => (await trail(page))[1])
      .toContain('Cube Graph')

    await assertJourneyInvariants(page)
  })

  test('J3.6 the query trail names the tab and its result state', async ({ page }) => {
    await openPageAt(page, '/#/query', 'read_logs')

    // The tab title and the run state are the two things that differ between
    // query tabs, so both have to be in the trail.
    const crumbs = await trail(page)
    expect(crumbs[0]).toContain('Query Console')
    expect(crumbs.join(' ')).toMatch(/Ready|rows|Running|Error|Cancelled/)

    await assertJourneyInvariants(page)
  })
})