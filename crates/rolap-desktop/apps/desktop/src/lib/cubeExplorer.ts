import {
  buildStarterMdxForCube,
  formatCubeMdx,
  formatDimensionLevelMdx,
  formatMeasureMdx,
  type CubeDimensionMeta,
  type CubeLevelMeta,
  type CubeMeasureMeta,
  type CubeMeta,
} from './mdxLanguage.ts'

export type CubeTreeNodeKind =
  | 'cube'
  | 'section'
  | 'measure'
  | 'dimension'
  | 'hierarchy'
  | 'level'

export type CubeTreeKindFilter = 'all' | 'measures' | 'dimensions'

export interface CubeTreeNodeMeta {
  description?: string | null
  datasource?: string | null
  factTable?: string | null
  grain?: string | null
  measureCount?: number
  dimensionCount?: number
  column?: string | null
  aggregation?: string | null
  calculated?: boolean
  expression?: string | null
  formatString?: string | null
  folder?: string | null
  hidden?: boolean
  offset?: string | null
  offsetKey?: string | null
  semiAdditive?: string | null
  table?: string | null
  ref?: string | null
  degenerate?: boolean
  join?: { fact_column?: string; dim_column?: string; relationship?: string } | null
  isCalendar?: boolean
  hierarchyName?: string
  parentDimension?: string
  timePart?: string | null
  cubeSpec?: CubeMeta
  measureSpec?: CubeMeasureMeta
  dimensionSpec?: CubeDimensionMeta
  levelSpec?: CubeLevelMeta
}

export interface CubeTreeNode {
  id: string
  kind: CubeTreeNodeKind
  label: string
  subtitle?: string
  mdxSnippet?: string
  starterMdx?: string
  cubeName: string
  meta?: CubeTreeNodeMeta
  children: CubeTreeNode[]
}

export interface CubeExplorerOptions {
  includeHidden?: boolean
}

function buildMeasureNode(cube: CubeMeta, cubeKey: string, m: CubeMeasureMeta, mi: number): CubeTreeNode {
  const subtitleParts: string[] = []
  if (m.aggregation) subtitleParts.push(m.aggregation)
  if (m.column) subtitleParts.push(m.column)
  if (m.offset) subtitleParts.push(m.offset)
  if (m.semi_additive) subtitleParts.push(m.semi_additive)
  if (m.hidden) subtitleParts.push('hidden')
  const isCalculated = m.aggregation === 'calculated' || Boolean(m.expression && !m.column)
  return {
    id: `${cubeKey}:m:${mi}:${m.name}`,
    kind: 'measure',
    label: m.name,
    subtitle: subtitleParts.join(' · ') || undefined,
    mdxSnippet: formatMeasureMdx(m.name),
    cubeName: cube.name,
    meta: {
      column: m.column ?? null,
      aggregation: m.aggregation ?? null,
      calculated: isCalculated,
      expression: m.expression ?? null,
      formatString: m.format_string ?? null,
      folder: m.folder ?? null,
      hidden: m.hidden === true,
      offset: m.offset ?? null,
      offsetKey: m.offset_key ?? null,
      semiAdditive: m.semi_additive ?? null,
      measureSpec: m,
    },
    children: [],
  }
}

/**
 * Project semantic cube definitions into a hierarchical Cube Explorer / Semantic Layer tree:
 * Cube -> [Measures section (-> Folder subsections) -> Measures, Dimensions section -> Dimensions -> Hierarchies -> Levels].
 */
