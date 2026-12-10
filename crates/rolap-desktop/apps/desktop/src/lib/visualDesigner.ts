import type {
  CubeAggregateTableMeta,
  CubeBridgeJoinMeta,
  CubeDimensionMeta,
  CubeMeta,
} from './mdxLanguage.ts'
import {
  parseCubeYamlToMeta,
  serializeAggregateTablesSection,
  spliceSection,
  updateCubeMetadataInYaml,
  upsertDimensionInYaml,
} from './semanticManager.ts'

export type DesignerNodeKind = 'fact' | 'dimension' | 'snowflake' | 'aggregate'

export interface DesignerNode {
  id: string
  kind: DesignerNodeKind
  label: string
  subtitle: string
  position: { x: number; y: number }
  cubeName: string
  dimension?: CubeDimensionMeta
  aggregateTable?: CubeAggregateTableMeta
  finalRequired?: boolean
}

export interface DesignerEdge {
  id: string
  source: string
  target: string
  label: string
  kind: 'star' | 'snowflake' | 'bridge' | 'aggregate'
  relationship?: string
}

export interface DesignerValidationIssue {
  severity: 'error' | 'warning'
  target: string
  message: string
}

export interface DesignerGraphModel {
  nodes: DesignerNode[]
  edges: DesignerEdge[]
  issues: DesignerValidationIssue[]
}

/**
 * Computes any cycles or dangling `parent_dimension` chains on a cube.
 */
export function validateDesignerTopology(cube: CubeMeta): DesignerValidationIssue[] {
  const issues: DesignerValidationIssue[] = []
  const dimNames = new Map<string, CubeDimensionMeta>()
  for (const d of cube.dimensions) {
    dimNames.set(d.name.trim().toLowerCase(), d)
  }

  for (const dim of cube.dimensions) {
    if (dim.parent_dimension) {
      const visited = new Set<string>([dim.name.trim().toLowerCase()])
      let cur: CubeDimensionMeta | undefined = dim
      while (cur?.parent_dimension) {
        const parentKey = cur.parent_dimension.trim().toLowerCase()
        if (!dimNames.has(parentKey)) {
          issues.push({
            severity: 'error',
            target: dim.name,
            message: `Dimension '${dim.name}' references missing parent_dimension '${cur.parent_dimension}'.`,
          })
          break
        }
        if (visited.has(parentKey)) {
          issues.push({
            severity: 'error',
            target: dim.name,
            message: `Cycle detected in parent_dimension chain starting at '${dim.name}'.`,
          })
          break
        }
        visited.add(parentKey)
        cur = dimNames.get(parentKey)
      }
    }

    if (dim.join && dim.bridge?.bridge_table) {
      issues.push({
        severity: 'error',
        target: dim.name,
        message: `Dimension '${dim.name}' cannot declare both 'join' and 'bridge'.`,
      })
    }

    if (dim.table && !dim.ref && !dim.join && !dim.bridge) {
      issues.push({
        severity: 'warning',
        target: dim.name,
        message: `Table-backed dimension '${dim.name}' has no join or bridge edge to the fact table.`,
      })
    }
  }

  for (const agg of cube.aggregate_tables ?? []) {
    for (const gd of agg.grain_dimensions) {
      const dimPart = gd.split('.')[0]?.trim().toLowerCase()
      if (dimPart && !dimNames.has(dimPart)) {
        issues.push({
          severity: 'warning',
          target: agg.table,
          message: `Aggregate table '${agg.table}' references unknown grain dimension '${gd}'.`,
        })
      }
    }
  }

  return issues
}

/**
 * Builds deterministic Star, Snowflake, M:M Bridge, and Aggregate Table ER graph
 * coordinates for a semantic cube model without touching `@vue-flow/core` types.
 */
