/**
 * Pure splitter geometry for the OlapAssist shell.
 *
 * Framework-free so it can be unit-tested under node:test. The
 * `useSplitter()` composable (`src/composables/useSplitter.ts`) wires this to
 * pointer events. Adapted from DataVu 03 §4: pointer-based, clamps to min/max,
 * double-click resets to default.
 */
export interface SplitterSpec {
  /** Total available width (px). */
  total: number
  /** Minimum width of the first (leading) pane (px). */
  minLead: number
  /** Minimum width of the second (trailing) pane (px). */
  minTrail: number
  /** Default split position (px from leading edge). */
  default: number
}

/** Clamp a split position to the valid [minLead, total - minTrail] range. */
export function clampPosition(position: number, spec: SplitterSpec): number {
  const min = spec.minLead
  const max = spec.total - spec.minTrail
  return Math.min(Math.max(position, min), max)
}

/** Compute the new split position from a pointer delta. */
export function positionFromDelta(
  startX: number,
  currentX: number,
  startPosition: number,
  spec: SplitterSpec,
): number {
  return clampPosition(startPosition + (currentX - startX), spec)
}

/** Reset position to the default (double-click behaviour). */
export function resetPosition(spec: SplitterSpec): number {
  return clampPosition(spec.default, spec)
}

/** Whether a position is at either clamp edge (for visual / a11y hints). */
export function atEdge(position: number, spec: SplitterSpec): 'none' | 'min' | 'max' {
  const min = spec.minLead
  const max = spec.total - spec.minTrail
  if (position <= min) return 'min'
  if (position >= max) return 'max'
  return 'none'
}
