import { defineStore } from 'pinia'
import { ref } from 'vue'
import { invoke } from '@/lib/tauri'
import {
  mapQueryPage,
  type QueryHistoryPage,
  type QueryHistoryWire,
  type QueryStatusName,
} from '@/lib/queryLog'
import {
  mapActiveQueries,
  mapAuditSummary,
  mapSystemEventPage,
  type ActiveQuery,
  type ActiveQueryWire,
  type AuditSummarySnapshot,
  type AuditSummaryWire,
  type EventStatusName,
  type SystemEventPage,
  type SystemEventPageWire,
} from '@/lib/auditManager'

/**
 * Server-side query history, system events, active query management, and summary
 * telemetry over the authenticated control plane (ADR-0019).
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

  // --- Centralized System Events state (/logs/events) ----------------------
  const eventsPage = ref<SystemEventPage | null>(null)
  const eventsCurrentPage = ref(0)
  const eventsPageSize = ref(50)
  const eventsSearch = ref('')
  const eventsStatus = ref<'' | EventStatusName>('')
  const eventsType = ref('')
  const eventsLoading = ref(false)
  const eventsError = ref<string | null>(null)
  const eventsPurging = ref(false)

  // --- Summary & Active Queries state (/logs/summary, /queries/active) -----
  const summary = ref<AuditSummarySnapshot | null>(null)
  const activeQueries = ref<ActiveQuery[]>([])
  const activeLoading = ref(false)
  const cancellingId = ref<string | null>(null)

  let searchTimer: ReturnType<typeof setTimeout> | null = null
  let eventsSearchTimer: ReturnType<typeof setTimeout> | null = null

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

  // --- System Events actions -----------------------------------------------

  const loadEvents = async (targetPage = eventsCurrentPage.value) => {
    eventsLoading.value = true
    try {
      const res = await invoke<SystemEventPageWire>('list_system_events', {
        filter: {
          search: eventsSearch.value,
          eventType: eventsType.value,
          status: eventsStatus.value,
          page: targetPage,
          pageSize: eventsPageSize.value,
        },
      })
      eventsPage.value = mapSystemEventPage(res)
      eventsCurrentPage.value = eventsPage.value.page
      eventsError.value = null
    } catch (e: any) {
      eventsError.value = String(e?.message ?? e)
    } finally {
      eventsLoading.value = false
    }
  }

  const nextEvents = async () => {
    if (!eventsPage.value?.hasNext) return
    await loadEvents(eventsCurrentPage.value + 1)
  }

  const prevEvents = async () => {
    if (!eventsPage.value?.hasPrev) return
    await loadEvents(Math.max(0, eventsCurrentPage.value - 1))
  }

  const setEventsStatus = async (value: '' | EventStatusName) => {
    eventsStatus.value = value
    await loadEvents(0)
  }

  const setEventsType = async (value: string) => {
    eventsType.value = value
    await loadEvents(0)
  }

  const setEventsSearch = (value: string) => {
    eventsSearch.value = value
    if (eventsSearchTimer) clearTimeout(eventsSearchTimer)
    eventsSearchTimer = setTimeout(() => {
      eventsSearchTimer = null
      void loadEvents(0)
    }, 250)
  }

  const purgeEvents = async (scope: { olderThanDays?: number; all?: boolean }) => {
    eventsPurging.value = true
    try {
      const res = await invoke<{ deleted: number }>('purge_system_events', {
        request: {
          olderThanDays: scope.olderThanDays,
          all: scope.all ?? false,
        },
      })
      await loadEvents(0)
      return res.deleted ?? 0
    } finally {
      eventsPurging.value = false
    }
  }

  // --- Audit summary & in-flight query management --------------------------

  const loadSummary = async () => {
    const res = await invoke<AuditSummaryWire>('get_audit_summary')
    summary.value = mapAuditSummary(res)
    return summary.value
  }

  const loadActiveQueries = async () => {
    activeLoading.value = true
    try {
      const res = await invoke<{ active?: ActiveQueryWire[] | null }>('list_active_queries')
      activeQueries.value = mapActiveQueries(res)
    } finally {
      activeLoading.value = false
    }
  }

  const cancelRunningQuery = async (requestId: string) => {
    cancellingId.value = requestId
    try {
      await invoke('cancel_running_query', { requestId })
      await loadActiveQueries().catch(() => {})
      await load(currentPage.value).catch(() => {})
    } finally {
      cancellingId.value = null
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
    // System events
    eventsPage,
    eventsCurrentPage,
    eventsPageSize,
    eventsSearch,
    eventsStatus,
    eventsType,
    eventsLoading,
    eventsError,
    eventsPurging,
    loadEvents,
    nextEvents,
    prevEvents,
    setEventsStatus,
    setEventsType,
    setEventsSearch,
    purgeEvents,
    // Summary & Active queries
    summary,
    activeQueries,
    activeLoading,
    cancellingId,
    loadSummary,
    loadActiveQueries,
    cancelRunningQuery,
  }
})
