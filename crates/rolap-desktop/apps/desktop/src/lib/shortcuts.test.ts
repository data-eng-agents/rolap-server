import { test } from 'node:test'
import assert from 'node:assert/strict'
import { ShortcutRegistry } from './shortcuts.ts'

function keyEvent(key: string, opts: { ctrlKey?: boolean; shiftKey?: boolean; altKey?: boolean } = {}) {
  return {
    key,
    ctrlKey: opts.ctrlKey ?? false,
    metaKey: false,
    shiftKey: opts.shiftKey ?? false,
    altKey: opts.altKey ?? false,
  } as unknown as KeyboardEvent
}

test('matches exact key + modifiers', () => {
  const registry = new ShortcutRegistry()
  const handler = () => {}
  registry.register({ key: 's', ctrlKey: true, label: 'Save', handler })
  assert.equal(registry.match(keyEvent('s', { ctrlKey: true })), registry.getAll()[0])
})

test('key matching is case-insensitive', () => {
  const registry = new ShortcutRegistry()
  registry.register({ key: 'Enter', label: 'Run', handler: () => {} })
  assert.ok(registry.match(keyEvent('enter')))
  assert.ok(registry.match(keyEvent('ENTER')))
})

test('metaKey is treated as ctrlKey', () => {
  const registry = new ShortcutRegistry()
  registry.register({ key: 's', ctrlKey: true, label: 'Save', handler: () => {} })
  const metaEvent = keyEvent('s', { ctrlKey: false })
  ;(metaEvent as any).metaKey = true
  assert.ok(registry.match(metaEvent))
  assert.equal(registry.match(keyEvent('s')), null)
})

test('most specific match wins when several match', () => {
  const registry = new ShortcutRegistry()
  const generic = { key: 's', label: 'Generic', handler: () => {} }
  const specific = { key: 's', ctrlKey: true, shiftKey: true, label: 'Specific', handler: () => {} }
  registry.register(generic)
  registry.register(specific)
  const e = keyEvent('s', { ctrlKey: true, shiftKey: true })
  assert.equal(registry.match(e), specific)
})

test('disabled shortcut never matches', () => {
  const registry = new ShortcutRegistry()
  registry.register({ key: 's', ctrlKey: true, label: 'Save', handler: () => {}, disabled: true })
  assert.equal(registry.match(keyEvent('s', { ctrlKey: true })), null)
})

test('scope editor matches only when editorFocused', () => {
  const registry = new ShortcutRegistry()
  registry.register({ key: '1', scope: 'editor', label: 'Editor1', handler: () => {} })
  assert.equal(registry.match(keyEvent('1')), null)
  assert.ok(registry.match(keyEvent('1'), { editorFocused: true }))
})

test('scope global does not match when editorFocused', () => {
  const registry = new ShortcutRegistry()
  registry.register({ key: '2', scope: 'global', label: 'Global2', handler: () => {} })
  assert.ok(registry.match(keyEvent('2')))
  assert.equal(registry.match(keyEvent('2'), { editorFocused: true }), null)
})

test('getAll returns every registered shortcut', () => {
  const registry = new ShortcutRegistry()
  registry.register({ key: 'a', label: 'A', handler: () => {} })
  registry.register({ key: 'b', label: 'B', handler: () => {} })
  assert.equal(registry.getAll().length, 2)
})

test('unregister removes a shortcut', () => {
  const registry = new ShortcutRegistry()
  const unregister = registry.register({ key: 'c', label: 'C', handler: () => {} })
  assert.ok(registry.match(keyEvent('c')))
  unregister()
  assert.equal(registry.match(keyEvent('c')), null)
})

test('no match returns null', () => {
  const registry = new ShortcutRegistry()
  registry.register({ key: 'z', label: 'Z', handler: () => {} })
  assert.equal(registry.match(keyEvent('x')), null)
})
