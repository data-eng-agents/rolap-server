/**
 * Pure logic for the Profile panel (Stage 1).
 *
 * Builds a schema table from a cube graph, marking values "unavailable"
 * (R-12: never invent a number — show `—`/unavailable instead).
 *
 * Framework-free, unit-tested under node:test.
 */
export interface ProfileMeasure {
  name: string
  column?: string | null
  aggregation?: string | null
  expression?: string | null
  available: boolean
}

export interface ProfileDimension {
  name: string
  table?: string | null
  available: boolean
  hierarchies: ProfileHierarchy[]
}

export interface ProfileHierarchy {
  name: string
  levels: ProfileLevel[]
}

export interface ProfileLevel {
  name: string
  column?: string | null
  available: boolean
}

export interface ProfileCube {
  name: string
  factTable?: string | null
  grain?: string | null
  available: boolean
  measures: ProfileMeasure[]
  dimensions: ProfileDimension[]
}

/** Placeholder rendered when a value is not available (R-12). */
export const UNAVAILABLE = '—'

/** A value is "available" when it is a non-empty string. */
export function isAvailable(v: string | null | undefined): v is string {
  return typeof v === 'string' && v.length > 0
}

/** Return the value or the unavailable placeholder. */
export function unavailableWhen(
  v: string | null | undefined,
  fallback: string = UNAVAILABLE,
): string {
  return isAvailable(v) ? v : fallback
}

/** A measure is available only if it has a name. */
export function measureAvailable(m: { name: string }): boolean {
  return isAvailable(m.name)
}

/** Build profile rows from the raw cube graph (the `get_cube_graph` shape). */
export function buildProfile(
  graph: {
    cubes: Array<{
      name: string
      fact_table?: string | null
      grain?: string | null
      measures: Array<{
        name?: string | null
        column?: string | null
        aggregation?: string | null
        expression?: string | null
      }>
      dimensions: Array<{
        name: string
        table?: string | null
        hierarchies: Array<{
          name: string
          levels: Array<{ name?: string | null; column?: string | null }>
        }>
      }>
    }>
  },
): ProfileCube[] {
  return (graph.cubes ?? []).map((c) => ({
    name: c.name,
    factTable: c.fact_table ?? null,
    grain: c.grain ?? null,
    available: isAvailable(c.name),
    measures: (c.measures ?? []).map((m) => ({
      name: m.name ?? '',
      column: m.column ?? null,
      aggregation: m.aggregation ?? null,
      expression: m.expression ?? null,
      available: measureAvailable({ name: m.name ?? '' }),
    })),
    dimensions: (c.dimensions ?? []).map((d) => ({
      name: d.name,
      table: d.table ?? null,
      available: isAvailable(d.name),
      hierarchies: (d.hierarchies ?? []).map((h) => ({
        name: h.name,
        levels: (h.levels ?? []).map((l) => ({
          name: l.name ?? '',
          column: l.column ?? null,
          available: isAvailable(l.name),
        })),
      })),
    })),
  }))
}

/** Count available measures across all cubes. */
export function availableMeasureCount(cubes: ProfileCube[]): number {
  return cubes.reduce(
    (acc, c) => acc + c.measures.filter(measureAvailable).length,
    0,
  )
}

/** Count available dimensions across all cubes. */
export function availableDimensionCount(cubes: ProfileCube[]): number {
  return cubes.reduce((acc, c) => acc + c.dimensions.filter((d) => d.available).length, 0)
}
