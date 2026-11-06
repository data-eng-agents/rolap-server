import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  clampPosition,
  positionFromDelta,
  resetPosition,
  atEdge,
  type SplitterSpec,
} from './splitter.ts'

const spec: SplitterSpec = {
  total: 1000,
  minLead: 200,
  minTrail: 300,
  default: 280,
}

// Valid range: [200, 700]

test('clampPosition returns the value when inside range', () => {
  assert.equal(clampPosition(400, spec), 400)
})

test('clampPosition clamps below minLead', () => {
  assert.equal(clampPosition(100, spec), 200)
})

test('clampPosition clamps above maxTrail', () => {
  assert.equal(clampPosition(900, spec), 700)
})

test('clampPosition clamps to exact edges', () => {
  assert.equal(clampPosition(200, spec), 200)
  assert.equal(clampPosition(700, spec), 700)
})

test('positionFromDelta moves with the pointer', () => {
  assert.equal(positionFromDelta(100, 150, 400, spec), 450)
  assert.equal(positionFromDelta(100, 50, 400, spec), 350)
})

test('positionFromDelta clamps the result', () => {
  // Dragging far left clamps to minLead
  assert.equal(positionFromDelta(100, 0, 250, spec), 200)
  // Dragging far right clamps to maxTrail
  assert.equal(positionFromDelta(100, 900, 650, spec), 700)
})

test('resetPosition returns the default', () => {
  assert.equal(resetPosition(spec), 280)
})

test('resetPosition clamps a default that is out of range', () => {
  const badDefault: SplitterSpec = { ...spec, default: 900 }
  assert.equal(resetPosition(badDefault), 700)
})

test('atEdge reports min / max / none', () => {
  assert.equal(atEdge(200, spec), 'min')
  assert.equal(atEdge(700, spec), 'max')
  assert.equal(atEdge(400, spec), 'none')
  assert.equal(atEdge(100, spec), 'min') // below min still reports min
  assert.equal(atEdge(900, spec), 'max') // above max still reports max
})
