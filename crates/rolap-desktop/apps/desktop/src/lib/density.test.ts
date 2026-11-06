import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// T-UNIT-02: Density mirror. src/lib/density.ts must mirror the CSS density
// vars --row-h, --header-h, --explorer-row-h, --control-h for Compact /
// Standard / Comfortable. This test reads both and asserts equality.
//
// Written FIRST: it fails because src/lib/density.ts does not exist yet.

const css = readFileSync(new URL('../assets/index.css', import.meta.url), 'utf8')

function cssVar(cssBlock: string, name: string): number | null {
  const m = cssBlock.match(new RegExp(`--${name}:\\s*([\\d.]+)px`))
  return m ? Number(m[1]) : null
}

const densities = ['compact', 'standard', 'comfortable'] as const

// Compact vars live in :root; standard/comfortable live in [data-density='…'] blocks.
const cssRows: Record<string, { row: number; header: number; explorer: number; control: number }> = {
  compact: {
    row: cssVar(css, 'row-h')!,
    header: cssVar(css, 'header-h')!,
    explorer: cssVar(css, 'explorer-row-h')!,
    control: cssVar(css, 'control-h')!,
  },
}
for (const d of ['standard', 'comfortable']) {
  const block = css.match(new RegExp(`\\[data-density='${d}'\\]\\s*\\{([^}]*)\\}`, 's'))?.[1] ?? ''
  cssRows[d] = {
    row: cssVar(block, 'row-h')!,
    header: cssVar(block, 'header-h')!,
    explorer: cssVar(block, 'explorer-row-h')!,
    control: cssVar(block, 'control-h')!,
  }
}

let DENSITY: Record<string, { row: number; header: number; explorer: number; control: number }> = {}
try {
  // eslint-disable-next-line @typescript-eslint/no-var-requires
  DENSITY = (await import('./density.ts')).DENSITY
} catch {
  // density.ts does not exist yet - test fails on purpose until M1 implements it.
}

test('T-UNIT-02: density.ts mirrors CSS density vars for all three densities', async () => {
  const failures: string[] = []
  for (const d of densities) {
    const expected = cssRows[d]
    const actual = DENSITY[d]
    if (!actual) {
      failures.push(`${d}: missing from density.ts`)
      continue
    }
    for (const key of ['row', 'header', 'explorer', 'control'] as const) {
      if (actual[key] !== expected[key]) {
        failures.push(
          `${d}.${key}: density.ts = ${actual[key]}px, CSS = ${expected[key]}px`,
        )
      }
    }
  }
  assert.equal(
    failures.length,
    0,
    `density mismatches:\n${failures.join('\n')}\nCreate src/lib/density.ts mirroring index.css`,
  )
})
