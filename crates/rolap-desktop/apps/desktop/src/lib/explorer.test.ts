import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  filterBySearch,
  computeTriState,
  setNodeChecked,
  reorderSiblings,
  cycleSort,
  togglePivot,
  flattenTree,
  nodeIcon,
} from './explorer.ts'

const tree = (): any[] => [
  {
    id: 'cube-1',
    label: 'Sales',
    kind: 'cube',
    checked: false,
    children: [
      {
        id: 'dim-1',
        label: 'Product',
        kind: 'dimension',
        checked: false,
        children: [
          {
            id: 'hier-1',
            label: 'Brand',
            kind: 'hierarchy',
            checked: false,
            children: [
              { id: 'lvl-1', label: 'Brand Name', kind: 'level', column: 'brand', checked: false, children: [], pivot: false, sort: null, order: 0 },
              { id: 'lvl-2', label: 'Category', kind: 'level', column: 'category', checked: true, children: [], pivot: false, sort: null, order: 1 },
            ],
            pivot: false,
            sort: null,
            order: 0,
          },
        ],
        pivot: false,
        sort: null,
        order: 0,
      },
      {
        id: 'meas-1',
        label: 'Unit Sales',
        kind: 'measure',
        column: 'unit_sales',
        checked: true,
        children: [],
        pivot: false,
        sort: null,
        order: 1,
      },
    ],
    pivot: false,
    sort: null,
    order: 0,
  },
]

test('nodeIcon returns a glyph per kind', () => {
  assert.equal(nodeIcon('cube'), 'Database')
  assert.equal(nodeIcon('measure'), 'Hash')
  assert.equal(nodeIcon('dimension'), 'Database')
  assert.equal(nodeIcon('hierarchy'), 'GitBranch')
  assert.equal(nodeIcon('level'), 'FileText')
})

test('flattenTree depth-first includes all nodes', () => {
  const flat = flattenTree(tree())
  const labels = flat.map((n: any) => n.label)
  assert.ok(labels.includes('Sales'))
  assert.ok(labels.includes('Product'))
  assert.ok(labels.includes('Brand'))
  assert.ok(labels.includes('Brand Name'))
  assert.ok(labels.includes('Category'))
  assert.ok(labels.includes('Unit Sales'))
  assert.equal(flat.length, 6)
})

test('filterBySearch keeps matching nodes and their ancestors', () => {
  const out = filterBySearch(tree(), 'Brand')
  const flat = flattenTree(out)
  const labels = flat.map((n: any) => n.label)
  assert.ok(labels.includes('Sales'), 'cube ancestor kept')
  assert.ok(labels.includes('Product'), 'dimension ancestor kept')
  assert.ok(labels.includes('Brand'), 'hierarchy match kept')
  assert.ok(!labels.includes('Unit Sales'), 'non-matching sibling dropped')
})

test('filterBySearch empty term returns the tree unchanged shape', () => {
  const out = filterBySearch(tree(), '')
  assert.equal(out.length, 1)
  assert.equal(out[0].children.length, 2)
})

test('computeTriState: all checked -> checked', () => {
  const t = tree()
  const allChecked = setNodeChecked([setNodeChecked(t, 'lvl-1', true)[0]], 'lvl-2', true)[0]
  const map = computeTriState([allChecked])
  assert.equal(map.get('cube-1'), 'checked')
})

test('computeTriState: none checked -> unchecked', () => {
  const noneChecked = setNodeChecked([setNodeChecked(tree(), 'lvl-2', false)[0]], 'meas-1', false)[0]
  const map = computeTriState([noneChecked])
  assert.equal(map.get('cube-1'), 'unchecked')
  assert.equal(map.get('dim-1'), 'unchecked')
})

test('computeTriState: mixed -> indeterminate', () => {
  const t = setNodeChecked([setNodeChecked(tree(), 'lvl-2', false)[0]], 'lvl-1', true)[0]
  const map = computeTriState([t])
  assert.equal(map.get('hier-1'), 'indeterminate')
  assert.equal(map.get('dim-1'), 'indeterminate')
  assert.equal(map.get('cube-1'), 'indeterminate')
})

test('setNodeChecked toggles target and descendants', () => {
  const out = setNodeChecked(tree(), 'dim-1', true)[0]
  const dim = out.children[0]
  assert.ok(dim.checked)
  assert.ok(dim.children[0].checked)
  assert.ok(dim.children[0].children[0].checked)
  assert.ok(dim.children[0].children[1].checked)
  assert.ok(out.children[1].checked)
})

test('reorderSiblings clamps out-of-range', () => {
  const out = reorderSiblings(tree(), null, 5, 5)
  assert.equal(out.length, 1)
})

test('cycleSort cycles null -> asc -> desc -> null', () => {
  assert.equal(cycleSort(null), 'asc')
  assert.equal(cycleSort('asc'), 'desc')
  assert.equal(cycleSort('desc'), null)
})

test('togglePivot flips', () => {
  assert.equal(togglePivot(false), true)
  assert.equal(togglePivot(true), false)
})
