export type DbType = 'clickhouse' | 'starrocks' | 'doris' | 'iceberg_rest' | 'duckdb'

export interface DatabaseConfig {
  name: string
  db_type: DbType
  host: string
  port: number
  user?: string
  password?: string
  database?: string
  schema?: string
  options?: Record<string, string>
}

export interface ServerConfig {
  databases: DatabaseConfig[]
  active?: string | null
}

export interface ServerInfo {
  version?: string
  backend?: string
  uptime?: string
  capabilities?: string[]
}

export interface SchemaEntry {
  path: string
  content: string
}

export interface QueryResultColumn {
  name: string
  type?: string
}

export interface QueryResult {
    columns: QueryResultColumn[]
    rows: unknown[][]
    row_count?: number
    elapsed_ms?: number
    /**
     * The ClickHouse statement this MDX compiled to, sent by the server in a
     * response header. Optional: an older server omits it, so the UI must treat
     * its absence as "not available" rather than "no SQL".
     */
    sql?: string
}

export interface MdxQuery {
  id: string
  name: string
  mdx: string
  connection?: string
  createdAt: number
}

export interface QueryHistoryEntry {
  id: string
  mdx: string
  connection: string
  executedAt: number
  elapsedMs?: number
  rowCount?: number
  error?: string
}

export type NodeKind = 'cube' | 'dimension' | 'hierarchy' | 'level' | 'measure' | 'attribute'

export interface SchemaNode {
  id: string
  label: string
  kind: NodeKind
  children?: SchemaNode[]
}

export interface XmlaDiscoverRequest {
  requestType: 'DBSCHEMA_CATALOGS' | 'MDSCHEMA_CUBES' | 'MDSCHEMA_DIMENSIONS' | 'MDSCHEMA_HIERARCHIES' | 'MDSCHEMA_LEVELS' | 'MDSCHEMA_MEASURES' | 'MDSCHEMA_PROPERTIES'
}

export interface XmlaExecuteResult {
  cellsetXml?: string
  mddatasetXml?: string
  raw?: string
}
