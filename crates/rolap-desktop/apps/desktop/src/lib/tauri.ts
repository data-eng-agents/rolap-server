import { invoke as tauriInvoke } from '@tauri-apps/api/core'
import { clientEventDispatcher } from './events.ts'
import { formatLogForBridge, logger } from './logger.ts'

export const TAURI_UNAVAILABLE_MESSAGE =
  'Desktop IPC bridge is unavailable (running in browser preview outside Tauri).'

/**
 * True only when running inside the Tauri WebView (or E2E mock) where
 * `window.__TAURI_INTERNALS__.invoke` exists.
 */
export function isTauriRuntime(): boolean {
  if (typeof window === 'undefined') return false
  const internals = (window as unknown as { __TAURI_INTERNALS__?: { invoke?: unknown } })
    .__TAURI_INTERNALS__
  return typeof internals?.invoke === 'function'
}

clientEventDispatcher.setBridgeSink((ev) => {
  if (!isTauriRuntime() || (ev.status === 'ok' && ev.category === 'ipc')) return
  if (ev.eventType === 'ipc_error' || ev.eventType === 'frontend_error') return
  void tauriInvoke('log_frontend_event', {
    context: `${ev.category}:${ev.eventType}`,
    message: `[${ev.eventId}] ${ev.target}${ev.detail ? ` · ${ev.detail}` : ''}`,
    stack: ev.requestId ? `request_id=${ev.requestId}` : null,
  }).catch(() => {})
})

logger.setHostSink((record) => {
  if (!isTauriRuntime()) return
  const payload = formatLogForBridge(record)
  void tauriInvoke('log_frontend_event', payload).catch(() => {})
}, 'warn')

/**
 * A single entry point for Tauri calls, so no failure is ever visible only as a
 * toast.
 *
 * On rejection, `logger.trackError` records the structured error once, emits
 * `app:error` on `workspaceEvents` (which mirrors into `clientEventDispatcher`),
 * and `log_frontend_event` persists the failure to `app.log.*` before rethrowing.
 */
export async function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauriRuntime()) {
    throw new Error(TAURI_UNAVAILABLE_MESSAGE)
  }
  try {
    return await tauriInvoke<T>(command, args)
  } catch (err) {
    const message = typeof err === 'string' ? err : ((err as Error)?.message ?? String(err))
    logger.trackError(command, err, {
      module: 'ipc',
      skipHostSink: true,
    })
    if (isTauriRuntime()) {
      try {
        await tauriInvoke('log_frontend_event', {
          context: command,
          message,
          stack: (err as Error)?.stack ?? null,
        })
      } catch {
        // Logging must never mask the original failure.
      }
    }
    throw err
  }
}

/** Report a frontend-only error (no Tauri command involved). */
export function reportFrontendError(context: string, err: unknown): void {
  const message = typeof err === 'string' ? err : ((err as Error)?.message ?? String(err))
  logger.trackError(context, err, {
    module: 'frontend',
    skipHostSink: true,
  })
  if (!isTauriRuntime()) return
  void tauriInvoke('log_frontend_event', {
    context,
    message,
    stack: (err as Error)?.stack ?? null,
  }).catch(() => {
    // Best effort only.
  })
}
