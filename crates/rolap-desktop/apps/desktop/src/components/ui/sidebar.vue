<script setup lang="ts">
import { ref, computed } from 'vue'
import { ChevronLeft, ChevronRight, ChevronDown, ChevronUp, LayoutDashboard, Database, FileText, Terminal, Server, Settings, RefreshCw, Plus, Bug, GitBranch, List, PieChart } from '@lucide/vue'
import { useRoute } from 'vue-router'
import { useConnectionsStore, type Connection } from '@/stores/connections'
import { invoke } from '@/lib/tauri'
import { toast } from 'vue-sonner'
import SidebarFooter from '@/components/sidebar-footer.vue'

const route = useRoute()
const props = defineProps<{ collapsed?: boolean }>()
const emit = defineEmits(['update:collapsed'])
const connectionsOpen = ref(true)
const connStore = useConnectionsStore()

const selfCollapsed = ref(false)
/** Controlled by parent (responsive) when provided, otherwise self-managed. */
const collapsed = computed(() => props.collapsed ?? selfCollapsed.value)

const toggleCollapsed = () => {
  selfCollapsed.value = !selfCollapsed.value
  emit('update:collapsed', selfCollapsed.value)
}

const connections = computed(() => connStore.connections)
const testingName = computed(() => connStore.testingName)

const setActive = (name: string) => {
  connStore.setActive(name)
}

const testConnection = async (conn: Connection) => {
    connStore.testingName = conn.name
    try {
      // Through the shell, not `fetch()` from the WebView. The old version
      // bypassed the proxy config, hardcoded 8123 instead of using the
      // connection's own port, sent no credentials, and never reached the log.
      //
      // By name, not by argument: the shell looks the entry up in
      // OlapAssist.yaml, so the stored password stays in Rust and the probe
      // cannot drift from what is actually configured.
      await invoke('probe_database', { name: conn.name })
      toast.success('Connection OK', { description: conn.name })
    } catch (err: any) {
      toast.error('Connection failed', { description: String(err?.message ?? err) })
    } finally {
      connStore.testingName = null
    }
  }

const refreshConnections = () => {
  connStore.reload()
  toast.info('Connections refreshed')
}

const addConnection = () => {
  window.location.hash = '#/connections'
}

const navItems = [
  { label: 'Dashboard', icon: LayoutDashboard, path: '/' },
  { label: 'Schema', icon: FileText, path: '/schema' },
  { label: 'Explorer', icon: GitBranch, path: '/explorer' },
  { label: 'Filter', icon: List, path: '/filter' },
  { label: 'Profile', icon: PieChart, path: '/profile' },
  { label: 'Query', icon: Terminal, path: '/query' },
  { label: 'XMLA', icon: Server, path: '/xmla' },
  { label: 'Logs', icon: Bug, path: '/logs' },
  { label: 'Settings', icon: Settings, path: '/settings' },
]

const isActive = (path: string) => route.path.startsWith(path) && path !== '/'
</script>

