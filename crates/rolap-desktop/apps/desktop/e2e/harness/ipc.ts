import type { Page } from '@playwright/test'

export interface IpcCall {
  command: string
  args: Record<string, unknown>
  outcome: 'resolved' | 'rejected'
}

export interface FrontendLogEntry {
  level: string
  message: string
  context: unknown
}

interface E2EIPC {
  calls: IpcCall[]
  logs: FrontendLogEntry[]
  consoleErrors: string[]
}

/**
 * Marker for a command that should reject with the given message.
 *
 * JSON-safe on purpose: `addInitScript` serializes its argument, so a failure
 * has to cross the boundary as data rather than as an Error instance.
 */
export interface CommandFailure {
  __error: string
}

export function fails(message: string): CommandFailure {
  return { __error: message }
}

/**
 * A response that resolves after `ms`, for journeys that must act while a
 * command is still in flight.
 *
 * Cancel is the reason this exists: the Query console only renders the Cancel
 * button while `execute_mdx` is outstanding, and the store keeps the tab in a
 * `cancelled` state afterwards. With an instant response there is no window in
 * which to press it, so the whole cancellation path - detach, discard the late
 * result, offer "Run again" - was untestable.
 *
 * JSON-safe for the same reason `fails` is: `addInitScript` serialises its
 * argument, so this has to be plain data rather than a Promise or an Error.
 */
export function slow(value: unknown, ms = 1500): unknown {
  return { __delay: ms, __value: value }
}

/**
 * Installs the fake IPC layer. Must run before the app's first invoke.
 *
 * Unlike an ad-hoc mock, this records the commands, arguments, outcomes,
 * console errors, and `log_frontend_event` payloads that journeys assert on.
 * Failures are first-class data via `fails()`, so a test reads as a backend
 * state rather than as callback wiring.
 */
export async function installTauriMock(
  page: Page,
  responses: Record<string, unknown>,
): Promise<void> {
  await page.addInitScript(
    ({ seed }: { seed: Record<string, unknown> }) => {
      const ipc: E2EIPC = { calls: [], logs: [], consoleErrors: [] }
      const w = window as unknown as {
        __E2E_IPC__?: E2EIPC
        __TAURI_INTERNALS__?: {
          invoke: (command: string, args?: unknown) => Promise<unknown>
        }
        __setFixture?: (next: Record<string, unknown>) => void
      }
      w.__E2E_IPC__ = ipc

      const originalError = console.error.bind(console)
      console.error = (...args: unknown[]) => {
        const text = args.map((item) => String(item)).join(' ')
        if (!/favicon|404 \(Not Found\)/.test(text)) {
          ipc.consoleErrors.push(text)
        }
        originalError(...args)
      }

      // A subresource that fails to load makes the browser log
      // "net::ERR_..." to the console with no URL in the text, so the failure
      // message alone cannot be acted on. A capture-phase error listener sees
      // the element that failed, which does carry its src/href.
      window.addEventListener(
        'error',
        (event: Event) => {
          const el = event.target as { src?: string; href?: string } | null
          const url = el?.src || el?.href
          if (url && /favicon/.test(url)) return
          if (url) ipc.consoleErrors.push(`resource load failed: ${url}`)
        },
        true,
      )

      window.addEventListener('unhandledrejection', (event) => {
        ipc.consoleErrors.push(`unhandledrejection: ${String((event as PromiseRejectionEvent).reason)}`)
      })

      const fixture: Record<string, unknown> = seed

      w.__TAURI_INTERNALS__ = {
        invoke: async (command: string, args: unknown = {}) => {
          const safeArgs = (args ?? {}) as Record<string, unknown>

          // The logging channel is consumed here so the recorder can assert
          // that a visible error reached the log, rather than only that it was
          // displayed.
          if (command === 'log_frontend_event') {
            ipc.logs.push({
              level: 'ERROR',
              message: String(safeArgs.message ?? ''),
              context: safeArgs.context ?? null,
            })
            ipc.calls.push({ command, args: safeArgs, outcome: 'resolved' })
            return null
          }

          const response = fixture[command]
          const isFailure =
            typeof response === 'object' &&
            response !== null &&
            typeof (response as { __error?: unknown }).__error === 'string'

          if (isFailure) {
            ipc.calls.push({ command, args: safeArgs, outcome: 'rejected' })
            return Promise.reject(new Error((response as { __error: string }).__error))
          }

          // Mirror the real shell: an unknown command rejects, so a missing
          // fixture surfaces as a test failure rather than an empty screen.
          if (!(command in fixture)) {
            ipc.calls.push({ command, args: safeArgs, outcome: 'rejected' })
            return Promise.reject(new Error(`unmocked Tauri command: ${command}`))
          }

          ipc.calls.push({ command, args: safeArgs, outcome: 'resolved' })

          // A slow response, so a journey can be mid-flight when it acts. Cancel
          // is the case that needs this: the button is only rendered *while* the
          // command is outstanding, so an instant response makes it untestable.
          const delay = (response as { __delay?: unknown } | null)?.__delay
          if (typeof delay === 'number') {
            const payload = (response as { __value?: unknown }).__value
            return new Promise((resolve) => setTimeout(() => resolve(payload), delay))
          }

          return Promise.resolve(response)
        },
      }

      w.__setFixture = (next: Record<string, unknown>) => {
        Object.keys(fixture).forEach((key) => {
          delete fixture[key]
        })
        Object.assign(fixture, next)
      }
    },
    { seed: responses },
  )
}

