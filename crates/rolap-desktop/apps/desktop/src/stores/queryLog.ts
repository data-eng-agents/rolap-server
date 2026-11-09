import { defineStore } from 'pinia'
import { ref } from 'vue'
import { invoke } from '@/lib/tauri'
import {
  mapQueryPage,
  type QueryHistoryPage,
  type QueryHistoryWire,
  type QueryStatusName,
} from '@/lib/queryLog'

/**
 * Server-side query history: read, filter, page and purge.
 *
 * The desktop's own `logStore` reads `app.log`, which only contains events from
 * this client process. Queries that `rolap-server` runs for Excel or Power
 * Query never appear there; they live in the durable `query_log` table and are
 * reached through the authenticated control-plane route.
 */
export const useQueryLogStore = defineStore('queryLog', () => {
  const page = ref<QueryHistoryPage | null>(null)
  const currentPage = ref(0)
  const pageSize = ref(50)
  const search = ref('')
  const status = ref<'' | QueryStatusName>('')
  const loading = ref(false)
  const loadError = ref<string | null>(null)
  /** True while a purge is in flight, so the button cannot be double-fired. */
  const purging = ref(false)

  // The search box is typed into; a request per keystroke would both hammer the
  // server and race responses.
  let searchTimer: ReturnType<typeof setTimeout> | null = null

  const load = async (targetPage = currentPage.value) => {
    loading.value = true
    try {
      const res = await invoke<QueryHistoryWire>('query_history', {
        filter: {
          search: search.value,
          status: status.value,
          page: targetPage,
          page_size: pageSize.value,
        },
      })
      page.value = mapQueryPage(res)
      currentPage.value = page.value.page
      loadError.value = null
    } catch (e: any) {
      // An unreachable server must read as "I could not look", not as "there
      // are no queries" - the whole point of the page is diagnosis.
      loadError.value = String(e?.message ?? e)
    } finally {
      loading.value = false
    }
  }

  const next = async () => {
    if (!page.value?.hasNext) return
    await load(currentPage.value + 1)
  }

  const prev = async () => {
    if (!page.value?.hasPrev) return
    await load(Math.max(0, currentPage.value - 1))
  }

  const setStatus = async (value: '' | QueryStatusName) => {
    status.value = value
    await load(0)
  }

  const setSearch = (value: string) => {
    search.value = value
    if (searchTimer) clearTimeout(searchTimer)
    searchTimer = setTimeout(() => {
      searchTimer = null
      void load(0)
    }, 250)
  }

  /** Flush a pending debounced search immediately (e.g. on form submit). */
  const flushSearch = async () => {
    if (searchTimer) {
      clearTimeout(searchTimer)
      searchTimer = null
    }
    await load(0)
  }

  /**
   * Delete rows and reload from page 0.
   *
   * Either `olderThanDays` or `all` - never neither, never both. The Rust
   * command rejects ambiguity before it reaches the server, and the server
   * rejects it again for any other client.
   */
  const purge = async (scope: { olderThanDays?: number; all?: boolean }) => {
    purging.value = true
    try {
      const res = await invoke<{ deleted: number }>('purge_query_history', {
        request: {
          older_than_days: scope.olderThanDays,
          all: scope.all ?? false,
        },
      })
      await load(0)
      return res.deleted ?? 0
    } finally {
      purging.value = false
    }
  }

  return {
    page,
    currentPage,
    pageSize,
    search,
    status,
    loading,
    loadError,
    purging,
    load,
    next,
    prev,
    setStatus,
    setSearch,
    flushSearch,
    purge,
  }
})
