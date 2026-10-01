/**
 * CubeGraph -> Vue Flow adapter (XMLA_SPEC.md §3.4/§3.5).
 *
 * Pure functions only: the canvas component owns rendering, this owns
 * geometry. Tested with the Node built-in test runner
 * (`node --test src/lib/xmla/cube-graph-adapter.test.ts`) — the desktop app
 * has no Vitest dependency and adding one is not warranted for ~100 lines
 * of pure logic.
 */

export interface Measure {
  name: string
  column: string | null
  aggregation: string
  expression: string | null
  calculated?: boolean
}

export interface Level {
  name: string
  column: string
}

export interface Join {
  factColumn: string
  dimColumn: string
  relationship: string
}

export interface FlowNodeData {
  label: string
  factTable?: string
  grain?: string
  description?: string | null
  measures?: Measure[]
  levels?: Level[]
  join?: Join
  table?: string | null
  ref?: string | null
  roleCount?: number
}

export interface FlowNode {
  id: string
  type: 'fact' | 'dimension'
  position: { x: number; y: number }
  data: FlowNodeData
}

export interface FlowEdge {
  id: string
  source: string
  target: string
  label: string
  data: { factColumn: string; dimColumn: string; relationship: string }
}

export interface FlowGraph {
  nodes: FlowNode[]
  edges: FlowEdge[]
}

interface RawCube {
  name: string
  description?: string | null
  datasource?: string
  fact_table?: string
  grain?: string
  source_file?: string
  measures?: Measure[]
  dimensions?: Array<{
    name: string
    table?: string | null
    ref?: string | null
    join?: { fact_column: string; dim_column: string; relationship: string } | null
    hierarchies?: Array<{ name: string; levels?: Level[] }>
  }>
  roles?: unknown[]
}

const slug = (s: string) => s.replace(/\s+/g, '_')

/** Convert the server/local cube graph JSON into nodes + edges. */
export function toFlowGraph(payload: { cubes?: RawCube[]; notes?: unknown[] }): FlowGraph {
  const nodes: FlowNode[] = []
  const edges: FlowEdge[] = []

  for (const cube of payload.cubes ?? []) {
    const cubeId = `cube:${slug(cube.name)}`
    const measures = (cube.measures ?? []).map((m) => ({
      ...m,
      calculated: m.aggregation === 'calculated',
    }))

    nodes.push({
      id: cubeId,
      type: 'fact',
      position: { x: 0, y: 0 },
      data: {
        label: cube.name,
        factTable: cube.fact_table ?? '',
        grain: cube.grain ?? '',
        description: cube.description ?? null,
        measures,
        roleCount: cube.roles?.length ?? 0,
      },
    })

    for (const dim of cube.dimensions ?? []) {
      const dimId = `dim:${slug(cube.name)}.${slug(dim.name)}`
      const levels = (dim.hierarchies ?? []).flatMap((h) => h.levels ?? [])
      nodes.push({
        id: dimId,
        type: 'dimension',
        position: { x: 0, y: 0 },
        data: {
          label: dim.name,
          table: dim.table ?? null,
          ref: dim.ref ?? null,
          levels,
          join: dim.join
            ? {
                factColumn: dim.join.fact_column,
                dimColumn: dim.join.dim_column,
                relationship: dim.join.relationship,
              }
            : undefined,
        },
      })

      if (dim.join) {
        edges.push({
          id: `${cubeId}->${dimId}`,
          source: cubeId,
          target: dimId,
          label: dim.join.relationship,
          data: {
            factColumn: dim.join.fact_column,
            dimColumn: dim.join.dim_column,
            relationship: dim.join.relationship,
          },
        })
      }
    }
  }

  return { nodes, edges }
}

export interface StarLayoutOptions {
  radius: number
  center: { x: number; y: number }
}

/**
 * Radial star layout: fact node(s) at the centre, dimension nodes evenly
 * spaced on a circle around them.
 *
 * Deliberately trigonometry-only — ELK is reserved for the multi-cube
 * layered graph (XMLA_PLAN.md F3); a star needs no layout engine.
 */
export function starLayout(
  nodes: FlowNode[],
  options: StarLayoutOptions,
): Map<string, { x: number; y: number }> {
  const { radius, center } = options
  const positions = new Map<string, { x: number; y: number }>()
  const facts = nodes.filter((n) => n.type === 'fact')
  const dims = nodes.filter((n) => n.type === 'dimension')

  // Multiple cubes: ring the facts so they do not stack.
  if (facts.length <= 1) {
    for (const f of facts) positions.set(f.id, { ...center })
  } else {
    const factRadius = Math.max(120, radius * 0.35)
    facts.forEach((f, i) => {
      const a = (2 * Math.PI * i) / facts.length - Math.PI / 2
      positions.set(f.id, {
        x: center.x + factRadius * Math.cos(a),
        y: center.y + factRadius * Math.sin(a),
      })
    })
  }

  const n = dims.length
  dims.forEach((d, i) => {
    // Offset by -90deg so the first dimension sits at the top.
    const angle = n === 0 ? 0 : (2 * Math.PI * i) / n - Math.PI / 2
    positions.set(d.id, {
      x: center.x + radius * Math.cos(angle),
      y: center.y + radius * Math.sin(angle),
    })
  })

  return positions
}

/** Axis-aligned overlap test used by the layout test. */
export function hasOverlap(
  boxes: Array<{ id: string; x: number; y: number; width?: number; height?: number }>,
  gap = 0,
): boolean {
  const w = 220
  const h = 140
  for (let i = 0; i < boxes.length; i++) {
    for (let j = i + 1; j < boxes.length; j++) {
      const a = boxes[i]
      const b = boxes[j]
      const aw = a.width ?? w
      const ah = a.height ?? h
      const bw = b.width ?? w
      const bh = b.height ?? h
      const overlapX = Math.abs(a.x - b.x) * 2 < aw + bw - gap * 2
      const overlapY = Math.abs(a.y - b.y) * 2 < ah + bh - gap * 2
      if (overlapX && overlapY) return true
    }
  }
  return false
}
