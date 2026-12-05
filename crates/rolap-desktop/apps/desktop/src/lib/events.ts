/**
 * Central Event Dispatcher for the OlapAssist Studio workspace (`src/lib/events.ts`).
 *
 * Implements the cross-component communication bus planned in
 * `CENTRAL-EVENT-DISPATCHER-PLAN.md` (ADR-0022), giving stores, Vue components,
 * and background services a strongly typed pub/sub channel with:
 * - typed OLAP workspace events (`schema:*`, `connection:*`, `server:*`,
 *   `query:*`, `pivot:*`, `wizard:*`, `explorer:*`, `xmla:*`,
 *   `workspace:state-changed`, `app:error`, `app:log`),
 * - exact topic (`on`, `once`), namespace (`schema:*`), wildcard (`*`), and
 *   async promise (`waitFor`) subscriptions,
 * - canonical `eventId` + optional `requestId` correlation and ISO-8601
 *   timestamps,
 * - automatic recursive secret redaction before buffering or bridging,
 * - automatic forwarding into `ClientEventDispatcher` (`eventDispatcher.ts`)
 *   so domain & state transitions surface in the Logs / System events UI.
 *
 * Kept dependency-free of `@/` aliases so `node --test` executes natively.
 */

import {
  ClientEventDispatcher,
  clientEventDispatcher,
  dispatchClientEvent,
  filterClientEvents,
  redactSecrets,
  type ClientEventCategory,
  type ClientEventInput,
  type ClientEventRecord,
  type ClientEventStatus,
} from './eventDispatcher.ts'

import type {
  EmitEventOptions,
  EventBusStats,
  EventHistoryFilter,
  OlapEventType,
  OlapWorkspaceEventMap,
  TypedEventHandler,
  WildcardEventHandler,
  WorkspaceEventEnvelope,
} from './events.types.ts'

export {
  ClientEventDispatcher,
  clientEventDispatcher,
  dispatchClientEvent,
  filterClientEvents,
  redactSecrets,
  type ClientEventCategory,
  type ClientEventInput,
  type ClientEventRecord,
  type ClientEventStatus,
}

export * from './events.types.ts'

const DEFAULT_BUS_CAPACITY = 250

const SENSITIVE_FIELD_KEYS = new Set([
  'password',
  'passwd',
  'pwd',
  'secret',
  'token',
  'api_key',
  'apikey',
  'access_key',
  'secret_key',
  'authorization',
  'auth',
  'credentials',
])

function createUuid(): string {
  const g = globalThis as unknown as { crypto?: { randomUUID?: () => string } }
  if (typeof g?.crypto?.randomUUID === 'function') {
    return g.crypto.randomUUID()
  }
  const hex = () => Math.floor(Math.random() * 0xffffffff).toString(16).padStart(8, '0')
  return `${hex()}-${hex().slice(0, 4)}-4${hex().slice(1, 4)}-a${hex().slice(1, 4)}-${hex()}${hex().slice(0, 4)}`
}

/**
 * Strip embedded user:password@ credentials from URIs and scrub labeled secret
 * strings so sensitive values never enter diagnostics, logs, or UI subscribers.
 */
export function redactStringSecrets(raw: string): string {
  if (!raw) return ''
  const withoutUriPass = raw.replace(/(:\/\/[^/\s:@"]+):[^/\s@"]+@/g, '$1@')
  return redactSecrets(withoutUriPass)
}

/**
 * Recursively sanitize an arbitrary payload value without mutating the caller's object.
 */
export function sanitizeEventValue<T>(value: T, depth = 0): T {
  if (depth > 8 || value === null || value === undefined) return value
  if (typeof value === 'string') {
    return redactStringSecrets(value) as unknown as T
  }
  if (typeof value === 'number' || typeof value === 'boolean') {
    return value
  }
  if (Array.isArray(value)) {
    return value.map((item) => sanitizeEventValue(item, depth + 1)) as unknown as T
  }
  if (typeof value === 'object') {
    const out: Record<string, unknown> = {}
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
      if (SENSITIVE_FIELD_KEYS.has(k.toLowerCase())) {
        // Mask without leaving a secret value; keep non-empty sentinel redacted.
        out[k] = v ? '***' : ''
      } else {
        out[k] = sanitizeEventValue(v, depth + 1)
      }
    }
    return out as T
  }
  return String(value) as unknown as T
}

