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
}

/**
 * The wire shapes returned by the Rust commands, in the snake_case they
 * actually use. Tauri does not rename JSON keys, so these are what arrives.
 *
 * This indirection is not ceremony: the store used to type the response as the
 * camelCase `LogPage` and assign it straight through, which silently made
 * errorCount/warnCount/hasNext/hasPrev/pageSize/logDir all `undefined`. The
 * error badge read 0 with errors present, paging never advanced, and the folder
 * controls showed blanks. The compiler could not catch it because the shape was
 * only an assertion on `invoke<...>`.
 */
interface LogPageWire {
  entries: LogEntry[]
  total: number
  page: number
  page_size: number
  has_next: boolean
  has_prev: boolean
  error_count: number
  warn_count: number
  log_dir: string
  files: string[]
}

interface LoggingSettingsWire {
  dir: string
  configured_dir: string
  project_root: string
  project_log_dir: string | null
  temp_dir: string
  temp_dir_source: string
  retention_days: number
  file_prefix: string
}

const toLogPage = (w: LogPageWire): LogPage => ({
  entries: w.entries ?? [],
  total: w.total ?? 0,
  page: w.page ?? 0,
  pageSize: w.page_size ?? 50,
  hasNext: w.has_next ?? false,
  hasPrev: w.has_prev ?? false,
  errorCount: w.error_count ?? 0,
  warnCount: w.warn_count ?? 0,
  logDir: w.log_dir ?? '',
  files: w.files ?? [],
})

const toLoggingSettings = (w: LoggingSettingsWire): LoggingSettings => ({
  dir: w.dir ?? '',
  configuredDir: w.configured_dir ?? '',
  projectRoot: w.project_root ?? '',
  projectLogDir: w.project_log_dir ?? null,
  tempDir: w.temp_dir ?? '',
  tempDirSource: w.temp_dir_source ?? '',
  retentionDays: w.retention_days ?? 30,
  filePrefix: w.file_prefix ?? 'app.log',
})

export const useLogStore = defineStore('logs', () => {
  const page = ref<LogPage | null>(null)
  const level = ref<string>('problems')
  const search = ref('')
  const loadError = ref<string | null>(null)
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
      // `LogQuery` has no serde rename, so the wire key is snake_case. Sending
      // `pageSize` was ignored and the page size silently fell back to the
      // Rust default.
      const res = await invoke<LogPageWire>('read_logs', {
        query: {
          level: level.value,
          page: targetPage,
          page_size: pageSize.value,
          search: search.value,
        },
      })
      page.value = toLogPage(res)
      currentPage.value = page.value.page
      loadError.value = null
    } catch (e: any) {
      // Surfaced rather than swallowed. `load` had no catch at all, so a failed
      // read - an unreadable log directory, say - rejected out of the async
      // onMounted, landed in the global handler and reached the log, and the page
      // rendered an empty table reading "No entries match the current filter".
      // On the page whose entire job is diagnosis, that reads as "no problems"
      // when the truth is "I could not look".
      loadError.value = String(e?.message ?? e)
    } finally {
      loading.value = false
    }
  }

  const loadSettings = async () => {
    settings.value = toLoggingSettings(
      await invoke<LoggingSettingsWire>('get_logging_settings'),
    )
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
    loadError,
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
