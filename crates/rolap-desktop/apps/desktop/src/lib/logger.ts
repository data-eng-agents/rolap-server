/**
 * Structured Logging System for OlapAssist Studio (`src/lib/logger.ts`).
 *
 * Integrates directly with the Central Workspace Event Dispatcher
 * (`src/lib/events.ts`) to capture:
 * - correlated application & workspace state transitions (`schema:*`,
 *   `connection:*`, `server:*`, `query:*`, `pivot:*`, `workspace:state-changed`),
 * - normalized, secret-scrubbed frontend & command errors (`app:error`),
 * - scoped module loggers (`createLogger('schema')`) writing into a bounded
 *   newest-first structured ring buffer,
 * - optional host sink forwarding into Tauri's `log_frontend_event` (`app.log.*`).
 *
 * Avoids calling `console.error` directly so handled failures go through the
 * centralized structured log channel without triggering spurious console errors.
 * Kept dependency-free of `@/` aliases so `node --test` executes natively.
 */

import {
  OlapEventBus,
  redactStringSecrets,
  sanitizeEventValue,
  workspaceEvents,
  type OlapEventType,
  type SystemAlertPayload,
  type WorkspaceEventEnvelope,
} from './events.ts'

export type LogLevel = 'debug' | 'info' | 'warn' | 'error'

export const LOG_LEVEL_WEIGHT: Record<LogLevel, number> = {
  debug: 10,
  info: 20,
  warn: 30,
  error: 40,
}

export interface LogErrorInfo {
  name: string
  message: string
  stack?: string
}

export interface StructuredLogRecord {
  id: string
  timestamp: string
  level: LogLevel
  module: string
  message: string
  eventId?: string
  requestId?: string | null
  fields?: Record<string, unknown>
  error?: LogErrorInfo
}

export interface LogQueryFilter {
  level?: LogLevel
  minLevel?: LogLevel
  module?: string
  requestId?: string
  search?: string
  limit?: number
}

export type LogHostSink = (record: StructuredLogRecord) => void | Promise<void>
export type LogListener = (record: StructuredLogRecord) => void

export interface StructuredLoggerOptions {
  minLevel?: LogLevel
  capacity?: number
  bus?: OlapEventBus | null
  attachBusObserver?: boolean
  hostSink?: LogHostSink | null
  hostSinkMinLevel?: LogLevel
}

export interface ScopedLogger {
  readonly module: string
  debug(message: string, fields?: Record<string, unknown>, requestId?: string | null): StructuredLogRecord | null
  info(message: string, fields?: Record<string, unknown>, requestId?: string | null): StructuredLogRecord | null
  warn(message: string, fields?: Record<string, unknown>, requestId?: string | null): StructuredLogRecord | null
  error(
    message: string,
    err?: unknown,
    fields?: Record<string, unknown>,
    requestId?: string | null,
  ): StructuredLogRecord | null
  stateChange(
    scope: string,
    description: string,
    change?: StateChangeOptions,
  ): StructuredLogRecord
  trackError(
    context: string,
    err: unknown,
    extra?: TrackErrorOptions,
  ): StructuredLogRecord
  raiseAlert(alert: SystemAlertPayload): StructuredLogRecord
  child(subModule: string, baseFields?: Record<string, unknown>): ScopedLogger
}

export interface StateChangeOptions {
  key?: string
  previous?: unknown
  next?: unknown
  fields?: Record<string, unknown>
  requestId?: string | null
}

export interface TrackErrorOptions {
  module?: string
  code?: string
  requestId?: string | null
  fields?: Record<string, unknown>
  skipBus?: boolean
  skipHostSink?: boolean
}

const DEFAULT_LOG_CAPACITY = 300

