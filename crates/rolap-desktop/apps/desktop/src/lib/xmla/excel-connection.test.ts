import { test } from 'node:test'
import assert from 'node:assert/strict'

import {
  describeControlPlaneError,
  excelConnectionString,
  xmlaEndpoint,
} from './excel-connection.ts'

test('an XMLA endpoint is normalized without changing its host or port', () => {
  assert.equal(xmlaEndpoint('http://localhost:8081'), 'http://localhost:8081/xmla')
  assert.equal(xmlaEndpoint('http://localhost:8081/'), 'http://localhost:8081/xmla')
  assert.equal(xmlaEndpoint('  https://bi.example.invalid:9090/base/  '), 'https://bi.example.invalid:9090/base/xmla')
})

test('a non-HTTP server URL is rejected before it can reach Excel', () => {
  for (const value of ['', 'localhost:8081', 'ftp://localhost:8081', 'file:///tmp/server']) {
    assert.throws(() => xmlaEndpoint(value), /must start with http:\/\/ or https:\/\//)
  }
})

test('the copied provider string contains the endpoint but no credential fields', () => {
  const endpoint = 'http://127.0.0.1:8081/xmla'
  const connectionString = excelConnectionString(endpoint)

  assert.equal(
    connectionString,
    'Provider=MSOLAP;Data Source=http://127.0.0.1:8081/xmla;Persist Security Info=False',
  )
  assert.doesNotMatch(connectionString, /password|passwd|pwd|secret|token|user id/i)
  assert.doesNotMatch(connectionString, /:\/\/[^/\s:@"]+:[^/\s@"]+@/)
})

test('control-plane failures are classified as unconfigured, unauthorized, or unreachable', () => {
  assert.equal(
    describeControlPlaneError('control plane is disabled: server is disabled').status,
    'server-auth-disabled',
  )
  assert.equal(
    describeControlPlaneError('control plane rejected the credentials (bad password)').status,
    'authentication-required',
  )
  assert.equal(
    describeControlPlaneError('control.request: request to http://127.0.0.1:8081/server/info failed: connection refused')
      .status,
    'unreachable',
  )
    assert.equal(describeControlPlaneError('control plane returned 500: boom').status, 'unknown')
    assert.equal(
    describeControlPlaneError(new Error('control plane rejected the credentials (bad password)'))
      .status,
    'authentication-required',
  )
  assert.equal(
    describeControlPlaneError('Error: control plane is disabled: server is disabled').status,
    'server-auth-disabled',
  )
})
