/**
 * Pure domain catalog & validation helpers for the Informative Studio Landing
 * Page (`src/pages/Index.vue`). Kept framework-free so `node:test` verifies
 * every contract without spinning up a browser.
 */

export interface CapabilityGroup {
  id: string
  title: string
  items: string[]
}

export interface ValuePillar {
  id: 'pushdown' | 'parity' | 'governance'
  title: string
  description: string
}

export interface StudioShortcutItem {
  id: string
  keys: string[]
  label: string
  route?: string
  triggerCommandPalette?: boolean
}

export const MAX_DROPPED_SCHEMA_BYTES = 512 * 1024

export const CAPABILITY_GROUPS: readonly CapabilityGroup[] = [
  {
    id: 'engines',
    title: 'OLAP & Lakehouse Engines',
    items: [
      'ClickHouse (Native / HTTP)',
      'StarRocks',
      'Apache Doris',
      'DuckDB v2',
      'Iceberg REST (Polaris)',
    ],
  },
  {
    id: 'protocols',
    title: 'BI & Protocol Endpoints',
    items: [
      'Excel PivotTables (XMLA / MDX)',
      'Power BI / Power Query M',
      'PostgreSQL Wire SQL',
      'Governed AI MCP',
    ],
  },
  {
    id: 'semantics',
    title: 'Semantic Modeling & Security',
    items: [
      'Star / Snowflake / Degenerate',
      'Semi-Additive & Period Offsets',
      'IR Row-Level Security',
      'Governed Drillthrough',
    ],
  },
  {
    id: 'exports',
    title: 'Exports & GitOps Workflows',
    items: [
      'Clean .xlsx',
      'Live .odc',
      'Formula-Safe CSV',
      'RLS Share Links',
      'YAML GitOps',
    ],
  },
] as const

export const VALUE_PILLARS: readonly ValuePillar[] = [
  {
    id: 'pushdown',
    title: 'Live SQL pushdown, zero ETL',
    description:
      'Compile MDX, PostgreSQL Wire SQL, and MCP calls directly to native warehouse SQL — zero cube processing and zero duplicated storage.',
  },
  {
    id: 'parity',
    title: 'Excel-verified XMLA parity',
    description:
      'Validated against the 43-case eMondrian corpus with live Excel PivotTable refresh, clean .xlsx downloads, and safe non-additive totals.',
  },
  {
    id: 'governance',
    title: 'Fail-closed RLS & observability',
    description:
      'Row-level security predicates inject inside OLAP IR before SQL lowering, and every query correlates end-to-end by request ID.',
  },
] as const

export const STUDIO_SHORTCUTS: readonly StudioShortcutItem[] = [
  { id: 'commands', keys: ['Ctrl', 'K'], label: 'Commands', triggerCommandPalette: true },
  { id: 'query', keys: ['Ctrl', 'Enter'], label: 'Run MDX', route: '/query' },
  { id: 'schema', keys: ['Ctrl', 'S'], label: 'Save Schema', route: '/schema' },
  { id: 'explorer', keys: ['Ctrl', 'B'], label: 'Explorer', route: '/explorer' },
] as const

export type DroppedSchemaValidation =
  | { ok: true; fileName: string; targetPath: string }
  | { ok: false; error: string }

const SAFE_BASENAME_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/
const YAML_MAPPING_RE = /^[ \t]*[A-Za-z0-9_.-]+[ \t]*:/m

/**
 * Validates a user-dropped or file-picked semantic schema YAML before writing
 * it into the workspace `schemas/` directory.
 */
export function validateDroppedSchemaFile(
  rawFileName: string,
  content: string,
): DroppedSchemaValidation {
  const trimmedName = rawFileName.trim()
  if (!trimmedName) {
    return { ok: false, error: 'Schema file name cannot be empty.' }
  }

  if (
    trimmedName.includes('/') ||
    trimmedName.includes('\\') ||
    trimmedName.includes('..') ||
    trimmedName.includes('\0')
  ) {
    return { ok: false, error: 'File name must not contain path separators or traversal segments.' }
  }

  const lower = trimmedName.toLowerCase()
  if (!lower.endsWith('.yaml') && !lower.endsWith('.yml')) {
    return { ok: false, error: 'Only semantic cube .yaml or .yml files can be imported here.' }
  }

  if (!SAFE_BASENAME_RE.test(trimmedName)) {
    return {
      ok: false,
      error: 'Use only letters, numbers, dots, hyphens, or underscores in the schema file name.',
    }
  }

  const trimmedContent = content.trim()
  if (!trimmedContent) {
    return { ok: false, error: 'The selected YAML file is empty.' }
  }

  const byteLength = new TextEncoder().encode(content).length
  if (byteLength > MAX_DROPPED_SCHEMA_BYTES) {
    return {
      ok: false,
      error: `Schema file exceeds the ${Math.round(MAX_DROPPED_SCHEMA_BYTES / 1024)} KB import limit.`,
    }
  }

  if (/^\s*<!doctype\s+html|^\s*<html\b/i.test(trimmedContent)) {
    return { ok: false, error: 'HTML documents are not valid semantic YAML schemas.' }
  }

  if (!YAML_MAPPING_RE.test(trimmedContent)) {
    return {
      ok: false,
      error: 'File does not look like a semantic YAML document (expected key: value mappings).',
    }
  }

  return {
    ok: true,
    fileName: trimmedName,
    targetPath: `schemas/${trimmedName}`,
  }
}
