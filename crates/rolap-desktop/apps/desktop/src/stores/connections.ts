import { defineStore } from 'pinia'
import { ref, computed, watch } from 'vue'

/**
 * One connection, one definition.
 *
 * `user`, `password` and `schema_file` used to exist only in the local interface
 * the Connections page declared, while this store's `Connection` lacked them. Two
 * models of the same `localStorage` array meant the page and the header/sidebar
 * disagreed about what a connection is, and a password typed on the page was
 * invisible to everything else.
 */
export interface Connection {
  id: string
  name: string
  type: string
  host: string
  port: number
  user: string
  password: string
  database: string
  schema_file: string
  active: boolean
}

/** Fill in fields an older saved entry predates, so a stale row cannot render blank. */
function normalise(raw: Partial<Connection> & { id: string; name: string }): Connection {
  return {
    id: raw.id,
    name: raw.name,
    type: raw.type ?? 'clickhouse',
    host: raw.host ?? '127.0.0.1',
    port: Number(raw.port ?? 9000),
    user: raw.user ?? 'rolap',
    password: raw.password ?? '',
    database: raw.database ?? 'foodmart',
    schema_file: raw.schema_file ?? '',
    active: raw.active ?? false,
  }
}

const STORAGE_KEY = 'olapassist_connections'

/**
 * Demo connections for a first run.
 *
 * They are written through to `localStorage` on first use, so the Connections
 * page and the header agree instead of the page showing an empty list while the
 * header names an active connection.
 */
function seed(): Connection[] {
  return [
    normalise({ id: 'ch-local', name: 'ClickHouse Local', type: 'clickhouse', host: '127.0.0.1', port: 9000, user: 'rolap', password: 'rolap', database: 'foodmart', schema_file: 'foodmart_cube.yaml', active: true }),
    normalise({ id: 'ch-dev', name: 'ClickHouse Dev', type: 'clickhouse', host: '127.0.0.1', port: 9000, user: 'rolap', password: 'rolap', database: 'default', schema_file: 'foodmart_cube.yaml', active: false }),
  ]
}

function load(): Connection[] {
  try {
    const saved = localStorage.getItem(STORAGE_KEY)
    if (saved) {
      const parsed = JSON.parse(saved)
      // An explicitly empty list is a legitimate state - the user deleted them
      // all - so only an absent or malformed key falls back to the demo rows.
      if (Array.isArray(parsed)) return parsed.map(normalise)
    }
  } catch {}
  return seed()
}

export const useConnectionsStore = defineStore('connections', () => {
  const connections = ref<Connection[]>(load())
  const testingId = ref<string | null>(null)

  const activeConnection = computed(() => connections.value.find(c => c.active) || null)

  const save = () => {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(connections.value))
  }

  const reload = () => {
    connections.value = load()
  }

  const setActive = (id: string) => {
    connections.value.forEach(c => { c.active = c.id === id })
    save()
  }

  /**
   * Add or replace a connection.
   *
   * Lives here so the page cannot diverge from the header and sidebar: those read
   * this store, and the page used to write `localStorage` directly.
   */
  const upsert = (conn: Omit<Connection, 'id' | 'active'> & { id?: string }) => {
    if (conn.id) {
      const idx = connections.value.findIndex(c => c.id === conn.id)
      if (idx !== -1) {
        connections.value[idx] = { ...connections.value[idx], ...conn } as Connection
        save()
        return connections.value[idx]
      }
    }
    const created = normalise({
      ...conn,
      id: conn.id ?? `ch-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`,
      active: false,
    })
    connections.value.push(created)
    save()
    return created
  }

  /** Remove a connection. Returns whether anything was removed. */
  const remove = (id: string) => {
    const before = connections.value.length
    connections.value = connections.value.filter(c => c.id !== id)
    const removed = connections.value.length !== before
    if (removed) save()
    return removed
  }

  watch(connections, save, { deep: true })

  return {
    connections,
    testingId,
    activeConnection,
    save,
    reload,
    setActive,
    upsert,
    remove,
  }
})
