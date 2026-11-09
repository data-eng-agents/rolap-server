import { expect, test, type Page } from '@playwright/test'

import { invokedCommands } from '../harness/ipc'
import {
  assertJourneyInvariants,
  openPage,
  startJourney,
} from '../harness/journey'

/**
 * J7 - Data Explorer: the cube tree built from the loaded model.
 *
 * This journey did not exist, and that gap is exactly how a shipped Data
 * Explorer came to render "No matches." against a healthy backend: the
 * component loaded `get_cube_graph`, built a tree, then threw it away by only
 * emitting it to a parent that ignores the event. Nothing asserted that the
 * tree was ever *rendered*, so nothing failed.
 *
 * The assertions below are therefore about what a user sees after the model
 * loads - the cube row, then dimensions/hierarchies/levels and measures once
 * expanded - rather than about the command having been called.
 */

async function openExplorer(page: Page) {
  await startJourney(page)
  await openPage(page, '/#/explorer', 'get_cube_graph')
}

/** Expands the single cube node the fixture model declares. */
async function expandCube(page: Page, name = 'sales') {
  await page.getByRole('button', { name: `Toggle ${name}`, exact: true }).click()
}

test('renders the loaded cube instead of the empty state', async ({ page }) => {
  await openExplorer(page)

  // The bug's signature: model loaded, tree discarded, empty state on screen.
  await expect(page.getByText('No matches.')).toHaveCount(0)
  await expect(page.getByText('No schema file loaded. Open one in Schema Studio.')).toHaveCount(0)

  // The model really was requested, so a passing empty state cannot be blamed
  // on the fixture failing to answer.
  expect(await invokedCommands(page)).toContain('get_cube_graph')
  await expect(page.getByText('sales', { exact: true })).toBeVisible()
})

test('expands a cube into dimensions, hierarchies and levels', async ({ page }) => {
  await openExplorer(page)
  await expandCube(page)

  // Four levels deep: cube -> dimension -> hierarchy -> level. `store` is the
  // model's dimension name, `Store` the hierarchy inside it, so each branch is
  // a separate click; collapsing is the default.
  await expect(page.getByText('store', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Toggle store', exact: true }).click()
  await expect(page.getByText('Store', { exact: true })).toBeVisible()

  // `exact` matters twice over here: the accessible-name match is a substring
  // *and* case-insensitive, so plain 'Toggle Store' resolves to both the
  // dimension and the hierarchy.
  await page.getByRole('button', { name: 'Toggle Store', exact: true }).click()
  await expect(page.getByText('Store Name', { exact: true })).toBeVisible()
  await expect(page.getByText('store_name', { exact: true })).toBeVisible()
})

test('lists measures alongside the dimensions', async ({ page }) => {
  await openExplorer(page)
  await expandCube(page)

  await expect(page.getByText('sales_amount', { exact: true })).toBeVisible()
  await expect(page.getByText('freight_cost', { exact: true })).toBeVisible()
  // The measure's source column is shown next to its label, so a measure that
  // lost its column is visible rather than silently blank.
  await expect(page.getByText('net_amount', { exact: true })).toBeVisible()
})

test('search reveals matches in collapsed branches and preserves expansion', async ({ page }) => {
  await openExplorer(page)
  await expandCube(page)
  await expect(page.getByText('sales_amount', { exact: true })).toBeVisible()

  // Collapse the cube: a search must still reach a descendant, because the
  // ancestors of a match are opened for the duration of the search.
  await expandCube(page)
  await expect(page.getByText('sales_amount', { exact: true })).toHaveCount(0)

  await page.getByPlaceholder('Search model…').fill('freight')

  await expect(page.getByText('freight_cost', { exact: true })).toBeVisible()
  await expect(page.getByText('sales_amount', { exact: true })).toHaveCount(0)
  // The cube remains as the path to the match.
  await expect(page.getByText('sales', { exact: true })).toBeVisible()

  // A term that matches nothing is the one case where the empty state is
  // correct, so search must not appear broken.
  await page.getByPlaceholder('Search model…').fill('no-such-column')
  await expect(page.getByText('No matches.')).toBeVisible()

  // Clearing restores the tree *and* the collapsed state the user left it in:
  // filtering unmounts the rows, so expansion cannot live in the row.
  await page.getByRole('button', { name: 'Clear search' }).click()
  await expect(page.getByText('sales', { exact: true })).toBeVisible()
  await expect(page.getByText('sales_amount', { exact: true })).toHaveCount(0)

  // Expanding still works after the round trip.
  await expandCube(page)
  await expect(page.getByText('sales_amount', { exact: true })).toBeVisible()
})

test('checking a measure marks it checked for the query builder', async ({ page }) => {
  await openExplorer(page)
  await expandCube(page)

  await page.getByRole('button', { name: 'Check sales_amount', exact: true }).click()
  await expect(
    page.getByRole('button', { name: 'Uncheck sales_amount', exact: true }),
  ).toBeVisible()

  // Checking a measure makes the cube itself indeterminate, which is the
  // tri-state a user reads as "something below me is selected". `exact` is
  // required: Playwright's accessible-name match is a substring by default, so
  // "Check sales" also matched "Uncheck sales_amount" and the assertion failed
  // in strict mode.
  await expect(
    page.getByRole('button', { name: 'Check sales', exact: true }),
  ).toHaveAttribute('aria-checked', 'mixed')

  await assertJourneyInvariants(page)
})
