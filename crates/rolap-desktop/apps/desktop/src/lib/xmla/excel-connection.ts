/**
 * Excel connection details for the rolap-server XMLA endpoint.
 *
 * Excel connects to the server configured in Settings, not to an individual
 * warehouse row on the Connections page. Those rows describe ClickHouse
 * databases; the Analysis Services endpoint is `{server URL}/xmla`.
 *
 * The copied provider string intentionally contains no username or password.
 * The server requires HTTP Basic authentication, so Excel must prompt for—or be
 * given by the user—the server credentials separately. Embedding a password in a
 * copied string would put it in Excel workbooks, screenshots, logs, and bug
 * reports.
 */

export type ServerConnectionStatus =
  | 'connected'
  | 'authentication-required'
  | 'server-auth-disabled'
  | 'unreachable'
  | 'unknown'

/** Normalize a configured server URL to its XMLA endpoint. */
export function xmlaEndpoint(serverUrl: string): string {
  const normalized = serverUrl.trim().replace(/\/+$/, '')
  if (!normalized.startsWith('http://') && !normalized.startsWith('https://')) {
    throw new Error('server URL must start with http:// or https://')
  }
  return `${normalized}/xmla`
}

/**
 * Build the Analysis Services provider string for an already-normalized endpoint.
 *
 * This is deliberately minimal and credential-free. Provider-specific extras and
 * an initial catalog are not guessed here: Excel supplies catalog selection
 * during connection, and inventing properties would create a string that looks
 * authoritative while failing in the client.
 */
export function excelConnectionString(endpoint: string): string {
  const normalized = endpoint.trim()
  if (!normalized.startsWith('http://') && !normalized.startsWith('https://')) {
    throw new Error('XMLA endpoint must start with http:// or https://')
  }
  return `Provider=MSOLAP;Data Source=${normalized};Persist Security Info=False`
}

/** Classify a `get_server_info` failure into UI-actionable connection state. */
export function describeControlPlaneError(error: unknown): {
  status: Exclude<ServerConnectionStatus, 'connected'>
  message: string
} {
  const rawMessage =
    typeof error === 'string' ? error : (error as Error | null)?.message ?? String(error ?? '')
  // Tauri rejections are frequently stringified as `Error: <detail>` before they
  // reach the UI. Strip that transport wrapper so status matching sees the same
  // detail text the Rust command produced.
  const message = rawMessage.replace(/^Error:\s*/, '')

  // These prefixes are produced by `control_error` in
  // `crates/rolap-desktop/src/commands/mod.rs`; matching the full message would
  // couple the UI to server-provided detail text.
  if (message.startsWith('control plane is disabled:')) {
    return { status: 'server-auth-disabled', message }
  }
  if (message.startsWith('control plane rejected the credentials')) {
    return { status: 'authentication-required', message }
  }
  if (message.startsWith('control.request:') || message.startsWith('control.read:')) {
    return { status: 'unreachable', message }
  }
  return { status: 'unknown', message }
}
