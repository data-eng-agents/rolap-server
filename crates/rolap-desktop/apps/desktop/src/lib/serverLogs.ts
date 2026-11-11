/**
 * Wire shapes for the server's **own** application log (`GET /logs/app`, SPEC §4)
 * and the mapping onto the shape the Logs table already renders.
 *
 * Two things live here rather than in the page, for the reasons the local log
 * learned the hard way (`stores/logs.ts`): the server speaks snake_case, so an
 * un-mapped response silently yields `undefined` pagination; and the page's
 * level vocabulary is not the server's, so the translation has to be one
 * function that a test can pin instead of a ternary in a template.
 */

/** One line of `rolap-server.log.*`, as `GET /logs/app` returns it. */
export interface ServerLogItemWire {
  ts: string | null
  level: string
  target: string | null
  message: string
  fields: Record<string, unknown> | null
  raw: string
}

export interface ServerLogPageWire {
  items: ServerLogItemWire[] | null
  total: number
  page: number
  page_size: number
  /** The file these lines came from, echoed by the server. */
  file: string
  /** True when the scan budget meant the window was not the whole file. */
  truncated: boolean
  has_next: boolean
  has_prev: boolean
}

export interface ServerLogFileWire {
  name: string
  size: number
  modified: string
}

export interface ServerLogListingWire {
  dir: string
  prefix: string
  max_bytes: number
  files: ServerLogFileWire[] | null
}

export interface ServerLogFile {
  name: string
  size: number
  modified: string
}

export interface ServerLogListing {
  dir: string
  prefix: string
  maxBytes: number
  /** Newest first, as the server orders them. */
  files: ServerLogFile[]
}

/** One remote line, in exactly the shape `read_logs` returns for a local one. */
export interface ServerLogEntry {
  id: string
  timestamp: string
  level: string
  target: string
  message: string
  extra: string
  raw: string
}

export interface ServerLogPage {
  entries: ServerLogEntry[]
  total: number
  page: number
  pageSize: number
  hasNext: boolean
  hasPrev: boolean
  file: string
  truncated: boolean
  /** Problems among the returned page only; the server does not total them. */
  errorCount: number
  warnCount: number
}

/**
 * The page's level vocabulary → the server's `level=` parameter.
 *
 * `problems` is the page's default view and is the reason the server accepts a
 * comma-separated set: "errors and warnings" must be **one** request so
 * `total`, `has_next` and page boundaries describe one filter. Two requests
 * merged in the client would double-count rows that are both, and page 2 of
 * each half is not page 2 of the whole.
 *
 * `undefined` means "send no level filter" (all levels). An unknown value is
 * passed through upper-cased rather than silently widening the view: a typo
 * then shows the server's 400 naming the bad level, instead of quietly showing
 * everything and looking like a working filter.
 */
export function serverLevelParam(level: string): string | undefined {
  const value = level.trim().toLowerCase()
  switch (value) {
    case '':
    case 'all':
      return undefined
    case 'problems':
      return 'ERROR,WARN'
    case 'error':
      return 'ERROR'
    case 'warn':
    case 'warning':
      return 'WARN'
    case 'info':
      return 'INFO'
    case 'debug':
      return 'DEBUG'
    case 'trace':
      return 'TRACE'
    default:
      return value.toUpperCase()
  }
}

function renderField(value: unknown): string {
  return typeof value === 'string' ? value : JSON.stringify(value)
}

export function mapServerEntry(
  w: ServerLogItemWire,
  file: string,
  index: number,
): ServerLogEntry {
  const extra = Object.entries(w.fields ?? {})
    .map(([key, value]) => `${key}=${renderField(value)}`)
    .join('  ')
  return {
    // The server's line has no id: it is a position in a file, and the page
    // renders one filter at a time, so file + ordinal is unique where it matters.
    id: `${file}#${index}`,
    timestamp: w.ts ?? '',
    // The local table renders lower-case levels and colours on them.
    level: (w.level ?? '').toLowerCase(),
    target: w.target ?? '',
    message: w.message ?? '',
    extra,
    raw: w.raw ?? '',
  }
}

export function mapServerPage(w: ServerLogPageWire): ServerLogPage {
  const pageSize = w.page_size ?? 200
  const page = w.page ?? 0
  const file = w.file ?? ''
  const entries = (w.items ?? []).map((item, i) =>
    // Ordinal across pages, so row 1 of page 2 does not reuse row 1's id.
    mapServerEntry(item, file, page * pageSize + i),
  )
  return {
    entries,
    total: w.total ?? 0,
    page,
    pageSize,
    hasNext: w.has_next ?? false,
    hasPrev: w.has_prev ?? false,
    file,
    truncated: w.truncated ?? false,
    errorCount: entries.filter((e) => e.level === 'error').length,
    warnCount: entries.filter((e) => e.level === 'warn' || e.level === 'warning').length,
  }
}

/**
 * The truthful page for a server that has written no log file yet.
 *
 * Asking `/logs/app` for "the newest file" on such a server is a `404`, and
 * rendering that as a failure would put a red banner on the page whose job is
 * to say "nothing has happened yet". The listing already answered "no files",
 * so that *is* the answer.
 */
export function emptyServerPage(targetPage: number, pageSize: number): ServerLogPage {
  return {
    entries: [],
    total: 0,
    page: targetPage,
    pageSize,
    hasNext: false,
    hasPrev: false,
    file: '',
    truncated: false,
    errorCount: 0,
    warnCount: 0,
  }
}

export function mapServerListing(w: ServerLogListingWire): ServerLogListing {
  return {
    dir: w.dir ?? '',
    prefix: w.prefix ?? '',
    maxBytes: w.max_bytes ?? 0,
    files: (w.files ?? []).map((f) => ({
      name: f.name ?? '',
      size: f.size ?? 0,
      modified: f.modified ?? '',
    })),
  }
}