function makeLogId(): string {
  const g = globalThis as unknown as { crypto?: { randomUUID?: () => string } }
  if (typeof g?.crypto?.randomUUID === 'function') {
    return g.crypto.randomUUID()
  }
  const hex = () => Math.floor(Math.random() * 0xffffffff).toString(16).padStart(8, '0')
  return `${hex()}-${hex().slice(0, 4)}-4${hex().slice(1, 4)}-a${hex().slice(1, 4)}-${hex()}${hex().slice(0, 4)}`
}

export function normalizeError(err: unknown): LogErrorInfo {
  if (err instanceof Error) {
    return {
      name: redactStringSecrets(err.name || 'Error'),
      message: redactStringSecrets(err.message || String(err)),
      stack: err.stack ? redactStringSecrets(err.stack) : undefined,
    }
  }
  if (typeof err === 'string') {
    return {
      name: 'Error',
      message: redactStringSecrets(err),
    }
  }
  if (err && typeof err === 'object' && 'message' in err) {
    const obj = err as { name?: unknown; message?: unknown; stack?: unknown }
    return {
      name: typeof obj.name === 'string' ? redactStringSecrets(obj.name) : 'Error',
      message: redactStringSecrets(String(obj.message ?? err)),
      stack: typeof obj.stack === 'string' ? redactStringSecrets(obj.stack) : undefined,
    }
  }
  return {
    name: 'Error',
    message: redactStringSecrets(String(err)),
  }
}

/**
 * Format a structured log record into flat, redacted key=value context suitable
 * for the Tauri `log_frontend_event` bridge (`app.log.*`).
 */
export function formatLogForBridge(record: StructuredLogRecord): {
  context: string
  message: string
  stack: string | null
} {
  const parts: string[] = []
  if (record.eventId) parts.push(`event_id=${record.eventId}`)
  if (record.requestId) parts.push(`request_id=${record.requestId}`)
  if (record.fields) {
    for (const [k, v] of Object.entries(record.fields)) {
      if (v === undefined) continue
      const formatted =
        v === null
          ? 'null'
          : typeof v === 'string'
            ? redactStringSecrets(v)
            : typeof v === 'number' || typeof v === 'boolean'
              ? String(v)
              : redactStringSecrets(JSON.stringify(v))
      parts.push(`${k}=${formatted}`)
    }
  }
  const suffix = parts.length > 0 ? ` (${parts.join(' ')})` : ''
  const errMsg = record.error?.message ? `: ${record.error.message}` : ''
  return {
    context: `${record.module}:${record.level}`,
    message: `[${record.level.toUpperCase()}] ${record.message}${errMsg}${suffix}`,
    stack: record.error?.stack ?? null,
  }
}

