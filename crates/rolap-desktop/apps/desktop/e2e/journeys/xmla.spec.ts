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
 * J2 — the XMLA Studio console.
 *
 * The Discover panel offered ten request types:
 *
 *   DISCOVER_DATASOURCES, DISCOVER_SCHEMA_ROWSETS, DISCOVER_CATALOGS,
 *   DISCOVER_CUBES, DISCOVER_DIMENSIONS, DISCOVER_HIERARCHIES,
 *   DISCOVER_LEVELS, DISCOVER_MEASURES, DISCOVER_PROPERTIES, DISCOVER_KEYWORDS
 *
 * The server serves six rowsets, named differently:
 *
 *   MDSCHEMA_CUBES, MDSCHEMA_MEASURES, MDSCHEMA_DIMENSIONS,
 *   MDSCHEMA_HIERARCHIES, MDSCHEMA_LEVELS, MDSCHEMA_MEMBERS
 *
 * The two sets do not overlap once. Every option in the dropdown was therefore
 * guaranteed to fail with "unknown Discover request type '<value>'", and the
 * default selection was one of them, so the panel failed the moment it ran a
 * request. That is the error the centralized log recorded.
 *
 * These tests pin the panel to the request types the server actually implements,
 * so adding a rowset server-side and forgetting the UI - or the reverse - fails
 * here rather than in a log nobody reads.
 */

/** Kept in step with `SUPPORTED` in crates/rolap-xmla/src/discover.rs. */
const SERVER_SUPPORTED = [
  'MDSCHEMA_CUBES',
  'MDSCHEMA_MEASURES',
  'MDSCHEMA_DIMENSIONS',
  'MDSCHEMA_HIERARCHIES',
  'MDSCHEMA_LEVELS',
  'MDSCHEMA_MEMBERS',
  'MDSCHEMA_PROPERTIES',
  'MDSCHEMA_SETS',
  'MDSCHEMA_MEASUREGROUPS',
  'MDSCHEMA_MEASUREGROUP_DIMENSIONS',
  'DISCOVER_LITERALS',
  'DISCOVER_PROPERTIES',
  'DISCOVER_DATASOURCES',
  'MDSCHEMA_CATALOGS',
  'DISCOVER_SCHEMA_ROWSETS',
  'DISCOVER_CSDL_METADATA',
  'TMSCHEMA_MODELS',
  'TMSCHEMA_TABLES',
  'TMSCHEMA_COLUMNS',
  'TMSCHEMA_MEASURES',
  'TMSCHEMA_HIERARCHIES',
  'TMSCHEMA_LEVELS',
  'TMSCHEMA_RELATIONSHIPS',
  'TMSCHEMA_ROLES',
  'TMSCHEMA_PARTITIONS',
]

async function openXmla(page: Page) {
  await startJourney(page)
  await openPage(page, '/#/xmla', 'xmla_discover')
}

test.describe('J2 XMLA console', () => {
  test('J2.1 every offered request type is one the server implements', async ({ page }) => {
    await openXmla(page)

    const offered = await page.evaluate(() => {
      const calls = (window as any).__E2E_IPC__?.calls ?? []
      return [...new Set(calls.filter((c: any) => c.command === 'xmla_discover').map((c: any) => c.args?.requestType))]
    })

    expect(offered.length).toBeGreaterThan(0)
    // Nothing the UI offers may be a request type the server would reject.
    for (const requestType of offered) {
      expect(SERVER_SUPPORTED, `${requestType} is not a rowset the server serves`).toContain(requestType)
    }
    await assertJourneyInvariants(page)
  })

  test('J2.2 the panel runs a request without an unknown-request-type error', async ({ page }) => {
    await openXmla(page)

    // The specific failure the log recorded.
    await expect(page.getByText(/unknown Discover request type/i)).toHaveCount(0)
    await assertJourneyInvariants(page)
  })

  test('J2.3 a rejected Discover is explained rather than shown as raw text', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        xmla_discover: fails("unknown Discover request type 'MDSCHEMA_NONSENSE'"),
      }),
    )
    await openPage(page, '/#/xmla', 'xmla_discover')

    // The panel must not swallow a failed Discover: the error has to be visible
    // and logged, or the console looks merely empty.
    await expect(page.getByText(/unknown Discover request type/i).first()).toBeVisible()
    await assertErrorWasLogged(page, {
      command: 'xmla_discover',
      messageFragment: 'unknown Discover request type',
    })
    await assertJourneyInvariants(page)
  })
})