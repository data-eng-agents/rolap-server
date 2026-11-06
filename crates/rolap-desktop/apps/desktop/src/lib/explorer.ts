/**
 * Pure logic for the Data Explorer tree model.
 *
 * Framework-free so it can be unit-tested under node:test. The Vue component
 * (`DataExplorer.vue`) wires this to the `get_cube_graph` response and to
 * pointer reorder.
 *
 * Node kinds (structural glyphs, since the cube graph carries no ClickHouse
 * types): cube, measure, dimension, hierarchy, level.
 */
export type ExplorerNodeKind =
  | 'cube'
  | 'measure'
  | 'dimension'
  | 'hierarchy'
  | 'level'

export interface ExplorerNode {
  id: string
  label: string
  kind: ExplorerNodeKind
  /** The underlying column name, when the node maps to one (measure/level). */
  column?: string
  /** Whether this node is included in the result set. Tri-state derived. */
  checked: boolean
  children: ExplorerNode[]
  /** Pivot marker: node is on the pivot (rows/columns) axis. */
  pivot: boolean
  /** Sort badge: 'asc' | 'desc' | null. */
  sort: 'asc' | 'desc' | null
  /** Stable display order (pointer reorder mutates this). */
  order: number
}

const NODE_ICONS: Record<ExplorerNodeKind, string> = {
  cube: 'Database',
  measure: 'Hash',
  dimension: 'Database',
  hierarchy: 'GitBranch',
  level: 'FileText',
}

export function nodeIcon(kind: ExplorerNodeKind): string {
  return NODE_ICONS[kind]
}

/**
 * Flatten the tree into depth-first order, skipping nothing (search/expand
 * filtering happens in the component). Used for virtualization and iteration.
 */
export function flattenTree(
  roots: ExplorerNode[],
  opts: { includeCollapsedChildren?: boolean } = {},
): ExplorerNode[] {
  const { includeCollapsedChildren = false } = opts
  const out: ExplorerNode[] = []
  const walk = (node: ExplorerNode) => {
    out.push(node)
    if (node.children.length && (includeCollapsedChildren || true)) {
      // The component controls collapse visually; here we always descend so
      // virtualization sees the full logical set.
      for (const c of node.children) walk(c)
    }
  }
  for (const r of roots) walk(r)
  return out
}

/**
 * Filter nodes by a search term, keeping ancestors of matches so matches stay
 * reachable. Returns a new tree shape (shallow-copied nodes) with only
 * matching branches.
 */
export function filterBySearch(
  roots: ExplorerNode[],
  term: string,
): ExplorerNode[] {
  const t = term.toLowerCase().trim()
  if (!t) return roots.map((r) => ({ ...r, children: [...r.children] }))

  const walk = (node: ExplorerNode): ExplorerNode | null => {
    const match = node.label.toLowerCase().includes(t)
    const keptChildren: ExplorerNode[] = []
    for (const c of node.children) {
      const kept = walk(c)
      if (kept) keptChildren.push(kept)
    }
    if (match || keptChildren.length) {
      return { ...node, children: keptChildren }
    }
    return null
  }

  const out: ExplorerNode[] = []
  for (const r of roots) {
    const kept = walk(r)
    if (kept) out.push(kept)
  }
  return out
}

/**
 * Compute tri-state for every node from its leaf checks: a node is checked
 * only when all descendants are checked, unchecked when none are, otherwise
 * indeterminate (represented as checked=false with an `indeterminate` flag
 * carried on the node via a symbol property is not possible here, so we
 * return a separate map).
 *
 * Returns a map id -> 'checked' | 'unchecked' | 'indeterminate'.
 */
export function computeTriState(roots: ExplorerNode[]): Map<string, string> {
  const out = new Map<string, string>()

  const walk = (node: ExplorerNode): string => {
    if (node.children.length === 0) {
      const state = node.checked ? 'checked' : 'unchecked'
      out.set(node.id, state)
      return state
    }
    const childStates = node.children.map(walk)
    const allChecked = childStates.every((s) => s === 'checked')
    const allUnchecked = childStates.every((s) => s === 'unchecked')
    const state = allChecked
      ? 'checked'
      : allUnchecked
        ? 'unchecked'
        : 'indeterminate'
    out.set(node.id, state)
    // A parent's explicit check only matters when it has no children; for
    // branch nodes the derived state wins.
    return state
  }

  for (const r of roots) walk(r)
  return out
}

/**
 * Apply a checked/unchecked toggle to a node and propagate down to all
 * descendants. Returns a new tree with the change applied.
 */
export function setNodeChecked(
  roots: ExplorerNode[],
  id: string,
  checked: boolean,
): ExplorerNode[] {
  const walk = (node: ExplorerNode): ExplorerNode => {
    if (node.id === id) {
      return {
        ...node,
        checked,
        children: node.children.map((c) =>
          setNodeChecked([c], c.id, checked)[0],
        ),
      }
    }
    return {
      ...node,
      children: node.children.map((c) => walk(c)),
    }
  }
  return roots.map(walk)
}

/**
 * Reorder: move the node at `fromIndex` to `toIndex` among siblings of the
 * same parent, used by pointer reorder (forceFallback: true). Returns a new
 * tree (nodes shallow-copied along the path to the reordered parent).
 */
export function reorderSiblings(
  roots: ExplorerNode[],
  parentId: string | null,
  fromIndex: number,
  toIndex: number,
): ExplorerNode[] {
  if (parentId === null) {
    const out = [...roots]
    if (fromIndex < 0 || fromIndex >= out.length || toIndex < 0 || toIndex >= out.length)
      return out
    const [moved] = out.splice(fromIndex, 1)
    out.splice(toIndex, 0, moved)
    for (let i = 0; i < out.length; i++) out[i].order = i
    return out
  }

  const walk = (
    nodes: ExplorerNode[],
    pid: string,
  ): { found: boolean; out: ExplorerNode[] } => {
    const out: ExplorerNode[] = []
    let didReorder = false
    for (const n of nodes) {
      if (n.id === pid && !didReorder) {
        const list = [...n.children]
        if (
          fromIndex >= 0 &&
          fromIndex < list.length &&
          toIndex >= 0 &&
          toIndex < list.length
        ) {
          const [moved] = list.splice(fromIndex, 1)
          list.splice(toIndex, 0, moved)
          for (let i = 0; i < list.length; i++) list[i].order = i
          didReorder = true
        }
        out.push({ ...n, children: list })
        continue
      }
      const rec = walk(n.children, pid)
      if (rec.found && !didReorder) {
        didReorder = true
      }
      out.push({ ...n, children: rec.out })
    }
    return { found: didReorder, out }
  }

  return walk(roots, parentId).out
}

/** Sort badge toggle cycle: null -> asc -> desc -> null. */
export function cycleSort(sort: 'asc' | 'desc' | null): 'asc' | 'desc' | null {
  if (sort === null) return 'asc'
  if (sort === 'asc') return 'desc'
  return null
}

/** Pivot marker toggle. */
export function togglePivot(pivot: boolean): boolean {
  return !pivot
}
