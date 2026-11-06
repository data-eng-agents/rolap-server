import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  operatorsFor,
  opRequiresValue,
  opTakesTwoValues,
  opLabel,
  newDraft,
  validate,
  hasDraft,
  apply,
  cancel,
  removeFilter,
  startDraft,
  updateDraft,
  type FilterState,
} from './filter.ts'

const emptyState: FilterState = { applied: [], draft: null }

test('operatorsFor returns the per-kind matrix', () => {
  assert.deepEqual(operatorsFor('text'), [
    'eq', 'ne', 'contains', 'startsWith', 'endsWith', 'in', 'isNull', 'isNotNull',
  ])
  assert.deepEqual(operatorsFor('boolean'), ['eq', 'ne', 'isNull', 'isNotNull'])
  assert.deepEqual(operatorsFor('numeric'), [
    'eq', 'ne', 'gt', 'lt', 'gte', 'lte', 'between', 'in', 'isNull', 'isNotNull',
  ])
})

test('opRequiresValue / opTakesTwoValues', () => {
  assert.ok(opRequiresValue('eq'))
  assert.ok(opRequiresValue('between'))
  assert.ok(!opRequiresValue('isNull'))
  assert.ok(!opRequiresValue('isNotNull'))
  assert.ok(opTakesTwoValues('between'))
  assert.ok(opTakesTwoValues('in'))
  assert.ok(!opTakesTwoValues('eq'))
})

test('opLabel', () => {
  assert.equal(opLabel('eq'), 'equals')
  assert.equal(opLabel('isNull'), 'is null')
})

test('newDraft creates a draft with the first operator', () => {
  const d = newDraft('f1', 'Brand', 'text')
  assert.equal(d.id, 'f1')
  assert.equal(d.column, 'Brand')
  assert.equal(d.kind, 'text')
  assert.equal(d.op, 'eq')
  assert.equal(d.applied, false)
  assert.equal(d.value, '')
})

test('validate: missing column', () => {
  const msgs = validate({ ...newDraft('f1', '', 'text') })
  assert.ok(msgs.some((m) => m.includes('Column')))
})

test('validate: missing value for value-requiring op', () => {
  const msgs = validate({ ...newDraft('f1', 'Brand', 'text'), op: 'eq', value: '' })
  assert.ok(msgs.some((m) => m.includes('Value is required')))
})

test('validate: isNull does not require a value', () => {
  assert.equal(validate({ ...newDraft('f1', 'Brand', 'text'), op: 'isNull', value: '' }).length, 0)
})

test('validate: between needs two comma values', () => {
  const msgs = validate({ ...newDraft('f1', 'Sales', 'numeric'), op: 'between', value: '10' })
  assert.ok(msgs.some((m) => m.includes('two values')))
  assert.equal(validate({ ...newDraft('f1', 'Sales', 'numeric'), op: 'between', value: '10,20' }).length, 0)
})

test('validate: in needs at least one value', () => {
  assert.ok(validate({ ...newDraft('f1', 'Brand', 'text'), op: 'in', value: '' }).length > 0)
  assert.equal(validate({ ...newDraft('f1', 'Brand', 'text'), op: 'in', value: 'a,b' }).length, 0)
})

test('hasDraft', () => {
  assert.ok(hasDraft(newDraft('f1', 'Brand', 'text')))
  assert.ok(!hasDraft(null))
  assert.ok(!hasDraft({ ...newDraft('f1', '', 'text') }))
})

test('apply promotes draft to applied and clears draft', () => {
  const draft = newDraft('f1', 'Brand', 'text')
  draft.value = 'Foo'
  const state = startDraft(emptyState, draft)
  assert.ok(hasDraft(state.draft))
  const next = apply(state)
  assert.ok(!next.draft)
  assert.equal(next.applied.length, 1)
  assert.equal(next.applied[0].column, 'Brand')
  assert.ok(next.applied[0].applied)
})

test('apply does not apply an invalid draft', () => {
  const state = startDraft(emptyState, { ...newDraft('f1', 'Brand', 'text'), op: 'eq', value: '' })
  const next = apply(state)
  assert.ok(next.draft) // draft retained
  assert.equal(next.applied.length, 0)
})

test('apply with no draft is a no-op', () => {
  const next = apply(emptyState)
  assert.ok(!next.draft)
  assert.equal(next.applied.length, 0)
})

test('cancel discards the draft', () => {
  const state = startDraft(emptyState, newDraft('f1', 'Brand', 'text'))
  assert.ok(hasDraft(state.draft))
  const next = cancel(state)
  assert.ok(!next.draft)
  assert.equal(next.applied.length, 0)
})

test('cancel does not touch applied filters', () => {
  const draft = newDraft('f1', 'Brand', 'text')
  draft.value = 'Foo'
  const applied = apply(startDraft(emptyState, draft))
  const withDraft = startDraft(applied, newDraft('f2', 'City', 'text'))
  const next = cancel(withDraft)
  assert.equal(next.applied.length, 1)
  assert.ok(!next.draft)
})

test('removeFilter deletes an applied filter by id', () => {
  const draft = newDraft('f1', 'Brand', 'text')
  draft.value = 'Foo'
  const applied = apply(startDraft(emptyState, draft))
  const id = applied.applied[0].id
  const next = removeFilter(applied, id)
  assert.equal(next.applied.length, 0)
})

test('updateDraft updates the draft field', () => {
  const state = startDraft(emptyState, newDraft('f1', 'Brand', 'text'))
  const next = updateDraft(state, { op: 'contains', value: 'Foo' })
  assert.equal(next.draft?.op, 'contains')
  assert.equal(next.draft?.value, 'Foo')
})

test('startDraft replaces the draft', () => {
  const s1 = startDraft(emptyState, newDraft('f1', 'Brand', 'text'))
  const s2 = startDraft(s1, newDraft('f2', 'City', 'text'))
  assert.equal(s2.draft?.column, 'City')
})