export function buildCubeExplorerTree(
  cubes: CubeMeta[],
  options: CubeExplorerOptions = {},
): CubeTreeNode[] {
  const includeHidden = options.includeHidden === true
  return cubes.map((cube, ci) => {
    const cubeKey = `cube:${ci}:${cube.name}`
    const rawMeasures = cube.measures ?? []
    const visibleMeasures = includeHidden
      ? rawMeasures
      : rawMeasures.filter((m) => !m.hidden)

    const folderBuckets = new Map<string, CubeTreeNode[]>()
    const rootMeasures: CubeTreeNode[] = []
    visibleMeasures.forEach((m, mi) => {
      const node = buildMeasureNode(cube, cubeKey, m, mi)
      const folder = m.folder?.trim()
      if (folder) {
        const list = folderBuckets.get(folder) ?? []
        list.push(node)
        folderBuckets.set(folder, list)
      } else {
        rootMeasures.push(node)
      }
    })

    const folderNodes: CubeTreeNode[] = Array.from(folderBuckets.entries()).map(([folder, children]) => ({
      id: `${cubeKey}:folder:${folder}`,
      kind: 'section',
      label: folder,
      subtitle: String(children.length),
      cubeName: cube.name,
      meta: { folder },
      children,
    }))
    const measureNodes: CubeTreeNode[] = [...folderNodes, ...rootMeasures]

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
            meta: {
              column: l.column ?? null,
              timePart: l.time_part ?? null,
              hierarchyName: h.name,
              parentDimension: d.name,
              table: d.table ?? null,
              join: d.join ?? null,
              levelSpec: l,
            },
            children: [],
          }
        })
        return {
          id: hierKey,
          kind: 'hierarchy',
          label: h.name,
          subtitle: `${levelNodes.length} level${levelNodes.length === 1 ? '' : 's'}`,
          cubeName: cube.name,
          meta: {
            hierarchyName: h.name,
            parentDimension: d.name,
          },
          children: levelNodes,
        }
      })

      const dimSubtitle = d.is_calendar
        ? `${isDegenerate ? 'degenerate' : d.table || 'dim'} · calendar`
        : isDegenerate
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
        meta: {
          table: d.table ?? null,
          ref: d.ref ?? null,
          degenerate: isDegenerate,
          join: d.join ?? null,
          isCalendar: d.is_calendar === true,
          dimensionSpec: d,
        },
        children: hierarchyNodes,
      }
    })

    const hiddenCount = rawMeasures.length - visibleMeasures.length
    const measuresSubtitle = hiddenCount > 0
      ? `${visibleMeasures.length} (+${hiddenCount} hidden)`
      : String(visibleMeasures.length)

    const sections: CubeTreeNode[] = [
      {
        id: `${cubeKey}:sec:measures`,
        kind: 'section',
        label: 'Measures',
        subtitle: measuresSubtitle,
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
      meta: {
        description: cube.description ?? null,
        datasource: cube.datasource ?? null,
        factTable: cube.fact_table ?? null,
        grain: cube.grain ?? null,
        measureCount: rawMeasures.length,
        dimensionCount: (cube.dimensions ?? []).length,
        cubeSpec: cube,
      },
      children: sections,
    }
  })
}

/**
 * Filter a Cube Explorer tree by search query and optional semantic section filter
 * (`all` | `measures` | `dimensions`), preserving ancestor paths without mutation.
 */
export function filterCubeTree(
  nodes: CubeTreeNode[],
  query: string,
  kindFilter: CubeTreeKindFilter = 'all',
): CubeTreeNode[] {
  const sectionScoped =
    kindFilter === 'all'
      ? nodes
      : nodes.map((cubeNode) => ({
          ...cubeNode,
          children: cubeNode.children.filter((sec) =>
            kindFilter === 'measures' ? sec.label === 'Measures' : sec.label === 'Dimensions',
          ),
        }))

  const q = query.trim().toLowerCase()
  if (!q) return sectionScoped

  const visit = (node: CubeTreeNode): CubeTreeNode | null => {
    const selfMatches =
      node.label.toLowerCase().includes(q) ||
      (node.subtitle?.toLowerCase().includes(q) ?? false) ||
      (node.meta?.expression?.toLowerCase().includes(q) ?? false) ||
      (node.meta?.folder?.toLowerCase().includes(q) ?? false)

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
  for (const node of sectionScoped) {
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

/** Collect every node id that has children, supporting Expand All actions. */
export function collectExpandableCubeIds(nodes: CubeTreeNode[]): Set<string> {
  const ids = new Set<string>()
  const walk = (list: CubeTreeNode[]) => {
    for (const node of list) {
      if (node.children.length > 0) {
        ids.add(node.id)
        walk(node.children)
      }
    }
  }
  walk(nodes)
  return ids
}
