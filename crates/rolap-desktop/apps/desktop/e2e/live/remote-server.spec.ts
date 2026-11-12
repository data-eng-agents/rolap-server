/**
 * Live e2e against a real `rolap-server`, typically the WSL deployment.
 *
 * Every other spec in `e2e/journeys` runs the Vue app against a fake Tauri IPC
 * bridge, which proves the UI handles a *shape* of answer. This one proves the
 * server produces that answer: it speaks HTTP to the configured host exactly as
 * the desktop commands do, with certificate verification **on** (`ca` from the
 * PEM, never `rejectUnauthorized: false`) whenever the URL is https.
 *
 * It is opt-in because it needs a deployed server:
 *
 *   $env:OLAP_E2E_LIVE_URL      = "https://172.31.117.1:8443"
 *   $env:OLAP_E2E_LIVE_USER     = "studio"
 *   $env:OLAP_E2E_LIVE_PASS     = "s3cret"
 *   $env:OLAP_E2E_LIVE_CACERT   = "C:\rolap-wsl\cert.pem"   # required for https
 *   $env:OLAP_E2E_LIVE_LOG_DIR  = "/var/log/rolap"          # optional, asserted
 *   npx playwright test --config playwright.live.config.ts
 *
 * `scripts/test-e2e-wsl.ps1` sets all of it, starts the WSL service and stops it
 * afterwards, which is the one-command form of the above.
 *
 * What it deliberately does not do: disable certificate verification to "make it
 * pass". The one connection that accepts any chain is the pin probe, and it
 * exists to read the leaf — the same split `crates/rolap-desktop/src/tls.rs`
 * makes, and the test asserts the two agree.
 */
import { test, expect } from '@playwright/test'
import { X509Certificate } from 'node:crypto'
import fs from 'node:fs'
import http from 'node:http'
import https from 'node:https'
import net from 'node:net'
import tls from 'node:tls'

const BASE_URL = process.env.OLAP_E2E_LIVE_URL ?? ''
const USERNAME = process.env.OLAP_E2E_LIVE_USER ?? 'studio'
const PASSWORD = process.env.OLAP_E2E_LIVE_PASS ?? 's3cret'
const CACERT = process.env.OLAP_E2E_LIVE_CACERT ?? ''
const EXPECT_LOG_DIR = process.env.OLAP_E2E_LIVE_LOG_DIR ?? ''
const LOG_PREFIX = process.env.OLAP_E2E_LIVE_LOG_PREFIX ?? 'rolap-server.log'

const target = BASE_URL ? new URL(BASE_URL) : null
const isHttps = target?.protocol === 'https:'
// A PEM chain holds the leaf first. Node's X509Certificate parses one
// certificate, so the first block is extracted rather than handed the file.
const caPem = CACERT && fs.existsSync(CACERT) ? fs.readFileSync(CACERT, 'utf8') : ''
const leafPem = caPem ? caPem.slice(0, caPem.indexOf('-----END CERTIFICATE-----') + 25) : ''

interface Reply {
  status: number
  headers: http.IncomingHttpHeaders
  body: string
  json: Record<string, unknown> | null
}

function hostAndPort(): { host: string; port: number } {
  if (!target) throw new Error('OLAP_E2E_LIVE_URL is not set')
  return {
    host: target.hostname,
    port: Number(target.port || (isHttps ? 443 : 80)),
  }
}

/**
 * One control-plane request, with Basic auth unless `anonymous`.
 *
 * `auth` is built here rather than through the URL so a password containing
 * `@` or `:` cannot be re-parsed into a different host.
 */
function request(path: string, options: { anonymous?: boolean } = {}): Promise<Reply> {
  const { host, port } = hostAndPort()
  const transport = isHttps ? https : http
  const headers: Record<string, string> = {}
  if (!options.anonymous) {
    headers.Authorization =
      'Basic ' + Buffer.from(`${USERNAME}:${PASSWORD}`, 'utf8').toString('base64')
  }
  return new Promise((resolve, reject) => {
    const req = transport.request(
      {
        host,
        port,
        path,
        method: 'GET',
        headers,
        // Verification stays on whenever there is a CA to verify against. An
        // https URL without a CA is a configuration error, not a reason to
        // weaken the check.
        ...(isHttps ? { ca: caPem, rejectUnauthorized: true, servername: net.isIP(host) ? undefined : host } : {}),
      },
      (res) => {
        let body = ''
        res.setEncoding('utf8')
        res.on('data', (chunk) => (body += chunk))
        res.on('end', () => {
          let json: Record<string, unknown> | null = null
          try {
            json = JSON.parse(body) as Record<string, unknown>
          } catch {
            json = null
          }
          resolve({ status: res.statusCode ?? 0, headers: res.headers, body, json })
        })
      },
    )
    req.on('error', reject)
    req.setTimeout(15_000, () => req.destroy(new Error(`timeout: GET ${BASE_URL}${path}`)))
    req.end()
  })
}

/** The leaf the server presents, from a connection that may or may not verify. */
function peerFingerprint(verify: boolean): Promise<string> {
  const { host, port } = hostAndPort()
  return new Promise((resolve, reject) => {
    const socket = tls.connect(
      {
        host,
        port,
        servername: net.isIP(host) ? undefined : host,
        ...(verify ? { ca: caPem, rejectUnauthorized: true } : { rejectUnauthorized: false }),
      },
      () => {
        const cert = socket.getPeerCertificate()
        socket.end()
        if (!cert || !cert.fingerprint256) {
          reject(new Error('the server presented no certificate'))
          return
        }
        resolve(cert.fingerprint256)
      },
    )
    socket.setTimeout(15_000, () => socket.destroy(new Error('timeout: TLS handshake')))
    socket.on('error', reject)
  })
}

