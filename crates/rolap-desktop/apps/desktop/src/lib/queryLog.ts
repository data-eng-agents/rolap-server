/**
 * Wire shapes for the server's query log (`GET /logs/queries`).
 *
 * The server speaks snake_case; the UI speaks camelCase. Mapping happens here,
 * in one place, rather than in the page: reading `row.row_count` in a template
 * is how the Logs page previously rendered `undefined` columns and empty
 * pagination, because the TypeScript type was an assertion on a shape that did
 * not match the wire.
 */

export type QueryStatusName =
  | 'success'
  | 'error'
  | 'cancelled'
  | 'governor_rejected'

/** One recorded XMLA execution, as the server returns it. */
export interface QueryEntryWire {
  request_id: string
  user_id: string
  tenant_id: string | null
  cube: string
  mdx_text: string
  compiled_sql: string | null
  backend: string | null
  started_at: string
  duration_ms: number | null
  row_count: number | null
  status: QueryStatusName
  error_message: string | null
}

export interface QueryHistoryWire {
  entries: QueryEntryWire[] | null
  total: number
  page: number
  page_size: number
  has_next: boolean
  has_prev: boolean
}

export interface QueryEntry {
  requestId: string
  userId: string
  tenantId: string | null
  cube: string
  mdxText: string
  compiledSql: string | null
  backend: string | null
  startedAt: string
  durationMs: number | null
  rowCount: number | null
  status: QueryStatusName
  errorMessage: string | null
}

export interface QueryHistoryPage {
  entries: QueryEntry[]
  total: number
  page: number
  pageSize: number
  hasNext: boolean
  hasPrev: boolean
}

/** The status filter choices the API accepts (empty value = no filter). */
export const QUERY_STATUS_OPTIONS: ReadonlyArray<{
  value: '' | QueryStatusName
  label: string
}> = [
  { value: '', label: 'All' },
  { value: 'success', label: 'Success' },
  { value: 'error', label: 'Error' },
  { value: 'cancelled', label: 'Cancelled' },
  { value: 'governor_rejected', label: 'Governor rejected' },
]

/** Human label for a stored status, including one a newer server adds. */
export function queryStatusLabel(status: string): string {
  return (
    QUERY_STATUS_OPTIONS.find((option) => option.value === status)?.label ??
    status.replace(/_/g, ' ')
  )
}

export function mapQueryEntry(w: QueryEntryWire): QueryEntry {
  return {
    requestId: w.request_id ?? '',
    userId: w.user_id ?? '',
    tenantId: w.tenant_id ?? null,
    cube: w.cube ?? '',
    mdxText: w.mdx_text ?? '',
    compiledSql: w.compiled_sql ?? null,
    backend: w.backend ?? null,
    startedAt: w.started_at ?? '',
    durationMs: w.duration_ms ?? null,
    rowCount: w.row_count ?? null,
    status: w.status ?? 'success',
    errorMessage: w.error_message ?? null,
  }
}

export function mapQueryPage(w: QueryHistoryWire): QueryHistoryPage {
  return {
    // A JSON null would otherwise reach a `v-for` and throw; an empty page is
    // the truthful degradation.
    entries: (w.entries ?? []).map(mapQueryEntry),
    total: w.total ?? 0,
    page: w.page ?? 0,
    pageSize: w.page_size ?? 50,
    hasNext: w.has_next ?? false,
    hasPrev: w.has_prev ?? false,
  }
}
