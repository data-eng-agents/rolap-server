import { defineStore } from 'pinia'
import { ref, computed, watch } from 'vue'

export interface Connection {
  id: string
  name: string
  type: string
  host: string
  port: number
  database: string
  active: boolean
}

const STORAGE_KEY = 'olapassist_connections'

function seed(): Connection[] {
  return [
    { id: 'ch-local', name: 'ClickHouse Local', type: 'clickhouse', host: '127.0.0.1', port: 9000, database: 'foodmart', active: true },
    { id: 'ch-dev', name: 'ClickHouse Dev', type: 'clickhouse', host: '127.0.0.1', port: 9000, database: 'default', active: false },
  ]
}

function load(): Connection[] {
  try {
    const saved = localStorage.getItem(STORAGE_KEY)
    if (saved) {
      const parsed = JSON.parse(saved)
      if (Array.isArray(parsed) && parsed.length > 0) return parsed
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

  watch(connections, save, { deep: true })

  return {
    connections,
    testingId,
    activeConnection,
    save,
    reload,
    setActive,
  }
})
