import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  formatCheckedTime,
  statusTone,
  summarizeHeaderServerStatus,
  type ServerStatus,
} from './serverStatus.ts'

/**
 * The status bar's severity decision, kept here so a component change and a
 * journey assertion cannot disagree about what colour a `degraded` server gets.
 *
 * The distinction that matters is `degraded` (amber, one banner, read-only pages
 * keep working) versus `failed` (red): SPEC 6.5 says a below-minimum api_version
 * must not take the app down, so it must never fall through to the failure
 * colour.
 */
function verdict(state: ServerStatus['state'], fault: ServerStatus['fault'] = null): ServerStatus {
  return {
    state,
    profile: 'default',
    url: 'https://h:8443',
    version: '0.1.0',
    api_version: state === 'degraded' ? 0 : 1,
    capabilities: ['server.info'],
    label: 'server 0.1.0 · api 0 · default',
    fault,
    checked_at_unix: 0,
  }
}

test('a connected server is green', () => {
  assert.equal(statusTone(verdict('connected').state), 'ok')
})

test('a degraded server is amber, not red', () => {
  // SPEC 6.5: read-only pages keep working, so it is a warning rather than a
  // failure - and the two are different colours, which is the whole decision.
  assert.equal(
    statusTone(verdict('degraded', { code: 'server.api_too_old', message: '', remediation: '' }).state),
    'warn',
  )
})

test('a failed server is red', () => {
  assert.equal(
    statusTone(verdict('failed', { code: 'server.unreachable', message: '', remediation: '' }).state),
    'error',
  )
})

test('an unconfigured profile is neutral rather than broken', () => {
  // Nothing to connect to is a settings state, not a server failure.
  assert.equal(statusTone(verdict('unconfigured').state), 'idle')
})

test('an unknown state never renders as success', () => {
  // A future state must fail closed rather than look healthy.
  assert.notEqual(statusTone(undefined as unknown as ServerStatus['state']), 'ok')
})

test('summarizeHeaderServerStatus formats live connected, offline, degraded, and browser preview states', () => {
  const connected = summarizeHeaderServerStatus(verdict('connected'), {
    version: '0.1.0',
    backend: 'ClickHouse',
    cube_count: 3,
    active_queries: 1,
  })
  assert.equal(connected.tone, 'ok')
  assert.equal(connected.stateLabel, 'Online')
  assert.equal(connected.detailLabel, 'ClickHouse · v0.1.0')
  assert.match(connected.ariaLabel, /Main OLAP server: Online/)

  const failed = summarizeHeaderServerStatus(verdict('failed'))
  assert.equal(failed.tone, 'error')
  assert.equal(failed.stateLabel, 'Offline')

  const degraded = summarizeHeaderServerStatus(verdict('degraded'))
  assert.equal(degraded.tone, 'warn')
  assert.equal(degraded.stateLabel, 'Degraded')

  const preview = summarizeHeaderServerStatus({
    ...verdict('unconfigured'),
    profile: 'browser',
    version: '',
    label: 'browser preview · desktop IPC unavailable',
  })
  assert.equal(preview.tone, 'idle')
  assert.equal(preview.stateLabel, 'Preview')
  assert.equal(preview.detailLabel, 'Desktop IPC inactive')

  const checking = summarizeHeaderServerStatus(null, null, true)
  assert.equal(checking.stateLabel, 'Checking')
})

test('formatCheckedTime formats timestamps cleanly and handles empty input', () => {
  assert.equal(formatCheckedTime(0), '—')
  assert.equal(formatCheckedTime(null), '—')
  assert.match(formatCheckedTime(1734000000), /^\d{2}:\d{2}:\d{2}$/)
})
