<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { Server, Database, Save, RefreshCw, Trash2, FolderOpen } from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import Badge from '@/components/ui/badge.vue'
import ExcelConnectionPanel from '@/components/server/ExcelConnectionPanel.vue'
import { useToast } from '@/composables/useToast'
import { invoke } from '@/lib/tauri'
import { useServerStore } from '@/stores/server'
import { useQueryTabsStore } from '@/stores/queryTabs'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import type {} from 'vue'

const serverStore = useServerStore()
const toast = useToast()

const serverUrl = ref(serverStore.url)
const savedServerUrl = ref(serverStore.url)
/**
 * Control-plane credentials, distinct from the per-connection ClickHouse ones.
 *
 * Without these the app cannot authenticate to a secured server: it gets 401,
 * every control-plane call fails, and the dashboard reports Offline against a
 * server that is running. There was previously no way to set them from the UI at
 * all - only by hand-editing OlapAssist.yaml.
 */
const serverUser = ref('')
const serverPassword = ref('')
const testing = ref(false)
const dbLoading = ref(false)
const databases = ref<string[]>([])
const activeDb = ref('')
const hasServerCredentials = ref(false)

/**
 * Whether this machine has a usable OS keychain (ADR-0014).
 *
 * `null` until the probe answers. When it is false the page says so *before* a
 * save is attempted, and offers the explicit "store in the config file"
 * checkbox: the backend refuses to fall back on its own, so this is the only
 * place that choice can be made.
 */
const keychainAvailable = ref<boolean | null>(null)
const keychainMessage = ref('')
const keychainRemediation = ref('')
const storeInConfig = ref(false)

/**
 * Certificate pinning (R5 P4c, ADR-0015).
 *
 * `pinnedFingerprint` is what this profile trusts on every connection;
 * `presentedFingerprint` is what the server presented a moment ago and what
 * "Pin this certificate" would store. Keeping them apart is the whole point: a
 * pin that was never displayed is trust-on-first-use without the consent.
 */
const pinnedFingerprint = ref<string | null>(null)
const presentedFingerprint = ref('')
const pinBusy = ref(false)
const pinNote = ref('')
const isHttps = computed(() => serverUrl.value.trim().toLowerCase().startsWith('https://'))

const showCertificate = async () => {
  pinBusy.value = true
  pinNote.value = ''
  try {
    const res = await invoke<{
      https: boolean
      fingerprint: string | null
      pinned_fingerprint: string | null
    }>('server_certificate', {})
    if (!res.https) {
      pinNote.value = 'Certificate pinning needs an https:// server URL.'
      presentedFingerprint.value = ''
      return
    }
    presentedFingerprint.value = res.fingerprint ?? ''
    pinnedFingerprint.value = res.pinned_fingerprint ?? null
  } catch (e) {
    // The message is a fault: what happened plus "How to fix: ...". Show it as
    // it comes, so the next step is on screen rather than in the log only.
    toast.error(`Could not read the certificate: ${typeof e === 'string' ? e : String(e)}`)
  } finally {
    pinBusy.value = false
  }
}

const pinCertificate = async () => {
  pinBusy.value = true
  try {
    const res = await invoke<{ pinned_fingerprint: string }>('pin_server_certificate', {
      fingerprint: presentedFingerprint.value,
    })
    pinnedFingerprint.value = res.pinned_fingerprint
    toast.success('Certificate pinned')
  } catch (e) {
    toast.error(`Pin failed: ${typeof e === 'string' ? e : String(e)}`)
  } finally {
    pinBusy.value = false
  }
}

const clearPin = async () => {
  pinBusy.value = true
  try {
    await invoke('clear_server_pin', {})
    pinnedFingerprint.value = null
    presentedFingerprint.value = ''
    toast.success('Pin cleared - the system trust store decides again')
  } catch (e) {
    toast.error(`Could not clear the pin: ${typeof e === 'string' ? e : String(e)}`)
  } finally {
    pinBusy.value = false
  }
}

const loadKeychainStatus = async () => {
  try {
    const res = await invoke<{
      available: boolean
      message?: string
      remediation?: string
    }>('keychain_status', {})
    keychainAvailable.value = res.available
    keychainMessage.value = res.message ?? ''
    keychainRemediation.value = res.remediation ?? ''
  } catch (e) {
    // A failed probe is not a failed page: the save path still works and will
    // report its own fault, so this stays "unknown" rather than blocking.
    keychainAvailable.value = null
  }
}

