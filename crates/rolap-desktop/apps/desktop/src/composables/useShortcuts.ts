/**
 * Wires the global `shortcuts` registry to a real `window` keydown listener.
 *
 * One instance per shell (mounted in `AppShell`). Components register their
 * shortcuts into the global `shortcuts` registry; this composable is the single
 * place that reads it, so there is one keydown listener, not one per page.
 *
 * WebView2 accelerators (Ctrl+R, Ctrl+F, Ctrl+S, Ctrl+W) call
 * `preventDefault()` so the WebView never navigates/reloads on them, per spec
 * §3.4 §10.
 */
import { onMounted, onUnmounted } from 'vue'
import { shortcuts } from '@/lib/shortcuts'

// Key combos the WebView would otherwise handle itself (navigation / find / save / close).
const PREVENT_DEFAULT_KEYS = new Set(['r', 'f', 's', 'w'])

export interface UseShortcutsOptions {
  /** Whether the Monaco editor currently has focus (scope-aware matching). */
  editorFocused?: () => boolean
  /** Optional callback for the command palette (Ctrl+K). */
  onCommandPalette?: () => void
}

export function useShortcuts(opts: UseShortcutsOptions = {}) {
  const { editorFocused = () => false, onCommandPalette } = opts

  // Register the shell's own shortcuts once.
  if (onCommandPalette) {
    shortcuts.register({
      key: 'k',
      ctrlKey: true,
      label: 'Command palette',
      handler: onCommandPalette,
      scope: 'global',
    })
  }

  const onKeydown = (e: KeyboardEvent) => {
    const match = shortcuts.match(e, { editorFocused: editorFocused() })
    if (!match) return

    // WebView2 accelerators must not navigate/reload the webview.
    if (match.ctrlKey && PREVENT_DEFAULT_KEYS.has(match.key.toLowerCase())) {
      e.preventDefault()
    }

    match.handler()
  }

  onMounted(() => window.addEventListener('keydown', onKeydown))
  onUnmounted(() => window.removeEventListener('keydown', onKeydown))

  return {
    /** All registered shortcuts, for rendering hints / the command palette. */
    shortcuts: shortcuts.getAll(),
    /** Register an additional shortcut at runtime. Returns an unregister fn. */
    register: shortcuts.register.bind(shortcuts),
  }
}
