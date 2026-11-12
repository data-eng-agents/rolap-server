import { defineConfig } from '@playwright/test'

/**
 * Live remote-server suite: no web bundle, no fake IPC bridge, no browser.
 *
 * It talks to a deployed server (usually the WSL one) over the network, so it
 * needs `OLAP_E2E_LIVE_URL` and, for https, `OLAP_E2E_LIVE_CACERT`. Without a
 * URL every test skips with a message rather than failing a normal checkout —
 * `scripts/test-e2e-wsl.ps1` sets the variables and runs this config.
 *
 * `fullyParallel: false` on purpose: the assertions read one server's real log
 * files, and a second worker paging the same file makes a flaky test out of a
 * correct server.
 */
export default defineConfig({
  testDir: './e2e/live',
  fullyParallel: false,
  workers: 1,
  forbidOnly: !!process.env.CI,
  retries: 0,
  reporter: [['list']],
  timeout: 60_000,
  expect: { timeout: 10_000 },
  // No `use.baseURL`: these tests build their own requests against the live
  // host, and a browser is never launched.
})
