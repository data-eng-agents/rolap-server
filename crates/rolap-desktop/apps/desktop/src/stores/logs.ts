import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { invoke } from '@/lib/tauri'

export interface LogEntry {
  id: string
  timestamp: string
  level: string
  /** Module/submodule the event came from, e.g. `rolap_server::validate`. */
  target: string
  message: string
  extra: string
  raw: string
}

export interface LogPage {
  entries: LogEntry[]
  total: number
  page: number
  pageSize: number
  hasNext: boolean
  hasPrev: boolean
  errorCount: number
  warnCount: number
  logDir: string
  files: string[]
}

export interface LoggingSettings {
  dir: string
  /** What `OlapAssist.yaml` implies, before the env var is applied. */
  configuredDir: string
  projectRoot: string
  projectLogDir: string | null
  /** The `%TEMP%` / `%TMP%` fallback directory. */
  tempDir: string
  tempDirSource: string
  retentionDays: number
  filePrefix: string
  envOverride: string | null
}

export const useLogStore = defineStore('logs', () => {
  const page = ref<LogPage | null>(null)
  const level = ref<string>('problems')
  const search = ref('')
  const currentPage = ref(0)
  const pageSize = ref(50)
  const loading = ref(false)
  const settings = ref<LoggingSettings | null>(null)
  /** Header badge: how many problems are in the current window. */
  const problemCount = computed(() => (page.value?.errorCount ?? 0) + (page.value?.warnCount ?? 0))
  const errorCount = computed(() => page.value?.errorCount ?? 0)

  const load = async (targetPage = currentPage.value) => {
    loading.value = true
    try {
      const res = await invoke<LogPage>('read_logs', {
        query: {
          level: level.value,
          page: targetPage,
          pageSize: pageSize.value,
          search: search.value,
        },
      })
      page.value = res
      currentPage.value = res.page
    } finally {
      loading.value = false
    }
  }

  const loadSettings = async () => {
    settings.value = await invoke<LoggingSettings>('get_logging_settings')
    return settings.value
  }

  const setLogDir = async (dir: string) => {
    const res = await invoke<{ dir: string }>('set_log_dir', { dir })
    await loadSettings()
    // Point the table at the new location immediately.
    await load(0)
    return res.dir
  }

  /** Next/prev only; there is no page jump by design. */
  const next = async () => {
    if (!page.value?.hasNext) return
    await load(currentPage.value + 1)
  }

  const prev = async () => {
    if (!page.value?.hasPrev) return
    await load(Math.max(0, currentPage.value - 1))
  }

  const setLevel = async (value: string) => {
    level.value = value
    await load(0)
  }

  const setSearch = async (value: string) => {
    search.value = value
    await load(0)
  }

  return {
    page,
    level,
    search,
    currentPage,
    pageSize,
    loading,
    settings,
    problemCount,
    errorCount,
    load,
    loadSettings,
    setLogDir,
    next,
    prev,
    setLevel,
    setSearch,
  }
})
