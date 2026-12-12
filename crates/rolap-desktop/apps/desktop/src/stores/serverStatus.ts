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
import { invoke, isTauriRuntime } from '@/lib/tauri'
import type { BackendServerInfo, ServerStatus } from '@/lib/serverStatus'

export type { BackendServerInfo, ServerStatus, ServerFault } from '@/lib/serverStatus'
export { formatCheckedTime, statusTone, summarizeHeaderServerStatus } from '@/lib/serverStatus'

function browserPreviewStatus(): ServerStatus {
  return {
    state: 'unconfigured',
    profile: 'browser',
    url: '',
    version: '',
    api_version: 0,
    capabilities: [],
    label: 'browser preview · desktop IPC unavailable',
    fault: null,
    checked_at_unix: Math.floor(Date.now() / 1000),
  }
}

export const useServerStatusStore = defineStore('serverStatus', () => {
  const status = ref<ServerStatus | null>(null)
  const liveInfo = ref<BackendServerInfo | null>(null)
  const loading = ref(false)
  let inflight: Promise<ServerStatus> | null = null

  /** The cached verdict, or one call to get it. Never spends a round trip twice. */
  async function ensure() {
    if (status.value) return status.value
    if (inflight) return await inflight
    return await refresh()
  }

  async function fetchLiveInfo() {
    if (!isTauriRuntime()) return null
    if (status.value && status.value.state !== 'connected' && status.value.state !== 'degraded') {
      liveInfo.value = null
      return null
    }
    try {
      const info = await invoke<BackendServerInfo>('get_server_info')
      liveInfo.value = info
      return info
    } catch {
      return null
    }
  }

  async function refresh() {
    if (inflight) return await inflight
    if (!isTauriRuntime()) {
      status.value = browserPreviewStatus()
      liveInfo.value = null
      return status.value
    }
    loading.value = true
    inflight = (async () => {
      try {
        status.value = await invoke<ServerStatus>('server_status', { refresh: true })
        if (status.value.state === 'failed' || status.value.state === 'unconfigured') {
          liveInfo.value = null
        }
        return status.value
      } catch (err) {
        const message = typeof err === 'string' ? err : ((err as Error)?.message ?? String(err))
        liveInfo.value = null
        status.value = {
          state: 'failed',
          profile: 'default',
          url: '',
          version: '',
          api_version: 0,
          capabilities: [],
          label: 'server status unavailable',
          fault: {
            code: 'server.status_probe_failed',
            message,
            remediation: 'Check Settings -> Server and retry.',
          },
          checked_at_unix: Math.floor(Date.now() / 1000),
        }
        return status.value
      } finally {
        loading.value = false
        inflight = null
      }
    })()
    return await inflight
  }

  return { status, liveInfo, loading, ensure, refresh, fetchLiveInfo }
})
