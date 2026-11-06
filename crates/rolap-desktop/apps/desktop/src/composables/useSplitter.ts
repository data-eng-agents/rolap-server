/**
 * Pointer-based splitter composable for the OlapAssist shell.
 *
 * Wires `src/lib/splitter.ts` geometry to pointer events: drag to resize,
 * double-click to reset, clamps to min/max. One window-level listener while
 * dragging so the split tracks the pointer even if it leaves the handle.
 *
 * Adapted from DataVu 03 §4: no HTML5 drag-and-drop (breaks in Tauri webview
 * on Windows), pointer-events based with clamp + keyboard/double-click reset.
 */
import { computed, onMounted, ref } from 'vue'
import {
  clampPosition,
  positionFromDelta,
  resetPosition,
  atEdge,
  type SplitterSpec,
} from '@/lib/splitter'

export function useSplitter(spec: SplitterSpec) {
  const position = ref(clampPosition(spec.default, spec))
  const dragging = ref(false)

  let startX = 0
  let startPosition = 0

  const edge = computed(() => atEdge(position.value, spec))

  const min = spec.minLead
  const max = spec.total - spec.minTrail

  const onPointerDown = (e: PointerEvent) => {
    dragging.value = true
    startX = e.clientX
    startPosition = position.value
    e.preventDefault()
    window.addEventListener('pointermove', onPointerMove)
    window.addEventListener('pointerup', onPointerUp)
    window.addEventListener('pointercancel', onPointerUp)
  }

  const onPointerMove = (e: PointerEvent) => {
    position.value = positionFromDelta(startX, e.clientX, startPosition, spec)
  }

  const onPointerUp = () => {
    dragging.value = false
    window.removeEventListener('pointermove', onPointerMove)
    window.removeEventListener('pointerup', onPointerUp)
    window.removeEventListener('pointercancel', onPointerUp)
  }

  const onDblClick = () => {
    position.value = resetPosition(spec)
  }

  onMounted(() => {
    // Ensure initial position is clamped to the spec range.
    position.value = clampPosition(spec.default, spec)
  })

  return {
    position,
    dragging,
    edge,
    min,
    max,
    onPointerDown,
    onDblClick,
  }
}