export function buildDesignerGraph(cubes: CubeMeta[]): DesignerGraphModel {
  if (cubes.length === 0) {
    return { nodes: [], edges: [], issues: [] }
  }
  const cube = cubes[0]
  const issues = validateDesignerTopology(cube)
  const nodes: DesignerNode[] = []
  const edges: DesignerEdge[] = []

  const factId = `fact::${cube.name}`
  nodes.push({
    id: factId,
    kind: 'fact',
    label: cube.name,
    subtitle: cube.fact_table || 'fact_table unset',
    position: { x: 0, y: 0 },
    cubeName: cube.name,
    finalRequired: Boolean(cube.final_required),
  })

  const dimByName = new Map<string, CubeDimensionMeta>()
  for (const d of cube.dimensions) {
    dimByName.set(d.name.trim().toLowerCase(), d)
  }

  // Depth calculation: 1 for direct star / bridge / degenerate dims, 2+ for snowflake children.
  const depthOf = (d: CubeDimensionMeta, seen = new Set<string>()): number => {
    if (!d.parent_dimension) return 1
    const key = d.parent_dimension.trim().toLowerCase()
    if (seen.has(key)) return 2
    const parent = dimByName.get(key)
    if (!parent) return 2
    seen.add(d.name.trim().toLowerCase())
    return 1 + depthOf(parent, seen)
  }

  const starDims = cube.dimensions.filter((d) => !d.parent_dimension)
  const snowflakeDims = cube.dimensions.filter((d) => Boolean(d.parent_dimension))

  const starAngles = new Map<string, number>()
  const starCount = Math.max(starDims.length, 1)
  starDims.forEach((dim, idx) => {
    const angle = (2 * Math.PI * idx) / starCount - Math.PI / 2
    starAngles.set(dim.name.trim().toLowerCase(), angle)
    const radius = 310
    const x = Math.round(Math.cos(angle) * radius)
    const y = Math.round(Math.sin(angle) * radius)
    const nodeId = `dim::${dim.name}`
    nodes.push({
      id: nodeId,
      kind: 'dimension',
      label: dim.name,
      subtitle: dim.table || (dim.ref ? `ref: ${dim.ref}` : 'degenerate'),
      position: { x, y },
      cubeName: cube.name,
      dimension: dim,
    })

    if (dim.bridge?.bridge_table) {
      const weightSuffix = dim.bridge.weight_column ? ` (wt: ${dim.bridge.weight_column})` : ''
      edges.push({
        id: `edge::${factId}->${nodeId}`,
        source: factId,
        target: nodeId,
        label: `M:M via ${dim.bridge.bridge_table}${weightSuffix}`,
        kind: 'bridge',
        relationship: 'many_to_many',
      })
    } else if (dim.join) {
      edges.push({
        id: `edge::${factId}->${nodeId}`,
        source: factId,
        target: nodeId,
        label: `${dim.join.fact_column || '?'} -> ${dim.join.dim_column || '?'}`,
        kind: 'star',
        relationship: dim.join.relationship || 'many_to_one',
      })
    } else {
      edges.push({
        id: `edge::${factId}->${nodeId}`,
        source: factId,
        target: nodeId,
        label: dim.ref ? `ref: ${dim.ref}` : 'degenerate',
        kind: 'star',
        relationship: dim.ref ? 'conformed' : 'degenerate',
      })
    }
  })

  snowflakeDims.forEach((dim, idx) => {
    const depth = depthOf(dim)
    const parentKey = dim.parent_dimension!.trim().toLowerCase()
    const baseAngle = starAngles.get(parentKey) ?? (2 * Math.PI * idx) / Math.max(snowflakeDims.length, 1)
    const offsetAngle = baseAngle + (idx % 2 === 0 ? 0.16 : -0.16)
    const radius = 310 + (depth - 1) * 260
    const x = Math.round(Math.cos(offsetAngle) * radius)
    const y = Math.round(Math.sin(offsetAngle) * radius)
    const nodeId = `dim::${dim.name}`
    nodes.push({
      id: nodeId,
      kind: 'snowflake',
      label: dim.name,
      subtitle: dim.table || `parent: ${dim.parent_dimension}`,
      position: { x, y },
      cubeName: cube.name,
      dimension: dim,
    })

    const sourceId = dimByName.has(parentKey)
      ? `dim::${dimByName.get(parentKey)!.name}`
      : factId
    const label = dim.join
      ? `${dim.join.fact_column || '?'} -> ${dim.join.dim_column || '?'}`
      : `snowflake -> ${dim.parent_dimension}`
    edges.push({
      id: `edge::${sourceId}->${nodeId}`,
      source: sourceId,
      target: nodeId,
      label,
      kind: 'snowflake',
      relationship: dim.join?.relationship || 'many_to_one',
    })
  })

  const aggList = cube.aggregate_tables ?? []
  aggList.forEach((agg, idx) => {
    const x = -220 + idx * 240
    const y = 470
    const aggId = `agg::${agg.table}`
    nodes.push({
      id: aggId,
      kind: 'aggregate',
      label: agg.table,
      subtitle: `${agg.grain_dimensions.length} dim grain · ${agg.measures.length} measure(s)`,
      position: { x, y },
      cubeName: cube.name,
      aggregateTable: agg,
    })
    edges.push({
      id: `edge::${aggId}->${factId}`,
      source: aggId,
      target: factId,
      label: 'MV rollup route',
      kind: 'aggregate',
    })
  })

  return { nodes, edges, issues }
}

/** Toggles `final_required` cleanly on the active cube YAML buffer. */
export function setCubeFinalRequiredInYaml(
  yamlText: string,
  finalRequired: boolean,
): { yaml: string; error?: string } {
  const cubes = parseCubeYamlToMeta(yamlText)
  if (cubes.length === 0) {
    return { yaml: yamlText, error: 'No `cube:` section found in active YAML file' }
  }
  const c = cubes[0]
  return updateCubeMetadataInYaml(yamlText, {
    name: c.name,
    description: c.description,
    datasource: c.datasource,
    fact_table: c.fact_table,
    grain: c.grain,
    final_required: finalRequired,
  })
}

