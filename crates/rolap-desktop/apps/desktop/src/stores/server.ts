import { defineStore } from 'pinia'
import { ref } from 'vue'
import { emitWorkspaceEvent } from '@/lib/events'

export const useServerStore = defineStore('server', () => {
  const url = ref('http://localhost:8081')
  const connected = ref(false)
  const version = ref('')
  const backend = ref('')
  const databases = ref<string[]>([])
  const activeDb = ref('')
  const queriesExecuted = ref(0)

  const setUrl = (newUrl: string) => {
    if (url.value === newUrl) return
    url.value = newUrl
    emitWorkspaceEvent(
      'server:state-changed',
      {
        connected: connected.value,
        url: newUrl,
        version: version.value || undefined,
        backend: backend.value || undefined,
        activeDb: activeDb.value || undefined,
      },
      { source: 'server', skipClientDispatcher: true },
    )
  }

  const setConnected = (status: boolean) => {
    if (connected.value === status) return
    connected.value = status
    emitWorkspaceEvent(
      'server:state-changed',
      {
        connected: status,
        url: url.value,
        version: version.value || undefined,
        backend: backend.value || undefined,
        activeDb: activeDb.value || undefined,
      },
      { source: 'server' },
    )
  }

  const setInfo = (info: { version: string; backend: string; databases: string[]; queries_executed: number; active_db?: string }) => {
    const changed =
      version.value !== info.version ||
      backend.value !== info.backend ||
      activeDb.value !== (info.active_db || '')
    version.value = info.version
    backend.value = info.backend
    databases.value = info.databases
    queriesExecuted.value = info.queries_executed
    activeDb.value = info.active_db || ''
    if (changed) {
      emitWorkspaceEvent(
        'server:state-changed',
        {
          connected: connected.value,
          url: url.value,
          version: version.value || undefined,
          backend: backend.value || undefined,
          activeDb: activeDb.value || undefined,
        },
        { source: 'server', skipClientDispatcher: true },
      )
    }
  }

  return {
    url,
    connected,
    version,
    backend,
    databases,
    activeDb,
    queriesExecuted,
    setUrl,
    setConnected,
    setInfo,
  }
}, {
  persist: true,
})