function classifyBusEventForLog(
  ev: WorkspaceEventEnvelope,
): { level: LogLevel; module: string; message: string; fields?: Record<string, unknown> } | null {
  const [ns] = ev.type.split(':')
  const module = ev.source && ev.source !== 'workspace' ? ev.source : ns || 'workspace'

  switch (ev.type) {
    case 'app:log':
      // Never recursively re-log app:log emissions.
      return null
    case 'app:error': {
      const p = ev.payload as WorkspaceEventEnvelope<'app:error'>['payload']
      return {
        level: 'error',
        module: p.context || module,
        message: p.message,
        fields: p.code ? { code: p.code } : undefined,
      }
    }
    case 'workspace:state-changed': {
      const p = ev.payload as WorkspaceEventEnvelope<'workspace:state-changed'>['payload']
      return {
        level: 'info',
        module: p.scope || module,
        message: p.detail || `state changed${p.key ? ` (${p.key})` : ''}`,
        fields: {
          ...(p.key ? { key: p.key } : {}),
          ...(p.previous !== undefined ? { previous: p.previous } : {}),
          ...(p.next !== undefined ? { next: p.next } : {}),
        },
      }
    }
    case 'query:failed': {
      const p = ev.payload as WorkspaceEventEnvelope<'query:failed'>['payload']
      return {
        level: 'error',
        module: 'query',
        message: p.message,
        fields: p.tabId ? { tabId: p.tabId } : undefined,
      }
    }
    case 'wizard:sql-import-failed': {
      const p = ev.payload as WorkspaceEventEnvelope<'wizard:sql-import-failed'>['payload']
      return {
        level: 'error',
        module: 'wizard',
        message: p.message,
      }
    }
    case 'connection:probed': {
      const p = ev.payload as WorkspaceEventEnvelope<'connection:probed'>['payload']
      return {
        level: p.ok ? 'info' : 'warn',
        module: 'connections',
        message: p.ok ? `Connection '${p.name}' reachable` : `Connection '${p.name}' probe failed`,
        fields: {
          name: p.name,
          ok: p.ok,
          ...(p.latencyMs != null ? { latencyMs: p.latencyMs } : {}),
          ...(p.error ? { error: p.error } : {}),
        },
      }
    }
    case 'schema:validated': {
      const p = ev.payload as WorkspaceEventEnvelope<'schema:validated'>['payload']
      return {
        level: !p.ok ? 'warn' : p.degraded ? 'warn' : 'info',
        module: 'schema',
        message: `Schema validated: ${p.path}`,
        fields: { ok: p.ok, degraded: p.degraded, errorCount: p.errorCount },
      }
    }
    case 'pivot:drillthrough': {
      const p = ev.payload as WorkspaceEventEnvelope<'pivot:drillthrough'>['payload']
      return {
        level: p.error ? 'error' : 'info',
        module: 'pivot',
        message: p.error ? `Drillthrough failed on '${p.cube}': ${p.error}` : `Drillthrough on '${p.cube}' (${p.rowCount} rows)`,
        fields: { cube: p.cube, rowCount: p.rowCount },
      }
    }
    case 'query:cancelled': {
      const p = ev.payload as WorkspaceEventEnvelope<'query:cancelled'>['payload']
      return {
        level: 'warn',
        module: 'query',
        message: `Query cancelled${p.tabId ? ` (${p.tabId})` : ''}`,
      }
    }
    case 'query:started': {
      const p = ev.payload as WorkspaceEventEnvelope<'query:started'>['payload']
      return {
        level: 'debug',
        module: 'query',
        message: `Executing query${p.cube ? ` on ${p.cube}` : ''}`,
        fields: p.tabId ? { tabId: p.tabId } : undefined,
      }
    }
    case 'metadata:load-started': {
      const p = ev.payload as WorkspaceEventEnvelope<'metadata:load-started'>['payload']
      return {
        level: 'debug',
        module: 'metadata',
        message: `Loading ${p.target} from ${p.source}`,
        fields: p.schema ? { schema: p.schema } : undefined,
      }
    }
    case 'metadata:loaded': {
      const p = ev.payload as WorkspaceEventEnvelope<'metadata:loaded'>['payload']
      return {
        level: 'info',
        module: 'metadata',
        message: `Loaded ${p.itemCount} ${p.target} from ${p.source}`,
        fields: {
          source: p.source,
          target: p.target,
          itemCount: p.itemCount,
          ...(p.elapsedMs != null ? { elapsedMs: p.elapsedMs } : {}),
        },
      }
    }
    case 'metadata:load-failed': {
      const p = ev.payload as WorkspaceEventEnvelope<'metadata:load-failed'>['payload']
      return {
        level: 'error',
        module: 'metadata',
        message: `Metadata load failed (${p.source}:${p.target}): ${p.message}`,
      }
    }
    case 'system:alert': {
      const p = ev.payload as WorkspaceEventEnvelope<'system:alert'>['payload']
      const level: LogLevel =
        p.severity === 'error' || p.severity === 'critical'
          ? 'error'
          : p.severity === 'warning'
            ? 'warn'
            : 'info'
      return {
        level,
        module: p.source || 'system',
        message: `${p.title}: ${p.message}`,
        fields: {
          severity: p.severity,
          ...(p.code ? { code: p.code } : {}),
        },
      }
    }
    case 'system:alert-dismissed': {
      const p = ev.payload as WorkspaceEventEnvelope<'system:alert-dismissed'>['payload']
      return {
        level: 'debug',
        module: 'system',
        message: `Alert dismissed (${p.alertId})`,
      }
    }
    case 'ui:interaction': {
      const p = ev.payload as WorkspaceEventEnvelope<'ui:interaction'>['payload']
      return {
        level: 'info',
        module: p.component || module,
        message: `UI action: ${p.action}${p.target ? ` (${p.target})` : ''}`,
        fields: p.metadata,
      }
    }
    case 'ui:lifecycle': {
      const p = ev.payload as WorkspaceEventEnvelope<'ui:lifecycle'>['payload']
      return {
        level: p.phase === 'error' ? 'error' : 'debug',
        module: p.component || module,
        message: `Lifecycle ${p.phase}${p.detail ? `: ${p.detail}` : ''}`,
        fields: {
          ...(p.route ? { route: p.route } : {}),
          ...(p.elapsedMs != null ? { elapsedMs: p.elapsedMs } : {}),
        },
      }
    }
    default: {
      return {
        level: 'info',
        module,
        message: ev.type,
        fields: ev.payload as unknown as Record<string, unknown>,
      }
    }
  }
}

