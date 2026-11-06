import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { type Density, DEFAULT_DENSITY } from '@/lib/density'

export type ThemeMode = 'light' | 'dark' | 'system'
export type ContentLayout = 'centered' | 'full'

export const useThemeStore = defineStore('theme', () => {
  const mode = ref<ThemeMode>('system')
  const accentColor = ref('stone')
  const radius = ref('0.5')
  const contentLayout = ref<ContentLayout>('full')
  const density = ref<Density>(DEFAULT_DENSITY)

  const saved = localStorage.getItem('olapassist_theme')
  if (saved) {
    try {
      const parsed = JSON.parse(saved)
      if (parsed.mode) mode.value = parsed.mode
      if (parsed.accentColor) accentColor.value = parsed.accentColor
      if (parsed.radius) radius.value = parsed.radius
      if (parsed.contentLayout) contentLayout.value = parsed.contentLayout
      if (parsed.density && ['compact', 'standard', 'comfortable'].includes(parsed.density)) {
        density.value = parsed.density as Density
      }
    } catch {}
  }

  watch([mode, accentColor, radius, contentLayout, density], () => {
    localStorage.setItem('olapassist_theme', JSON.stringify({
      mode: mode.value,
      accentColor: accentColor.value,
      radius: radius.value,
      contentLayout: contentLayout.value,
      density: density.value,
    }))
  }, { deep: true })

  const setMode = (m: ThemeMode) => { mode.value = m }
  const setAccentColor = (c: string) => { accentColor.value = c }
  const setRadius = (r: string) => { radius.value = r }
  const setContentLayout = (l: ContentLayout) => { contentLayout.value = l }
  const setDensity = (d: Density) => { density.value = d }

  return {
    mode,
    accentColor,
    radius,
    contentLayout,
    density,
    setMode,
    setAccentColor,
    setRadius,
    setContentLayout,
    setDensity,
  }
}, {
  persist: true,
})