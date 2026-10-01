import { invoke as tauriInvoke } from '@tauri-apps/api/core'

/**
 * A single entry point for Tauri calls, so no failure is ever visible only as a
 * toast.
 *
 * On rejection the error is forwarded to the `log_frontend_event` command,
 * which writes it to the same JSON-lines log the backend uses. The original
 * error is always rethrown so callers behave exactly as before.
 *
 * The log call is fire-and-forget and deliberately cannot mask the real error:
 * a failure to log is swallowed, because losing the log entry is strictly
 * better than replacing a useful error message with a logging error.
 */
export async function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await tauriInvoke<T>(command, args)
  } catch (err) {
    const message = typeof err === 'string' ? err : ((err as Error)?.message ?? String(err))
    try {
      await tauriInvoke('log_frontend_event', {
        context: command,
        message,
        stack: (err as Error)?.stack ?? null,
      })
    } catch {
      // Logging must never mask the original failure.
    }
    throw err
  }
}

/** Report a frontend-only error (no Tauri command involved). */
export function reportFrontendError(context: string, err: unknown): void {
  const message = typeof err === 'string' ? err : ((err as Error)?.message ?? String(err))
  void tauriInvoke('log_frontend_event', {
    context,
    message,
    stack: (err as Error)?.stack ?? null,
  }).catch(() => {
    // Best effort only.
  })
}
