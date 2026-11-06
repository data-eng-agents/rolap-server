import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// T-UNIT-01: Token contrast. Parses the Tailwind 4 @theme inline oklch tokens
// from src/assets/index.css for both :root and .dark, computes WCAG contrast
// for every text-on-surface pair used in the app, and asserts:
//   - text pairs (fg, fg-secondary, fg-tertiary on background/surface/sidebar) >= 4.5:1
//   - primary-foreground on primary >= 4.5:1
//   - destructive-foreground on destructive >= 4.5:1
//   - focus ring on background >= 3:1
//
// This test is written FIRST (test-first per AGENTS.md). It must fail against
// the un-themed index.css, then pass once the design-system tokens are added.

const css = readFileSync(new URL('../assets/index.css', import.meta.url), 'utf8')

// --- oklch -> relative luminance (implemented inline, no dep) ----------------
function oklchToRgb(L: number, C: number, hDeg: number): [number, number, number] {
  const h = (hDeg * Math.PI) / 180
  // oklab -> xyz (D65)
  const l = L + 0.396337 * C * Math.cos(h) + 0.215803 * C * Math.sin(h)
  const m = L - 0.105561 * C * Math.cos(h) - 0.063889 * C * Math.sin(h)
  const s = L - 0.089484 * C * Math.cos(h) - 1.291485 * C * Math.sin(h)
  const l3 = l ** 3
  const m3 = m ** 3
  const s3 = s ** 3
  const x =
    l3 * 1.2268796735594706 + m3 * -0.6746354219668012 + s3 * 0.11873308725202233
  const y =
    l3 * -0.5575921522719603 + m3 * 1.4332369013332945 + s3 * -0.21069701845613486
  const z =
    l3 * 0.06141019796916819 + m3 * -0.14763105960013067 + s3 * 1.2031215643206198
  // xyz -> linear sRGB
  const rLin = x * 3.2404542 + y * -1.5371385 + z * -0.4985314
  const gLin = x * -0.9692660 + y * 1.8760108 + z * 0.0415560
  const bLin = x * 0.0556434 + y * -0.2040259 + z * 1.0572252
  // linear -> sRGB gamma
  const enc = (c: number) => (c <= 0.0031308 ? c * 12.92 : 1.055 * c ** (1 / 2.4) - 0.055)
  return [enc(rLin), enc(gLin), enc(bLin)].map((c) =>
    Math.max(0, Math.min(1, c)),
  ) as [number, number, number]
}

function relativeLuminance(rgb: [number, number, number]): number {
  const lin = rgb.map((c) =>
    c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4,
  )
  return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]
}

function contrastRatio(a: [number, number, number], b: [number, number, number]): number {
  const la = relativeLuminance(a)
  const lb = relativeLuminance(b)
  const light = Math.max(la, lb)
  const dark = Math.min(la, lb)
  return (light + 0.05) / (dark + 0.05)
}

function parseOklch(block: string, name: string): [number, number, number] | null {
  const m = block.match(new RegExp(`--${name}:\\s*oklch\\(([^)]+)\\)`))
  if (!m) return null
  const parts = m[1].split(/\s+/).filter(Boolean)
  const L = Number(parts[0])
  const C = Number(parts[1])
  const h = Number(parts[2].replace(/[^\d.-]/g, ''))
  return [L, C, h]
}

function themeBlock(css: string, selector: string): string {
  const re = new RegExp(`${selector}\\s*\\{([^}]*)\\}`, 's')
  const m = css.match(re)
  return m ? m[1] : ''
}

const textPairs: Array<{
  foreground: string
  background: string
  min: number
  label: string
}> = [
  { foreground: 'foreground', background: 'background', min: 4.5, label: 'fg on background' },
  { foreground: 'fg-secondary', background: 'background', min: 4.5, label: 'fg-secondary on background' },
  { foreground: 'fg-tertiary', background: 'background', min: 4.5, label: 'fg-tertiary on background' },
  { foreground: 'foreground', background: 'surface', min: 4.5, label: 'fg on surface' },
  { foreground: 'fg-secondary', background: 'surface', min: 4.5, label: 'fg-secondary on surface' },
  { foreground: 'fg-tertiary', background: 'surface', min: 4.5, label: 'fg-tertiary on surface' },
  { foreground: 'foreground', background: 'sidebar', min: 4.5, label: 'fg on sidebar' },
  { foreground: 'primary-foreground', background: 'primary', min: 4.5, label: 'primary-foreground on primary' },
  { foreground: 'destructive-foreground', background: 'destructive', min: 4.5, label: 'destructive-foreground on destructive' },
  { foreground: 'ring', background: 'background', min: 3.0, label: 'focus ring on background' },
]

function tokenRgb(block: string, name: string): [number, number, number] | null {
  const parsed = parseOklch(block, name)
  if (!parsed) return null
  return oklchToRgb(parsed[0], parsed[1], parsed[2])
}

test('T-UNIT-01: every text-on-surface token pair meets WCAG contrast in both themes', () => {
  const failures: string[] = []
  for (const selector of [':root', '.dark']) {
    const block = themeBlock(css, selector)
    if (!block) {
      failures.push(`${selector}: missing theme block`)
      continue
    }
    for (const pair of textPairs) {
      const fg = tokenRgb(block, pair.foreground)
      const bg = tokenRgb(block, pair.background)
      if (!fg || !bg) {
        failures.push(`${selector}: missing token ${pair.foreground} or ${pair.background}`)
        continue
      }
      const ratio = contrastRatio(fg, bg)
      if (ratio < pair.min - 0.01) {
        failures.push(
          `${selector}: ${pair.label} = ${ratio.toFixed(2)}:1 (need >= ${pair.min}:1)`,
        )
      }
    }
  }
  assert.equal(failures.length, 0, `contrast failures:\n${failures.join('\n')}`)
})
