/**
 * Canonical Workspace Event Types (`src/lib/events.types.ts`).
 *
 * Standardizes payload shapes, envelope metadata, and filter contracts used by
 * the Central Workspace Event Dispatcher (`src/lib/events.ts`), Structured Logger
 * (`src/lib/logger.ts`), and UI composables (`src/composables/useLogger.ts`).
 *
 * Covers five cohesive OLAP workspace domains:
 * - Query Execution & Pivot Analytics (`query:*`, `pivot:*`, `explorer:*`, `xmla:*`)
 * - Metadata Loading & Schema Authoring (`metadata:*`, `schema:*`, `wizard:*`)
 * - Connections & Server State (`connection:*`, `server:*`)
 * - System Alerts & Diagnostics (`system:*`, `workspace:*`, `app:*`)
 * - UI Interactions & Component Lifecycle (`ui:*`)
 *
 * Kept dependency-free of runtime UI imports so Node tests run directly.
 */

export type EventNamespace =
  | 'query'
  | 'pivot'
  | 'metadata'
  | 'schema'
  | 'wizard'
  | 'connection'
  | 'server'
  | 'explorer'
  | 'xmla'
  | 'system'
  | 'workspace'
  | 'ui'
  | 'app'

export type MetadataResourceKind =
  | 'catalog'
  | 'cubes'
  | 'tables'
  | 'columns'
  | 'preview'
  | 'schema'

export type SystemAlertSeverity = 'info' | 'warning' | 'error' | 'critical'

export type UiLifecyclePhase =
  | 'mounted'
  | 'unmounted'
  | 'activated'
  | 'deactivated'
  | 'error'

// --- Query Execution & Pivot Payloads --------------------------------------

export interface QueryStartedPayload {
  tabId?: string
  cube?: string
  mdx?: string
  requestId?: string | null
}

export interface QueryTabActivatedPayload {
  tabId: string
  title: string
}

export interface QueryExecutedPayload {
  tabId?: string
  cube?: string
  rowCount: number
  elapsedMs: number
  truncated?: boolean
  requestId?: string | null
}

export interface QueryCancelledPayload {
  tabId?: string
  reason?: string
  requestId?: string | null
}

export interface QueryFailedPayload {
  tabId?: string
  cube?: string
  message: string
  code?: string
  requestId?: string | null
}

export interface PivotDrillthroughPayload {
  cube: string
  rowCount: number
  coordinates: string[]
  requestId?: string | null
  error?: string
}

export interface PivotExportedPayload {
  cube: string
  format: 'xlsx' | 'odc' | 'csv' | 'pbids' | 'pq'
  rowCount?: number
}

export interface PivotSharedPayload {
  cube: string
  reportId: string
  url?: string
}

export interface ExplorerInsertSnippetPayload {
  snippet: string
  cube?: string
  kind?: string
}

export interface XmlaDiscoveredPayload {
  requestType: string
  rowCount?: number
  elapsedMs?: number
}

// --- Metadata Loading & Schema Authoring Payloads --------------------------

export interface MetadataLoadStartedPayload {
  source: string
  target: MetadataResourceKind
  schema?: string
  requestId?: string | null
}

export interface MetadataLoadedPayload {
  source: string
  target: MetadataResourceKind
  itemCount: number
  elapsedMs?: number
  cached?: boolean
  requestId?: string | null
}

export interface MetadataLoadFailedPayload {
  source: string
  target: MetadataResourceKind
  message: string
  requestId?: string | null
}

export interface SchemaSelectedPayload {
  path: string
  name?: string
}

export interface SchemaSavedPayload {
  path: string
  noop?: boolean
  archivePath?: string
}

export interface SchemaValidatedPayload {
  path: string
  ok: boolean
  degraded: boolean
  errorCount: number
}

export interface SchemaDeployedPayload {
  path: string
  cubesCount?: number
}

export interface SchemaRestoredPayload {
  path: string
  archivePath: string
}

export interface WizardSqlImportedPayload {
  cubeName: string
  factTable: string
  measureCount: number
  dimensionCount: number
}

export interface WizardSqlImportFailedPayload {
  message: string
}

// --- Connections & Server State Payloads -----------------------------------

export interface ConnectionActivatedPayload {
  name: string
  previous?: string | null
}

export interface ConnectionSavedPayload {
  name: string
  created: boolean
  type?: string
}

export interface ConnectionRemovedPayload {
  name: string
}

export interface ConnectionProbedPayload {
  name: string
  ok: boolean
  latencyMs?: number
  error?: string
}

