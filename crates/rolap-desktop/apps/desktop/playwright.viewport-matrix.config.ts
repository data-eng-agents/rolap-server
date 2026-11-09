import { defineConfig, devices } from '@playwright/test'

const port = 1421
// 127.0.0.1, not `localhost`: on this host `localhost` resolves to ::1 first,
// and a preview server bound to IPv4 then times out before any test runs.
const baseURL = `http://127.0.0.1:${port}`

// The five viewports from DESKTOP-UI-PLAN.md M7 task 2, each in light and dark.
const viewports = [
  { name: '1920x1080', width: 1920, height: 1080 },
  { name: '1668x835', width: 1668, height: 835 },
  { name: '1440x900', width: 1440, height: 900 },
  { name: '1100x700', width: 1100, height: 700 },
  { name: '900x560', width: 900, height: 560 },
] as const

const themes = ['light', 'dark'] as const

const projects = viewports.flatMap((vp) =>
  themes.map((theme) => ({
    name: `${vp.name}-${theme}`,
    use: {
      ...devices['Desktop Chrome'],
      viewport: { width: vp.width, height: vp.height },
      colorScheme: theme, // theme store defaults to 'system', follows color scheme
      baseURL,
      trace: 'retain-on-failure',
      channel: process.env.PLAYWRIGHT_BROWSER_CHANNEL ?? 'chrome',
    },
  }))
)

export default defineConfig({
  testDir: './e2e',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
  reporter: [['list']],
  timeout: 60_000,
  expect: { timeout: 10_000 },
  projects,
})
