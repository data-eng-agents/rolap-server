import { expect, test } from '@playwright/test'

import { assertJourneyInvariants, openPage, startJourney } from '../harness/journey'

/**
 * J-controls — two presentation defects that a passing typecheck cannot see.
 *
 * Both were caused by the same class of mistake: a value the component asked
 * for never arrived at runtime, so it silently fell back to a default.
 */

test('an outline button renders the outline variant, not the default one', async ({ page }) => {
  await startJourney(page, 'populated')
  await openPage(page, '/#/schema', undefined, { settleOptional: true })

  // `Schema.vue` renders `<Button variant="outline" size="sm">Validate</Button>`.
  // Before the prop-declaration fix, `variant` and `size` were never registered
  // as props: they landed in `$attrs` as bare attributes and every button got
  // `bg-primary` + `h-10`. The assertion is on the resolved class list because
  // that is what the stylesheet acts on.
  const validate = page.getByRole('button', { name: 'Validate' })
  await expect(validate).toBeVisible()

  await expect(validate).toHaveClass(/border-input/)
  await expect(validate).toHaveClass(/\bh-9\b/)
  await expect(validate).not.toHaveClass(/bg-primary/)

  await assertJourneyInvariants(page)
})

test('the Ready pill is a dark chip with readable text in dark theme', async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem(
      'olapassist_theme',
      JSON.stringify({ mode: 'dark', accentColor: 'stone', radius: '0.5', contentLayout: 'full', density: 'compact' }),
    )
  })
  await startJourney(page, 'populated')
  await openPage(page, '/#/query', undefined, { settleOptional: true })

  // Scoped to `<main>`: the breadcrumb trail also ends in a "Ready" crumb, and
  // the point of this test is the pill, not the trail.
  const pill = page.getByRole('main').getByText('Ready', { exact: true })
  await expect(pill).toBeVisible()

  // Measured, not inferred: the report was "the pill is white in dark theme",
  // and a class-name assertion would have passed while the *computed* colour
  // stayed light. Chrome serializes these tokens as `oklch(...)`, so the
  // luminance is derived from oklch rather than from an rgb() match.
  const measured = await pill.evaluate((el) => {
    const toLuminance = (value: string) => {
      const m = value.match(/oklch\(([^)]+)\)/)
      if (!m) return NaN
      const [L, C, hDeg] = m[1].split(/\s+/).map(Number)
      const h = (hDeg * Math.PI) / 180
      const l = L + 0.396337 * C * Math.cos(h) + 0.215803 * C * Math.sin(h)
      const mm = L - 0.105561 * C * Math.cos(h) - 0.063889 * C * Math.sin(h)
      const s = L - 0.089484 * C * Math.cos(h) - 1.291485 * C * Math.sin(h)
      const l3 = l ** 3
      const m3 = mm ** 3
      const s3 = s ** 3
      const x = l3 * 1.2268796735594706 + m3 * -0.6746354219668012 + s3 * 0.11873308725202233
      const y = l3 * -0.5575921522719603 + m3 * 1.4332369013332945 + s3 * -0.21069701845613486
      const z = l3 * 0.06141019796916819 + m3 * -0.14763105960013067 + s3 * 1.2031215643206198
      const lin = [
        x * 3.2404542 + y * -1.5371385 + z * -0.4985314,
        x * -0.969266 + y * 1.8760108 + z * 0.041556,
        x * 0.0556434 + y * -0.2040259 + z * 1.0572252,
      ].map((c) => Math.max(0, Math.min(1, c)))
      return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]
    }
    const style = getComputedStyle(el)
    const bg = toLuminance(style.backgroundColor)
    const fg = toLuminance(style.color)
    return {
      bg,
      contrast: (Math.max(bg, fg) + 0.05) / (Math.min(bg, fg) + 0.05),
    }
  })

  // A dark chip: the previous near-white pill measured ~0.9.
  expect(measured.bg, 'the Ready pill background must be dark in dark theme').toBeLessThan(0.2)
  expect(measured.contrast, 'pill text must stay readable').toBeGreaterThanOrEqual(4.5)

  await assertJourneyInvariants(page)
})
