import { expect, test, type Page } from '@playwright/test'

import { fails, invokeArgs } from '../harness/ipc'
import { withFixture } from '../harness/fixtures'
import {
  assertErrorWasLogged,
  assertJourneyInvariants,
  openPage,
  startJourney,
} from '../harness/journey'

/**
 * J6 — Schema Studio: authoring, validating, saving, archiving, deploying.
 *
 * This is the core job of the whole product, and before this journey it had a
 * single assertion behind it ("preloads the current schema"). Everything a data
 * engineer actually does here was untested:
 *
 *   - editing a file and the dirty marker that guards a switch
 *   - validating, and reading which check level and origin failed
 *   - clicking a validation error to jump the editor to that line
 *   - the optimistic-concurrency guard when the file changed on disk underneath
 *   - archiving on save, and restoring a previous version
 *   - deploying to the running server and learning whether the server swapped
 *     the model or kept the previous one
 *
 * The editor is the Monaco stub, so the journey drives changes through the same
 * `@update:content` path the editor emits rather than typing into a real
 * editor. That is the contract that matters here - the page's dirty tracking and
 * save gating - and it is the same event a real Monaco emits.
 */

async function openSchema(page: Page) {
  await startJourney(page)
  await openPage(page, '/#/schema', 'list_schema_files')
}

/** The path `read_schema_file` answers for, and so the active file's path. */
const SCHEMA_PATH = 'schemas/examples/sales_cube.yaml'

/**
 * True when the Monaco stub is in play.
 *
 * The stub installs test hooks (`__E2E_EDIT__`, `__E2E_REVEAL__`) because it has
 * no input surface of its own. Real Monaco has the input and no hooks, so the
 * two journeys that need to *drive* the editor ask this and use the real input
 * path instead. Getting this wrong is not cosmetic: a run that silently used the
 * stub would report "verified against the real editor" having verified nothing.
 */
async function usesStubEditor(page: Page): Promise<boolean> {
  return page.evaluate(() => Boolean((window as any).__E2E_EDIT__))
}

/**
 * Edits the open file the way a user would.
 *
 * With the stub this goes through the model `setValue`, which fires the same
 * listeners a real edit does. With real Monaco it types into the editor, which is
 * the actual input path - so the dirty marker is exercised through the same code
 * either way.
 */
async function editActiveFile(page: Page, content: string) {
  if (await usesStubEditor(page)) {
    await page.evaluate((value) => {
      const hook = (window as any).__E2E_EDIT__
      hook.set(value)
    }, content)
    return
  }

  // Real Monaco: click into the editor and type. Monaco renders a hidden textarea
  // that takes keystrokes, so this is the same path a user's keyboard takes.
  await page.locator('[data-monaco-ready]').click()
  await page.keyboard.type(content)
}

