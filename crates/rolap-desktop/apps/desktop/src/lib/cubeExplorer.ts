import {
  buildStarterMdxForCube,
  formatCubeMdx,
  formatDimensionLevelMdx,
  formatMeasureMdx,
  type CubeMeta,
} from './mdxLanguage.ts'

export type CubeTreeNodeKind =
  | 'cube'
  | 'section'
  | 'measure'
  | 'dimension'
  | 'hierarchy'
  | 'level'

export interface CubeTreeNode {
  id: string
  kind: CubeTreeNodeKind
  label: string
  subtitle?: string
  mdxSnippet?: string
  starterMdx?: string
  cubeName: string
  children: CubeTreeNode[]
}

/**
 * Project semantic cube definitions into a hierarchical Cube Explorer tree:
 * Cube -> [Measures section -> Measures, Dimensions section -> Dimensions -> Hierarchies -> Levels].
 */
export function buildCubeExplorerTree(cubes: CubeMeta[]): CubeTreeNode[] {
  return cubes.map((cube, ci) => {
    const cubeKey = `cube:${ci}:${cube.name}`
    const measureNodes: CubeTreeNode[] = (cube.measures ?? []).map((m, mi) => {
      const subtitleParts: string[] = []
      if (m.aggregation) subtitleParts.push(m.aggregation)
      if (m.column) subtitleParts.push(m.column)
      return {
        id: `${cubeKey}:m:${mi}:${m.name}`,
        kind: 'measure',
        label: m.name,
        subtitle: subtitleParts.join(' · ') || undefined,
        mdxSnippet: formatMeasureMdx(m.name),
        cubeName: cube.name,
        children: [],
      }
    })

    const dimensionNodes: CubeTreeNode[] = (cube.dimensions ?? []).map((d, di) => {
      const dimKey = `${cubeKey}:d:${di}:${d.name}`
      const isDegenerate = !d.table && !d.join
      const hierarchyNodes: CubeTreeNode[] = (d.hierarchies ?? []).map((h, hi) => {
        const hierKey = `${dimKey}:h:${hi}:${h.name}`
        const levelNodes: CubeTreeNode[] = (h.levels ?? []).map((l, li) => {
          const levelParts: string[] = []
          if (l.column) levelParts.push(l.column)
          if (l.time_part) levelParts.push(l.time_part)
          return {
            id: `${hierKey}:l:${li}:${l.name}`,
            kind: 'level',
            label: l.name,
            subtitle: levelParts.join(' · ') || undefined,
            mdxSnippet: formatDimensionLevelMdx(d.name, h.name, l.name),
            cubeName: cube.name,
            children: [],
          }
        })
        return {
          id: hierKey,
          kind: 'hierarchy',
          label: h.name,
          subtitle: `${levelNodes.length} level${levelNodes.length === 1 ? '' : 's'}`,
          cubeName: cube.name,
          children: levelNodes,
        }
      })

      const dimSubtitle = isDegenerate
        ? 'degenerate'
        : d.table
          ? d.table
          : d.ref
            ? `ref ${d.ref}`
            : undefined

      return {
        id: dimKey,
        kind: 'dimension',
        label: d.name,
        subtitle: dimSubtitle,
        cubeName: cube.name,
        children: hierarchyNodes,
      }
    })

    const sections: CubeTreeNode[] = [
      {
        id: `${cubeKey}:sec:measures`,
        kind: 'section',
        label: 'Measures',
        subtitle: String(measureNodes.length),
        cubeName: cube.name,
        children: measureNodes,
      },
      {
        id: `${cubeKey}:sec:dimensions`,
        kind: 'section',
        label: 'Dimensions',
        subtitle: String(dimensionNodes.length),
        cubeName: cube.name,
        children: dimensionNodes,
      },
    ]

    const cubeSubtitleParts: string[] = []
    if (cube.datasource) cubeSubtitleParts.push(cube.datasource)
    if (cube.fact_table) cubeSubtitleParts.push(cube.fact_table)

    return {
      id: cubeKey,
      kind: 'cube',
      label: cube.name,
      subtitle: cubeSubtitleParts.join(' · ') || undefined,
      mdxSnippet: formatCubeMdx(cube.name),
      starterMdx: buildStarterMdxForCube(cube),
      cubeName: cube.name,
      children: sections,
    }
  })
}

/**
 * Filter a Cube Explorer tree by search query, keeping matching nodes and their
 * full ancestor paths intact without mutating the source nodes.
 */
export function filterCubeTree(nodes: CubeTreeNode[], query: string): CubeTreeNode[] {
  const q = query.trim().toLowerCase()
  if (!q) return nodes

  const visit = (node: CubeTreeNode): CubeTreeNode | null => {
    const selfMatches =
      node.label.toLowerCase().includes(q) ||
      (node.subtitle?.toLowerCase().includes(q) ?? false)

    if (selfMatches) {
      return {
        ...node,
        children: node.children.map((child) => ({ ...child })),
      }
    }

    const keptChildren: CubeTreeNode[] = []
    for (const child of node.children) {
      const next = visit(child)
      if (next) keptChildren.push(next)
    }

    if (keptChildren.length > 0) {
      return {
        ...node,
        children: keptChildren,
      }
    }

    return null
  }

  const out: CubeTreeNode[] = []
  for (const node of nodes) {
    const kept = visit(node)
    if (kept) out.push(kept)
  }
  return out
}

/** Expand the first cube and its Measures/Dimensions sections by default. */
export function defaultExpandedCubeIds(nodes: CubeTreeNode[]): Set<string> {
  const ids = new Set<string>()
  const firstCube = nodes[0]
  if (!firstCube) return ids
  ids.add(firstCube.id)
  for (const sec of firstCube.children) {
    ids.add(sec.id)
  }
  return ids
}