function deriveClientEventMeta<K extends OlapEventType>(
  type: K,
  payload: OlapWorkspaceEventMap[K],
): {
  eventType: string
  category: ClientEventCategory
  status: ClientEventStatus
  target: string
  detail: string | null
  forward: boolean
} {
  const [ns] = type.split(':')
  const category: ClientEventCategory =
    ns === 'query' || ns === 'explorer' || ns === 'xmla'
      ? 'query'
      : ns === 'pivot'
        ? 'pivot'
        : ns === 'wizard' || ns === 'schema' || ns === 'metadata'
          ? 'wizard'
          : ns === 'connection' || ns === 'server'
            ? 'connection'
            : type === 'app:error' || type === 'system:alert'
              ? 'ipc'
              : 'ui'

  switch (type) {
    case 'schema:selected': {
      const p = payload as OlapWorkspaceEventMap['schema:selected']
      return {
        eventType: 'schema_selected',
        category,
        status: 'ok',
        target: p.name || p.path,
        detail: p.path,
        forward: false,
      }
    }
    case 'schema:saved': {
      const p = payload as OlapWorkspaceEventMap['schema:saved']
      return {
        eventType: 'schema_saved',
        category,
        status: 'ok',
        target: p.path,
        detail: p.noop ? 'unchanged' : p.archivePath ? `archived=${p.archivePath}` : 'saved',
        forward: !p.noop,
      }
    }
    case 'schema:validated': {
      const p = payload as OlapWorkspaceEventMap['schema:validated']
      return {
        eventType: p.ok ? 'schema_validated' : 'schema_validation_failed',
        category,
        status: p.ok ? (p.degraded ? 'warn' : 'ok') : 'error',
        target: p.path,
        detail: `ok=${p.ok} degraded=${p.degraded} errors=${p.errorCount}`,
        forward: !p.ok || p.degraded,
      }
    }
    case 'schema:deployed': {
      const p = payload as OlapWorkspaceEventMap['schema:deployed']
      return {
        eventType: 'schema_reloaded',
        category,
        status: 'ok',
        target: p.path,
        detail: p.cubesCount != null ? `cubes=${p.cubesCount}` : null,
        forward: true,
      }
    }
    case 'schema:restored': {
      const p = payload as OlapWorkspaceEventMap['schema:restored']
      return {
        eventType: 'schema_restored',
        category,
        status: 'ok',
        target: p.path,
        detail: `archive=${p.archivePath}`,
        forward: true,
      }
    }
    case 'wizard:sql-imported': {
      const p = payload as OlapWorkspaceEventMap['wizard:sql-imported']
      return {
        eventType: 'sql_view_imported',
        category,
        status: 'ok',
        target: p.cubeName,
        detail: `fact=${p.factTable} measures=${p.measureCount} dims=${p.dimensionCount}`,
        forward: true,
      }
    }
    case 'wizard:sql-import-failed': {
      const p = payload as OlapWorkspaceEventMap['wizard:sql-import-failed']
      return {
        eventType: 'sql_view_imported',
        category,
        status: 'error',
        target: 'sql_import',
        detail: p.message,
        forward: true,
      }
    }
    case 'connection:activated': {
      const p = payload as OlapWorkspaceEventMap['connection:activated']
      return {
        eventType: 'connection_activated',
        category,
        status: 'ok',
        target: p.name,
        detail: p.previous ? `previous=${p.previous}` : null,
        forward: true,
      }
    }
    case 'connection:saved': {
      const p = payload as OlapWorkspaceEventMap['connection:saved']
      return {
        eventType: 'connection_saved',
        category,
        status: 'ok',
        target: p.name,
        detail: `${p.created ? 'created' : 'updated'}${p.type ? ` (${p.type})` : ''}`,
        forward: true,
      }
    }
    case 'connection:removed': {
      const p = payload as OlapWorkspaceEventMap['connection:removed']
      return {
        eventType: 'connection_removed',
        category,
        status: 'ok',
        target: p.name,
        detail: null,
        forward: true,
      }
    }
    case 'connection:probed': {
      const p = payload as OlapWorkspaceEventMap['connection:probed']
      return {
        eventType: 'connection_probed',
        category,
        status: p.ok ? 'ok' : 'error',
        target: p.name,
        detail: p.ok
          ? p.latencyMs != null
            ? `${p.latencyMs}ms`
            : 'reachable'
          : (p.error ?? 'probe failed'),
        forward: true,
      }
    }
    case 'connection:snippet-copied': {
      const p = payload as OlapWorkspaceEventMap['connection:snippet-copied']
      return {
        eventType: 'connection_snippet_copied',
        category,
        status: 'ok',
        target: p.target,
        detail: `kind=${p.kind}`,
        forward: true,
      }
    }
    case 'server:state-changed': {
      const p = payload as OlapWorkspaceEventMap['server:state-changed']
      return {
        eventType: 'server_state_changed',
        category,
        status: p.connected ? 'ok' : 'warn',
        target: p.url || p.backend || 'server',
        detail: `connected=${p.connected}${p.version ? ` v=${p.version}` : ''}${p.activeDb ? ` db=${p.activeDb}` : ''}`,
        forward: true,
      }
    }
    case 'query:tab-activated': {
      const p = payload as OlapWorkspaceEventMap['query:tab-activated']
      return {
        eventType: 'query_tab_activated',
        category,
        status: 'ok',
        target: p.title,
        detail: `tab=${p.tabId}`,
        forward: false,
      }
    }
    case 'query:executed': {
      const p = payload as OlapWorkspaceEventMap['query:executed']
      return {
        eventType: 'query_executed',
        category,
        status: 'ok',
        target: p.cube || p.tabId || 'mdx',
        detail: `rows=${p.rowCount} elapsed_ms=${p.elapsedMs}`,
        forward: false,
      }
    }
    case 'query:cancelled': {
      const p = payload as OlapWorkspaceEventMap['query:cancelled']
      return {
        eventType: 'query_cancelled',
        category,
        status: 'warn',
        target: p.tabId || 'query',
        detail: null,
        forward: true,
      }
    }
    case 'query:failed': {
      const p = payload as OlapWorkspaceEventMap['query:failed']
      return {
        eventType: 'query_failed',
        category,
        status: 'error',
        target: p.tabId || 'query',
        detail: p.message,
        forward: true,
      }
    }
    case 'pivot:drillthrough': {
      const p = payload as OlapWorkspaceEventMap['pivot:drillthrough']
      return {
        eventType: 'drillthrough_executed',
        category,
        status: p.error ? 'error' : 'ok',
        target: p.cube,
        detail: p.error ? p.error : `rows=${p.rowCount} coords=${p.coordinates.join(', ')}`,
        forward: true,
      }
    }
    case 'pivot:exported': {
      const p = payload as OlapWorkspaceEventMap['pivot:exported']
      return {
        eventType: 'pivot_report_exported',
        category,
        status: 'ok',
        target: p.cube,
        detail: `format=${p.format}${p.rowCount != null ? ` rows=${p.rowCount}` : ''}`,
        forward: true,
      }
    }
    case 'pivot:shared': {
      const p = payload as OlapWorkspaceEventMap['pivot:shared']
      return {
        eventType: 'pivot_report_shared',
        category,
        status: 'ok',
        target: p.cube,
        detail: `report_id=${p.reportId}`,
        forward: true,
      }
    }
    case 'explorer:insert-snippet': {
      const p = payload as OlapWorkspaceEventMap['explorer:insert-snippet']
      return {
        eventType: 'explorer_insert_snippet',
        category,
        status: 'ok',
        target: p.cube || 'explorer',
        detail: p.kind ? `kind=${p.kind}` : null,
        forward: false,
      }
    }
    case 'xmla:discovered': {
      const p = payload as OlapWorkspaceEventMap['xmla:discovered']
      return {
        eventType: 'xmla_discovered',
        category,
        status: 'ok',
        target: p.requestType,
        detail: p.rowCount != null ? `rows=${p.rowCount}` : null,
        forward: false,
      }
    }
    case 'workspace:state-changed': {
      const p = payload as OlapWorkspaceEventMap['workspace:state-changed']
      return {
        eventType: 'workspace_state_changed',
        category,
        status: 'ok',
        target: p.scope,
        detail: p.detail ?? (p.key ? `${p.key}` : null),
        forward: true,
      }
    }
    case 'app:error': {
      const p = payload as OlapWorkspaceEventMap['app:error']
      return {
        eventType: 'frontend_error',
        category: 'ui',
        status: 'error',
        target: p.context,
        detail: p.message,
        forward: true,
      }
    }
    case 'query:started': {
      const p = payload as OlapWorkspaceEventMap['query:started']
      return {
        eventType: 'query_started',
        category,
        status: 'ok',
        target: p.cube || p.tabId || 'mdx',
        detail: null,
        forward: false,
      }
    }
    case 'metadata:load-started': {
      const p = payload as OlapWorkspaceEventMap['metadata:load-started']
      return {
        eventType: 'metadata_load_started',
        category,
        status: 'ok',
        target: `${p.source}:${p.target}`,
        detail: p.schema ?? null,
        forward: false,
      }
    }
    case 'metadata:loaded': {
      const p = payload as OlapWorkspaceEventMap['metadata:loaded']
      return {
        eventType: 'metadata_loaded',
        category,
        status: 'ok',
        target: `${p.source}:${p.target}`,
        detail: `items=${p.itemCount}${p.elapsedMs != null ? ` elapsed_ms=${p.elapsedMs}` : ''}`,
        forward: false,
      }
    }
    case 'metadata:load-failed': {
      const p = payload as OlapWorkspaceEventMap['metadata:load-failed']
      return {
        eventType: 'metadata_load_failed',
        category,
        status: 'error',
        target: `${p.source}:${p.target}`,
        detail: p.message,
        forward: true,
      }
    }
    case 'system:alert': {
      const p = payload as OlapWorkspaceEventMap['system:alert']
      const status: ClientEventStatus =
        p.severity === 'error' || p.severity === 'critical'
          ? 'error'
          : p.severity === 'warning'
            ? 'warn'
            : 'ok'
      return {
        eventType: 'system_alert',
        category,
        status,
        target: p.title,
        detail: p.message,
        forward: status !== 'ok',
      }
    }
    case 'system:alert-dismissed': {
      const p = payload as OlapWorkspaceEventMap['system:alert-dismissed']
      return {
        eventType: 'system_alert_dismissed',
        category,
        status: 'ok',
        target: p.alertId,
        detail: p.reason ?? null,
        forward: false,
      }
    }
    case 'ui:interaction': {
      const p = payload as OlapWorkspaceEventMap['ui:interaction']
      return {
        eventType: 'ui_interaction',
        category: 'ui',
        status: 'ok',
        target: `${p.component}:${p.action}`,
        detail: p.target ?? null,
        forward: false,
      }
    }
    case 'ui:lifecycle': {
      const p = payload as OlapWorkspaceEventMap['ui:lifecycle']
      return {
        eventType: 'ui_lifecycle',
        category: 'ui',
        status: p.phase === 'error' ? 'error' : 'ok',
        target: p.component,
        detail: `${p.phase}${p.detail ? ` · ${p.detail}` : ''}`,
        forward: p.phase === 'error',
      }
    }
    case 'app:log': {
      const p = payload as OlapWorkspaceEventMap['app:log']
      return {
        eventType: `log_${p.level}`,
        category: 'ui',
        status: p.level === 'error' ? 'error' : p.level === 'warn' ? 'warn' : 'ok',
        target: p.module,
        detail: p.message,
        forward: false,
      }
    }
  }
}

