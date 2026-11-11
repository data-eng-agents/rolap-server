import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { invoke } from '@/lib/tauri'
import {
  emptyServerPage,
  mapServerListing,
  mapServerPage,
  serverLevelParam,
  type ServerLogListing,
  type ServerLogListingWire,
  type ServerLogPageWire,
} from '@/lib/serverLogs'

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
  /** Remote only: the file these lines came from. */
  file?: string
  /** Remote only: the scan budget did not cover the whole file (SPEC §4.4). */
  truncated?: boolean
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

/** Where the page's lines come from. */
export type LogSource = 'local' | 'server'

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

/** `get_server_capabilities`, the reduced `/server/info` contract (R0). */
interface ServerCapabilitiesWire {
  api_version: number
  capabilities: string[]
  version: string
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

/** How often Live re-reads. Short enough to feel live, long enough not to hammer
 * a server that re-scans up to 32 MiB of tail per request (SPEC §4.4). */
export const LIVE_INTERVAL_MS = 1500

export const useLogStore = defineStore('logs', () => {
  const page = ref<LogPage | null>(null)
  const level = ref<string>('problems')
  const search = ref('')
  const loadError = ref<string | null>(null)
  const currentPage = ref(0)
  const pageSize = ref(50)
  const loading = ref(false)
  const settings = ref<LoggingSettings | null>(null)

  // --- source selection (SPEC §5.1) --------------------------------------
  const source = ref<LogSource>('local')
  /** The endpoint the server source talks to; also its display name until
   * connection profiles land (R5 adds `server.profiles[]`). */
  const serverUrl = ref('')
  const serverVersion = ref('')
  /**
   * `null` means "unknown": either the server is unreachable or it is an older
   * build that advertises no capability list. Both are reasons to still offer
   * the source — the page then shows the real error (§5.6) rather than silently
   * pretending the server has no logs.
   */
  const serverCapabilities = ref<string[] | null>(null)
  const serverInfoError = ref<string | null>(null)
  const listing = ref<ServerLogListing | null>(null)
  const selectedFile = ref('')

  // --- live refresh (SPEC §5.7) ------------------------------------------
  const liveActive = ref(false)
  let liveTimer: ReturnType<typeof setInterval> | null = null

  /** Header badge: how many problems are in the current window. */
  const problemCount = computed(() => (page.value?.errorCount ?? 0) + (page.value?.warnCount ?? 0))
  const errorCount = computed(() => page.value?.errorCount ?? 0)

  /** The label the source selector shows for the remote end. */
  const serverLabel = computed(() => {
    if (!serverUrl.value) return 'Server'
    // `http://host:8081` -> `host:8081`; a path prefix stays, because two
    // deployments behind one reverse proxy differ only there.
    return serverUrl.value.replace(/^https?:\/\//, '').replace(/\/+$/, '')
  })

  /** Whether the server source may be offered at all (§5.5). */
  const serverSourceAvailable = computed(() => {
    const caps = serverCapabilities.value
    return caps ? caps.includes('logs.app') : true
  })

  /** Why the server source is missing, in the words §5.5 asks for. */
  const serverUnavailableReason = computed(() => {
    if (serverSourceAvailable.value) return ''
    return serverVersion.value
      ? `server ${serverVersion.value} does not provide application logs`
      : 'this server does not provide application logs'
  })

  const loadLocal = async (targetPage: number) => {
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
  }

  const loadServer = async (targetPage: number) => {
    // A server that has never written a line has no file to read, and asking
    // for "the newest" would be a 404 rendered as a red banner. The listing
    // already answered the question, so show it as an empty page instead.
    if (!selectedFile.value && (listing.value?.files.length ?? 0) === 0) {
      page.value = {
        ...emptyServerPage(targetPage, pageSize.value),
        logDir: listing.value?.dir ?? '',
        files: [],
      }
      currentPage.value = targetPage
      return
    }
    const res = await invoke<ServerLogPageWire>('read_server_logs', {
      filter: {
        file: selectedFile.value || undefined,
        // One request, server-side filtering (§5.4): `problems` is a level set,
        // not two merged responses.
        levels: serverLevelParam(level.value),
        search: search.value || undefined,
        page: targetPage,
        page_size: pageSize.value,
      },
    })
    const mapped = mapServerPage(res)
    // The server answers with the file it actually read: "newest" is a server
    // decision, so the picker follows the answer instead of guessing.
    if (mapped.file) selectedFile.value = mapped.file
    page.value = {
      entries: mapped.entries,
      total: mapped.total,
      page: mapped.page,
      pageSize: mapped.pageSize,
      hasNext: mapped.hasNext,
      hasPrev: mapped.hasPrev,
      errorCount: mapped.errorCount,
      warnCount: mapped.warnCount,
      logDir: listing.value?.dir ?? '',
      files: (listing.value?.files ?? []).map((f) => f.name),
      file: mapped.file,
      truncated: mapped.truncated,
    }
    currentPage.value = page.value.page
  }

  const load = async (targetPage = currentPage.value) => {
    loading.value = true
    try {
      if (source.value === 'server') await loadServer(targetPage)
      else await loadLocal(targetPage)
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

  /**
   * Learn whether the server offers `logs.app` (§5.5).
   *
   * Failure is not an error state for the page: an unreachable server is
   * exactly when a DBA wants the remote source available, so it stays offered
   * and the read reports the real reason. Only a *successful* answer that
   * omits the capability removes the source.
   */
  const loadServerInfo = async () => {
    try {
      const settings = await invoke<{ url: string }>('get_server_settings')
      serverUrl.value = settings?.url ?? ''
    } catch {
      serverUrl.value = ''
    }
    try {
      const info = await invoke<ServerCapabilitiesWire>('get_server_capabilities')
      serverVersion.value = info?.version ?? ''
      // The shell answers with a list even for an old server (`[]`), so an
      // absent `logs.app` here means "this server cannot serve it" — hide the
      // source. `null` is reserved for "we could not ask" (below).
      serverCapabilities.value = Array.isArray(info?.capabilities) ? info.capabilities : []
      serverInfoError.value = null
    } catch (e: any) {
      serverCapabilities.value = null
      serverInfoError.value = String(e?.message ?? e)
    }
  }

  /** List the server's log files and pick the newest (§5.2). */
  const loadServerFiles = async () => {
    const res = await invoke<ServerLogListingWire>('list_server_log_files')
    listing.value = mapServerListing(res)
    const names = listing.value.files.map((f) => f.name)
    if (!selectedFile.value || !names.includes(selectedFile.value)) {
      selectedFile.value = names[0] ?? ''
    }
    return listing.value
  }

  const setServerFile = async (name: string) => {
    selectedFile.value = name
    await load(0)
  }

  /**
   * Switch the page between this machine and the server (§5.4).
   *
   * The level filter and the search term survive on purpose: a DBA who has
   * narrowed to errors wants the same narrowing on the other machine. The page
   * resets to the first one, because page 7 of a different file is meaningless.
   */
  const setSource = async (next: LogSource) => {
    if (next === source.value) return
    stopLive()
    source.value = next
    page.value = null
    currentPage.value = 0
    if (next === 'server') {
      try {
        await loadServerFiles()
      } catch (e: any) {
        // The listing is the first thing that touches the network; report it
        // here so the user sees one error and one Retry, not two banners.
        loadError.value = String(e?.message ?? e)
        return
      }
    }
    await load(0)
  }

  const retry = async () => {
    if (source.value === 'server') {
      try {
        await loadServerFiles()
      } catch (e: any) {
        loadError.value = String(e?.message ?? e)
        return
      }
    }
    await load(currentPage.value)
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

  /** One Live tick: re-read the page you are looking at. */
  const liveTick = async () => {
    // A hidden page is not being read; skipping keeps a backgrounded manager
    // from querying the server forever (§5.7).
    if (typeof document !== 'undefined' && document.visibilityState === 'hidden') return
    if (loading.value) return
    await load(currentPage.value)
  }

  const startLive = () => {
    if (liveTimer !== null) return
    liveActive.value = true
    liveTimer = setInterval(() => void liveTick(), LIVE_INTERVAL_MS)
  }

  const stopLive = () => {
    liveActive.value = false
    if (liveTimer !== null) {
      clearInterval(liveTimer)
      liveTimer = null
    }
  }

  const toggleLive = () => {
    if (liveActive.value) stopLive()
    else startLive()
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
    // source
    source,
    serverUrl,
    serverVersion,
    serverCapabilities,
    serverInfoError,
    serverLabel,
    serverSourceAvailable,
    serverUnavailableReason,
    listing,
    selectedFile,
    // live
    liveActive,
    // actions
    load,
    loadSettings,
    loadServerInfo,
    loadServerFiles,
    setServerFile,
    setSource,
    retry,
    setLogDir,
    next,
    prev,
    setLevel,
    setSearch,
    startLive,
    stopLive,
    toggleLive,
  }
})
