import type { CubeMeta } from './mdxLanguage.ts'

export interface ExplainStage {
  id: string
  title: string
  summary: string
  detail: string
}

export interface ExplainResult {
  ok: boolean
  source: 'server' | 'offline-preview'
  cube: string
  backend: string
  fact_table: string
  effective_table: string
  used_aggregate_table: boolean
  has_rls: boolean
  role?: string | null
  sql?: string
  stages: ExplainStage[]
}

/**
 * Pure client-side EXPLAIN MDX analyzer used when the server `/mdx/explain`
 * endpoint is unreachable or unconfigured, matching the 4-stage pipeline contract.
 */
export function analyzeMdxOffline(
  mdx: string,
  cubes: CubeMeta[],
  compiledSql?: string | null,
): ExplainResult {
  const fromMatch = /\bFROM\s+\[?([A-Za-z0-9_.\- ]+)\]?/i.exec(mdx)
  const cubeName = (fromMatch?.[1] || cubes[0]?.name || 'Sales').trim()
  const cube = cubes.find((c) => c.name.toLowerCase() === cubeName.toLowerCase()) ?? cubes[0]

  const isDrillthrough = /^\s*DRILLTHROUGH\b/i.test(mdx)
  const hasWith = /\bWITH\s+(MEMBER|SET)\b/i.test(mdx)
  const hasFilter = /\bFILTER\s*\(/i.test(mdx)
  const hasTimeWindow = /\b(YTD|QTD|MTD|PARALLELPERIOD|PCTOFTOTAL)\s*\(/i.test(mdx)
  const hasWhere = /\bWHERE\b/i.test(mdx)

  const measureMatches = Array.from(mdx.matchAll(/\[Measures\]\.\[([^\]]+)\]/gi)).map((m) => m[1])
  const referencedDims = Array.from(
    new Set(
      Array.from(
        mdx.matchAll(/(?:^|[^.])\[([A-Za-z0-9_ ]+)\](?=\.(?:\[|Members\b|AllMembers\b|Children\b))/gi),
      )
        .map((m) => m[1])
        .filter((d) => d.toLowerCase() !== 'measures'),
    ),
  )

  const candidateAgg =
    !isDrillthrough &&
    !hasTimeWindow &&
    !cube?.final_required &&
    cube?.aggregate_tables?.find((agg) => {
      const dimsOk = referencedDims.every((d) =>
        agg.grain_dimensions.some((gd) => gd.split('.')[0].trim().toLowerCase() === d.toLowerCase()),
      )
      const measOk =
        measureMatches.length === 0 ||
        measureMatches.every(
          (m) =>
            agg.measures.some((am) => am.toLowerCase() === m.toLowerCase()) ||
            Boolean(agg.measure_columns?.[m]),
        )
      return dimsOk && measOk
    })

  const factTable = cube?.fact_table || 'fact_table'
  const effectiveTable = candidateAgg ? candidateAgg.table : factTable
  const usedAggregateTable = Boolean(candidateAgg)

  const stages: ExplainStage[] = [
    {
      id: 'mdx_ast',
      title: '1. MDX AST (Offline Preview)',
      summary: `${isDrillthrough ? 'DRILLTHROUGH' : 'SELECT'} on [${cube?.name || cubeName}] · ${measureMatches.length} measure(s) · ${referencedDims.length} dimension(s)`,
      detail: `with_member=${hasWith} | filter_fn=${hasFilter} | slicer_where=${hasWhere} | time_window=${hasTimeWindow}`,
    },
    {
      id: 'olap_ir',
      title: '2. OLAP IR & ADR-0001 Security',
      summary: 'Connect rolap-server for server-bound RLS predicate inspection.',
      detail: `cube=${cube?.name || cubeName} | dimensions=${referencedDims.join(', ') || 'none'}`,
    },
    {
      id: 'rel_plan',
      title: '3. Relational Plan & Aggregate Routing',
      summary: usedAggregateTable
        ? `Matched rollup aggregate table '${effectiveTable}'`
        : cube?.final_required
          ? `Scanning '${factTable}' with FINAL deduplication`
          : `Scanning base fact table '${factTable}'`,
      detail: `effective_table=${effectiveTable} | used_aggregate_table=${usedAggregateTable} | bridge_dims=${(cube?.dimensions.filter((d) => d.bridge).map((d) => d.name) ?? []).join(', ') || 'none'}`,
    },
    {
      id: 'dialect_sql',
      title: '4. Dialect SQL & Capabilities',
      summary: compiledSql ? 'Captured SQL from last execution.' : 'Run query or connect rolap-server for exact compiled dialect SQL.',
      detail: compiledSql || '-- Run query or connect server for compiled dialect SQL --',
    },
  ]

  return {
    ok: true,
    source: 'offline-preview',
    cube: cube?.name || cubeName,
    backend: 'clickhouse',
    fact_table: factTable,
    effective_table: effectiveTable,
    used_aggregate_table: usedAggregateTable,
    has_rls: false,
    sql: compiledSql ?? undefined,
    stages,
  }
}
