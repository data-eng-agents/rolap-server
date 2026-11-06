<script setup lang="ts">
import { Check, ChevronDown, Database, Settings2 } from '@lucide/vue'
import { onMounted } from 'vue'
import { useRouter } from 'vue-router'
import { useConnectionsStore } from '@/stores/connections'
import {
  DropdownMenuRoot as DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuPortal,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuItem,
} from 'reka-ui'

const router = useRouter()
const connStore = useConnectionsStore()

// The list comes from `OlapAssist.yaml` over an async command, so it is empty
// until it is asked for. This picker is in the header and renders on every page.
onMounted(() => connStore.ensureLoaded())

const manage = () => {
  router.push('/connections')
}
</script>

<template>
  <DropdownMenu>
    <DropdownMenuTrigger as-child>
      <button
        class="flex h-9 items-center gap-2 rounded-md border border-input bg-background px-3 text-sm transition-colors hover:bg-accent"
        :title="connStore.activeConnection ? `${connStore.activeConnection.host}:${connStore.activeConnection.port}/${connStore.activeConnection.database}` : 'No connection'"
      >
        <span class="h-1.5 w-1.5 flex-shrink-0 rounded-full" :class="connStore.activeConnection ? 'bg-success' : 'bg-fg-disabled'" />
        <Database class="h-4 w-4 text-muted-foreground" />
        <span class="max-w-40 truncate font-medium">{{ connStore.activeConnection?.name || 'No connection' }}</span>
        <ChevronDown class="h-3.5 w-3.5 text-muted-foreground" />
      </button>
    </DropdownMenuTrigger>
    <DropdownMenuPortal>
      <DropdownMenuContent align="start" :side-offset="4" class="z-50 w-64 overflow-hidden rounded-md border bg-popover p-1 text-popover-foreground shadow-md">
        <DropdownMenuLabel class="px-2 py-1.5 text-sm font-semibold">Active connection</DropdownMenuLabel>
        <DropdownMenuSeparator class="-mx-1 my-1 h-px bg-border" />
        <DropdownMenuItem
          v-for="conn in connStore.connections"
          :key="conn.name"
          @click="connStore.setActive(conn.name)"
          class="relative flex cursor-pointer select-none items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-none transition-colors hover:bg-accent hover:text-accent-foreground"
        >
          <span class="h-1.5 w-1.5 flex-shrink-0 rounded-full" :class="conn.active ? 'bg-success' : 'bg-fg-disabled'" />
          <span class="flex-1 truncate">{{ conn.name }}</span>
          <span class="truncate text-xs text-muted-foreground">{{ conn.database }}</span>
          <Check v-if="conn.active" class="h-4 w-4 flex-shrink-0" />
        </DropdownMenuItem>
        <DropdownMenuSeparator class="-mx-1 my-1 h-px bg-border" />
        <DropdownMenuItem
          @click="manage"
          class="relative flex cursor-pointer select-none items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-none transition-colors hover:bg-accent hover:text-accent-foreground"
        >
          <Settings2 class="h-4 w-4" />
          <span>Manage connections...</span>
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenuPortal>
  </DropdownMenu>
</template>