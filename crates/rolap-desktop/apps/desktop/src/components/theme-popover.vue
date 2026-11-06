<script setup lang="ts">
import { ref } from 'vue'
import { Paintbrush, Check } from '@lucide/vue'
import { useThemeStore, type ContentLayout } from '@/stores/theme'
import type { Density } from '@/lib/density'
import {
  PopoverRoot as Popover,
  PopoverTrigger,
  PopoverPortal,
  PopoverContent,
} from 'reka-ui'

const themeStore = useThemeStore()
const open = ref(false)

const accentColors = [
  { name: 'stone', class: 'bg-stone-500' },
  { name: 'red', class: 'bg-red-500' },
  { name: 'orange', class: 'bg-orange-500' },
  { name: 'green', class: 'bg-green-500' },
  { name: 'blue', class: 'bg-blue-500' },
  { name: 'violet', class: 'bg-violet-500' },
]

const radii = [
  { label: '0', value: '0' },
  { label: '0.3', value: '0.3' },
  { label: '0.5', value: '0.5' },
  { label: '0.75', value: '0.75' },
  { label: '1', value: '1' },
]

const layouts: { value: ContentLayout; label: string }[] = [
  { value: 'full', label: 'Full width' },
  { value: 'centered', label: 'Centered' },
]

const densities: { value: Density; label: string }[] = [
  { value: 'compact', label: 'Compact' },
  { value: 'standard', label: 'Standard' },
  { value: 'comfortable', label: 'Comfortable' },
]

const setAccent = (color: string) => {
  themeStore.setAccentColor(color)
  document.documentElement.style.setProperty('--primary', `var(--${color}-500)`)
}

  // The store action is setContentLayout, not setLayout - the old name did not
  // exist, so choosing a layout threw instead of applying it.
  const setLayout = (layout: ContentLayout) => {
    themeStore.setContentLayout(layout)
  }

const setDensity = (d: Density) => {
  themeStore.setDensity(d)
}
</script>

<template>
  <Popover v-model:open="open">
    <PopoverTrigger as-child>
      <button class="inline-flex h-9 w-9 items-center justify-center rounded-md text-sm font-medium transition-colors hover:bg-accent hover:text-accent-foreground">
        <Paintbrush class="h-4 w-4" />
        <span class="sr-only">UI Settings</span>
      </button>
    </PopoverTrigger>
    <PopoverPortal>
    <PopoverContent align="end" :side-offset="4" class="z-50 w-72 rounded-md border bg-popover p-4 text-popover-foreground shadow-md outline-none">
      <div class="space-y-4">
        <div>
          <h4 class="mb-2 text-sm font-medium">Accent Color</h4>
          <div class="flex gap-2">
            <button
              v-for="color in accentColors"
              :key="color.name"
              @click="setAccent(color.name)"
              class="h-6 w-6 rounded-full flex items-center justify-center"
              :class="color.class"
            >
              <Check v-if="themeStore.accentColor === color.name" class="h-3 w-3 text-white" />
            </button>
          </div>
        </div>

        <div>
          <h4 class="mb-2 text-sm font-medium">Corner Radius</h4>
          <div class="flex gap-1">
            <button
              v-for="r in radii"
              :key="r.value"
              @click="themeStore.setRadius(r.value)"
              class="flex-1 rounded-md border px-2 py-1 text-xs transition-colors hover:bg-accent"
              :class="themeStore.radius === r.value ? 'border-primary bg-accent' : 'border-input'"
            >
              {{ r.label }}
            </button>
          </div>
        </div>

        <div>
          <h4 class="mb-2 text-sm font-medium">Content Layout</h4>
          <div class="flex gap-1">
            <button
              v-for="l in layouts"
              :key="l.value"
              @click="setLayout(l.value)"
              class="flex-1 rounded-md border px-2 py-1 text-xs transition-colors hover:bg-accent"
              :class="themeStore.contentLayout === l.value ? 'border-primary bg-accent' : 'border-input'"
            >
              {{ l.label }}
            </button>
          </div>
        </div>

        <div>
          <h4 class="mb-2 text-sm font-medium">Density</h4>
          <div class="flex gap-1">
            <button
              v-for="d in densities"
              :key="d.value"
              @click="setDensity(d.value)"
              class="flex-1 rounded-md border px-2 py-1 text-xs transition-colors hover:bg-accent"
              :class="themeStore.density === d.value ? 'border-primary bg-accent' : 'border-input'"
            >
              {{ d.label }}
            </button>
          </div>
        </div>
      </div>
    </PopoverContent>
    </PopoverPortal>
  </Popover>
</template>