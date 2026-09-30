<script setup lang="ts">
import { ref } from 'vue'
import { useRouter } from 'vue-router'
import { Settings, Database, Terminal, Server, Info, ChevronsUpDown } from '@lucide/vue'
import {
  DropdownMenuRoot as DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuPortal,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
} from 'reka-ui'

const router = useRouter()
const open = ref(false)

const menuItems = [
  { label: 'Settings', icon: Settings, path: '/settings' },
  { label: 'Connections', icon: Database, path: '/connections' },
  { label: 'Query Console', icon: Terminal, path: '/query' },
  { label: 'XMLA Explorer', icon: Server, path: '/xmla' },
  { label: 'About', icon: Info, path: '/settings' },
]

const navigate = (path: string) => {
  router.push(path)
  open.value = false
}
</script>

<template>
  <div class="border-t p-2">
    <DropdownMenu v-model:open="open">
      <DropdownMenuTrigger as-child>
        <button class="flex w-full items-center gap-3 rounded-lg px-3 py-2 text-sm font-medium transition-colors hover:bg-accent hover:text-accent-foreground">
          <div class="flex h-8 w-8 items-center justify-center rounded-full bg-primary text-primary-foreground text-xs font-bold">
            OA
          </div>
          <div class="flex-1 text-left">
            <div class="text-sm font-medium">OlapAssist</div>
            <div class="text-xs text-muted-foreground">v0.1.0</div>
          </div>
          <ChevronsUpDown class="h-4 w-4 text-muted-foreground" />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuPortal>
      <DropdownMenuContent align="start" :side-offset="4" class="z-50 w-56 overflow-hidden rounded-md border bg-popover p-1 text-popover-foreground shadow-md">
        <DropdownMenuLabel>
          <div class="flex items-center gap-2">
            <div class="flex h-8 w-8 items-center justify-center rounded-full bg-primary text-primary-foreground text-xs font-bold">
              OA
            </div>
            <div>
              <div class="text-sm font-medium">OlapAssist</div>
              <div class="text-xs text-muted-foreground">v0.1.0</div>
            </div>
          </div>
        </DropdownMenuLabel>
        <DropdownMenuSeparator />
        <DropdownMenuItem
          v-for="item in menuItems"
          :key="item.label"
          @click="navigate(item.path)"
          class="relative flex cursor-pointer select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none transition-colors hover:bg-accent hover:text-accent-foreground"
        >
          <component :is="item.icon" class="mr-2 h-4 w-4" />
          <span>{{ item.label }}</span>
        </DropdownMenuItem>
      </DropdownMenuContent>
      </DropdownMenuPortal>
    </DropdownMenu>
  </div>
</template>