export class StructuredLogger {
  private minLevel: LogLevel
  private readonly capacity: number
  private buffer: StructuredLogRecord[] = []
  private listeners = new Set<LogListener>()
  private bus: OlapEventBus | null
  private detachBus: (() => void) | null = null
  private hostSink: LogHostSink | null
  private hostSinkMinLevel: LogLevel
  private selfEmittedEventIds = new Set<string>()

  constructor(options: StructuredLoggerOptions = {}) {
    this.minLevel = options.minLevel ?? 'info'
    this.capacity = Math.max(1, options.capacity ?? DEFAULT_LOG_CAPACITY)
    this.bus = options.bus ?? null
    this.hostSink = options.hostSink ?? null
    this.hostSinkMinLevel = options.hostSinkMinLevel ?? 'warn'

    if (this.bus && options.attachBusObserver !== false) {
      this.attachEventBus(this.bus)
    }
  }

  setLevel(level: LogLevel): void {
    this.minLevel = level
  }

  getLevel(): LogLevel {
    return this.minLevel
  }

  setHostSink(sink: LogHostSink | null, minLevel: LogLevel = 'warn'): void {
    this.hostSink = sink
    this.hostSinkMinLevel = minLevel
  }

  attachEventBus(bus: OlapEventBus | null): void {
    if (this.detachBus) {
      this.detachBus()
      this.detachBus = null
    }
    this.bus = bus
    if (!bus) return

    this.detachBus = bus.onAny((ev) => {
      if (this.selfEmittedEventIds.has(ev.eventId)) {
        this.selfEmittedEventIds.delete(ev.eventId)
        return
      }
      const mapped = classifyBusEventForLog(ev)
      if (!mapped) return
      this.recordInternal(
        {
          level: mapped.level,
          module: mapped.module,
          message: mapped.message,
          eventId: ev.eventId,
          requestId: ev.requestId,
          fields: mapped.fields,
          error:
            ev.type === 'app:error'
              ? {
                  name: 'AppError',
                  message: (ev.payload as { message?: string }).message ?? mapped.message,
                  stack: (ev.payload as { stack?: string | null }).stack ?? undefined,
                }
              : undefined,
        },
        { emitToBus: false, skipHostSink: false },
      )
    })
  }

  private rememberSelfEventId(eventId: string): void {
    this.selfEmittedEventIds.add(eventId)
    if (this.selfEmittedEventIds.size > 500) {
      const first = this.selfEmittedEventIds.values().next().value
      if (first) this.selfEmittedEventIds.delete(first)
    }
  }

