import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import { invoke } from '@/lib/tauri'
import { emitWorkspaceEvent } from '@/lib/events'
import {
  DB_TYPES,
  fromWire,
  toWire,
  type Connection,
  type ConnectionDraft,
  type ListedDatabase,
  type SupportedDbType,
} from '@/lib/connectionPresets'

export { DB_TYPES }
export type { Connection, ConnectionDraft, ListedDatabase, SupportedDbType }

export const useConnectionsStore = defineStore('connections', () => {
  const connections = ref<Connection[]>([])
  const testingName = ref<string | null>(null)
  /** Set when the YAML could not be read, so the page can say so rather than showing "no databases". */
  const loadError = ref<string | null>(null)
  const loaded = ref(false)

  const activeConnection = computed(
    () => connections.value.find(c => c.active) || null,
  )

  /**
   * Re-read the list from `OlapAssist.yaml`.
   *
   * `list_databases` and `get_active_database` are two calls because the active
   * entry is chosen by the config, not derivable from the list alone. Either one
   * failing leaves `loadError` set rather than rendering an empty list that
   * looks like a deliberate configuration.
   */
  const reload = async () => {
    loadError.value = null
    try {
      const [listed, active] = await Promise.all([
        invoke<{ databases: ListedDatabase[] }>('list_databases'),
        // Absent `active` is normal: the config falls back to the first entry.
        invoke<{ name: string } | undefined>('get_active_database').catch(
          () => undefined,
        ),
      ])
      const activeName = active?.name ?? null
      connections.value = (listed.databases ?? []).map(db =>
        fromWire(db, activeName),
      )
    } catch (e: any) {
      connections.value = []
      loadError.value = String(e?.message ?? e)
    } finally {
      loaded.value = true
    }
  }

  /**
   * Load once per mount, whichever component asks first.
   *
   * The list now comes from an async command, so it is empty until something
   * asks for it. Two components read it - the header's connection picker and the
   * Connections page - and the picker renders on every page, so it cannot wait for
   * the page to be visited or it would show "No connection" everywhere else.
   */
  const ensureLoaded = async () => {
    if (loaded.value) return
    await reload()
  }

  /** Create or update, depending on whether `previousName` matches an entry. */
  const save = async (
    draft: ConnectionDraft,
    previousName?: string,
    allowConfigStorage?: boolean,
  ) => {
    const editing = previousName !== undefined
    const database = toWire(draft)
    const extra = allowConfigStorage ? { allowConfigStorage: true } : {}
    if (editing) {
      await invoke('update_database', { previousName, database, ...extra })
    } else {
      await invoke('add_database', { database, ...extra })
    }
    emitWorkspaceEvent(
      'connection:saved',
      { name: draft.name, created: !editing, type: draft.type },
      { source: 'connections' },
    )
    await reload()
  }

  const remove = async (name: string) => {
    await invoke('remove_database', { name })
    emitWorkspaceEvent('connection:removed', { name }, { source: 'connections' })
    await reload()
  }

  const setActive = async (name: string) => {
    const previous = activeConnection.value?.name ?? null
    await invoke('set_active_database', { name })
    emitWorkspaceEvent(
      'connection:activated',
      { name, previous },
      { source: 'connections' },
    )
    await reload()
  }

  /**
   * Probe a configured database.
   *
   * By name, not by argument: the credential stays in the shell this way. The
   * page used to hold the password in `localStorage` and pass it in.
   */
  const test = async (name: string) => {
    testingName.value = name
    const startedAt = Date.now()
    try {
      await invoke('probe_database', { name })
      emitWorkspaceEvent(
        'connection:probed',
        { name, ok: true, latencyMs: Date.now() - startedAt },
        { source: 'connections' },
      )
      return true
    } catch (e: unknown) {
      const error = e instanceof Error ? e.message : String(e)
      emitWorkspaceEvent(
        'connection:probed',
        { name, ok: false, latencyMs: Date.now() - startedAt, error },
        { source: 'connections', skipClientDispatcher: true },
      )
      throw e
    } finally {
      testingName.value = null
    }
  }

  return {
    connections,
    testingName,
    loadError,
    loaded,
activeConnection,
      reload,
      ensureLoaded,
      save,
    remove,
    setActive,
    test,
  }
})