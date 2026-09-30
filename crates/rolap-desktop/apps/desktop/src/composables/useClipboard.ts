import { ref } from 'vue'

const copied = ref(false)

export function useClipboard() {
  async function copy(text: string): Promise<boolean> {
    try {
      await navigator.clipboard.writeText(text)
      copied.value = true
      setTimeout(() => (copied.value = false), 1500)
      return true
    } catch {
      return false
    }
  }

  return { copy, copied }
}
