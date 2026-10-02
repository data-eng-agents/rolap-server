<script setup lang="ts">
import { Check, ChevronRight } from '@lucide/vue'
import {
  DropdownMenuRoot,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuGroup,
  DropdownMenuPortal,
  DropdownMenuSub,
  DropdownMenuSubTrigger,
  DropdownMenuSubContent,
} from 'reka-ui'

/**
 * Written against reka-ui v2. The v1 names (`DropdownMenu` for the root and
 * `DropdownMenuShortcut`) no longer exist, so the old import resolved to
 * undefined and the menu could not render. Root is `DropdownMenuRoot`, and a
 * shortcut is just a right-aligned span - there is no component for it.
 *
 * Highlight/open state comes from reka-ui's `data-highlighted` and
 * `data-state` attributes rather than destructured slot props: v2's item slot
 * is empty, so `{ active, checked, open }` were all undefined at runtime and
 * the highlight styling never applied.
 */
interface DropdownMenuItemModel {
  label: string
  value?: string
  icon?: unknown
  shortcut?: string
  disabled?: boolean
  items?: DropdownMenuItemModel[]
}

interface DropdownMenuProps {
  items?: DropdownMenuItemModel[]
}

const props = defineProps<DropdownMenuProps>()

const ITEM_CLASS =
  'relative flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none transition-colors focus:bg-accent focus:text-accent-foreground data-[highlighted]:bg-accent data-[highlighted]:text-accent-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-50'
const SUB_TRIGGER_CLASS =
  'flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none transition-colors focus:bg-accent focus:text-accent-foreground data-[state=open]:bg-accent data-[state=open]:text-accent-foreground'
</script>

<template>
  <DropdownMenuRoot>
    <DropdownMenuTrigger as-child><slot name="trigger" /></DropdownMenuTrigger>
    <DropdownMenuPortal>
      <DropdownMenuContent
        class="z-50 min-w-[8rem] overflow-hidden rounded-md border bg-popover p-1 text-popover-foreground shadow-md data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2"
      >
        <slot />

        <template v-if="props.items">
          <DropdownMenuGroup v-for="item in props.items" :key="item.label">
            <DropdownMenuItem
              v-if="!item.items"
              :disabled="item.disabled"
              class="relative"
            >
              <div :class="ITEM_CLASS">
                <component :is="item.icon" v-if="item.icon" class="mr-2 h-4 w-4" />
                <span>{{ item.label }}</span>
                <span
                  v-if="item.shortcut"
                  class="ml-auto text-xs tracking-widest text-muted-foreground"
                >
                  {{ item.shortcut }}
                </span>
              </div>
            </DropdownMenuItem>

            <DropdownMenuSub v-else>
              <DropdownMenuSubTrigger>
                <div :class="SUB_TRIGGER_CLASS">
                  <component :is="item.icon" v-if="item.icon" class="mr-2 h-4 w-4" />
                  {{ item.label }}
                  <ChevronRight class="ml-auto h-4 w-4" />
                </div>
              </DropdownMenuSubTrigger>
              <DropdownMenuSubContent>
                <DropdownMenuGroup v-for="sub in item.items" :key="sub.label">
                  <DropdownMenuItem :disabled="sub.disabled" class="relative">
                    <div :class="ITEM_CLASS">
                      <component :is="sub.icon" v-if="sub.icon" class="mr-2 h-4 w-4" />
                      <span>{{ sub.label }}</span>
                      <span
                        v-if="sub.shortcut"
                        class="ml-auto text-xs tracking-widest text-muted-foreground"
                      >
                        {{ sub.shortcut }}
                      </span>
                      <Check class="ml-auto h-4 w-4" />
                    </div>
                  </DropdownMenuItem>
                </DropdownMenuGroup>
              </DropdownMenuSubContent>
            </DropdownMenuSub>
          </DropdownMenuGroup>
        </template>
      </DropdownMenuContent>
    </DropdownMenuPortal>
  </DropdownMenuRoot>
</template>