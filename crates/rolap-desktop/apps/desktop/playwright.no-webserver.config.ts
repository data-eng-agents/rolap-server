import { defineConfig, devices } from '@playwright/test'

const port = 1421
// 127.0.0.1, not `localhost`: on this host `localhost` resolves to ::1 first,
// and a preview server bound to IPv4 then times out before any test runs.
const baseURL = `http://127.0.0.1:${port}`

export default defineConfig({
  testDir: './e2e',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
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
})
