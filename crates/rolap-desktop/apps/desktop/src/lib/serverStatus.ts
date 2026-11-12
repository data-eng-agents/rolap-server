/**
 * The connect sequence's verdict, and how severe it is.
 *
 * The backend walks TCP -> TLS -> `/server/info` -> version check
 * (`crates/rolap-desktop/src/connect.rs`) and answers with a *status* rather
 * than an error, so the shell caches one verdict per profile for the session.
 * A re-probe is always deliberate: clicking the status bar segment, or changing
 * the server settings the verdict was derived from.
 */

export interface ServerFault {
  code: string
  message: string
  remediation: string
}

export interface ServerStatus {
  state: 'connected' | 'degraded' | 'failed' | 'unconfigured'
  profile: string
  url: string
  version: string
  api_version: number
  capabilities: string[]
  /** `server <version> · api <n> · <profile>` — the status bar text. */
  label: string
  fault: ServerFault | null
  checked_at_unix: number
}

export type StatusTone = 'ok' | 'warn' | 'error' | 'idle'

/**
 * The severity the status segment renders, from the connect sequence's state.
 *
 * The distinction that matters is `degraded` (amber, one banner, read-only pages
 * keep working) versus `failed` (red): a below-minimum `api_version` must not
 * take the app down (REMOTE-SERVER-SPEC 6.5), so it must never fall through to
 * the failure colour. An unknown state fails closed - a future state must not
 * render as success.
 */
export function statusTone(state: ServerStatus['state']): StatusTone {
  switch (state) {
    case 'connected':
      return 'ok'
    case 'degraded':
      return 'warn'
    case 'unconfigured':
      return 'idle'
    default:
      return 'error'
  }
}