export interface ConnectionSnippetCopiedPayload {
  kind: 'mcp' | 'pgwire' | 'odc' | 'xmla'
  target: string
}

export interface ServerStateChangedPayload {
  connected: boolean
  version?: string
  backend?: string
  activeDb?: string
  url?: string
}

// --- System Alerts, Workspace State & Structured Logs ----------------------

export interface SystemAlertPayload {
  alertId?: string
  severity: SystemAlertSeverity
  title: string
  message: string
  source?: string
  code?: string
  remediation?: string
  dismissible?: boolean
  requestId?: string | null
}

export interface SystemAlertDismissedPayload {
  alertId: string
  reason?: 'user' | 'timeout' | 'resolved'
}

export interface WorkspaceStateChangedPayload {
  scope: string
  key?: string
  previous?: unknown
  next?: unknown
  detail?: string
}

export interface AppErrorPayload {
  context: string
  message: string
  code?: string
  requestId?: string | null
  stack?: string | null
}

export interface AppLogPayload {
  level: 'debug' | 'info' | 'warn' | 'error'
  module: string
  message: string
  eventId?: string
  requestId?: string | null
  fields?: Record<string, unknown>
}

// --- UI Interactions & Component Lifecycle Payloads ------------------------

export interface UiInteractionPayload {
  component: string
  action: string
  target?: string
  value?: string | number | boolean
  metadata?: Record<string, unknown>
  requestId?: string | null
}

export interface UiLifecyclePayload {
  component: string
  phase: UiLifecyclePhase
  detail?: string
  route?: string
  elapsedMs?: number
}

// --- Canonical Workspace Event Map -----------------------------------------

export interface OlapWorkspaceEventMap {
  // Query Execution & Pivot
  'query:started': QueryStartedPayload
  'query:tab-activated': QueryTabActivatedPayload
  'query:executed': QueryExecutedPayload
  'query:cancelled': QueryCancelledPayload
  'query:failed': QueryFailedPayload
  'pivot:drillthrough': PivotDrillthroughPayload
  'pivot:exported': PivotExportedPayload
  'pivot:shared': PivotSharedPayload
  'explorer:insert-snippet': ExplorerInsertSnippetPayload
  'xmla:discovered': XmlaDiscoveredPayload

  // Metadata Loading & Schema Authoring
  'metadata:load-started': MetadataLoadStartedPayload
  'metadata:loaded': MetadataLoadedPayload
  'metadata:load-failed': MetadataLoadFailedPayload
  'schema:selected': SchemaSelectedPayload
  'schema:saved': SchemaSavedPayload
  'schema:validated': SchemaValidatedPayload
  'schema:deployed': SchemaDeployedPayload
  'schema:restored': SchemaRestoredPayload
  'wizard:sql-imported': WizardSqlImportedPayload
  'wizard:sql-import-failed': WizardSqlImportFailedPayload

  // Connections & Server
  'connection:activated': ConnectionActivatedPayload
  'connection:saved': ConnectionSavedPayload
  'connection:removed': ConnectionRemovedPayload
  'connection:probed': ConnectionProbedPayload
  'connection:snippet-copied': ConnectionSnippetCopiedPayload
  'server:state-changed': ServerStateChangedPayload

  // System Alerts & Diagnostics
  'system:alert': SystemAlertPayload
  'system:alert-dismissed': SystemAlertDismissedPayload
  'workspace:state-changed': WorkspaceStateChangedPayload
  'app:error': AppErrorPayload
  'app:log': AppLogPayload

  // UI Interactions & Lifecycle
  'ui:interaction': UiInteractionPayload
  'ui:lifecycle': UiLifecyclePayload
}

export type OlapEventType = keyof OlapWorkspaceEventMap

export interface WorkspaceEventEnvelope<K extends OlapEventType = OlapEventType> {
  eventId: string
  timestamp: string
  type: K
  payload: OlapWorkspaceEventMap[K]
  source: string
  requestId: string | null
}

export interface EmitEventOptions {
  eventId?: string
  source?: string
  requestId?: string | null
  /** Skip mirroring into ClientEventDispatcher (e.g. low-level debug logs). */
  skipClientDispatcher?: boolean
}

export type TypedEventHandler<K extends OlapEventType> = (
  event: WorkspaceEventEnvelope<K>,
) => void

export type WildcardEventHandler = (event: WorkspaceEventEnvelope) => void

export interface EventHistoryFilter<K extends OlapEventType = OlapEventType> {
  type?: K
  namespace?: string
  search?: string
  requestId?: string
  limit?: number
}

export interface EventBusStats {
  buffered: number
  capacity: number
  listeners: number
}
