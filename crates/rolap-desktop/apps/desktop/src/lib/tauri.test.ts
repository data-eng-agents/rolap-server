import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  invoke,
  isTauriRuntime,
  reportFrontendError,
  TAURI_UNAVAILABLE_MESSAGE,
} from './tauri.ts'

test('isTauriRuntime is false when window or __TAURI_INTERNALS__ is absent', () => {
  const prevWindow = (globalThis as { window?: unknown }).window
  try {
    delete (globalThis as { window?: unknown }).window
    assert.equal(isTauriRuntime(), false)

    ;(globalThis as { window?: unknown }).window = {}
    assert.equal(isTauriRuntime(), false)

    ;(globalThis as { window?: unknown }).window = { __TAURI_INTERNALS__: {} }
    assert.equal(isTauriRuntime(), false)
  } finally {
    if (prevWindow === undefined) {
      delete (globalThis as { window?: unknown }).window
    } else {
      ;(globalThis as { window?: unknown }).window = prevWindow
    }
  }
})

test('invoke rejects cleanly without throwing TypeError outside Tauri runtime', async () => {
  const prevWindow = (globalThis as { window?: unknown }).window
  try {
    ;(globalThis as { window?: unknown }).window = {}
    await assert.rejects(
      () => invoke('server_status', { refresh: true }),
      (err: unknown) => err instanceof Error && err.message === TAURI_UNAVAILABLE_MESSAGE,
    )
    assert.doesNotThrow(() => reportFrontendError('test', new Error('boom')))
  } finally {
    if (prevWindow === undefined) {
      delete (globalThis as { window?: unknown }).window
    } else {
      ;(globalThis as { window?: unknown }).window = prevWindow
    }
  }
})

test('invoke delegates to __TAURI_INTERNALS__.invoke when present', async () => {
  const prevWindow = (globalThis as { window?: unknown }).window
  const calls: Array<{ cmd: string; args: unknown }> = []
  try {
    ;(globalThis as { window?: unknown }).window = {
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, args: unknown) => {
          calls.push({ cmd, args })
          if (cmd === 'failing_cmd') {
            throw new Error('backend boom')
          }
          return { ok: true }
        },
      },
    }
    assert.equal(isTauriRuntime(), true)
    const ok = await invoke<{ ok: boolean }>('ping', { a: 1 })
    assert.deepEqual(ok, { ok: true })

    await assert.rejects(() => invoke('failing_cmd'), /backend boom/)
    assert.equal(calls[0]?.cmd, 'ping')
    assert.equal(calls[1]?.cmd, 'failing_cmd')
    assert.equal(calls[2]?.cmd, 'log_frontend_event')
  } finally {
    if (prevWindow === undefined) {
      delete (globalThis as { window?: unknown }).window
    } else {
      ;(globalThis as { window?: unknown }).window = prevWindow
    }
  }
})
