/**
 * Auto-width computation for grid columns.
 *
 * Adapted from DataVu 03 §8 (autoWidth.ts) and 04 §4. Header text + 56 px
 * for glyph/sort/menu; sample up to 200 rows, p95 of value widths + 24 px;
 * clamp 70-600; type floors for temporal/uuid kinds.
 *
 * Accepts a `measureText` function so it can be unit-tested without a
 * canvas (no DOM dependency).
 */
export type ColumnWidths = Record<string, number>

const MIN_WIDTH = 70
const MAX_WIDTH = 600

// Type floors (px) applied only to temporal and uuid kinds (DataVu 04 §4:
// "never below the type default for temporal/uuid kinds").
const TYPE_FLOORS: Record<string, number> = {
  DATE: 130, DATE32: 130,
  DATETIME: 200, DATETIME64: 200, TIMESTAMP: 200, TIMESTAMPTZ: 200, INTERVAL: 200,
  UUID: 290,
}

const SAMPLE_ROWS = 200

export interface WidthInput {
  column: string
  type: string | null
  header: string
  sampleValues: unknown[]
  fontPx: number
}

export function computeColumnWidths(
  inputs: WidthInput[],
  measureText: (text: string, fontPx: number) => number,
): ColumnWidths {
  const out: ColumnWidths = {}
  for (const { column, type, header, sampleValues, fontPx } of inputs) {
    // Header: header text + 56 px for kind glyph, sort arrow and menu.
    const headerWidth = measureText(header, fontPx) + 56

    // Values: p95 of up to 200 sampled values + 24 px padding.
    const sample = sampleValues.slice(0, SAMPLE_ROWS)
    const valueWidths = sample.map((v) => {
      const s = v === null || v === undefined ? 'null' : String(v)
      return measureText(s, fontPx)
    })
    valueWidths.sort((a, b) => a - b)
    const p95Index = Math.ceil(valueWidths.length * 0.95) - 1
    const p95 = valueWidths.length > 0 ? valueWidths[Math.max(0, p95Index)] : 0
    const valueWidth = p95 + 24

    let width = Math.max(headerWidth, valueWidth)

    // Type floor (never below it for temporal/uuid kinds).
    const t = (type ?? '').toUpperCase().replace(/\(\s*\d+.*\)/, '')
    const floor = TYPE_FLOORS[t] ?? MIN_WIDTH
    width = Math.max(width, floor)

    // Clamp.
    width = Math.min(Math.max(width, MIN_WIDTH), MAX_WIDTH)

    out[column] = width
  }
  return out
}