  private shouldLog(level: LogLevel): boolean {
    return LOG_LEVEL_WEIGHT[level] >= LOG_LEVEL_WEIGHT[this.minLevel]
  }

  private recordInternal(
    input: {
      level: LogLevel
      module: string
      message: string
      eventId?: string
      requestId?: string | null
      fields?: Record<string, unknown>
      error?: LogErrorInfo
    },
    opts: { emitToBus?: boolean; skipHostSink?: boolean } = {},
  ): StructuredLogRecord | null {
    if (!this.shouldLog(input.level)) return null

    const cleanFields = input.fields
      ? sanitizeEventValue(input.fields)
      : undefined
    const cleanError = input.error
      ? {
          name: redactStringSecrets(input.error.name),
          message: redactStringSecrets(input.error.message),
          stack: input.error.stack ? redactStringSecrets(input.error.stack) : undefined,
        }
      : undefined

    const record: StructuredLogRecord = {
      id: makeLogId(),
      timestamp: new Date().toISOString(),
      level: input.level,
      module: redactStringSecrets(input.module.trim() || 'app'),
      message: redactStringSecrets(input.message),
      ...(input.eventId ? { eventId: input.eventId } : {}),
      ...(input.requestId !== undefined ? { requestId: input.requestId } : {}),
      ...(cleanFields && Object.keys(cleanFields).length > 0 ? { fields: cleanFields } : {}),
      ...(cleanError ? { error: cleanError } : {}),
    }

    this.buffer.unshift(record)
    if (this.buffer.length > this.capacity) {
      this.buffer.length = this.capacity
    }

    for (const listener of this.listeners) {
      try {
        listener(record)
      } catch {
        // Observers never disrupt callers.
      }
    }

    if (this.bus && opts.emitToBus !== false) {
      this.bus.emit(
        'app:log',
        {
          level: record.level,
          module: record.module,
          message: record.message,
          eventId: record.eventId,
          requestId: record.requestId ?? null,
          fields: record.fields,
        },
        {
          source: record.module,
          requestId: record.requestId ?? null,
          skipClientDispatcher: true,
        },
      )
    }

    if (
      this.hostSink &&
      !opts.skipHostSink &&
      LOG_LEVEL_WEIGHT[record.level] >= LOG_LEVEL_WEIGHT[this.hostSinkMinLevel]
    ) {
      try {
        const res = this.hostSink(record)
        if (res && typeof (res as Promise<void>).catch === 'function') {
          void (res as Promise<void>).catch(() => {})
        }
      } catch {
        // Host log sink failures never throw to UI callers.
      }
    }

    return record
  }

  log(
    level: LogLevel,
    module: string,
    message: string,
    options: {
      fields?: Record<string, unknown>
      error?: unknown
      requestId?: string | null
      eventId?: string
      skipHostSink?: boolean
    } = {},
  ): StructuredLogRecord | null {
    return this.recordInternal(
      {
        level,
        module,
        message,
        eventId: options.eventId,
        requestId: options.requestId,
        fields: options.fields,
        error: options.error !== undefined ? normalizeError(options.error) : undefined,
      },
      { emitToBus: true, skipHostSink: options.skipHostSink },
    )
  }

  debug(
    module: string,
    message: string,
    fields?: Record<string, unknown>,
    requestId?: string | null,
  ): StructuredLogRecord | null {
    return this.log('debug', module, message, { fields, requestId })
  }

  info(
    module: string,
    message: string,
    fields?: Record<string, unknown>,
    requestId?: string | null,
  ): StructuredLogRecord | null {
    return this.log('info', module, message, { fields, requestId })
  }

  warn(
    module: string,
    message: string,
    fields?: Record<string, unknown>,
    requestId?: string | null,
  ): StructuredLogRecord | null {
    return this.log('warn', module, message, { fields, requestId })
  }

