import { defineStore } from 'pinia'
import { ref } from 'vue'

export const useServerStore = defineStore('server', () => {
  const url = ref('http://localhost:8081')
  const connected = ref(false)
  const version = ref('')
  const backend = ref('')
  const databases = ref<string[]>([])
  const activeDb = ref('')
  const queriesExecuted = ref(0)

  const setUrl = (newUrl: string) => {
    url.value = newUrl
  }

  const setConnected = (status: boolean) => {
    connected.value = status
  }

  const setInfo = (info: { version: string; backend: string; databases: string[]; queries_executed: number; active_db?: string }) => {
    version.value = info.version
    backend.value = info.backend
    databases.value = info.databases
    queriesExecuted.value = info.queries_executed
    activeDb.value = info.active_db || ''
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