/**
 * What an empty credential box means.
 *
 * `get_server_settings` never returns the secret - it only says one is stored
 * (`has_credentials`) - so the boxes are always blank on load. The old copy
 * said "leave empty if the server has none" in both states, which reads as
 * "this app has no credentials" even while the header says Connected and the
 * control plane answers. Blank means *keep the saved pair*, not *unset it*.
 */
const credentialsPlaceholder = computed(() =>
  hasServerCredentials.value
    ? 'saved — leave blank to keep it'
    : 'leave empty if the server has none',
)
const connectionError = ref<string | null>(null)
const queriesExecuted = ref(0)
const version = ref('')
const backend = ref('')

// Log folder settings (OlapAssist.yaml `logging.dir`)
const logDir = ref('')
const configuredLogDir = ref('')
const projectRoot = ref('')
const projectLogDir = ref('')
const tempDir = ref('')
const tempDirSource = ref('')
const savingLogDir = ref(false)

const saveSettings = async () => {
    try {
      // Credentials are sent only when the user has typed something, so opening
      // Settings and changing nothing but the URL does not blank the stored pair.
      const hasCredentials = serverUser.value.trim() !== '' || serverPassword.value !== ''
      await invoke('set_server_settings', {
        url: serverUrl.value,
        // ADR-0014: the password goes to the OS keychain. `allowConfigStorage` is
        // the explicit opt-in above, and it is only ever sent when the user
        // ticked the box after the page told them the keychain is unavailable.
        ...(hasCredentials
          ? {
              username: serverUser.value,
              password: serverPassword.value,
              allowConfigStorage: storeInConfig.value,
            }
          : {}),
      })
      serverStore.setUrl(serverUrl.value)
      toast.success('Saved')
      // Clear the password field so it is not left sitting in a DOM input.
      serverPassword.value = ''
      await testConnection()
    } catch (e) {
      // The message is a Fault: "what happened" followed by "How to fix: ...".
      // Showing it verbatim is the requirement - a save failure whose next step
      // is missing is the bug this whole path exists to prevent.
      toast.error(`Save failed: ${typeof e === 'string' ? e : String(e)}`)
      if (keychainAvailable.value === null) await loadKeychainStatus()
    }
  }

const saveLogDir = async () => {
    savingLogDir.value = true
    try {
      const dir = await invoke<{ dir: string }>('set_log_dir', { dir: logDir.value })
      toast.success(`Logs now written to ${dir.dir}`)
    } catch (e: any) {
      toast.error(`Save failed: ${typeof e === 'string' ? e : String(e)}`)
    } finally {
      savingLogDir.value = false
    }
  }

const testConnection = async () => {
  testing.value = true
  try {
    // Config-only fields (url, databases, active_db) are read locally. Version
    // and backend come from the server, and are best-effort: if the control
    // plane is unreachable we still want the configured databases listed
    // rather than the whole panel blowing up on a missing field.
    const res = await invoke<{
      url?: string
      databases?: string[]
      active_db?: string
      has_credentials?: boolean
      active_profile?: string
      profiles?: { name: string; fingerprint?: string | null }[]
    }>('get_server_settings', {})

    databases.value = res.databases ?? []
    activeDb.value = res.active_db || ''
    hasServerCredentials.value = res.has_credentials === true
    // Which profile is active decides which certificate is pinned, so read the
    // pin from the profile list rather than from a separate command: two reads
    // could disagree about which profile they are describing.
    const active = (res.profiles ?? []).find((p) => p.name === res.active_profile)
    pinnedFingerprint.value = active?.fingerprint ?? null
    if (res.url) {
      // The Excel endpoint must reflect the backend’s saved configuration, not
      // this browser tab’s persisted default or an unsaved edit in the URL box.
      savedServerUrl.value = res.url
    }
    connectionError.value = null

    try {
      const info = await invoke<Record<string, unknown>>('get_server_info', {})
      version.value = String(info.version ?? info.server_version ?? 'unknown')
      backend.value = String(info.backend ?? info.engine ?? 'unknown')
    } catch (e) {
      // A failed info read is actionable connection state for the Excel panel:
      // it distinguishes wrong credentials, disabled authentication, and an
      // unreachable server. Swallowing it here would leave that panel “unknown”.
      connectionError.value = typeof e === 'string' ? e : String(e)
      version.value = 'unknown'
      backend.value = 'unknown'
    }
    toast.success('Connected')
  } catch (e) {
    connectionError.value = typeof e === 'string' ? e : String(e)
    version.value = 'unknown'
    backend.value = 'unknown'
    databases.value = []
    queriesExecuted.value = 0
    activeDb.value = ''
    toast.error('Disconnected')
  } finally {
    testing.value = false
  }
}

