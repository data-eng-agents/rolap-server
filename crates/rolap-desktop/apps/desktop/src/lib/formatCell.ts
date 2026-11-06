/**
 * Cell formatting for the virtualized results grid.
 *
 * Adapted from DataVu 03 §8 (formatCell.ts) and 04 §6. Never alters the
 * underlying value; returns display text + CSS class. NULL vs empty string
 * are distinguishable (G-04). Complex types summarized (§04 §8).
 */
export type CellFormat = {
  text: string
  className: string
  title?: string
  isNull: boolean
  isEmptyString: boolean
  isComplex: boolean
}

const NULL_DISPLAY = 'null'
const EMPTY_DISPLAY = '""'

// ClickHouse serialises complex types as JSON-ish strings from the server.
// Summary cap (04 §8): no more than 60 characters.
const SUMMARY_CAP = 60

function summarizeComplex(raw: string): string {
  let s = raw.trim()
  if (s.length > SUMMARY_CAP) s = s.slice(0, SUMMARY_CAP - 1).trim() + '…'
  return s
}

export function formatCell(
  value: unknown,
  type: string | null | undefined,
): CellFormat {

  // NULL
  if (value === null || value === undefined) {
    return {
      text: NULL_DISPLAY,
      className: 'font-mono text-xs italic text-fg-tertiary',
      title: 'NULL',
      isNull: true,
      isEmptyString: false,
      isComplex: false,
    }
  }

  // Empty string vs NULL - distinguishable (G-04)
  if (typeof value === 'string' && value === '') {
    return {
      text: EMPTY_DISPLAY,
      className: 'font-mono text-xs text-fg-tertiary',
      title: 'empty string',
      isNull: false,
      isEmptyString: true,
      isComplex: false,
    }
  }

  // Whitespace-only strings render with visible quotes (04 §6)
  if (typeof value === 'string' && /^\s+$/.test(value)) {
    return {
      text: `"${value}"`,
      className: 'font-mono text-xs text-fg-tertiary',
      title: 'whitespace-only string',
      isNull: false,
      isEmptyString: false,
      isComplex: false,
    }
  }

  // Booleans: true/false, true uses fg, false uses fg-secondary (04 §6)
  if (typeof value === 'boolean') {
    return {
      text: value ? 'true' : 'false',
      className: `font-mono text-xs ${value ? 'text-foreground' : 'text-fg-secondary'}`,
      isNull: false,
      isEmptyString: false,
      isComplex: false,
    }
  }

  // Numbers: as returned, no grouping, no rounding (04 §6). tabular-nums.
  if (typeof value === 'number') {
    return {
      text: String(value),
      className: 'font-mono text-xs text-right tabular-nums text-foreground',
      isNull: false,
      isEmptyString: false,
      isComplex: false,
    }
  }

  // Strings
  if (typeof value === 'string') {
    const t = type ? type.toUpperCase() : ''
    // BLOB -> <blob N KB> (04 §6)
    if (t === 'BLOB') {
      // Each latin1 char is one byte; blob values arrive hex/base64-encoded.
      const bytes = value.length
      const kb = bytes / 1024
      const display = kb >= 1 ? `${kb.toFixed(1)} KB` : `${bytes} bytes`
      return {
        text: `<blob ${display}>`,
        className: 'font-mono text-xs text-left text-fg-tertiary',
        title: value,
        isNull: false,
        isEmptyString: false,
        isComplex: false,
      }
    }
    const isComplexType = /^(ARRAY|MAP|TUPLE|NESTED)\(/.test(t)
    if (isComplexType) {
      // Parse lazily; guard with try/catch, show raw on failure (04 §8)
      let summary: string
      try {
        summary = summarizeComplex(value)
      } catch {
        summary = value.length > SUMMARY_CAP ? value.slice(0, SUMMARY_CAP) + '…' : value
      }
      return {
        text: summary,
        className: 'font-mono text-xs text-left text-foreground',
        title: value,
        isNull: false,
        isEmptyString: false,
        isComplex: true,
      }
    }
    // Long single-line text: truncate display to 500 chars (04 §12.9)
    const display = value.length > 500 ? value.slice(0, 500) + '…' : value
    return {
      text: display,
      className: 'font-mono text-xs text-left text-foreground',
      title: value.length > 500 ? value : undefined,
      isNull: false,
      isEmptyString: false,
      isComplex: false,
    }
  }

  // BigInt / other objects - stringify
  const text = String(value)
  return {
    text,
    className: 'font-mono text-xs text-left text-foreground',
    title: text.length > 500 ? text : undefined,
    isNull: false,
    isEmptyString: false,
    isComplex: false,
  }
}