/** Inserts or updates an aggregate table rollup mapping on the active cube YAML buffer. */
export function upsertAggregateTableInYaml(
  yamlText: string,
  input: CubeAggregateTableMeta,
  originalTable?: string,
): { yaml: string; error?: string } {
  const table = input.table.trim()
  if (!table) {
    return { yaml: yamlText, error: 'Aggregate table name is required' }
  }
  const cubes = parseCubeYamlToMeta(yamlText)
  if (cubes.length === 0) {
    return { yaml: yamlText, error: 'No `cube:` section found in active YAML file' }
  }
  const list = [...(cubes[0].aggregate_tables ?? [])]
  const lookup = (originalTable ?? table).trim().toLowerCase()
  const idx = list.findIndex((a) => a.table.trim().toLowerCase() === lookup)
  const cleanItem: CubeAggregateTableMeta = {
    table,
    grain_dimensions: input.grain_dimensions.map((g) => g.trim()).filter(Boolean),
    measures: input.measures.map((m) => m.trim()).filter(Boolean),
    ...(input.measure_columns && Object.keys(input.measure_columns).length > 0
      ? { measure_columns: input.measure_columns }
      : {}),
  }
  if (idx >= 0) list[idx] = cleanItem
  else list.push(cleanItem)

  // Compute body indentation by inspecting first property under `cube:`
  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const cubeLineIdx = lines.findIndex((l) => /^cube\s*:/.test(l.trim()))
  let bodyIndent = 2
  if (cubeLineIdx >= 0) {
    for (let i = cubeLineIdx + 1; i < lines.length; i++) {
      const trimmed = lines[i].trim()
      if (!trimmed || trimmed.startsWith('#')) continue
      bodyIndent = lines[i].length - lines[i].trimStart().length
      break
    }
  }
  const block = serializeAggregateTablesSection(list, bodyIndent)
  return { yaml: spliceSection(yamlText, 'aggregate_tables', block) }
}

/** Deletes a declared aggregate table entry cleanly from active YAML buffer. */
export function deleteAggregateTableInYaml(
  yamlText: string,
  tableName: string,
): { yaml: string; error?: string } {
  const cubes = parseCubeYamlToMeta(yamlText)
  if (cubes.length === 0) {
    return { yaml: yamlText, error: 'No `cube:` section found in active YAML file' }
  }
  const nextList = (cubes[0].aggregate_tables ?? []).filter(
    (a) => a.table.trim().toLowerCase() !== tableName.trim().toLowerCase(),
  )
  const lines = yamlText.replace(/\r\n/g, '\n').split('\n')
  const cubeLineIdx = lines.findIndex((l) => /^cube\s*:/.test(l.trim()))
  let bodyIndent = 2
  if (cubeLineIdx >= 0) {
    for (let i = cubeLineIdx + 1; i < lines.length; i++) {
      const trimmed = lines[i].trim()
      if (!trimmed || trimmed.startsWith('#')) continue
      bodyIndent = lines[i].length - lines[i].trimStart().length
      break
    }
  }
  const block = serializeAggregateTablesSection(nextList, bodyIndent)
  return { yaml: spliceSection(yamlText, 'aggregate_tables', block) }
}

/** Updates a dimension's snowflake parent or M:M bridge join configuration in YAML. */
export function updateDimensionJoinInYaml(
  yamlText: string,
  dimName: string,
  opts: {
    table?: string | null
    parent_dimension?: string | null
    fact_column?: string | null
    dim_column?: string | null
    relationship?: string | null
    bridge?: CubeBridgeJoinMeta | null
  },
): { yaml: string; error?: string } {
  const cubes = parseCubeYamlToMeta(yamlText)
  if (cubes.length === 0) {
    return { yaml: yamlText, error: 'No `cube:` section found in active YAML file' }
  }
  const existing = cubes[0].dimensions.find(
    (d) => d.name.trim().toLowerCase() === dimName.trim().toLowerCase(),
  )
  if (!existing) {
    return { yaml: yamlText, error: `Dimension '${dimName}' not found` }
  }
  const useBridge = Boolean(opts.bridge?.bridge_table?.trim())
  return upsertDimensionInYaml(
    yamlText,
    {
      name: existing.name,
      table: opts.table !== undefined ? opts.table : existing.table,
      parent_dimension:
        opts.parent_dimension !== undefined ? opts.parent_dimension : existing.parent_dimension,
      is_calendar: existing.is_calendar,
      degenerate: !useBridge && !(opts.table ?? existing.table) && !opts.fact_column,
      fact_column: useBridge ? null : opts.fact_column ?? existing.join?.fact_column,
      dim_column: useBridge ? null : opts.dim_column ?? existing.join?.dim_column,
      relationship: useBridge ? null : opts.relationship ?? existing.join?.relationship,
      bridge: useBridge ? opts.bridge : null,
    },
    existing.name,
  )
}