<template>
  <aside class="flex-shrink-0 border-r bg-sidebar transition-all duration-300" :class="{ 'w-64': !collapsed, 'w-16': collapsed }">
    <div class="flex h-full flex-col">
      <div class="flex h-14 items-center justify-between border-b px-4" v-if="!collapsed">
        <h1 class="text-lg font-semibold">OlapAssist</h1>
        <button @click="toggleCollapsed()" class="p-1 rounded hover:bg-accent" aria-label="Collapse sidebar">
          <ChevronLeft class="h-4 w-4" />
        </button>
      </div>
      <div v-else class="flex h-14 items-center justify-center border-b">
        <button @click="toggleCollapsed()" class="p-1 rounded hover:bg-accent" aria-label="Expand sidebar">
          <ChevronRight class="h-4 w-4" />
        </button>
      </div>

      <nav class="flex-1 overflow-y-auto p-2 space-y-1">
        <router-link
          v-for="item in navItems"
          :key="item.path"
          :to="item.path"
          class="flex items-center gap-3 rounded-lg px-3 py-2 text-sm font-medium transition-colors hover:bg-accent hover:text-accent-foreground"
          :class="{ 'bg-accent text-accent-foreground': isActive(item.path), 'text-sidebar-foreground': !isActive(item.path), 'justify-center px-2': collapsed }"
          :title="collapsed ? item.label : ''"
        >
          <component :is="item.icon" class="h-4 w-4 flex-shrink-0" />
          <span v-if="!collapsed">{{ item.label }}</span>
        </router-link>

        <div class="pt-2">
          <div
            class="flex w-full items-center gap-3 rounded-lg px-3 py-2 text-sm font-medium transition-colors hover:bg-accent hover:text-accent-foreground"
            :class="{ 'bg-accent text-accent-foreground': route.path.startsWith('/connections'), 'text-sidebar-foreground': !route.path.startsWith('/connections'), 'justify-center px-2': collapsed }"
          >
            <router-link v-if="collapsed" to="/connections" class="flex items-center justify-center" title="Connections" @click.stop>
              <Database class="h-4 w-4 flex-shrink-0" />
            </router-link>
            <template v-else>
              <Database class="h-4 w-4 flex-shrink-0" />
              <router-link to="/connections" class="flex-1 text-left" @click.stop>
                Connections
              </router-link>
              <button @click.stop="connectionsOpen = !connectionsOpen" class="p-0.5 rounded hover:bg-accent" :title="connectionsOpen ? 'Collapse' : 'Expand'">
                <ChevronDown v-if="connectionsOpen" class="h-3 w-3" />
                <ChevronUp v-else class="h-3 w-3" />
              </button>
            </template>
          </div>

          <div v-if="connectionsOpen && !collapsed" class="mt-1">
            <div class="flex items-center justify-between px-3 py-1">
              <span class="text-xs font-medium text-muted-foreground">Connections</span>
              <div class="flex gap-0.5">
                <button @click="refreshConnections" class="rounded p-1 hover:bg-accent" title="Refresh">
                  <RefreshCw class="h-3 w-3" />
                </button>
                <button @click="addConnection" class="rounded p-1 hover:bg-accent" title="Add connection">
                  <Plus class="h-3 w-3" />
                </button>
              </div>
            </div>

            <div v-for="conn in connections" :key="conn.name" class="group flex items-center gap-2 rounded-md px-2 py-1.5 hover:bg-accent">
                <button
                  @click="setActive(conn.name)"
                  class="flex flex-1 items-center gap-2 text-left"
                >
                  <div class="h-1.5 w-1.5 rounded-full" :class="conn.active ? 'bg-success' : 'bg-fg-disabled'" />
                  <Database class="h-3.5 w-3.5 text-muted-foreground" />
                  <span class="truncate text-sm" :class="conn.active ? 'font-medium' : ''">{{ conn.name }}</span>
                </button>
                <button
                  @click="testConnection(conn)"
                  class="rounded p-1 opacity-0 group-hover:opacity-100 hover:bg-accent"
                  :title="'Test connection'"
                >
                  <RefreshCw v-if="testingName === conn.name" class="h-3 w-3 animate-spin" />
                  <span v-else class="text-xs">T</span>
                </button>
            </div>
          </div>

          <div v-if="connectionsOpen && collapsed" class="mt-1 space-y-0.5">
            <button
              v-for="conn in connections"
              :key="conn.name"
              @click="setActive(conn.name)"
              class="flex w-full items-center justify-center rounded px-2 py-1.5 transition-colors hover:bg-accent"
              :title="conn.name"
            >
              <div class="h-1.5 w-1.5 rounded-full" :class="conn.active ? 'bg-success' : 'bg-fg-disabled'" />
            </button>
          </div>
        </div>
      </nav>

      <SidebarFooter />
    </div>
  </aside>
</template>