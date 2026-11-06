/**
 * Keyboard shortcut registry for the OlapAssist shell.
 *
 * Pure, framework-free logic so it can be unit-tested under node:test without
 * a browser. The `useShortcuts()` composable wires a `useShortcuts` instance
 * to a real `window` keydown listener (see `src/composables/useShortcuts.ts`).
 *
 * WebView2 accelerators (Ctrl+R refresh, Ctrl+F find, Ctrl+S save, Ctrl+W
 * close) are registered as global shortcuts whose handlers call
 * `preventDefault()` so the WebView never navigates/reloads on them.
 */
export interface Shortcut {
  /** Key name as in `KeyboardEvent.key`, case-insensitive. */
  key: string
  ctrlKey?: boolean
  metaKey?: boolean // treated as ctrlKey
  shiftKey?: boolean
  altKey?: boolean
  /** Human-readable label shown in hints / command palette. */
  label: string
  description?: string
  handler: () => void
  /** When true the shortcut is ignored. */
  disabled?: boolean
  /** 'global' (always) or 'editor' (only when the Monaco editor has focus). */
  scope?: 'global' | 'editor'
}

/**
 * A registry of shortcuts. `match(e)` returns the single shortcut whose
 * modifiers+key exactly match the event, preferring the most specific match
 * (more modifier keys wins) when several match. Disabled shortcuts never
 * match.
 */
export class ShortcutRegistry {
  private shortcuts = new Map<string, Shortcut>()

  /** Register a shortcut and return an unregister function. */
  register(shortcut: Shortcut): () => void {
    this.shortcuts.set(shortcut.key.toLowerCase(), shortcut)
    return () => {
      this.shortcuts.delete(shortcut.key.toLowerCase())
    }
  }

  /** All registered shortcuts (for hints / command palette). */
  getAll(): Shortcut[] {
    return [...this.shortcuts.values()]
  }

  /**
   * Find the shortcut matching a keyboard event. Returns `null` when nothing
   * matches (including when the only candidate is disabled).
   */
  match(
    e: KeyboardEvent,
    opts: { editorFocused?: boolean } = {},
  ): Shortcut | null {
    const { editorFocused = false } = opts
    const candidates: Shortcut[] = []

    for (const s of this.shortcuts.values()) {
      if (s.disabled) continue
      if (s.scope === 'editor' && !editorFocused) continue
      if (s.scope === 'global' && editorFocused) continue
      if (
        s.key.toLowerCase() !== e.key.toLowerCase() ||
        !!s.ctrlKey !== (e.ctrlKey || e.metaKey) ||
        !!s.shiftKey !== e.shiftKey ||
        !!s.altKey !== e.altKey
      ) {
        continue
      }
      candidates.push(s)
    }

    if (candidates.length === 0) return null

    // Most specific match wins: more explicit modifier keys first.
    candidates.sort(
      (a, b) =>
        Number(!!b.ctrlKey) +
        Number(!!b.shiftKey) +
        Number(!!b.altKey) -
        (Number(!!a.ctrlKey) + Number(!!a.shiftKey) + Number(!!a.altKey)),
    )
    return candidates[0]
  }
}

/** The process-wide registry. All shell shortcuts register here. */
export const shortcuts = new ShortcutRegistry()
