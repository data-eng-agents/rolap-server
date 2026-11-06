import { defineStore } from 'pinia'
import { ref, computed, watch } from 'vue'

export interface QueryResult {
    /** Column name + ClickHouse type (for kind glyphs and cell formatting). */
    columns: { name: string; type?: string | null }[]
    rows: any[][]
    rowCount: number
    executionTimeMs: number
    /**
     * The ClickHouse statement this MDX compiled to, when the server sent it.
     * Diagnostic output, not part of the persisted tab - `tabSignature` reads
     * only persisted fields, so this never triggers a save.
     */
    sql?: string
}

export interface QueryTab {
  id: string
  title: string
  mdx: string
  lastExecutedMdx: string
  result: QueryResult | null
  error: string | null
  running: boolean
  /** Set when the user detaches from the in-flight request via Cancel. */
  cancelled: boolean
  executedAt: number | null
}

export interface HistoryEntry {
  mdx: string
  executedAt: number
  rowCount: number
  executionTimeMs: number
  success: boolean
}

export interface SavedQuery {
  id: string
  name: string
  mdx: string
  database: string
  pinned: boolean
  createdAt: number
  updatedAt: number
}

const STORAGE_KEY = 'olapassist_query_workspace'

/**
 * Cheap change signatures for persistence.
 *
 * These read only the fields that are actually written to localStorage. In
 * particular they must never touch `tab.result` — reading it would re-introduce
 * the deep-traversal freeze documented at the watcher below. Exported so the
 * "does not read rows" property is unit-testable (see queryTabs.test.ts).
 */
export const tabSignature = (t: QueryTab): string =>
  `${t.id} ${t.title} ${t.mdx} ${t.lastExecutedMdx} ${t.executedAt}`

export const historySignature = (h: HistoryEntry): string =>
  `${h.executedAt} ${h.rowCount} ${h.success}`

export const savedSignature = (q: SavedQuery): string =>
  `${q.id} ${q.name} ${q.updatedAt} ${q.pinned} ${q.mdx}`

