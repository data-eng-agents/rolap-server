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

export interface BackendServerInfo {
  version: string
  backend: string
  uptime?: string
  cube_count?: number
  active_queries?: number
  catalogs?: string[]
}

export interface HeaderServerSummary {
  tone: StatusTone
  stateLabel: string
  detailLabel: string
  ariaLabel: string
}

/**
 * Compact header summary for the live main OLAP server indicator next to the
 * dark-mode toggle. Never renders raw secret tokens or signals state by hue
 * alone: `stateLabel` is always explicit human text.
 */
export function summarizeHeaderServerStatus(
  status: ServerStatus | null,
  info: BackendServerInfo | null = null,
  loading = false,
): HeaderServerSummary {
  if (!status) {
    return {
      tone: 'idle',
      stateLabel: loading ? 'Checking' : 'Unknown',
      detailLabel: 'Main OLAP server',
      ariaLabel: 'Main OLAP server status: checking connection',
    }
  }

  const tone = statusTone(status.state)
  const isBrowserPreview = status.profile === 'browser' && status.state === 'unconfigured'

  let stateLabel: string
  if (isBrowserPreview) {
    stateLabel = 'Preview'
  } else if (status.state === 'connected') {
    stateLabel = 'Online'
  } else if (status.state === 'degraded') {
    stateLabel = 'Degraded'
  } else if (status.state === 'unconfigured') {
    stateLabel = 'Unconfigured'
  } else {
    stateLabel = 'Offline'
  }

  const detailParts: string[] = []
  if (info?.backend) {
    detailParts.push(info.backend)
  } else if (isBrowserPreview) {
    detailParts.push('Desktop IPC inactive')
  }
  if (status.version) {
    detailParts.push(`v${status.version}`)
  } else if (status.profile && !isBrowserPreview) {
    detailParts.push(status.profile)
  }

  const detailLabel = detailParts.join(' · ') || status.label || 'Main OLAP server'
  const ariaLabel = `Main OLAP server: ${stateLabel}${detailLabel ? ` (${detailLabel})` : ''}`

  return { tone, stateLabel, detailLabel, ariaLabel }
}

/** Formats a Unix epoch timestamp (seconds) as local `HH:MM:SS`. */
export function formatCheckedTime(unixSeconds: number | undefined | null): string {
  if (!unixSeconds || !Number.isFinite(unixSeconds) || unixSeconds <= 0) return '—'
  const d = new Date(unixSeconds * 1000)
  const hh = String(d.getHours()).padStart(2, '0')
  const mm = String(d.getMinutes()).padStart(2, '0')
  const ss = String(d.getSeconds()).padStart(2, '0')
  return `${hh}:${mm}:${ss}`
}
