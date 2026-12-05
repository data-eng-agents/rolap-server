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
 *
 * Serves a real build (`vite preview`), not the dev server - see the comment on
 * `webServer` below for why.
 */
const port = 1421
const baseURL = `http://127.0.0.1:${port}`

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
    ...(process.env.PLAYWRIGHT_EXECUTABLE_PATH
      ? { launchOptions: { executablePath: process.env.PLAYWRIGHT_EXECUTABLE_PATH } }
      : { channel: process.env.PLAYWRIGHT_BROWSER_CHANNEL ?? 'chrome' }),
  },

  projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }],

  webServer: {
    // A dedicated port, not Tauri's 1420, so an E2E run and a dev server can
    // coexist. This builds first, then serves the bundle, rather than running
    // the dev server. A dev server transforms modules on demand, so the first
    // hit on each route is slow - and several workers hitting it cold is how you
    // get a suite that passes alone and fails in a full run. Serving the built
    // output removes that contention and validates the artifact that ships.
    //
    // Built to dist-e2e, NOT dist: a test-only bundle must never be what the
    // Tauri app loads. dist-e2e/ is gitignored.
    command:
      'npm run typecheck && npx vite build --outDir dist-e2e && npx vite preview --outDir dist-e2e --port ' +
      port +
      ' --strictPort --host 127.0.0.1',
    url: baseURL,
    reuseExistingServer: !process.env.CI,
    // Generous, because the build is the slow part and happens here.
    timeout: 300_000,
    // The suite runs the REAL editor by default, matching vite.config.ts and
    // AGENTS.md: real Monaco is what ships, and the freeze that motivated the
    // stub is gone now that a built bundle is served instead of the dev server.
    //
    // This previously defaulted to 'stub', which silently contradicted that
    // intent - and asking for the real editor by setting the variable to an empty
    // string did not work either, because Windows drops an empty environment
    // variable when the process is created, so the child saw it as unset. Both
    // modes looked like they were running the real editor while running the stub.
    //
    // Stubbing is therefore opt-in with an explicit value: OLAP_E2E_MONACO=stub.
    env: { OLAP_E2E_MONACO: process.env.OLAP_E2E_MONACO ?? 'real' },
  },
})