  error(
    module: string,
    message: string,
    err?: unknown,
    fields?: Record<string, unknown>,
    requestId?: string | null,
  ): StructuredLogRecord | null {
    return this.log('error', module, message, { error: err, fields, requestId })
  }

  /**
   * Track an application/workspace state change both as a structured log entry
   * and as a correlated `workspace:state-changed` event on the dispatcher bus.
   */
  stateChange(
    scope: string,
    description: string,
    change: StateChangeOptions = {},
  ): StructuredLogRecord {
    let eventId: string | undefined
    if (this.bus) {
      const candidateId = makeLogId()
      this.rememberSelfEventId(candidateId)
      const env = this.bus.emit(
        'workspace:state-changed',
        {
          scope,
          key: change.key,
          previous: change.previous,
          next: change.next,
          detail: description,
        },
        {
          eventId: candidateId,
          source: scope,
          requestId: change.requestId ?? null,
        },
      )
      eventId = env.eventId
    }

    const fields: Record<string, unknown> = {
      ...(change.fields ?? {}),
      ...(change.key ? { key: change.key } : {}),
      ...(change.previous !== undefined ? { previous: change.previous } : {}),
      ...(change.next !== undefined ? { next: change.next } : {}),
    }

    const rec = this.recordInternal({
      level: 'info',
      module: scope,
      message: description,
      eventId,
      requestId: change.requestId ?? null,
      fields,
    })

    if (rec) return rec
    // If minLevel filtered out 'info', return a synthetic snapshot record for callers.
    return {
      id: makeLogId(),
      timestamp: new Date().toISOString(),
      level: 'info',
      module: scope,
      message: redactStringSecrets(description),
      eventId,
      requestId: change.requestId ?? null,
      fields: sanitizeEventValue(fields),
    }
  }

  /**
   * Capture and correlate an application error into both the structured log
   * buffer (+ host sink) and the `app:error` channel on the dispatcher bus.
   */
  trackError(
    context: string,
    err: unknown,
    extra: TrackErrorOptions = {},
  ): StructuredLogRecord {
    const info = normalizeError(err)
    const module = extra.module ?? (context.split(':')[0] || 'app')

    let eventId: string | undefined
    if (this.bus && !extra.skipBus) {
      const candidateId = makeLogId()
      this.rememberSelfEventId(candidateId)
      const env = this.bus.emit(
        'app:error',
        {
          context,
          message: info.message,
          code: extra.code,
          requestId: extra.requestId ?? null,
          stack: info.stack ?? null,
        },
        {
          eventId: candidateId,
          source: module,
          requestId: extra.requestId ?? null,
        },
      )
      eventId = env.eventId
    }

    const rec = this.recordInternal(
      {
        level: 'error',
        module,
        message: context,
        eventId,
        requestId: extra.requestId ?? null,
        fields: {
          ...(extra.fields ?? {}),
          ...(extra.code ? { code: extra.code } : {}),
        },
        error: info,
      },
      { emitToBus: true, skipHostSink: extra.skipHostSink },
    )

    if (rec) return rec
    return {
      id: makeLogId(),
      timestamp: new Date().toISOString(),
      level: 'error',
      module,
      message: redactStringSecrets(context),
      eventId,
      requestId: extra.requestId ?? null,
      error: info,
    }
  }

