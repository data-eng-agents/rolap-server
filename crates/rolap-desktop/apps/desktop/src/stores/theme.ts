import { defineStore } from 'pinia'
import { ref, watch } from 'vue'

export type ThemeMode = 'light' | 'dark' | 'system'
export type ContentLayout = 'centered' | 'full'

export const useThemeStore = defineStore('theme', () => {
  const mode = ref<ThemeMode>('system')
  const accentColor = ref('stone')
  const radius = ref('0.5')
  const contentLayout = ref<ContentLayout>('full')

  const saved = localStorage.getItem('olapassist_theme')
  if (saved) {
    try {
      const parsed = JSON.parse(saved)
      if (parsed.mode) mode.value = parsed.mode
      if (parsed.accentColor) accentColor.value = parsed.accentColor
      if (parsed.radius) radius.value = parsed.radius
      if (parsed.contentLayout) contentLayout.value = parsed.contentLayout
    } catch {}
  }

  watch([mode, accentColor, radius, contentLayout], () => {
    localStorage.setItem('olapassist_theme', JSON.stringify({
      mode: mode.value,
      accentColor: accentColor.value,
      radius: radius.value,
      contentLayout: contentLayout.value,
    }))
  }, { deep: true })

  const setMode = (m: ThemeMode) => { mode.value = m }
  const setAccentColor = (c: string) => { accentColor.value = c }
  const setRadius = (r: string) => { radius.value = r }
  const setContentLayout = (l: ContentLayout) => { contentLayout.value = l }

  return {
    mode,
    accentColor,
    radius,
    contentLayout,
    setMode,
    setAccentColor,
    setRadius,
    setContentLayout,
  }
}, {
  persist: true,
})