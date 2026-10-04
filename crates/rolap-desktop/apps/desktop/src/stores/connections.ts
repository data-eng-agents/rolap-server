import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import { invoke } from '@/lib/tauri'

/**
 * The configured databases, owned by `OlapAssist.yaml`.
 *
 * ## Why this is not localStorage any more
 *
 * This store used to keep its own copy in `localStorage` under
 * `olapassist_connections`, keyed by a generated `id`. Meanwhile the server
 * config had its own list in `OlapAssist.yaml`, keyed by `name`. Nothing kept
 * them in step, so adding a database on this page never reached the server, and
 * the dashboard - which reads `list_databases` / `get_active_database` straight
 * from the YAML - could name a different active database than the badge here.
 *
 * So the YAML is the only source of truth now, and `name` is the identity, which
 * is what the Rust side keys on for `active` and `remove_database`. There is no
 * `id` any more; inventing one here is what produced two lists in the first
 * place.
 *
 * ## Naming
 *
 * `schema_file` is kept as the TypeScript field name even though the wire and
 * YAML name is `schema` (the localStorage era predates the YAML, and renaming it
 * would churn every call site for no gain). The translation happens in exactly
 * one place - `toWire` / `fromWire` below - so the old name cannot leak past the
 * boundary.
 *
 * ## Passwords
 *
 * There is no `password` field, and there is deliberately no way to get one.
 * `list_databases` does not return it and `probe_database` looks the credential
 * up in the shell, so a stored password never crosses into the WebView.
 */
export interface Connection {
  /** Primary key, and what the Rust commands address an entry by. */
  name: string
  type: string
  host: string
  port: number
  user: string
  database: string
  schema_file: string
  active: boolean
}

/** What the dialog edits. `password` is write-only: blank means "leave it alone". */
export interface ConnectionDraft {
  name: string
  type: string
  host: string
  port: number
  user: string
  password: string
  database: string
  schema_file: string
}

/**
 * Backend types `AssistConfig::validate` accepts.
 *
 * This must match `crates/rolap-desktop/src/config.rs`. The page used to offer
 * `doris`, which validation rejects outright - it survived only because the list
 * went to localStorage and nothing ever checked it, and it would have become a
 * config the server cannot load the moment this page was pointed at the YAML.
 * AGENTS.md is explicit that ClickHouse and Doris are not interchangeable.
 */
export const DB_TYPES = [
  { value: 'clickhouse', label: 'ClickHouse' },
] as const

interface ListedDatabase {
  name: string
  type: string
  host: string
  port: number
  user: string
  database: string
  schema: string | null
}

function fromWire(db: ListedDatabase, activeName: string | null): Connection {
  return {
    name: db.name,
    type: db.type,
    host: db.host,
    port: db.port,
    user: db.user ?? '',
    database: db.database,
    schema_file: db.schema ?? '',
    active: db.name === activeName,
  }
}

/** The exact shape `add_database` / `update_database` deserialize. */
function toWire(draft: ConnectionDraft) {
  return {
    name: draft.name,
    // `db_type` is renamed to `type` on the wire. Sending `db_type` would
    // deserialize to an empty type and then fail validation with a message about
    // the type rather than about the field name.
    type: draft.type,
    host: draft.host,
    port: Number(draft.port),
    user: draft.user,
    password: draft.password,
    database: draft.database,
    schema: draft.schema_file || null,
  }
}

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
  const save = async (draft: ConnectionDraft, previousName?: string) => {
    const editing = previousName !== undefined
    const database = toWire(draft)
    if (editing) {
      await invoke('update_database', { previousName, database })
    } else {
      await invoke('add_database', { database })
    }
    await reload()
  }

  const remove = async (name: string) => {
    await invoke('remove_database', { name })
    await reload()
  }

  const setActive = async (name: string) => {
    await invoke('set_active_database', { name })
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
    try {
      await invoke('probe_database', { name })
      return true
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