test.describe('live remote server', () => {
  test.skip(!BASE_URL, 'set OLAP_E2E_LIVE_URL (or run scripts/test-e2e-wsl.ps1) to run the live suite')
  test.skip(!!isHttps && !caPem, 'an https live URL needs OLAP_E2E_LIVE_CACERT; verification is never disabled')

  test('anonymous callers are refused on every route', async () => {
    // The data plane may be reached by Excel with credentials only; an
    // unauthenticated reader must not be able to list logs.
    for (const path of ['/server/info', '/logs/app/files', '/logs/app']) {
      const reply = await request(path, { anonymous: true })
      expect(reply.status, `${path} anonymous`).toBe(401)
      expect(String(reply.headers['www-authenticate'] ?? '')).toContain('Basic')
    }
  })

  test('/server/info advertises the capabilities the manager gates on', async () => {
    const reply = await request('/server/info')
    expect(reply.status).toBe(200)
    expect(reply.json, 'body must be JSON').not.toBeNull()
    const body = reply.json as { api_version?: number; version?: string; capabilities?: string[] }
    expect(typeof body.api_version).toBe('number')
    expect(body.version).toBeTruthy()
    // logs.app is what enables the Logs page's server source; without it the
    // manager hides the source, so its presence is the contract.
    expect(body.capabilities ?? []).toContain('logs.app')
  })

  test('the log listing reports the directory the server actually writes', async () => {
    const reply = await request('/logs/app/files')
    expect(reply.status).toBe(200)
    const body = reply.json as {
      dir?: string
      prefix?: string
      files?: { name: string; size: number; modified: string }[]
    }
    expect(body.prefix).toBe(LOG_PREFIX)
    if (EXPECT_LOG_DIR) {
      // The writer and the reader once disagreed here, and the manager showed a
      // directory nobody writes to.
      expect(body.dir).toBe(EXPECT_LOG_DIR)
    }
    const files = body.files ?? []
    expect(Array.isArray(files)).toBe(true)
    expect(files.length, 'the running server must have written at least one line').toBeGreaterThan(0)
    const pattern = new RegExp(`^${LOG_PREFIX.replace(/\./g, '\\.')}\\.\\d{4}-\\d{2}-\\d{2}(?:\\.\\d+)?$`)
    for (const file of files) {
      expect(file.name, 'only this server’s own files are listed').toMatch(pattern)
      expect(typeof file.size).toBe('number')
    }
    // Newest first, by name: the date and then the rotation index sort that way.
    const names = files.map((f) => f.name)
    expect([...names].sort().reverse()).toEqual(names)
  })

  test('a page of the server log is readable and shaped for the table', async () => {
    const listing = await request('/logs/app/files')
    const files = (listing.json as { files?: { name: string }[] })?.files ?? []
    expect(files.length).toBeGreaterThan(0)
    const name = files[0].name

    const reply = await request(`/logs/app?file=${encodeURIComponent(name)}&page_size=5`)
    expect(reply.status).toBe(200)
    const body = reply.json as {
      items?: { ts?: string; level?: string; message?: string; raw?: string }[]
      total?: number
      page?: number
      page_size?: number
      file?: string
      has_next?: boolean
    }
    expect(body.file).toBe(name)
    expect(body.page).toBe(0)
    expect(body.page_size).toBe(5)
    expect(typeof body.total).toBe('number')
    expect(Array.isArray(body.items)).toBe(true)
    expect(body.items.length).toBeGreaterThan(0)
    expect(body.items.length).toBeLessThanOrEqual(5)
    for (const line of body.items) {
      expect(line.raw, 'raw is what the copy-as-JSON button uses').toBeTruthy()
      expect(line.message, 'every rendered line has a message').toBeTruthy()
    }
  })

  test('a bad file name is 400, an absent one is 404', async () => {
    // Traversal must be a rejected request, not a filesystem read.
    const traversal = await request('/logs/app?file=' + encodeURIComponent('../../etc/passwd'))
    expect(traversal.status).toBe(400)
    const absent = await request(`/logs/app?file=${LOG_PREFIX}.1999-01-01`)
    expect(absent.status).toBe(404)
  })

  test('the pin a user confirms is the certificate the trusted connection uses', async () => {
    test.skip(!isHttps, 'the pin flow only applies to https')
    // Two connections: one verifies against the CA (what the app's reqwest path
    // does), one accepts any chain to read the leaf (what tls.rs does when it
    // shows a fingerprint). If they disagree, a user would pin a value the real
    // connection never presents.
    const trusted = await peerFingerprint(true)
    const probed = await peerFingerprint(false)
    expect(probed).toBe(trusted)

    const expected = new X509Certificate(leafPem).fingerprint256
    expect(trusted, 'the served leaf is the certificate the CA file describes').toBe(expected)
    // The same shape tls.rs stores: uppercase hex, colon separated, 95 chars.
    expect(trusted).toMatch(/^([0-9A-F]{2}:){31}[0-9A-F]{2}$/)
  })
})