interface PatternSubscription {
  pattern: string
  handler: WildcardEventHandler
}

export class OlapEventBus {
  private readonly capacity: number
  private ring: WorkspaceEventEnvelope[] = []
  private topicHandlers = new Map<OlapEventType, Set<WildcardEventHandler>>()
  private patternHandlers = new Set<PatternSubscription>()
  private clientDispatcher: ClientEventDispatcher | null

  constructor(
    clientDispatcher: ClientEventDispatcher | null = null,
    capacity = DEFAULT_BUS_CAPACITY,
  ) {
    this.clientDispatcher = clientDispatcher
    this.capacity = Math.max(1, capacity)
  }

  setClientDispatcher(dispatcher: ClientEventDispatcher | null): void {
    this.clientDispatcher = dispatcher
  }

  emit<K extends OlapEventType>(
    type: K,
    payload: OlapWorkspaceEventMap[K],
    options: EmitEventOptions = {},
  ): WorkspaceEventEnvelope<K> {
    const cleanPayload = sanitizeEventValue(payload)
    const reqFromPayload =
      typeof (cleanPayload as { requestId?: unknown })?.requestId === 'string'
        ? ((cleanPayload as { requestId?: string }).requestId ?? null)
        : null

    const envelope: WorkspaceEventEnvelope<K> = {
      eventId: options.eventId ?? createUuid(),
      timestamp: new Date().toISOString(),
      type,
      payload: cleanPayload,
      source: redactStringSecrets((options.source ?? 'workspace').trim() || 'workspace'),
      requestId: options.requestId ?? reqFromPayload,
    }

    this.ring.unshift(envelope)
    if (this.ring.length > this.capacity) {
      this.ring.length = this.capacity
    }

    const exact = this.topicHandlers.get(type)
    if (exact) {
      for (const handler of Array.from(exact)) {
        try {
          handler(envelope)
        } catch {
          // Subscriber failures must never break the emitting component.
        }
      }
    }

    const [namespace] = type.split(':')
    for (const sub of Array.from(this.patternHandlers)) {
      if (sub.pattern === '*' || sub.pattern === type || sub.pattern === `${namespace}:*`) {
        try {
          sub.handler(envelope)
        } catch {
          // Subscriber failures must never break the emitting component.
        }
      }
    }

    if (this.clientDispatcher && !options.skipClientDispatcher) {
      const mapped = deriveClientEventMeta(type, cleanPayload)
      if (mapped.forward) {
        this.clientDispatcher.dispatch({
          eventType: mapped.eventType,
          category: mapped.category,
          status: mapped.status,
          actor: envelope.source,
          target: mapped.target,
          requestId: envelope.requestId,
          detail: mapped.detail,
        })
      }
    }

    return envelope
  }