  /**
   * Publish a system alert to the dispatcher bus and record it at the matching
   * structured log severity without duplicating bus observer records.
   */
  raiseAlert(alert: SystemAlertPayload): StructuredLogRecord {
    const level: LogLevel =
      alert.severity === 'error' || alert.severity === 'critical'
        ? 'error'
        : alert.severity === 'warning'
          ? 'warn'
          : 'info'
    const module = alert.source || 'system'
    const alertId = alert.alertId ?? makeLogId()

    let eventId: string | undefined
    if (this.bus) {
      const candidateId = makeLogId()
      this.rememberSelfEventId(candidateId)
      const env = this.bus.emit(
        'system:alert',
        { ...alert, alertId },
        {
          eventId: candidateId,
          source: module,
          requestId: alert.requestId ?? null,
        },
      )
      eventId = env.eventId
    }

    const rec = this.recordInternal({
      level,
      module,
      message: `${alert.title}: ${alert.message}`,
      eventId,
      requestId: alert.requestId ?? null,
      fields: {
        alertId,
        severity: alert.severity,
        ...(alert.code ? { code: alert.code } : {}),
        ...(alert.remediation ? { remediation: alert.remediation } : {}),
      },
    })

    if (rec) return rec
    return {
      id: makeLogId(),
      timestamp: new Date().toISOString(),
      level,
      module,
      message: redactStringSecrets(`${alert.title}: ${alert.message}`),
      eventId,
      requestId: alert.requestId ?? null,
    }
  }

  child(module: string, baseFields: Record<string, unknown> = {}): ScopedLogger {
    const merge = (fields?: Record<string, unknown>) =>
      fields ? { ...baseFields, ...fields } : Object.keys(baseFields).length > 0 ? { ...baseFields } : undefined

    return {
      module,
      debug: (msg, fields, reqId) => this.debug(module, msg, merge(fields), reqId),
      info: (msg, fields, reqId) => this.info(module, msg, merge(fields), reqId),
      warn: (msg, fields, reqId) => this.warn(module, msg, merge(fields), reqId),
      error: (msg, err, fields, reqId) => this.error(module, msg, err, merge(fields), reqId),
      stateChange: (scope, desc, change) =>
        this.stateChange(scope || module, desc, {
          ...change,
          fields: merge(change?.fields),
        }),
      trackError: (ctx, err, extra) =>
        this.trackError(ctx, err, {
          ...extra,
          module: extra?.module ?? module,
          fields: merge(extra?.fields),
        }),
      raiseAlert: (alert) =>
        this.raiseAlert({
          ...alert,
          source: alert.source ?? module,
        }),
      child: (subModule, moreFields) =>
        this.child(`${module}.${subModule}`, { ...baseFields, ...(moreFields ?? {}) }),
    }
  }

  subscribe(listener: LogListener): () => void {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  recent(filter: LogQueryFilter = {}): StructuredLogRecord[] {
    const search = (filter.search ?? '').trim().toLowerCase()
    const mod = (filter.module ?? '').trim().toLowerCase()
    const out = this.buffer.filter((r) => {
      if (filter.level && r.level !== filter.level) return false
      if (filter.minLevel && LOG_LEVEL_WEIGHT[r.level] < LOG_LEVEL_WEIGHT[filter.minLevel]) {
        return false
      }
      if (mod && r.module.toLowerCase() !== mod) return false
      if (filter.requestId && r.requestId !== filter.requestId) return false
      if (search) {
        const hay = `${r.module} ${r.level} ${r.message} ${r.error?.message ?? ''} ${JSON.stringify(r.fields ?? {})}`.toLowerCase()
        if (!hay.includes(search)) return false
      }
      return true
    })
    return typeof filter.limit === 'number' ? out.slice(0, Math.max(0, filter.limit)) : out
  }

  clear(): void {
    this.buffer = []
  }

  stats(): { buffered: number; capacity: number; level: LogLevel; listeners: number } {
    return {
      buffered: this.buffer.length,
      capacity: this.capacity,
      level: this.minLevel,
      listeners: this.listeners.size,
    }
  }
}

export const logger = new StructuredLogger({
  minLevel: 'info',
  bus: workspaceEvents,
  attachBusObserver: true,
})

export function createLogger(
  module: string,
  baseFields: Record<string, unknown> = {},
): ScopedLogger {
  return logger.child(module, baseFields)
}

export type { OlapEventType, WorkspaceEventEnvelope }
