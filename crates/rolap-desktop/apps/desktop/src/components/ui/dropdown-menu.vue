<script setup lang="ts">
import { Check, ChevronRight } from '@lucide/vue'
import { DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuShortcut, DropdownMenuGroup, DropdownMenuPortal, DropdownMenuSub, DropdownMenuSubTrigger, DropdownMenuSubContent } from 'reka-ui'
interface DropdownMenuProps { items?: Array<{ label: string; value?: string; icon?: any; shortcut?: string; disabled?: boolean; items?: any[] }> }
const props = defineProps<DropdownMenuProps>()
</script>
<template>
  <DropdownMenu>
    <DropdownMenuTrigger as-child><slot name="trigger" /></DropdownMenuTrigger>
    <DropdownMenuPortal>
      <DropdownMenuContent class="z-50 min-w-[8rem] overflow-hidden rounded-md border bg-popover p-1 text-popover-foreground shadow-md data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2">
        <slot />
        <template v-if="props.items">
          <DropdownMenuGroup v-for="item in props.items" :key="item.label">
            <DropdownMenuItem v-if="!item.items" :disabled="item.disabled" :inset="item.icon"><template #default="{ active, checked }"><span class="relative flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none transition-colors focus:bg-accent focus:text-accent-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-50" :class="{ 'bg-accent text-accent-foreground': active }"><template v-if="item.icon"><component :is="item.icon" class="mr-2 h-4 w-4" /></template><span>{{ item.label }}</span><template v-if="item.shortcut"><DropdownMenuShortcut>{{ item.shortcut }}</DropdownMenuShortcut></template><Check class="ml-auto h-4 w-4" v-if="checked" /></span></template></DropdownMenuItem>
            <DropdownMenuSub v-else><DropdownMenuSubTrigger :inset="item.icon"><template #default="{ open }"><span class="flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none transition-colors focus:bg-accent focus:text-accent-foreground data-[state=open]:bg-accent data-[state=open]:text-accent-foreground" :class="{ 'bg-accent text-accent-foreground': open }"><template v-if="item.icon"><component :is="item.icon" class="mr-2 h-4 w-4" /></template>{{ item.label }}<ChevronRight class="ml-auto h-4 w-4" /></span></template></DropdownMenuSubTrigger><DropdownMenuSubContent><DropdownMenuGroup v-for="sub in item.items" :key="sub.label"><DropdownMenuItem :disabled="sub.disabled" :inset="sub.icon"><template #default="{ active, checked }"><span class="relative flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none transition-colors focus:bg-accent focus:text-accent-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-50" :class="{ 'bg-accent text-accent-foreground': active }"><template v-if="sub.icon"><component :is="sub.icon" class="mr-2 h-4 w-4" /></template><span>{{ sub.label }}</span><Check class="ml-auto h-4 w-4" v-if="checked" /></span></template></DropdownMenuItem></DropdownMenuGroup></DropdownMenuSubContent></DropdownMenuSub>
          </DropdownMenuGroup>
        </template>
      </DropdownMenuContent>
    </DropdownMenuPortal>
  </DropdownMenu>
</template>