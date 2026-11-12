import { expect, test } from '@playwright/test'

import { fails, invokeArgs, lastInvokeArgs } from '../harness/ipc'
import { withFixture } from '../harness/fixtures'
import {
  assertJourneyInvariants,
  assertNoSecretLeaked,
  openPage,
  startJourney,
} from '../harness/journey'

/**
 * J9 — pointing the app at a server, including authenticating to it.
 *
 * Found by driving the real desktop window rather than the browser: against a
 * running `rolap-server` with Basic Auth enabled, the dashboard said **Offline**
 * and every tile read zero. The cause was that `OlapAssist.yaml` had no
 * `credentials` block, so the app could not authenticate - there was 401 for
 * `/server/info`, and no UI to set them. A user could only fix it by hand-editing
 * the YAML.
 *
 * These journeys cover the credential half: that they can be entered, that they
 * reach the command, that they are masked, and that they never leak into a log.
 */

const PASSWORD = 'e2e-server-dummy-password'

test.describe('J9 server endpoint and credentials', () => {
  test('J9.1 credentials can be entered and reach the command', async ({ page }) => {
    await startJourney(page)
    await openPage(page, '/#/settings', 'read_logs')

    await page.getByLabel('Server URL').fill('http://localhost:8081')
    await page.getByLabel('Server username').fill('studio')
    await page.getByLabel('Server password').fill(PASSWORD)

    // The password field must be masked, or the credential is shoulder-readable.
    await expect(page.getByLabel('Server password')).toHaveAttribute('type', 'password')

    await page.getByRole('button', { name: 'Save & Test' }).first().click()

    await expect.poll(async () => invokeArgs(page, 'set_server_settings')).toMatchObject({
      url: 'http://localhost:8081',
      username: 'studio',
      password: PASSWORD,
    })

    await assertNoSecretLeaked(page, [PASSWORD])
    await assertJourneyInvariants(page)
  })

  test('J9.2 changing only the URL does not wipe stored credentials', async ({ page }) => {
    await startJourney(page)
    await openPage(page, '/#/settings', 'read_logs')

    await page.getByLabel('Server URL').fill('http://10.0.0.5:8081')
    await page.getByRole('button', { name: 'Save & Test' }).first().click()

    // `username`/`password` must be absent, not empty strings: the command treats
    // them as "leave alone", and sending empty values would quietly delete a
    // working credential set because someone changed the host.
    const args = await invokeArgs(page, 'set_server_settings')
    expect(args).toMatchObject({ url: 'http://10.0.0.5:8081' })
    expect(args).not.toHaveProperty('username')
    expect(args).not.toHaveProperty('password')

    await assertJourneyInvariants(page)
  })

  test('J9.3 an invalid URL is refused before anything is written', async ({ page }) => {
    await startJourney(
      page,
      withFixture('populated', {
        // The real command's own rejection for a scheme-less URL.
        set_server_settings: fails('server URL must start with http:// or https://'),
      }),
    )
    await openPage(page, '/#/settings', 'read_logs')

    await page.getByLabel('Server URL').fill('localhost:8081')
    await page.getByRole('button', { name: 'Save & Test' }).first().click()

    // The page must surface the command's reason rather than reporting a generic
    // "Error", or the user cannot tell a typo from a refused write.
    await expect(page.getByText(/must start with http/i).first()).toBeVisible()

    await assertJourneyInvariants(page)
  })

  test('J9.4 the password is cleared from the form after saving', async ({ page }) => {
    await startJourney(page)
    await openPage(page, '/#/settings', 'read_logs')

    await page.getByLabel('Server username').fill('studio')
    await page.getByLabel('Server password').fill(PASSWORD)
    await page.getByRole('button', { name: 'Save & Test' }).first().click()

    // Leaving a credential sitting in an input after it has been persisted is how
    // it ends up in a screenshot.
    await expect(page.getByLabel('Server password')).toHaveValue('')

    await assertNoSecretLeaked(page, [PASSWORD])
    await assertJourneyInvariants(page)
  })

  test('J9.5 no keychain: the page warns and the opt-in is explicit', async ({ page }) => {
    // ADR-0014. The backend refuses to write a password to the file on its own,
    // so the decision has to be visible here: a warning with the fix, and a
    // checkbox whose tick is what sends `allowConfigStorage: true`.
    await startJourney(
      page,
      withFixture('populated', {
        keychain_status: {
          available: false,
          code: 'keychain.unavailable',
          message: 'The system keychain could not be used to store or read this password.',
          remediation: 'Unlock your keyring, or choose config storage for this profile.',
        },
      }),
    )
    await openPage(page, '/#/settings', 'read_logs')

    await expect(page.getByText('This machine has no usable keychain')).toBeVisible()
    await expect(page.getByText(/How to fix:/)).toBeVisible()

    await page.getByLabel('Server username').fill('studio')
    await page.getByLabel('Server password').fill(PASSWORD)
    await page.getByRole('button', { name: 'Save & Test' }).first().click()

    // Unticked: nothing told the command to store a secret in the file.
    await expect
      .poll(async () => invokeArgs(page, 'set_server_settings'))
      .toMatchObject({ allowConfigStorage: false })

    await page.getByLabel('Server password').fill(PASSWORD)
    await page.getByRole('checkbox').check()
    await page.getByRole('button', { name: 'Save & Test' }).first().click()

    // `lastInvokeArgs`, not `invokeArgs`: the latter reports the first call, so
    // the unticked save above would satisfy it forever and the opt-in path would
    // never actually be asserted.
    await expect
      .poll(async () => lastInvokeArgs(page, 'set_server_settings'))
      .toMatchObject({ allowConfigStorage: true })

    await assertNoSecretLeaked(page, [PASSWORD])
    await assertJourneyInvariants(page)
  })

  test('J9.6 pinning stores exactly the fingerprint the page displayed', async ({ page }) => {
    // R5 P4c: the pin is only meaningful if the user saw the value first. This
    // asserts the two-step flow - display, then pin - and that the command
    // receives the displayed value rather than re-reading one of its own.
    const fingerprint =
      'AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89'
    await startJourney(
      page,
      withFixture('populated', {
        server_certificate: {
          https: true,
          fingerprint,
          pinned_fingerprint: null,
          matches_pin: null,
        },
        pin_server_certificate: { success: true, profile: 'default', pinned_fingerprint: fingerprint },
      }),
    )
    await openPage(page, '/#/settings', 'read_logs')

    // The default URL is plaintext, where pinning is refused - so point the page
    // at an https endpoint first, exactly as a user would.
    await page.getByLabel('Server URL').fill('https://server.example:8443')
    await expect(page.getByText(fingerprint)).toHaveCount(0)

    await page.getByRole('button', { name: 'Show certificate' }).click()
    await expect(page.getByText(fingerprint)).toBeVisible()

    await page.getByRole('button', { name: 'Pin this certificate' }).click()
    await expect
      .poll(async () => lastInvokeArgs(page, 'pin_server_certificate'))
      .toMatchObject({ fingerprint })
    await expect(page.getByText('Pinned', { exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Clear pin' })).toBeVisible()

    await page.getByRole('button', { name: 'Clear pin' }).click()
    await expect.poll(async () => lastInvokeArgs(page, 'clear_server_pin')).not.toBeNull()

    await assertJourneyInvariants(page)
  })

  test('J9.7 a plaintext profile says pinning needs https instead of offering it', async ({ page }) => {
    // The backend refuses a pin on an http URL rather than ignoring it, so the
    // page must not present a button that can only fail.
    await startJourney(page)
    await openPage(page, '/#/settings', 'read_logs')

    await expect(page.getByText(/Pinning needs an/)).toBeVisible()
    await expect(page.getByRole('button', { name: 'Show certificate' })).toHaveCount(0)

    await assertJourneyInvariants(page)
  })
})