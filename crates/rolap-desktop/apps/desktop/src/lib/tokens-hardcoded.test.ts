import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'

// T-UNIT-04: No hard-coded colours. Greps every component and composable file
// for raw Tailwind palette colour classes (bg-blue-100, text-green-500,
// border-red-500, ...) outside src/assets/index.css and the testing/ dir.
// Every match must be listed in the allowlist below (reviewed exceptions).
//
// Written FIRST: it must fail against the current codebase (18 hard-coded
// classes across 7 files) and pass once they are replaced with design tokens.

const srcDir = fileURLToPath(new URL('../', import.meta.url))

const paletteRe =
  /\b(bg|text|border|ring|outline|shadow|fill|stroke)-(blue|green|red|amber|yellow|gray|slate|stone|zinc|neutral|orange|indigo|purple|pink|cyan|rose|fuchsia|violet)-\d{3}\b/g

// Reviewed allowlist: file paths (relative to src/) that may contain
// hard-coded palette classes. Adding to this list requires a milestone-report
// justification (R-13).
const allowlist = new Set<string>([
  // theme-popover.vue: the six buttons are accent COLOUR SWATCHES - they ARE
  // the palette choices the user can pick, not decorative UI chrome. The
  // picker sets --primary via a CSS var (pre-existing behaviour, revisited in
  // M3 shell work).
  'components/theme-popover.vue',
])

function collectVueFiles(dir: string): string[] {
  const out: string[] = []
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name)
    try {
      if (statSync(full).isDirectory()) {
        if (entry.name === 'node_modules' || entry.name === '.vite' || entry.name === 'dist' || entry.name === 'dist-e2e') continue
        out.push(...collectVueFiles(full))
      } else if (
        entry.name.endsWith('.vue') ||
        (entry.name.endsWith('.ts') && !entry.name.endsWith('.test.ts'))
      ) {
        out.push(full)
      }
    } catch {
      // skip entries that cannot be stat'd
    }
  }
  return out
}

test('T-UNIT-04: no component hard-codes palette colours outside index.css', () => {
  const files = collectVueFiles(srcDir)
  const violations: Array<{ file: string; line: number; match: string }> = []

  for (const file of files) {
    // index.css is the token definition file - exempt.
    if (file.endsWith('/assets/index.css') || file.endsWith('\\assets\\index.css')) continue
    const rel = file.slice(srcDir.length).replace(/\\/g, '/')
    if (allowlist.has(rel)) continue
    const text = readFileSync(file, 'utf8')
    const lines = text.split('\n')
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i]
      for (const m of line.matchAll(paletteRe)) {
        violations.push({ file: rel, line: i + 1, match: m[0] })
      }
    }
  }

  const report = violations
    .map((v) => `${v.file}:${v.line}: ${v.match}`)
    .join('\n')
  assert.equal(
    violations.length,
    0,
    `Hard-coded palette colours found (replace with design tokens, or add to allowlist with justification):\n${report}`,
  )
})