  on<K extends OlapEventType>(type: K, handler: TypedEventHandler<K>): () => void {
    let set = this.topicHandlers.get(type)
    if (!set) {
      set = new Set()
      this.topicHandlers.set(type, set)
    }
    const wrapped = handler as WildcardEventHandler
    set.add(wrapped)
    return () => {
      set?.delete(wrapped)
      if (set && set.size === 0) {
        this.topicHandlers.delete(type)
      }
    }
  }

  once<K extends OlapEventType>(type: K, handler: TypedEventHandler<K>): () => void {
    const off = this.on(type, (event) => {
      off()
      handler(event)
    })
    return off
  }

  onPattern(pattern: string, handler: WildcardEventHandler): () => void {
    const sub: PatternSubscription = { pattern: pattern.trim() || '*', handler }
    this.patternHandlers.add(sub)
    return () => {
      this.patternHandlers.delete(sub)
    }
  }

  onAny(handler: WildcardEventHandler): () => void {
    return this.onPattern('*', handler)
  }

  waitFor<K extends OlapEventType>(
    type: K,
    options: { timeoutMs?: number; predicate?: (event: WorkspaceEventEnvelope<K>) => boolean } = {},
  ): Promise<WorkspaceEventEnvelope<K>> {
    const timeoutMs = options.timeoutMs ?? 5000
    return new Promise((resolve, reject) => {
      let timer: ReturnType<typeof setTimeout> | null = null
      const off = this.on(type, (ev) => {
        if (options.predicate && !options.predicate(ev)) return
        if (timer) clearTimeout(timer)
        off()
        resolve(ev)
      })
      if (timeoutMs > 0) {
        timer = setTimeout(() => {
          off()
          reject(new Error(`Timed out waiting for workspace event '${type}' after ${timeoutMs}ms`))
        }, timeoutMs)
      }
    })
  }