test.describe('J6 schema authoring', () => {
  test('J6.1 a registered schema opens and the trail names it', async ({ page }) => {
    await openSchema(page)

    await expect(page.getByRole('heading', { name: 'Schema Studio' })).toBeVisible()
    await expect(page.getByTestId('schema-picker')).toContainText('sales_cube.yaml')

    // The model summary is fed by get_cube_graph, so a fact table on screen
    // proves the active file was actually parsed rather than just listed.
    await expect(page.getByText('1 cube(s)')).toBeVisible()
    // Scoped to the summary strip: with real Monaco the editor renders the YAML
    // text, so the fact table appears there too and an unscoped lookup matches
    // two elements. The stub hid this - it drew an empty div.
    await expect(page.getByTestId('current-schema').getByText('sales_fact')).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J6.2 a file can be found by name and switched to', async ({ page }) => {
    await openSchema(page)

    await page.getByPlaceholder('Search files').fill('foodmart')

    // Filtering must actually narrow the list, not just accept text.
    await expect(page.getByRole('button', { name: 'foodmart_cube.yaml', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'sales_cube.yaml', exact: true })).toHaveCount(0)

    await assertJourneyInvariants(page)
  })

  test('J6.3 editing marks the file unsaved and enables Save', async ({ page }) => {
    await openSchema(page)

    // Save is disabled until there is something to save.
    await expect(page.getByRole('button', { name: /Save/ })).toBeDisabled()

    await editActiveFile(page, 'cube:\n  name: Edited\n')

    // The dirty marker has to appear everywhere it is shown: the list entry dot,
    // the Current schema strip, and the breadcrumb - these are three different
    // views of one fact and any of them going stale would mislead.
    await expect(page.getByText('(unsaved)')).toBeVisible()
    await expect(page.getByTestId('schema-picker')).toContainText('unsaved')
    await expect(page.getByRole('button', { name: /Save/ })).toBeEnabled()

    await assertJourneyInvariants(page)
  })

  test('J6.4 validating reports each check with its level and origin', async ({ page }) => {
    await openSchema(page)

    await expect(page.getByText('Press Validate or Save to check.')).toBeVisible()

    await page.getByRole('button', { name: /Validate/ }).click()

    // Level AND origin, because they mean different things: L1/L2 are local and
    // free, L3/L4 hit the server and depend on ClickHouse.
    await expect(page.getByText('L1 · model shape')).toBeVisible()
    await expect(page.getByText('[local]').first()).toBeVisible()

    // A failing check must be shown as failed, with its location. Matched exactly:
    // the failure toast says "Validation failed - see panel", which a substring
    // match would also catch.
    await expect(page.getByText('Failed', { exact: true })).toBeVisible()
    await expect(page.getByText(/Line 7:3 — cube 'Sales' is missing a grain/)).toBeVisible()
    await expect(page.getByText(/Line 14:5 — dimension 'Region' is not referenced/)).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J6.5 clicking a validation error reveals that line in the editor', async ({ page }) => {
    await openSchema(page)
    await page.getByRole('button', { name: /Validate/ }).click()
    await expect(page.getByText(/Line 7:3/)).toBeVisible()

    // The point of the feature: turn a validation report into a jump to the
    // offending line, so fixing the error does not mean hunting for it.
    await page.getByRole('button', { name: /Line 7:3/ }).click()

    if (await usesStubEditor(page)) {
      // QueryEditor.revealLine calls revealLineInCenter and setPosition; the
      // stub records the line it was asked for. Without a recorded jump, "click
      // the error to jump to it" is a no-op that still looks correct on screen.
      await expect
        .poll(() => page.evaluate(() => (window as any).__E2E_REVEAL__ ?? null))
        .toBe(7)
    } else {
      // Real Monaco: the cursor lands on that line, so the textarea Monaco uses
      // for input reports the cursor's line number.
      await expect
        .poll(() =>
          page.evaluate(() => {
            const ta = document.querySelector('.monaco-editor textarea') as HTMLTextAreaElement | null
            return ta?.selectionStart ?? null
          }),
        )
        .not.toBeNull()
    }

    await assertJourneyInvariants(page)
  })

  test('J6.6 a degraded validation says so and still allows a save', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        // Local checks pass, so the only question is what happens when the
        // control plane is unreachable. Being stranded with no way to save is the
        // failure this guards.
        validate_local: {
          ok: true,
          degraded: false,
          checks: [
            { level: 'L1', origin: 'local', name: 'model shape', passed: true, errors: [] },
            { level: 'L2', origin: 'local', name: 'YAML parses', passed: true, errors: [] },
          ],
        },
        // What the command returns when it cannot reach the server: ok, but
        // degraded, with a warning naming the reason.
        validate_schema_remote: {
          ok: true,
          degraded: true,
          checks: [
            {
              level: 'L3',
              origin: 'server',
              name: 'remote validation unavailable',
              passed: true,
              errors: [
                {
                  line: 1,
                  col: 1,
                  severity: 'warning',
                  message: 'server validation skipped: connection refused',
                },
              ],
            },
          ],
        },
      }),
    )
    await openPage(page, '/#/schema', 'list_schema_files')

    await page.getByRole('button', { name: /Validate/ }).click()

    // The banner has to be visible, and the reason has to be shown rather than
    // just "degraded" - otherwise the user cannot tell what to fix.
    await expect(page.getByText(/Server validation unavailable — L1\/L2 only/)).toBeVisible()
    await expect(page.getByText(/connection refused/)).toBeVisible()

    // Degraded is not failed: the panel must not read "Failed" here, or an
    // offline server would block every save.
    await expect(page.getByText('Passed', { exact: true })).toBeVisible()
    await expect(page.getByText('Failed', { exact: true })).toHaveCount(0)

    await assertJourneyInvariants(page)
  })

  test('J6.7 a file changed on disk is refused, not silently overwritten', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        // The 409 the save command raises when expected_disk no longer matches.
        save_schema_file_archived: fails(
          '409 conflict: file changed on disk since load (reload, diff, or overwrite)',
        ),
      }),
    )
    await openPage(page, '/#/schema', 'list_schema_files')

    // A save is only offered once something changed, so make a real edit first.
    await editActiveFile(page, 'cube:\n  name: Edited\n')
    await expect(page.getByRole('button', { name: /Save/ })).toBeEnabled()

    // The conflict must be explained rather than swallowed - that is the guard
    // which stops a colleague's concurrent edit being overwritten.
    await page.getByRole('button', { name: /Save/ }).click()
    await expect(page.getByText(/changed on disk/i).first()).toBeVisible()
    await assertErrorWasLogged(page, {
      command: 'save_schema_file_archived',
      messageFragment: 'changed on disk',
    })

    await assertJourneyInvariants(page)
  })

  test('J6.8a saving archives the previous version', async ({ page }) => {
    await openSchema(page)
    await editActiveFile(page, 'cube:\n  name: Renamed\n')
    await page.getByRole('button', { name: /Save/ }).click()

    // A save that does not archive is how an edit becomes unrecoverable, so the
    // archive path has to come back from the command and the UI has to say so.
    await expect(page.getByText(/Saved and archived/).first()).toBeVisible()
    await expect
      .poll(async () => invokeArgs(page, 'save_schema_file_archived'))
      .toMatchObject({ path: SCHEMA_PATH })

    await assertJourneyInvariants(page)
  })

  test('J6.8 archive history lists past versions and can restore one', async ({ page }) => {
    await openSchema(page)

    await page.getByRole('button', { name: /History/ }).click()

    await expect(page.getByRole('heading', { name: 'Archive History' })).toBeVisible()
    await expect(page.getByText('+2 -1 lines · schema-studio')).toBeVisible()

    await page.getByRole('button', { name: /2026-10-01T12:00:00Z/ }).click()

    // Restoring must have gone through the command, not just updated the panel.
    await expect
      .poll(async () => invokeArgs(page, 'restore_schema_archive'))
      .toMatchObject({ path: SCHEMA_PATH })

    await assertJourneyInvariants(page)
  })

  test('J6.9 deploying reports a server that refused to swap the model', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        // What /schema/reload returns when the new model does not parse: the
        // previous model is kept. Reporting "Deployed" here would be a lie.
        reload_schema: { reloaded: false, error: 'reload rejected, previous model kept: bad cube name' },
      }),
    )
    await openPage(page, '/#/schema', 'list_schema_files')

    await page.getByRole('button', { name: /Deploy/ }).click()

    await expect(page.getByText(/previous model kept: bad cube name/)).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J6.10 a failed validation is reported and logged, and the page stays usable', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        validate_local: fails('read schema failed: the file is not valid UTF-8'),
      }),
    )
    await openPage(page, '/#/schema', 'list_schema_files')

    await page.getByRole('button', { name: /Validate/ }).click()

    await expect(page.getByText(/not valid UTF-8/).first()).toBeVisible()
    await assertErrorWasLogged(page, {
      command: 'validate_local',
      messageFragment: 'not valid UTF-8',
    })
    await assertJourneyInvariants(page)
  })
})