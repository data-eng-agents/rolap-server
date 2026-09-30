import { defineStore } from 'pinia'
import { ref } from 'vue'

export const useQueryStore = defineStore('query', () => {
  const history = ref<string[]>([])
  const currentMdx = ref('')
  const running = ref(false)

  const addToHistory = (mdx: string) => {
    history.value.unshift(mdx)
    if (history.value.length > 50) history.value.pop()
  }

  const clearHistory = () => {
    history.value = []
  }

  const setCurrentMdx = (mdx: string) => {
    currentMdx.value = mdx
  }

  const setRunning = (status: boolean) => {
    running.value = status
  }

  return {
    history,
    currentMdx,
    running,
    addToHistory,
    clearHistory,
    setCurrentMdx,
    setRunning,
  }
}, {
  persist: true,
})