<script setup lang="ts">
import { ref, onMounted, watch } from 'vue'
import { Server, Database, Save, RefreshCw, Trash2 } from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import Badge from '@/components/ui/badge.vue'
import { useToast } from '@/composables/useToast'
import { invoke } from '@/lib/tauri'
import { useServerStore } from '@/stores/server'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import type {} from 'vue'

const serverStore = useServerStore()
const toast = useToast()

const serverUrl = ref(serverStore.url)
const testing = ref(false)
const dbLoading = ref(false)
const databases = ref<string[]>([])
const activeDb = ref('')
const queriesExecuted = ref(0)
const version = ref('')
const backend = ref('')

const saveSettings = async () => {
  try {
    await invoke('set_server_settings', { url: serverUrl.value })
    serverStore.setUrl(serverUrl.value)
    toast.success('Saved')
    await testConnection()
  } catch {
    toast.error('Error')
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
    }>('get_server_settings', {})

    databases.value = res.databases ?? []
    activeDb.value = res.active_db || ''

    try {
      const info = await invoke<Record<string, unknown>>('get_server_info', {})
      version.value = String(info.version ?? info.server_version ?? 'unknown')
      backend.value = String(info.backend ?? info.engine ?? 'unknown')
    } catch {
      version.value = 'unknown'
      backend.value = 'unknown'
    }
    toast.success('Connected')
  } catch {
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

const clearHistory = () => {
  localStorage.removeItem('olapassist_query_history')
  toast.success('History cleared')
}

onMounted(() => {
  testConnection()
  const saved = localStorage.getItem('olapassist_query_history')
  if (saved) {
    queriesExecuted.value = JSON.parse(saved).length
  }
  syncBreadcrumbs()
})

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
  <div class="space-y-6 max-w-3xl">
    <div>
      <h1 class="text-3xl font-bold tracking-tight">Settings</h1>
      <p class="text-muted-foreground">The XMLA endpoint this app talks to.</p>
    </div>

    <Card>
      <div class="p-4 border-b flex items-center gap-2">
        <Server class="h-5 w-5 text-primary" />
        <h2 class="font-medium">OlapAssistServer</h2>
      </div>
      <div class="p-4 space-y-4">
        <div class="space-y-2">
          <Label for="serverUrl">Server URL</Label>
          <Input id="serverUrl" v-model="serverUrl" type="url" placeholder="http://localhost:8081" />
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
</template>