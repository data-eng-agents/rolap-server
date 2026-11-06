import { ref, watch, onMounted } from 'vue'
import { useThemeStore } from '@/stores/theme'

export function useTheme() {
  const themeStore = useThemeStore()
  const systemDark = ref(false)

  const applyTheme = () => {
    const isDark = themeStore.mode === 'dark' ||
      (themeStore.mode === 'system' && systemDark.value)
    document.documentElement.classList.toggle('dark', isDark)
    document.documentElement.style.setProperty('--radius', `${themeStore.radius}rem`)
    document.documentElement.dataset.density = themeStore.density
  }

  const updateSystemPreference = () => {
    if (window.matchMedia) {
      systemDark.value = window.matchMedia('(prefers-color-scheme: dark)').matches
    }
  }

  onMounted(() => {
    updateSystemPreference()
    if (window.matchMedia) {
      window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', (e) => {
        systemDark.value = e.matches
        applyTheme()
      })
    }
    applyTheme()
  })

  watch(() => themeStore.mode, applyTheme)
  watch(() => themeStore.radius, applyTheme)
  watch(() => themeStore.density, applyTheme)

  return { applyTheme }
}