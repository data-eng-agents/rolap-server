/**
 * Density constants mirroring the CSS density vars in src/assets/index.css
 * (--row-h, --header-h, --explorer-row-h, --control-h).
 *
 * Kept in sync by T-UNIT-02: this file and the CSS block must agree for
 * Compact / Standard / Comfortable. When one changes, the other changes in
 * the same commit.
 */
export type Density = 'compact' | 'standard' | 'comfortable'

export const DENSITY: Record<Density, {
  row: number
  header: number
  explorer: number
  control: number
}> = {
  compact: { row: 28, header: 32, explorer: 32, control: 28 },
  standard: { row: 32, header: 36, explorer: 36, control: 30 },
  comfortable: { row: 36, header: 40, explorer: 40, control: 32 },
}

export const DEFAULT_DENSITY: Density = 'compact'
