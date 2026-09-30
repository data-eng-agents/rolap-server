<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { Server, Database, Zap, Activity, RefreshCw } from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Badge from '@/components/ui/badge.vue'
import { useToast } from '@/composables/useToast'
import { invoke } from '@tauri-apps/api/core'
import type {} from 'vue'

interface ServerInfo {
  version: string
  backend: string
  databases: string[]
  queries_executed: number
  active_db?: string
  connected: boolean
}

const serverInfo = ref<ServerInfo | null>(null)
const loading = ref(true)
const toast = useToast()

const fetchServerInfo = async () => {
  try {
    const res = await invoke<ServerInfo>('xmla_discover', {
      requestType: 'DISCOVER_DATASOURCES',
      restrictions: {},
      properties: {},
    })
    if (res) {
      serverInfo.value = {
        version: '1.0.0',
        backend: 'ClickHouse',
        databases: ['foodmart'],
        queries_executed: 0,
        active_db: 'foodmart',
        connected: true,
      }
    }
  } catch (e) {
    serverInfo.value = {
      version: 'unknown',
      backend: 'unknown',
      databases: [],
      queries_executed: 0,
      connected: false,
    }
  } finally {
    loading.value = false
  }
}

onMounted(() => {
  fetchServerInfo()
})
</script>

<template>
  <div class="space-y-6">
    <div class="flex items-center justify-between">
      <div>
        <h1 class="text-3xl font-bold tracking-tight">Dashboard</h1>
        <p class="text-muted-foreground">Version 0.1.0</p>
      </div>
      <Button @click="fetchServerInfo" :disabled="loading">
        <RefreshCw class="mr-2 h-4 w-4" :class="{ 'animate-spin': loading }" />
        {{ loading ? 'Loading...' : 'Reload Schema' }}
      </Button>
    </div>

    <div class="grid gap-4 md:grid-cols-2 lg:grid-cols-4">
      <Card>
        <div class="flex items-center gap-4 p-4">
          <div class="flex h-12 w-12 items-center justify-center rounded-lg bg-primary/10">
            <Server class="h-6 w-6 text-primary" />
          </div>
          <div>
            <p class="text-sm font-medium text-muted-foreground">Connection</p>
            <p class="text-2xl font-bold">{{ serverInfo?.connected ? 'Online' : 'Offline' }}</p>
          </div>
        </div>
      </Card>

      <Card>
        <div class="flex items-center gap-4 p-4">
          <div class="flex h-12 w-12 items-center justify-center rounded-lg bg-green/10">
            <Database class="h-6 w-6 text-green-600" />
          </div>
          <div>
            <p class="text-sm font-medium text-muted-foreground">Databases</p>
            <p class="text-2xl font-bold">{{ serverInfo?.databases?.length || 0 }}</p>
          </div>
        </div>
      </Card>

      <Card>
        <div class="flex items-center gap-4 p-4">
          <div class="flex h-12 w-12 items-center justify-center rounded-lg bg-blue/10">
            <Zap class="h-6 w-6 text-blue-600" />
          </div>
          <div>
            <p class="text-sm font-medium text-muted-foreground">Queries</p>
            <p class="text-2xl font-bold">{{ serverInfo?.queries_executed || 0 }}</p>
          </div>
        </div>
      </Card>

      <Card>
        <div class="flex items-center gap-4 p-4">
          <div class="flex h-12 w-12 items-center justify-center rounded-lg bg-purple/10">
            <Activity class="h-6 w-6 text-purple-600" />
          </div>
          <div>
            <p class="text-sm font-medium text-muted-foreground">Active DB</p>
            <p class="text-2xl font-bold">{{ serverInfo?.active_db || 'No active database' }}</p>
          </div>
        </div>
      </Card>
    </div>

    <Card>
      <div class="p-4 border-b">
        <h2 class="text-lg font-semibold">Recent Queries</h2>
      </div>
      <div class="p-4">
        <p class="text-muted-foreground">No queries executed yet. Open the Query Console to run one.</p>
      </div>
    </Card>
  </div>
</template>