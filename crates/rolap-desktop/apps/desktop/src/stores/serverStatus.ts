/**
 * The connect sequence's verdict, for the status bar and the API-version banner.
 *
 * The backend walks TCP -> TLS -> `/server/info` -> version check (`src/connect.rs`)
 * and answers with a *status*, not an error: the shell caches it per profile for
 * the session and only spends another round trip when `refresh` is true. That is
 * why this store never polls - the status bar renders what it has, and the only
 * way to re-probe is a deliberate action (clicking the segment, saving Settings,
 * switching profile).
 *
 * A `degraded` server (reachable, authenticated, `api_version` below what this
 * app speaks) is a state the UI shows, not a failure to swallow: read-only pages
 * keep working, so the banner explains and stays dismissible for the session.
 */
import { defineStore } from 'pinia'
import { ref } from 'vue'
import { invoke } from '@/lib/tauri'
import type { ServerStatus } from '@/lib/serverStatus'

export type { ServerStatus, ServerFault } from '@/lib/serverStatus'
export { statusTone } from '@/lib/serverStatus'

export const useServerStatusStore = defineStore('serverStatus', () => {
  const status = ref<ServerStatus | null>(null)
  const loading = ref(false)

  /** The cached verdict, or one call to get it. Never spends a round trip twice. */
  async function ensure() {
    if (status.value) return status.value
    return await refresh()
  }

  async function refresh() {
    loading.value = true
    try {
      status.value = await invoke<ServerStatus>('server_status', { refresh: true })
      return status.value
    } finally {
      loading.value = false
    }
  }

  return { status, loading, ensure, refresh }
})
