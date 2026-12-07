/**
 * CSV export for a query result.
 *
 * The result's `columns` are `{ name, type }[]`, not `string[]`. Joining that
 * array directly produced `[object Object]` as the header row, which still
 * looked like a CSV and still downloaded - the failure only showed up when
 * someone opened the file. Keeping this in a pure function makes the header a
 * tested contract rather than a line inside a component.
 */
export interface CsvColumn {
  name: string
}

export function csvEscape(value: unknown): string {
  if (typeof value === 'number' && Number.isFinite(value)) {
    return `"${value}"`
  }
  const raw = String(value)
  const safe = /^[=+\-@\t\r]/.test(raw) ? `'${raw}` : raw
  return `"${safe.replace(/"/g, '""')}"`
}

export function buildCsv(columns: CsvColumn[], rows: unknown[][]): string {
  const header = columns.map((column) => csvEscape(column.name)).join(',')
  const body = rows.map((row) => row.map(csvEscape).join(','))
  return [header, ...body].join('\n')
}