function generateId(): string {
  return `tab-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
}

function loadWorkspace(): { tabs: QueryTab[]; activeTabId: string | null; history: HistoryEntry[]; savedQueries: SavedQuery[] } {
  const empty = { tabs: [], activeTabId: null, history: [], savedQueries: [] } as {
    tabs: QueryTab[]; activeTabId: string | null; history: HistoryEntry[]; savedQueries: SavedQuery[]
  }
  try {
    const saved = localStorage.getItem(STORAGE_KEY)
    if (!saved) return empty
    const parsed = JSON.parse(saved)
    // Sanitize transient execution state: no request survives a restart.
    // A tab persisted with running:true (app killed mid-query) must come
    // back idle — otherwise the spinner runs forever with nothing behind it.
    const tabs: QueryTab[] = Array.isArray(parsed.tabs) ? parsed.tabs.map((t: any) => ({
      id: String(t.id || ''),
      title: String(t.title || 'Query'),
      mdx: typeof t.mdx === 'string' ? t.mdx : '',
      lastExecutedMdx: typeof t.lastExecutedMdx === 'string' ? t.lastExecutedMdx : '',
      result: t.result && typeof t.result === 'object' ? (() => {
        const r = t.result as any
        if (!r.columns) return null
        // Migrate persisted columns from string[] to {name, type}[].
        const cols = Array.isArray(r.columns)
          ? r.columns.map((c: any) => (typeof c === 'string' ? { name: c, type: null } : c))
          : []
        return { ...r, columns: cols }
      })() : null,
      error: typeof t.error === 'string' ? t.error : null,
      running: false,
      cancelled: false,
      executedAt: typeof t.executedAt === 'number' ? t.executedAt : null,
    })).filter((t: QueryTab) => t.id) : []
    const activeTabId = tabs.some(t => t.id === parsed.activeTabId) ? parsed.activeTabId : (tabs[0]?.id || null)
    return {
      tabs,
      activeTabId,
      history: Array.isArray(parsed.history) ? parsed.history : [],
      savedQueries: Array.isArray(parsed.savedQueries) ? parsed.savedQueries : [],
    }
  } catch {}
  return empty
}

export const useQueryTabsStore = defineStore('queryTabs', () => {
  const initial = loadWorkspace()

  const tabs = ref<QueryTab[]>(initial.tabs)
  const activeTabId = ref<string | null>(initial.activeTabId)
  const history = ref<HistoryEntry[]>(initial.history)
  const savedQueries = ref<SavedQuery[]>(initial.savedQueries)

  const sortedSavedQueries = computed(() => {
    return [...savedQueries.value].sort((a, b) => {
      if (a.pinned !== b.pinned) return a.pinned ? -1 : 1
      return b.updatedAt - a.updatedAt
    })
  })

  const activeTab = computed(() => tabs.value.find(t => t.id === activeTabId.value) || null)

  const isDirty = (tab: QueryTab) => tab.mdx !== tab.lastExecutedMdx

  const createTab = (mdx = '', title?: string): QueryTab => {
    const tab: QueryTab = {
      id: generateId(),
      title: title || `Query ${tabs.value.length + 1}`,
      mdx,
      lastExecutedMdx: '',
      result: null,
      error: null,
      running: false,
      cancelled: false,
      executedAt: null,
    }
    tabs.value.push(tab)
    activeTabId.value = tab.id
    return tab
  }

  const closeTab = (id: string) => {
    const idx = tabs.value.findIndex(t => t.id === id)
    if (idx === -1) return
    tabs.value.splice(idx, 1)
    if (activeTabId.value === id) {
      activeTabId.value = tabs.value[Math.min(idx, tabs.value.length - 1)]?.id || null
    }
  }

  const activateTab = (id: string) => {
    activeTabId.value = id
  }

  const updateTabMdx = (id: string, mdx: string) => {
    const tab = tabs.value.find(t => t.id === id)
    if (tab) tab.mdx = mdx
  }

  const renameTab = (id: string, title: string) => {
    const tab = tabs.value.find(t => t.id === id)
    if (tab) tab.title = title
  }

  const setTabRunning = (id: string, running: boolean) => {
    const tab = tabs.value.find(t => t.id === id)
    if (tab) {
      tab.running = running
      if (running) tab.cancelled = false
    }
  }

  /**
   * Detach from the in-flight request: the UI goes idle immediately.
   * The late response is discarded when it arrives (see Query.vue).
   * Note: this does not kill the server-side query — true cancellation
   * needs a cancel_query Tauri command (future work).
   */
  const cancelExecution = (id: string) => {
    const tab = tabs.value.find(t => t.id === id)
    if (tab && tab.running) {
      tab.cancelled = true
      tab.running = false
    }
  }

  const setTabResult = (id: string, result: QueryResult | null, error: string | null) => {
    const tab = tabs.value.find(t => t.id === id)
    if (tab) {
      tab.result = result
      tab.error = error
      tab.executedAt = Date.now()
      if (result) tab.lastExecutedMdx = tab.mdx
    }
  }

  const addHistory = (entry: HistoryEntry) => {
    history.value.unshift(entry)
    if (history.value.length > 100) history.value.pop()
  }

  const clearHistory = () => {
    history.value = []
  }

  const saveTabAs = (tabId: string, name: string, database = ''): SavedQuery | null => {
    const tab = tabs.value.find(t => t.id === tabId)
    const trimmed = name.trim()
    if (!tab || !trimmed) return null
    const now = Date.now()
    const saved: SavedQuery = {
      id: `sq-${now}-${Math.random().toString(36).slice(2, 6)}`,
      name: trimmed,
      mdx: tab.mdx,
      database,
      pinned: false,
      createdAt: now,
      updatedAt: now,
    }
    savedQueries.value.unshift(saved)
    tab.title = trimmed
    return saved
  }

  const openSavedAsNewTab = (savedId: string): QueryTab | null => {
    const saved = savedQueries.value.find(s => s.id === savedId)
    if (!saved) return null
    return createTab(saved.mdx, saved.name)
  }

  const renameSaved = (savedId: string, name: string) => {
    const saved = savedQueries.value.find(s => s.id === savedId)
    const trimmed = name.trim()
    if (saved && trimmed) {
      saved.name = trimmed
      saved.updatedAt = Date.now()
    }
  }

  const deleteSaved = (savedId: string) => {
    savedQueries.value = savedQueries.value.filter(s => s.id !== savedId)
  }

  const togglePinSaved = (savedId: string) => {
    const saved = savedQueries.value.find(s => s.id === savedId)
    if (saved) {
      saved.pinned = !saved.pinned
      saved.updatedAt = Date.now()
    }
  }

  /**
   * Persisted workspace snapshot. Result grids are intentionally excluded:
   * they can be megabytes (freezes the UI on every keystroke when
   * stringified) and are re-fetchable by re-running. Only query text,
   * titles, history and saved queries persist.
   */
  const snapshot = () => ({
    tabs: tabs.value.map(t => ({
      id: t.id,
      title: t.title,
      mdx: t.mdx,
      lastExecutedMdx: t.lastExecutedMdx,
      executedAt: t.executedAt,
    })),
    activeTabId: activeTabId.value,
    history: history.value,
    savedQueries: savedQueries.value,
  })

  let saveTimer: ReturnType<typeof setTimeout> | null = null
  const scheduleSave = () => {
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = setTimeout(() => {
      saveTimer = null
      try {
        localStorage.setItem(STORAGE_KEY, JSON.stringify(snapshot()))
      } catch {}
    }, 500)
  }

  // Watch cheap signatures, NOT `tabs` with `deep: true`.
  //
  // A deep watcher on `tabs` traverses every property of every tab, which
  // includes each result grid's full `rows` array. After a query runs, every
  // later mutation (opening an example, typing in Monaco) re-walked all those
  // cells on the main thread and froze the page, even though `snapshot()`
  // deliberately persists no result data. These signatures touch only the
  // fields that are actually written to localStorage.
  watch(() => tabs.value.map(tabSignature).join(''), scheduleSave)
  watch(activeTabId, scheduleSave)
  watch(() => history.value.map(historySignature).join(''), scheduleSave)
  watch(() => savedQueries.value.map(savedSignature).join(''), scheduleSave)

  return {
    tabs,
    activeTabId,
    activeTab,
    history,
    savedQueries,
    sortedSavedQueries,
    isDirty,
    createTab,
    closeTab,
    activateTab,
    updateTabMdx,
    renameTab,
    setTabRunning,
    cancelExecution,
    setTabResult,
    addHistory,
    clearHistory,
    saveTabAs,
    openSavedAsNewTab,
    renameSaved,
    deleteSaved,
    togglePinSaved,
  }
})
