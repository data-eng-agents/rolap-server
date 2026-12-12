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
  <div class="shrink-0 border-t p-1.5">
    <DropdownMenu v-model:open="open">
      <DropdownMenuTrigger as-child>
        <button class="flex w-full items-center gap-2.5 rounded-md px-1.5 py-1.5 text-left transition-colors hover:bg-sidebar-accent">
          <div class="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-primary text-[10px] font-bold text-primary-foreground">
            OR
          </div>
          <div class="min-w-0 flex-1 leading-tight">
            <div class="truncate text-xs font-medium">OLAP Reaver</div>
            <div class="text-[10px] text-fg-tertiary">v0.1.0 · local</div>
          </div>
          <ChevronsUpDown class="h-3.5 w-3.5 shrink-0 text-fg-tertiary" />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuPortal>
        <DropdownMenuContent align="start" :side-offset="6" class="z-50 w-56 overflow-hidden rounded-lg border bg-popover p-1 text-popover-foreground shadow-popover">
          <DropdownMenuLabel>
            <div class="flex items-center gap-2 px-1 py-1">
              <div class="flex h-7 w-7 items-center justify-center rounded-full bg-primary text-[10px] font-bold text-primary-foreground">
                OR
              </div>
              <div>
                <div class="text-xs font-medium">OLAP Reaver</div>
                <div class="text-[10px] text-fg-tertiary">v0.1.0</div>
              </div>
            </div>
          </DropdownMenuLabel>
          <DropdownMenuSeparator class="-mx-1 my-1 h-px bg-border" />
          <DropdownMenuItem
            v-for="item in menuItems"
            :key="item.label"
            @click="navigate(item.path)"
            class="relative flex cursor-pointer select-none items-center rounded-md px-2 py-1.5 text-xs outline-none transition-colors hover:bg-accent hover:text-accent-foreground"
          >
            <component :is="item.icon" class="mr-2 h-3.5 w-3.5 text-fg-tertiary" />
            <span>{{ item.label }}</span>
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenuPortal>
    </DropdownMenu>
  </div>
</template>
