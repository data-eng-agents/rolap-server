import { test, expect } from '@playwright/test'
import { AxeBuilder } from '@axe-core/playwright'

const pages = [
  '/',
  '/#/connections',
  '/#/explorer',
  '/#/query',
  '/#/schema',
  '/#/profile',
  '/#/settings',
  '/#/logs',
  '/#/xmla',
]

const themes = ['light', 'dark'] as const

for (const path of pages) {
  for (const theme of themes) {
    test(`axe: no critical/serious violations on ${path} (${theme})`, async ({
      page,
    }) => {
      // Theme store defaults to 'system', which follows the OS color scheme.
      await page.emulateMedia({ colorScheme: theme })
      await page.goto(path)
      // Wait for the app shell to render so axe sees the real UI.
      await page.waitForSelector('[data-testid="app-shell"]', { state: 'visible' })
      const results = await new AxeBuilder({ page }).analyze()
      const serious = results.violations.filter(
        (v) => v.impact === 'critical' || v.impact === 'serious',
      )
      expect(serious, `axe violations on ${path} (${theme}): ${JSON.stringify(serious, null, 2)}`).toEqual([])
    })
  }
}
