/**
 * Truncate a string in the middle with an ellipsis, keeping the start and end
 * visible. Used for the tab bar's middle-ellipsis path display
 * (spec §3.6 §3).
 *
 * Pure function, unit-tested.
 */
export function truncateMiddle(text: string, maxLen: number): string {
  if (maxLen < 3) return text.slice(0, maxLen)
  if (text.length <= maxLen) return text

  const ellipsis = '…'
  const remaining = maxLen - ellipsis.length
  const startLen = Math.floor(remaining / 2)
  const endLen = remaining - startLen
  const start = text.slice(0, startLen)
  const end = text.slice(text.length - endLen)
  return start + ellipsis + end
}
