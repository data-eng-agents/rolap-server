<script setup lang="ts">
import { ref, computed } from 'vue'
import {
  LayoutDashboard, Database, FileText, Terminal, Server, Settings, RefreshCw,
  Plus, Bug, GitBranch, List, PieChart, PanelLeftClose, PanelLeftOpen, Sparkles, Layers, ShieldCheck,
} from '@lucide/vue'
import { useRoute, useRouter } from 'vue-router'
import { useConnectionsStore, type Connection } from '@/stores/connections'
import { invoke } from '@/lib/tauri'
import { toast } from 'vue-sonner'
import SidebarFooter from '@/components/sidebar-footer.vue'

const route = useRoute()
const router = useRouter()
const props = defineProps<{ collapsed?: boolean }>()
const emit = defineEmits(['update:collapsed'])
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
  void router.push('/connections/new')
}

const navItems = [
  { label: 'Dashboard', icon: LayoutDashboard, path: '/' },
  { label: 'Setup Guide', icon: Sparkles, path: '/onboarding' },
  { label: 'Schema', icon: FileText, path: '/schema' },
  { label: 'Explorer', icon: GitBranch, path: '/explorer' },
  { label: 'Filter', icon: List, path: '/filter' },
  { label: 'Profile', icon: PieChart, path: '/profile' },
  { label: 'Query', icon: Terminal, path: '/query' },
  { label: 'XMLA', icon: Server, path: '/xmla' },
  { label: 'Lakehouse', icon: Layers, path: '/lakehouse' },
  { label: 'Logs', icon: Bug, path: '/logs' },
  { label: 'Plans & Licensing', icon: ShieldCheck, path: '/plans' },
  { label: 'Settings', icon: Settings, path: '/settings' },
]

const isActive = (path: string) =>
  path === '/' ? route.path === '/' : route.path === path || route.path.startsWith(`${path}/`)
</script>

<template>
  <aside
    class="flex shrink-0 flex-col border-r border-sidebar-border bg-sidebar transition-[width] duration-200"
    :class="collapsed ? 'w-[60px]' : 'w-[228px]'"
  >
    <!-- Brand -->
    <div class="flex h-12 shrink-0 items-center gap-2.5 px-3" :class="collapsed ? 'justify-center px-0' : ''">
      <div class="flex h-7 w-7 shrink-0 items-center justify-center rounded-md bg-primary text-primary-foreground">
        <svg viewBox="0 0 24 24" class="h-4 w-4" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <rect x="3" y="4" width="7" height="16" rx="1.5" />
          <rect x="14" y="4" width="7" height="9" rx="1.5" />
        </svg>
      </div>
      <div v-if="!collapsed" class="min-w-0 flex-1 leading-tight">
        <div class="truncate text-[13px] font-semibold tracking-tight text-foreground">OLAP Reaver</div>
        <div class="text-[9px] font-medium uppercase tracking-[0.16em] text-fg-tertiary">Studio</div>
      </div>
      <button
        v-if="!collapsed"
        @click="toggleCollapsed()"
        class="rounded-md p-1 text-fg-tertiary transition-colors hover:bg-sidebar-accent hover:text-foreground"
        aria-label="Collapse sidebar"
      >
        <PanelLeftClose class="h-3.5 w-3.5" />
      </button>
    </div>

    <!-- Navigation -->
    <nav class="min-h-0 flex-1 overflow-y-auto px-2 pb-2 pt-1">
      <div v-if="!collapsed" class="px-2 pb-1 pt-1 text-[10px] font-semibold uppercase tracking-[0.12em] text-fg-tertiary">
        Workspace
      </div>
      <router-link
        v-for="item in navItems"
        :key="item.path"
        :to="item.path"
        class="group relative my-px flex h-[30px] items-center gap-2.5 rounded-md px-2 text-[13px] transition-colors"
        :class="[
          isActive(item.path)
            ? 'bg-sidebar-accent font-medium text-foreground'
            : 'text-sidebar-foreground hover:bg-sidebar-accent/70 hover:text-foreground',
          collapsed ? 'justify-center px-0' : '',
        ]"
        :title="collapsed ? item.label : ''"
      >
        <span
          v-if="isActive(item.path)"
          class="absolute left-0 top-1.5 bottom-1.5 w-[2px] rounded-full bg-primary"
          aria-hidden="true"
        />
        <component :is="item.icon" class="h-[15px] w-[15px] shrink-0" :class="isActive(item.path) ? 'text-primary' : 'text-fg-tertiary'" />
        <span v-if="!collapsed" class="truncate">{{ item.label }}</span>
      </router-link>

      <!-- Connections -->
      <div class="mt-3 border-t pt-2">
        <div v-if="!collapsed" class="flex items-center justify-between px-2 pb-1">
          <router-link
            to="/connections"
            class="text-[10px] font-semibold uppercase tracking-[0.12em] text-fg-tertiary transition-colors hover:text-foreground"
          >
            Connections
          </router-link>
          <div class="flex items-center gap-0.5">
            <button
              @click="refreshConnections"
              class="rounded p-1 text-fg-tertiary transition-colors hover:bg-sidebar-accent hover:text-foreground"
              title="Refresh connections"
              aria-label="Refresh connections"
            >
              <RefreshCw class="h-3 w-3" />
            </button>
            <button
              @click="addConnection"
              class="rounded p-1 text-fg-tertiary transition-colors hover:bg-sidebar-accent hover:text-foreground"
              title="Add connection"
              aria-label="Add connection"
            >
              <Plus class="h-3 w-3" />
            </button>
          </div>
        </div>

        <div v-for="conn in connections" :key="conn.name" class="group flex items-center gap-1 rounded-md hover:bg-sidebar-accent/70">
          <button
            @click="setActive(conn.name)"
            class="flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 py-1.5 text-left"
            :class="collapsed ? 'justify-center px-0' : ''"
            :title="collapsed ? conn.name : `${conn.name} · ${conn.database}`"
          >
            <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="conn.active ? 'bg-success' : 'bg-fg-disabled'" />
            <Database v-if="!collapsed" class="h-3.5 w-3.5 shrink-0 text-fg-tertiary" />
            <span v-if="!collapsed" class="truncate text-xs" :class="conn.active ? 'font-medium text-foreground' : 'text-sidebar-foreground'">
              {{ conn.name }}
            </span>
          </button>
          <button
            v-if="!collapsed"
            @click="testConnection(conn)"
            class="mr-1 rounded p-1 text-fg-tertiary opacity-0 transition-opacity hover:bg-sidebar-accent hover:text-foreground group-hover:opacity-100 focus-visible:opacity-100"
            :title="`Test ${conn.name}`"
            :aria-label="`Test ${conn.name}`"
          >
            <RefreshCw v-if="testingName === conn.name" class="h-3 w-3 animate-spin" />
            <span v-else class="block h-1.5 w-1.5 rounded-full border border-current" />
          </button>
        </div>

        <div v-if="collapsed" class="mt-1 flex flex-col items-center gap-1">
          <button
            @click="toggleCollapsed()"
            class="rounded-md p-1.5 text-fg-tertiary transition-colors hover:bg-sidebar-accent hover:text-foreground"
            aria-label="Expand sidebar"
          >
            <PanelLeftOpen class="h-4 w-4" />
          </button>
        </div>
      </div>
    </nav>

    <SidebarFooter />
  </aside>
</template>