  history<K extends OlapEventType = OlapEventType>(
    filter: EventHistoryFilter<K> = {},
  ): WorkspaceEventEnvelope<K>[] {
    const search = (filter.search ?? '').trim().toLowerCase()
    const ns = (filter.namespace ?? '').trim().toLowerCase()
    const out = this.ring.filter((ev) => {
      if (filter.type && ev.type !== filter.type) return false
      if (ns && !ev.type.toLowerCase().startsWith(`${ns}:`)) return false
      if (filter.requestId && ev.requestId !== filter.requestId) return false
      if (search) {
        const hay = `${ev.type} ${ev.source} ${ev.requestId ?? ''} ${JSON.stringify(ev.payload)}`.toLowerCase()
        if (!hay.includes(search)) return false
      }
      return true
    }) as WorkspaceEventEnvelope<K>[]
    return typeof filter.limit === 'number' ? out.slice(0, Math.max(0, filter.limit)) : out
  }

  clearHistory(): void {
    this.ring = []
  }

  stats(): EventBusStats {
    let exactCount = 0
    for (const set of this.topicHandlers.values()) {
      exactCount += set.size
    }
    return {
      buffered: this.ring.length,
      capacity: this.capacity,
      listeners: exactCount + this.patternHandlers.size,
    }
  }
}

export const workspaceEvents = new OlapEventBus(clientEventDispatcher)

export function emitWorkspaceEvent<K extends OlapEventType>(
  type: K,
  payload: OlapWorkspaceEventMap[K],
  options?: EmitEventOptions,
): WorkspaceEventEnvelope<K> {
  return workspaceEvents.emit(type, payload, options)
}

export function onWorkspaceEvent<K extends OlapEventType>(
  type: K,
  handler: TypedEventHandler<K>,
): () => void {
  return workspaceEvents.on(type, handler)
}

export function onceWorkspaceEvent<K extends OlapEventType>(
  type: K,
  handler: TypedEventHandler<K>,
): () => void {
  return workspaceEvents.once(type, handler)
}

export function onWorkspacePattern(
  pattern: string,
  handler: WildcardEventHandler,
): () => void {
  return workspaceEvents.onPattern(pattern, handler)
}

export function waitForWorkspaceEvent<K extends OlapEventType>(
  type: K,
  options?: { timeoutMs?: number; predicate?: (event: WorkspaceEventEnvelope<K>) => boolean },
): Promise<WorkspaceEventEnvelope<K>> {
  return workspaceEvents.waitFor(type, options)
}