const reloadSchema = async () => {
  dbLoading.value = true
  try {
    // This used to call `xmla_discover` and then toast "Schema reloaded", which
    // reloaded nothing - Discover only reads. `reload_schema` is the command that
    // actually POSTs /schema/reload and swaps the live model; if the new schema
    // fails to parse, the server keeps the previous model and says so, which is
    // worth surfacing rather than reporting a success that did not happen.
    const res = await invoke<{ reloaded?: boolean; error?: string }>('reload_schema')
    if (res?.reloaded === false) {
      toast.error(res.error || 'Schema reload rejected; previous schema kept')
      return
    }
    await testConnection()
    toast.success('Schema reloaded')
  } catch (e) {
    toast.error(`Schema reload failed: ${typeof e === 'string' ? e : String(e)}`)
  } finally {
    dbLoading.value = false
  }
}

/**
 * Clear the query console's history.
 *
 * This used to `localStorage.removeItem('olapassist_query_history')` - a key
 * nothing in the app has ever written. The Query console persists to
 * `olapassist_query_workspace`, so the count always read 0 and this button
 * reported success while clearing nothing.
 */
const clearHistory = async () => {
  const store = useQueryTabsStore()
  const had = store.history.length
  store.clearHistory()
  queriesExecuted.value = 0
  toast.success(had > 0 ? `Cleared ${had} history ${had === 1 ? 'entry' : 'entries'}` : 'No history to clear')
}

onMounted(() => {
  testConnection()
  loadKeychainStatus()
  // Read the store's own state rather than guessing at a storage key, so the
  // figure cannot drift from what the Query console actually holds.
  const store = useQueryTabsStore()
  queriesExecuted.value = store.history.length
  syncBreadcrumbs()
  loadLoggingSettings()
})

const loadLoggingSettings = async () => {
  try {
    const s = await invoke<{
      dir?: string
      configured_dir?: string
      project_root?: string
      project_log_dir?: string
      temp_dir?: string
      temp_dir_source?: string
    }>('get_logging_settings', {})
    logDir.value = s.dir ?? ''
    configuredLogDir.value = s.configured_dir ?? ''
    projectRoot.value = s.project_root ?? ''
    projectLogDir.value = s.project_log_dir ?? ''
    tempDir.value = s.temp_dir ?? ''
    tempDirSource.value = s.temp_dir_source ?? ''
  } catch (e: any) {
    // Non-fatal: Settings still works without log dir info.
    console.warn('Could not load logging settings:', e)
  }
}

/**
 * `Settings > OlapAssistServer` or `Settings > ... (offline)`.
 *
 * The trailing crumb is the connection state rather than a section, because on
 * this page the server's reachability decides whether any of the controls mean
 * anything - the URL box and Reload Schema both act on it. Surfacing it in the
 * trail means a screenshot of the header says whether the page is usable.
 */
const { setBreadcrumbs } = useBreadcrumbs()

function syncBreadcrumbs() {
  setBreadcrumbs([
    { label: 'Settings', to: '/settings' },
    { label: version.value && version.value !== 'unknown' ? `Connected - ${version.value}` : 'Server offline' },
  ])
}

watch([version, backend], syncBreadcrumbs)
</script>

