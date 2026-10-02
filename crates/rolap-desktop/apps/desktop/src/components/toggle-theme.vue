<script setup lang="ts">
import { ref } from 'vue'
import { Sun, Moon, Monitor, Check } from '@lucide/vue'
import { useThemeStore, type ThemeMode } from '@/stores/theme'
import {
  DropdownMenuRoot as DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuPortal,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
} from 'reka-ui'

const themeStore = useThemeStore()
const open = ref(false)

const modes: { value: ThemeMode; label: string; icon: any }[] = [
  { value: 'light', label: 'Light', icon: Sun },
  { value: 'dark', label: 'Dark', icon: Moon },
  { value: 'system', label: 'System', icon: Monitor },
]

// reka-ui types the radio group's update payload as AcceptableValue (string |
// number | boolean | object), not as the store's ThemeMode. Narrow it here
// rather than widening ThemeMode, so a bad value cannot reach the store.
const setMode = (value: unknown) => {
  if (typeof value === 'string') {
    themeStore.setMode(value as ThemeMode)
    open.value = false
  }
}
</script>

<template>
  <DropdownMenu v-model:open="open">
    <DropdownMenuTrigger as-child>
      <button class="inline-flex h-9 w-9 items-center justify-center rounded-md text-sm font-medium transition-colors hover:bg-accent hover:text-accent-foreground">
        <Sun class="h-4 w-4 rotate-0 scale-100 transition-all dark:-rotate-90 dark:scale-0" />
        <Moon class="absolute h-4 w-4 rotate-90 scale-0 transition-all dark:rotate-0 dark:scale-100" />
        <span class="sr-only">Toggle theme</span>
      </button>
    </DropdownMenuTrigger>
    <DropdownMenuPortal>
      <DropdownMenuContent align="end" :side-offset="4" class="z-50 w-40 overflow-hidden rounded-md border bg-popover p-1 text-popover-foreground shadow-md">
        <DropdownMenuLabel class="px-2 py-1.5 text-sm font-semibold">Theme</DropdownMenuLabel>
        <DropdownMenuSeparator class="-mx-1 my-1 h-px bg-border" />
        <DropdownMenuRadioGroup :modelValue="themeStore.mode" @update:modelValue="setMode">
          <DropdownMenuRadioItem v-for="m in modes" :key="m.value" :value="m.value" class="relative flex cursor-pointer select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none transition-colors hover:bg-accent hover:text-accent-foreground">
            <component :is="m.icon" class="mr-2 h-4 w-4" />
            <span>{{ m.label }}</span>
            <Check v-if="themeStore.mode === m.value" class="ml-auto h-4 w-4" />
          </DropdownMenuRadioItem>
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenuPortal>
  </DropdownMenu>
</template>