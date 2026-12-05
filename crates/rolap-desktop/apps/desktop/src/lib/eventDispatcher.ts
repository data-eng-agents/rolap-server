/**
 * Pure, framework-agnostic Central Event Dispatcher for OlapAssist Studio (ADR-0022).
 *
 * Unites client-side domain events (cube wizard imports, pivot exports/shares,
 * query executions, and IPC errors) into a single correlated stream with:
 * - canonical `eventId` and optional `requestId` correlation,
 * - automatic in-place secret scrubbing before buffering or forwarding,
 * - bounded newest-first ring buffer + pub/sub listener notifications,
 * - non-blocking optional bridge sink into `log_frontend_event` (`app.log.*`).
 *
 * Kept free of `@/` imports so `node --test` runs directly without Vite aliases.
 */

export type ClientEventStatus = 'ok' | 'warn' | 'error'

export type ClientEventCategory =
  | 'ipc'
  | 'query'
  | 'pivot'
  | 'wizard'
  | 'connection'
  | 'ui'

export interface ClientEventInput {
  eventType: string
  status?: ClientEventStatus
  category?: ClientEventCategory
  actor?: string
  target?: string
  requestId?: string | null
  detail?: string | null
}

export interface ClientEventRecord {
  eventId: string
  createdAt: string
  eventType: string
  status: ClientEventStatus
  category: ClientEventCategory
  actor: string
  target: string
  requestId: string | null
  detail: string | null
}

export type ClientEventListener = (event: ClientEventRecord) => void
export type ClientEventBridgeSink = (event: ClientEventRecord) => void | Promise<void>

const MAX_BUFFER_LEN = 250

const SECRET_KEYS = [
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
]

function makeUuid(): string {
  const g = globalThis as unknown as { crypto?: { randomUUID?: () => string } }
  if (typeof g?.crypto?.randomUUID === 'function') {
    return g.crypto.randomUUID()
  }
  const hex = () => Math.floor(Math.random() * 0xffffffff).toString(16).padStart(8, '0')
  return `${hex()}-${hex().slice(0, 4)}-4${hex().slice(1, 4)}-a${hex().slice(1, 4)}-${hex()}${hex().slice(0, 4)}`
}

/**
 * Scrub labeled `key=value` / `key: value` secret fragments while preserving
 * surrounding diagnostic context.
 */
export function redactSecrets(input: string): string {
  if (!input) return ''
  const pattern = new RegExp(
    `\\b(${SECRET_KEYS.join('|')})(\\s*[:=]\\s*)("[^"]*"|'[^']*'|[^\\s,;})&]+)`,
    'gi',
  )
  return input.replace(pattern, (_match, key: string, sep: string) => `${key}${sep}***`)
}

export class ClientEventDispatcher {
  private buffer: ClientEventRecord[] = []
  private readonly capacity: number
  private listeners = new Set<ClientEventListener>()
  private bridgeSink: ClientEventBridgeSink | null = null

  constructor(capacity = MAX_BUFFER_LEN) {
    this.capacity = Math.max(1, capacity)
  }

  setBridgeSink(sink: ClientEventBridgeSink | null): void {
    this.bridgeSink = sink
  }

  dispatch(input: ClientEventInput): ClientEventRecord {
    const record: ClientEventRecord = {
      eventId: makeUuid(),
      createdAt: new Date().toISOString(),
      eventType: input.eventType.trim() || 'ui_event',
      status: input.status ?? 'ok',
      category: input.category ?? 'ui',
      actor: (input.actor ?? 'studio').trim() || 'studio',
      target: redactSecrets((input.target ?? '').trim()),
      requestId: input.requestId ? input.requestId.trim() : null,
      detail: input.detail != null ? redactSecrets(input.detail) : null,
    }

    this.buffer.unshift(record)
    if (this.buffer.length > this.capacity) {
      this.buffer.length = this.capacity
    }

    for (const listener of this.listeners) {
      try {
        listener(record)
      } catch {
        // Subscriber faults never disrupt dispatch callers.
      }
    }

    if (this.bridgeSink) {
      try {
        const res = this.bridgeSink(record)
        if (res && typeof (res as Promise<void>).catch === 'function') {
          void (res as Promise<void>).catch(() => {})
        }
      } catch {
        // Logging failures must never fail UI operations.
      }
    }

    return record
  }

  recent(limit = 50): ClientEventRecord[] {
    return this.buffer.slice(0, Math.max(0, limit))
  }

  subscribe(listener: ClientEventListener): () => void {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  clear(): void {
    this.buffer = []
  }

  stats(): { buffered: number; capacity: number; listeners: number } {
    return {
      buffered: this.buffer.length,
      capacity: this.capacity,
      listeners: this.listeners.size,
    }
  }
}

export function filterClientEvents(
  events: ReadonlyArray<ClientEventRecord>,
  filter: {
    search?: string
    eventType?: string
    status?: '' | ClientEventStatus
  } = {},
): ClientEventRecord[] {
  const search = (filter.search ?? '').trim().toLowerCase()
  const eventType = (filter.eventType ?? '').trim().toLowerCase()
  const status = filter.status ?? ''

  return events.filter((ev) => {
    if (status && ev.status !== status) return false
    if (eventType && ev.eventType.toLowerCase() !== eventType) return false
    if (search) {
      const hay = [
        ev.eventType,
        ev.category,
        ev.actor,
        ev.target,
        ev.detail ?? '',
        ev.requestId ?? '',
      ]
        .join(' ')
        .toLowerCase()
      if (!hay.includes(search)) return false
    }
    return true
  })
}

export const clientEventDispatcher = new ClientEventDispatcher()

export function dispatchClientEvent(input: ClientEventInput): ClientEventRecord {
  return clientEventDispatcher.dispatch(input)
}
