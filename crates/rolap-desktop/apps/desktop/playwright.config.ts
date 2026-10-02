import { defineConfig, devices } from '@playwright/test'

/**
 * E2E for the OlapAssist Studio frontend.
 *
 * The app is a Tauri shell, so in a browser there is no IPC bridge. The tests
 * install a fake `window.__TAURI_INTERNALS__.invoke` (see
 * `e2e/fixtures/tauri-mock.ts`) that answers the same commands the Rust side
 * does, with the same JSON shapes. That is what makes these tests able to catch
 * the class of bug we actually hit: a component throwing during render, a page
 * reading a field the command never returned, and state that should preload but
 * does not.
 *
 * Runs against the system Chrome (`channel: 'chrome'`) rather than a
 * downloaded Chromium, because the Playwright browser download is blocked on
 * this machine. Override with PLAYWRIGHT_BROWSER_CHANNEL=chromium if the
 * browsers are installed.
 */
// A dedicated port, not Tauri's 1420. The suite needs a server started with
// OLAP_E2E=1 (see vite.config.ts), and reusing a plain `npm run dev` on 1420
// would silently drop the Monaco stub and hang the Schema test. A separate port
// means the two can run side by side.
const port = 1421
const baseURL = `http://localhost:${port}`

export default defineConfig({
  testDir: './e2e',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  reporter: [['list']],
  timeout: 60_000,
  expect: { timeout: 10_000 },

  use: {
    baseURL,
    trace: 'retain-on-failure',
    channel: process.env.PLAYWRIGHT_BROWSER_CHANNEL ?? 'chrome',
  },

  projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }],

  webServer: {
    // Vite binds "localhost", which on Windows resolves to ::1 first, so the
    // server listens on [::1]:<port>. Playwright's baseURL uses localhost,
    // which matches. See docs/adr/0010 for the same trap on ClickHouse native.
    command: `npx vite --port ${port} --strictPort`,
    url: baseURL,
    reuseExistingServer: !process.env.CI,
    timeout: 180_000,
    env: { OLAP_E2E: '1' },
  },
})
