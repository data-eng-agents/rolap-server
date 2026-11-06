/**
 * Reactive breakpoint watcher.
 *
 * Returns a ref that is `true` while `window.innerWidth` is below `threshold`.
 * Used for responsive rules such as "explorer collapses to overlay below
 * 1100 px" (spec §3.6 §8).
 */
import { ref, onMounted, onUnmounted } from 'vue'

export function useBreakpoint(threshold: number) {
  const below = ref(window.innerWidth < threshold)

  const onResize = () => {
    below.value = window.innerWidth < threshold
  }

  onMounted(() => window.addEventListener('resize', onResize))
  onUnmounted(() => window.removeEventListener('resize', onResize))

  return below
}