<template>
  <!--
    Fills the window, like every other page.

    This page used `max-w-3xl`: on a maximized window every card stayed 768 px
    wide against ~1600 px of empty space, which reads as a broken layout rather
    than a deliberate form width. Cards now sit in a responsive grid so the
    width is used without stretching a single input to the full window.
  -->
  <div class="w-full space-y-6">
    <div>
      <h1 class="text-lg font-semibold tracking-tight">Settings</h1>
      <p class="text-muted-foreground">The XMLA endpoint this app talks to.</p>
    </div>

    <div class="grid grid-cols-1 gap-6 xl:grid-cols-2">
    <Card>
      <div class="p-4 border-b flex items-center gap-2">
        <Server class="h-5 w-5 text-primary" />
        <h2 class="font-medium">OLAP Reaver Server</h2>
      </div>
      <div class="p-4 space-y-4">
        <div class="space-y-2">
          <Label for="serverUrl">Server URL</Label>
          <Input id="serverUrl" v-model="serverUrl" type="url" placeholder="http://localhost:8081" />
        </div>

        <!--
          Control-plane credentials. Distinct from the ClickHouse credentials
          configured per connection: this pair is answered by the server itself,
          not by the warehouse. Omit both for a server started without them.
        -->
        <div class="grid gap-4 md:grid-cols-2">
          <div class="space-y-2">
            <Label for="serverUser">Server username</Label>
            <Input
              id="serverUser"
              v-model="serverUser"
              type="text"
              autocomplete="off"
              :placeholder="credentialsPlaceholder"
            />
          </div>
          <div class="space-y-2">
            <Label for="serverPassword">Server password</Label>
            <Input
              id="serverPassword"
              v-model="serverPassword"
              type="password"
              autocomplete="off"
              :placeholder="credentialsPlaceholder"
            />
          </div>
        </div>
        <p class="text-xs text-muted-foreground">
          Used for this app's authenticated server calls, including XMLA
          (<code>/xmla</code>), <code>/server/info</code>, and
          <code>/schema/*</code>. A secured server returns 401 without them and this page
          stays Disconnected. Not the ClickHouse password.
        </p>
        <!-- ADR-0014: the password is stored in the OS keychain by default. When
             this machine has no usable keychain the choice is made visible here
             rather than taken silently by the backend. -->
        <div
          v-if="keychainAvailable === false"
          class="rounded-md border border-destructive/40 bg-destructive/5 p-3 space-y-2"
        >
          <p class="text-xs font-medium">This machine has no usable keychain</p>
          <p class="text-xs text-muted-foreground">{{ keychainMessage }}</p>
          <p v-if="keychainRemediation" class="text-xs text-muted-foreground">
            How to fix: {{ keychainRemediation }}
          </p>
          <label class="flex items-start gap-2 text-xs">
            <input v-model="storeInConfig" type="checkbox" class="mt-0.5" />
            <span>
              Store the password in <code>OlapAssist.yaml</code> instead. It will be
              readable by anything that can read that file, and this profile stays
              badged while the secret is there.
            </span>
          </label>
        </div>
        <p v-else-if="keychainAvailable" class="text-xs text-muted-foreground">
          The password is stored in your operating system's keychain, not in
          <code>OlapAssist.yaml</code>.
        </p>
        <!-- Certificate pinning (R5 P4c, ADR-0015). The fingerprint is shown
             first and pinned only on a second click, because that display step is
             where the user compares it with the server. -->
        <div class="space-y-2 rounded-md border p-3">
          <div class="flex items-center gap-2">
            <p class="text-xs font-medium">Certificate pinning</p>
            <Badge v-if="pinnedFingerprint" variant="secondary">Pinned</Badge>
          </div>
          <template v-if="isHttps">
            <p v-if="pinnedFingerprint" class="font-mono text-[11px] break-all">
              {{ pinnedFingerprint }}
            </p>
            <p v-else class="text-xs text-muted-foreground">
              Not pinned. This app trusts whatever the operating system trusts.
            </p>
            <p v-if="presentedFingerprint" class="font-mono text-[11px] break-all">
              {{ presentedFingerprint }}
            </p>
            <p v-if="pinNote" class="text-xs text-muted-foreground">{{ pinNote }}</p>
            <div class="flex flex-wrap items-center gap-2">
              <Button size="sm" variant="outline" :disabled="pinBusy" @click="showCertificate">
                Show certificate
              </Button>
              <Button
                v-if="presentedFingerprint"
                size="sm"
                :disabled="pinBusy"
                @click="pinCertificate"
              >
                Pin this certificate
              </Button>
              <Button v-if="pinnedFingerprint" size="sm" variant="outline" :disabled="pinBusy" @click="clearPin">
                Clear pin
              </Button>
            </div>
            <p class="text-xs text-muted-foreground">
              SHA-256 of the server's leaf certificate. Compare it with the server's
              own output (<code>openssl x509 -noout -fingerprint -sha256 -in cert.pem</code>)
              before pinning. A pin is checked in addition to the system trust
              store, and a changed certificate blocks the connection instead of
              being accepted.
            </p>
          </template>
          <p v-else class="text-xs text-muted-foreground">
            Pinning needs an <code>https://</code> server URL; this profile talks
            plaintext. A pin on a plaintext URL is refused rather than ignored, so
            use the server's TLS variant (docs/DEPLOYMENT.md) to pin.
          </p>
        </div>
        <div class="flex items-center gap-2">
          <Button @click="saveSettings" :disabled="testing">
            <Save class="mr-2 h-4 w-4" />
            Save & Test
          </Button>
          <Badge :variant="version && version !== 'unknown' ? 'default' : 'destructive'">
            {{ version && version !== 'unknown' ? 'Connected' : 'Disconnected' }}
          </Badge>
        </div>
      </div>
    </Card>

    <Card>
      <div class="p-4 border-b flex items-center gap-2">
        <FolderOpen class="h-5 w-5 text-primary" />
        <h2 class="font-medium">Log Folder</h2>
      </div>
      <div class="p-4 space-y-4">
        <div class="space-y-2">
          <Label for="logDir">Log directory</Label>
          <div class="flex items-center gap-1">
            <Input id="logDir" v-model="logDir" type="text" placeholder="<project>/logs or an absolute path" />
            <Button size="sm" class="h-8 px-2 text-xs" :disabled="savingLogDir" @click="saveLogDir">
              Save
            </Button>
          </div>
        </div>
        <p class="text-xs text-muted-foreground">
          Where `app.log.&lt;date&gt;` JSON lines are written. Resolution order:
          this setting → `ROLAP_LOG_DIR` env var → project folder's `logs/`
          → `%TEMP%\olap-assist`. Persisted to `OlapAssist.yaml`.
        </p>
        <div class="grid grid-cols-2 md:grid-cols-4 gap-4 text-xs">
          <div>
            <p class="text-muted-foreground">Current dir</p>
            <p class="font-mono truncate">{{ logDir || 'loading...' }}</p>
          </div>
          <div v-if="configuredLogDir">
            <p class="text-muted-foreground">From OlapAssist.yaml</p>
            <p class="font-mono truncate">{{ configuredLogDir }}</p>
          </div>
          <div v-if="projectRoot">
            <p class="text-muted-foreground">Project folder</p>
            <p class="font-mono truncate">{{ projectRoot }}</p>
          </div>
          <div v-if="projectLogDir">
            <p class="text-muted-foreground">Project logs dir</p>
            <p class="font-mono truncate">{{ projectLogDir }}</p>
          </div>
          <div v-if="tempDir">
            <p class="text-muted-foreground">Temp fallback</p>
            <p class="font-mono truncate">{{ tempDirSource }} → {{ tempDir }}</p>
          </div>
        </div>
      </div>
    </Card>

    <ExcelConnectionPanel
      :saved-server-url="savedServerUrl"
      :connected="version !== '' && version !== 'unknown'"
      :connection-error="connectionError"
      :has-credentials="hasServerCredentials"
      :active-database="activeDb"
    />

    <Card>
      <div class="p-4 border-b flex items-center gap-2">
        <Database class="h-5 w-5 text-primary" />
        <h2 class="font-medium">Status</h2>
      </div>
      <div class="p-4 space-y-4">
        <div class="grid grid-cols-2 md:grid-cols-4 gap-4">
          <div>
            <p class="text-sm text-muted-foreground">Version</p>
            <p class="font-mono text-lg">{{ version || 'Loading...' }}</p>
          </div>
          <div>
            <p class="text-sm text-muted-foreground">Backend</p>
            <p class="font-mono text-lg">{{ backend || 'Loading...' }}</p>
          </div>
          <div>
            <p class="text-sm text-muted-foreground">Databases</p>
            <p class="font-mono text-lg">{{ databases.length }}</p>
          </div>
          <div>
            <p class="text-sm text-muted-foreground">Saved queries</p>
            <p class="font-mono text-lg">{{ queriesExecuted }}</p>
          </div>
        </div>
        <div v-if="databases.length > 0" class="space-y-2">
          <p class="text-sm text-muted-foreground">Active Database</p>
          <div class="flex flex-wrap gap-2">
            <Badge v-for="db in databases" :key="db" :variant="db === activeDb ? 'default' : 'outline'">
              {{ db }}
            </Badge>
          </div>
        </div>
        <div class="pt-4 border-t flex items-center gap-2">
          <Button @click="testConnection" :disabled="testing" variant="outline">
            <RefreshCw class="mr-2 h-4 w-4" :class="{ 'animate-spin': testing }" />
            Save & Test
          </Button>
          <Button @click="reloadSchema" :disabled="dbLoading" variant="outline">
            <Database class="mr-2 h-4 w-4" />
            Reload Schema on Server
          </Button>
        </div>
      </div>
    </Card>

    <Card>
      <div class="p-4 border-b flex items-center gap-2">
        <Trash2 class="h-5 w-5 text-destructive" />
        <h2 class="font-medium text-destructive">Session</h2>
      </div>
      <div class="p-4">
        <p class="text-muted-foreground mb-4">Queries executed this session.</p>
        <Button @click="clearHistory" variant="destructive">
          <Trash2 class="mr-2 h-4 w-4" />
          Clear Query History
        </Button>
      </div>
    </Card>
    </div>
  </div>
</template>