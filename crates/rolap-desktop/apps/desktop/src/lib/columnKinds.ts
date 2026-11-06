/**
 * Column kind classification for ClickHouse / Doris data types.
 *
 * Mirrors DataVu 02 §6 (kindOf) but re-mapped to ClickHouse types, since
 * ROLAP's warehouse is ClickHouse/Doris, not DuckDB. Pure function, unit
 * tested (T-UNIT-03 equivalent).
 *
 * Kind glyphs (reka-ui / lucide icon names, DataVu 02 §6):
 *   numeric -> Hash, text -> Type, temporal -> Calendar/Clock,
 *   boolean -> ToggleLeft, complex -> List/Braces, binary -> Binary,
 *   other -> CircleHelp
 */
export type ColumnKind =
  | 'numeric'
  | 'text'
  | 'temporal'
  | 'boolean'
  | 'complex'
  | 'binary'
  | 'other'

export interface ColumnKindInfo {
  kind: ColumnKind
  sub?: string   // e.g. 'uuid' for UUID, 'date' vs 'datetime' for temporal
  icon: string
  width: number  // default column width (px), DataVu 04 §4
}

const KIND_ICONS: Record<ColumnKind, string> = {
  numeric: 'Hash',
  text: 'Type',
  temporal: 'Calendar',
  boolean: 'ToggleLeft',
  complex: 'List',
  binary: 'Binary',
  other: 'CircleHelp',
}

const KIND_WIDTHS: Record<ColumnKind, number> = {
  numeric: 110,
  text: 150,
  temporal: 130,
  boolean: 90,
  complex: 220,
  binary: 130,
  other: 150,
}

// ClickHouse type -> kind
// Numeric
const NUMERIC = new Set([
  'INT8','INT16','INT32','INT64','INT128','INT256',
  'UINT8','UINT16','UINT32','UINT64','UINT128','UINT256',
  'FLOAT32','FLOAT64',
  'DECIMAL','DECIMAL32','DECIMAL64','DECIMAL128','DECIMAL256',
  // aliases
  'TINYINT','SMALLINT','INTEGER','BIGINT','HUGEINT',
  'UTINYINT','USMALLINT','UINTEGER','UBIGINT','UHUGEINT',
  'REAL','DOUBLE',
])
// Text
const TEXT = new Set([
  'STRING','VARCHAR','FIXEDSTRING','UUID','LOWCARDINALITY','ENUM8','ENUM16',
])
// Temporal
const TEMPORAL = new Set([
  'DATE','DATE32','DATETIME','DATETIME64','TIMESTAMP','TIMESTAMPTZ','INTERVAL',
])
// Boolean
const BOOLEAN = new Set(['BOOLEAN'])
// Complex
const COMPLEX_PREFIX = ['ARRAY','MAP','TUPLE','NESTED']
// Binary
const BINARY = new Set(['BLOB'])

export function kindOf(clickHouseType: string): ColumnKindInfo {
  let t = clickHouseType.trim().toUpperCase()
  // strip DECIMAL(p,s) parameters but keep DECIMAL base
  t = t.replace(/\(\s*\d+\s*(,\s*\d+\s*)?\)/, '')

  let kind: ColumnKind
  let sub: string | undefined

  if (NUMERIC.has(t)) {
    kind = 'numeric'
  } else if (t.startsWith('LOWCARDINALITY(')) {
    kind = 'text'
    sub = 'lowcardinality'
  } else if (t.startsWith('ENUM')) {
    kind = 'text'
    sub = 'enum'
  } else if (TEXT.has(t)) {
    kind = 'text'
    if (t === 'UUID') sub = 'uuid'
  } else if (TEMPORAL.has(t)) {
    kind = 'temporal'
    if (t === 'DATE' || t === 'DATE32') sub = 'date'
    else if (t.startsWith('DATETIME') || t.startsWith('TIMESTAMP')) sub = 'datetime'
    else sub = 'interval'
  } else if (BOOLEAN.has(t)) {
    kind = 'boolean'
  } else if (BINARY.has(t)) {
    kind = 'binary'
  } else if (COMPLEX_PREFIX.some((p) => t.startsWith(p + '(') || t === p)) {
    kind = 'complex'
    if (t.startsWith('ARRAY')) sub = 'array'
    else if (t.startsWith('MAP')) sub = 'map'
    else if (t.startsWith('TUPLE')) sub = 'tuple'
    else if (t.startsWith('NESTED')) sub = 'nested'
  } else {
    kind = 'other'
  }

  return {
    kind,
    sub,
    icon: KIND_ICONS[kind],
    width: KIND_WIDTHS[kind],
  }
}

export function kindColor(kind: ColumnKind): string {
  // oklch token names resolved via Tailwind var(--kind-*)
  return `var(--kind-${kind})`
}
