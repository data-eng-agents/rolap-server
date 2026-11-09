import { defineConfig, devices } from '@playwright/test'

const port = 1421
// 127.0.0.1, not `localhost`: on this host `localhost` resolves to ::1 first,
// and a preview server bound to IPv4 then times out before any test runs.
const baseURL = `http://127.0.0.1:${port}`

/**
 * DPI pass for DESKTOP-UI-PLAN §M7 task 3 (100 / 125 / 150 % Windows scaling).
 *
 * `deviceScaleFactor` is the browser-visible equivalent of the Windows scaling
 * percentage: it sets `devicePixelRatio`, which is what CSS pixel rounding,
 * hairline borders, canvas (Monaco) backing stores and the grid's fixed-pixel
 * column widths all react to. It does not reproduce the OS compositor's own
 * font rasterization, so a physical Windows run stays on the manual checklist.
 */
const scales = [
  { name: 'dpi-100', deviceScaleFactor: 1 },
  { name: 'dpi-125', deviceScaleFactor: 1.25 },
  { name: 'dpi-150', deviceScaleFactor: 1.5 },
] as const

export default defineConfig({
  testDir: './e2e',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
  reporter: [['list']],
  timeout: 60_000,
  expect: { timeout: 10_000 },
  projects: scales.map((scale) => ({
    name: scale.name,
    use: {
      ...devices['Desktop Chrome'],
      viewport: { width: 1440, height: 900 },
      deviceScaleFactor: scale.deviceScaleFactor,
      baseURL,
      trace: 'retain-on-failure',
      channel: process.env.PLAYWRIGHT_BROWSER_CHANNEL ?? 'chrome',
    },
  })),
})