/** Replace the active fixture after install, without reloading the page. */
export async function useFixture(page: Page, responses: Record<string, unknown>): Promise<void> {
  await page.evaluate((next) => {
    const w = window as unknown as {
      __setFixture?: (value: Record<string, unknown>) => void
    }
    w.__setFixture?.(next as Record<string, unknown>)
  }, responses)
}

/** Every command the page invoked, in order. */
export async function invokedCommands(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const ipc = (window as unknown as { __E2E_IPC__?: E2EIPC }).__E2E_IPC__
    return ipc?.calls.map((call) => call.command) ?? []
  })
}

/** Args of the first invoke of a command, or null when it was never called. */
export async function invokeArgs(
  page: Page,
  command: string,
): Promise<Record<string, unknown> | null> {
  return page.evaluate((name: string) => {
    const ipc = (window as unknown as { __E2E_IPC__?: E2EIPC }).__E2E_IPC__
    return ipc?.calls.find((call) => call.command === name)?.args ?? null
  }, command)
}

/**
 * The arguments of the *most recent* invocation of `command`.
 *
 * `invokeArgs` returns the first, which is right for a command issued once (a
 * save, a restore) and wrong for one the page re-issues on every interaction. A
 * logs journey asserts "what query did it just send", and reading the first call
 * would always report the initial page load - a green test that proves nothing.
 */
export async function lastInvokeArgs(
  page: Page,
  command: string,
): Promise<Record<string, unknown> | null> {
  return page.evaluate((name: string) => {
    const ipc = (window as unknown as { __E2E_IPC__?: E2EIPC }).__E2E_IPC__
    const calls = (ipc?.calls ?? []).filter((call) => call.command === name)
    return calls[calls.length - 1]?.args ?? null
  }, command)
}

/** Entries the page forwarded to `log_frontend_event`. */
export async function capturedLogs(page: Page): Promise<FrontendLogEntry[]> {
  return page.evaluate(() => {
    const ipc = (window as unknown as { __E2E_IPC__?: E2EIPC }).__E2E_IPC__
    return ipc?.logs ?? []
  })
}

/** Console errors and unhandled rejections recorded during the run. */
export async function consoleErrors(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const ipc = (window as unknown as { __E2E_IPC__?: E2EIPC }).__E2E_IPC__
    return ipc?.consoleErrors ?? []
  })
}
