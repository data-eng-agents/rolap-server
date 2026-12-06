//! Governed Model Context Protocol (MCP) Server (`ADR-0024`).
//!
//! Exposes semantic cubes as deterministic, read-only JSON-RPC 2.0 tools over
//! HTTP (`POST /mcp`) or stdin/stdout (`rolap-mcp-stdio`):
//! - `list_cubes`
//! - `describe_cube` (excludes `hidden: true` helper measures, surfaces `folder` & shorthands)
//! - `query_cube` (lowered strictly via `rolap-ir` with `ADR-0001` RLS + `rolap-governor`)
//! - `drillthrough_cube` (governed `DRILLTHROUGH MAXROWS`)
//!
//! Every tool call dispatches an `EventType::McpToolCalled` event into
//! [`EventDispatcher`] so AI agent access shares the exact same audit trail as
//! Excel, Power BI, and OlapAssist Studio.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use chrono::Utc;
use rolap_audit::{
    EventDispatcher, EventStatus, EventType, QueryLogEntry, QueryStatus, SystemEvent,
};
use rolap_semantic::rbac::UserPrincipal;
use rolap_xmla::execute::{self, ExecuteError};
use rolap_xmla::routes::{AppState, ExecutionPath};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Clone)]
pub struct McpServer {
    app: AppState,
    dispatcher: Option<Arc<EventDispatcher>>,
    default_principal: Option<UserPrincipal>,
}

#[derive(Debug, Deserialize)]
struct DimensionArg {
    dimension: String,
    #[serde(default)]
    hierarchy: Option<String>,
    level: String,
}

#[derive(Debug, Deserialize)]
struct FilterArg {
    member: String,
}

#[derive(Debug, Deserialize)]
struct QueryCubeArgs {
    #[serde(default)]
    catalog: Option<String>,
    cube: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    measures: Vec<String>,
    #[serde(default)]
    dimensions: Vec<DimensionArg>,
    #[serde(default)]
    filters: Vec<FilterArg>,
    #[serde(default)]
    max_rows: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct DrillthroughCubeArgs {
    #[serde(default)]
    catalog: Option<String>,
    cube: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    measures: Vec<String>,
    #[serde(default)]
    dimensions: Vec<DimensionArg>,
    #[serde(default)]
    filters: Vec<FilterArg>,
    #[serde(default)]
    coordinates: Vec<String>,
    #[serde(default)]
    max_rows: Option<u32>,
}

impl McpServer {
    pub fn new(app: AppState, dispatcher: Option<Arc<EventDispatcher>>) -> Self {
        Self {
            app,
            dispatcher,
            default_principal: None,
        }
    }

    pub fn with_default_principal(mut self, principal: UserPrincipal) -> Self {
        self.default_principal = Some(principal);
        self
    }

    fn fallback_principal(&self) -> UserPrincipal {
        if let Some(p) = &self.default_principal {
            return p.clone();
        }
        if let Ok(role) = std::env::var("ROLAP_XMLA_ROLE") {
            let trimmed = role.trim();
            if !trimmed.is_empty() {
                return UserPrincipal::with_role("mcp", trimmed);
            }
        }
        if std::env::var("ROLAP_ALLOW_UNRESTRICTED_ADMIN").is_ok_and(|v| v.trim() == "1") {
            UserPrincipal::admin("mcp")
        } else {
            UserPrincipal::restricted("mcp-anonymous", Vec::new(), None)
        }
    }

    pub fn tool_definitions() -> Value {
        json!([
            {
                "name": "list_cubes",
                "description": "List available semantic catalogs and cubes with measure and dimension counts.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "catalog": { "type": "string", "description": "Optional XMLA catalog filter." }
                    }
                }
            },
            {
                "name": "describe_cube",
                "description": "Return cube grain, visible measures (grouped by folder), calendar/shorthand flags, and dimensions/hierarchies/levels.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "catalog": { "type": "string" },
                        "cube": { "type": "string" }
                    },
                    "required": ["cube"]
                }
            },
            {
                "name": "query_cube",
                "description": "Run a governed analytical aggregation query against a semantic cube with ADR-0001 row-level security enforced.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "catalog": { "type": "string" },
                        "cube": { "type": "string" },
                        "role": { "type": "string", "description": "Optional RLS role name enforced in OLAP IR." },
                        "measures": {
                            "type": "array",
                            "items": { "type": "string" },
                            "minItems": 1
                        },
                        "dimensions": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "dimension": { "type": "string" },
                                    "hierarchy": { "type": "string" },
                                    "level": { "type": "string" }
                                },
                                "required": ["dimension", "level"]
                            }
                        },
                        "filters": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": { "member": { "type": "string" } },
                                "required": ["member"]
                            }
                        },
                        "max_rows": { "type": "integer", "minimum": 1, "maximum": 5000, "default": 500 }
                    },
                    "required": ["cube", "measures"]
                }
            },
            {
                "name": "drillthrough_cube",
                "description": "Fetch governed unaggregated underlying detail rows (DRILLTHROUGH MAXROWS) with ADR-0001 RLS applied.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "catalog": { "type": "string" },
                        "cube": { "type": "string" },
                        "role": { "type": "string" },
                        "measures": { "type": "array", "items": { "type": "string" } },
                        "dimensions": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "dimension": { "type": "string" },
                                    "hierarchy": { "type": "string" },
                                    "level": { "type": "string" }
                                },
                                "required": ["dimension", "level"]
                            }
                        },
                        "filters": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": { "member": { "type": "string" } },
                                "required": ["member"]
                            }
                        },
                        "coordinates": {
                            "type": "array",
                            "items": { "type": "string" }
                        },
                        "max_rows": { "type": "integer", "minimum": 1, "maximum": 2000, "default": 200 }
                    },
                    "required": ["cube"]
                }
            }
        ])
    }

    pub async fn handle_jsonrpc(&self, req: Value) -> Value {
        let principal = self.fallback_principal();
        self.handle_jsonrpc_for_principal(req, &principal).await
    }

    pub async fn handle_jsonrpc_for_principal(
        &self,
        req: Value,
        principal: &UserPrincipal,
    ) -> Value {
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "olapassist-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }),
            "notifications/initialized" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": Self::tool_definitions()
                }
            }),
            "tools/call" => self.handle_tool_call(id, params, principal).await,
            other => rpc_error(id, -32601, format!("method not found: {other}")),
        }
    }

    async fn dispatch_event(
        &self,
        actor_name: &str,
        tool: &str,
        target: impl Into<String>,
        status: EventStatus,
        request_id: Option<Uuid>,
        detail: impl Into<String>,
    ) {
        if let Some(dispatcher) = &self.dispatcher {
            let mut ev = SystemEvent::new(EventType::McpToolCalled, status)
                .actor(format!("mcp:{actor_name}:{tool}"))
                .target(target.into())
                .detail(detail.into());
            if let Some(req_id) = request_id {
                ev = ev.request_id(req_id);
            }
            dispatcher.dispatch_and_persist(ev).await;
        }
    }

    async fn handle_tool_call(&self, id: Value, params: Value, principal: &UserPrincipal) -> Value {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        match name {
            "list_cubes" => self.tool_list_cubes(id, args, principal).await,
            "describe_cube" => self.tool_describe_cube(id, args, principal).await,
            "query_cube" => self.tool_query_cube(id, args, principal).await,
            "drillthrough_cube" => self.tool_drillthrough_cube(id, args, principal).await,
            "" => rpc_error(id, -32602, "tools/call requires 'name'".to_string()),
            other => rpc_error(id, -32602, format!("unknown MCP tool '{other}'")),
        }
    }

    async fn tool_list_cubes(&self, id: Value, args: Value, principal: &UserPrincipal) -> Value {
        let catalog_filter = args
            .get("catalog")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let mut catalogs_out = Vec::new();
        for entry in self.app.catalogs().list() {
            if let Some(filter) = catalog_filter {
                if !entry.name.eq_ignore_ascii_case(filter) {
                    continue;
                }
            }
            let cubes: Vec<Value> = entry
                .model
                .cubes()
                .iter()
                .map(|c| {
                    let visible_measures = c.measures.iter().filter(|m| !m.hidden).count();
                    json!({
                        "name": c.name,
                        "description": c.description,
                        "datasource": c.datasource,
                        "grain": c.grain,
                        "measure_count": c.measures.len(),
                        "visible_measure_count": visible_measures,
                        "dimension_count": c.dimensions.len(),
                    })
                })
                .collect();
            catalogs_out.push(json!({
                "catalog": entry.name,
                "cubes": cubes,
            }));
        }

        if catalog_filter.is_some() && catalogs_out.is_empty() {
            let msg = format!("unknown catalog '{}'", catalog_filter.unwrap_or_default());
            self.dispatch_event(
                &principal.username,
                "list_cubes",
                "catalog",
                EventStatus::Error,
                None,
                &msg,
            )
            .await;
            return rpc_error(id, -32602, msg);
        }

        let payload = json!({ "catalogs": catalogs_out });
        self.dispatch_event(
            &principal.username,
            "list_cubes",
            catalog_filter.unwrap_or("*"),
            EventStatus::Ok,
            None,
            format!("catalogs={}", catalogs_out.len()),
        )
        .await;
        tool_ok(id, payload)
    }

    async fn tool_describe_cube(&self, id: Value, args: Value, principal: &UserPrincipal) -> Value {
        let catalog = args
            .get("catalog")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let cube_name = match args
            .get("cube")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(c) => c,
            None => return rpc_error(id, -32602, "'cube' is required".to_string()),
        };

        let Some(model) = self.app.model_for_catalog(catalog) else {
            return rpc_error(id, -32602, "unknown catalog".to_string());
        };
        let Some(cube) = model.cube(cube_name) else {
            let msg = format!("unknown cube '{cube_name}'");
            self.dispatch_event(
                &principal.username,
                "describe_cube",
                cube_name,
                EventStatus::Error,
                None,
                &msg,
            )
            .await;
            return rpc_error(id, -32602, msg);
        };

        let visible_measures: Vec<Value> = cube
            .measures
            .iter()
            .filter(|m| !m.hidden)
            .map(|m| {
                json!({
                    "name": m.name,
                    "aggregation": m.aggregation,
                    "calculated": m.calculated,
                    "format_string": m.format_string,
                    "folder": m.folder,
                    "offset": m.offset,
                    "semi_additive": m.semi_additive,
                    "exclude_dimensions": m.exclude_dimensions,
                })
            })
            .collect();

        let dimensions: Vec<Value> = cube
            .dimensions
            .iter()
            .map(|d| {
                json!({
                    "name": d.name,
                    "is_calendar": d.is_calendar,
                    "py_day_column": d.py_day_column,
                    "hierarchies": d.hierarchies.iter().map(|h| json!({
                        "name": h.name,
                        "levels": h.levels.iter().map(|l| json!({
                            "name": l.name,
                            "time_part": l.time_part,
                        })).collect::<Vec<_>>()
                    })).collect::<Vec<_>>()
                })
            })
            .collect();

        let payload = json!({
            "cube": cube.name,
            "description": cube.description,
            "datasource": cube.datasource,
            "grain": cube.grain,
            "default_measure": cube.default_measure,
            "measures": visible_measures,
            "hidden_measure_count": cube.measures.iter().filter(|m| m.hidden).count(),
            "dimensions": dimensions,
            "roles": cube.roles.iter().map(|r| json!({
                "name": r.name,
                "has_row_security": r.row_security.is_some(),
            })).collect::<Vec<_>>(),
        });

        self.dispatch_event(
            &principal.username,
            "describe_cube",
            &cube.name,
            EventStatus::Ok,
            None,
            format!("measures={}", visible_measures.len()),
        )
        .await;
        tool_ok(id, payload)
    }

    async fn tool_query_cube(&self, id: Value, args: Value, principal: &UserPrincipal) -> Value {
        let parsed: QueryCubeArgs = match serde_json::from_value(args) {
            Ok(a) => a,
            Err(e) => return rpc_error(id, -32602, format!("invalid query_cube args: {e}")),
        };
        let mdx = match build_select_mdx(&parsed) {
            Ok(m) => m,
            Err(msg) => return rpc_error(id, -32602, msg),
        };
        let catalog_name = parsed
            .catalog
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| self.app.catalogs().primary_name());
        let Some(model) = self.app.model_for_catalog(parsed.catalog.as_deref()) else {
            return rpc_error(id, -32602, format!("unknown catalog '{catalog_name}'"));
        };
        let cube_name = match sanitize_segment(&parsed.cube, "cube") {
            Ok(c) => c,
            Err(msg) => return rpc_error(id, -32602, msg),
        };
        if model.cube(&cube_name).is_none() {
            return rpc_error(id, -32602, format!("unknown cube '{cube_name}'"));
        }

        let requested_role = parsed
            .role
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let request_id = Uuid::new_v4();
        let query_id = request_id.to_string();
        let started_at = Utc::now();
        let started = Instant::now();

        let (connector, exec_path) = self.app.resolve_execution_target(&model, Some(&cube_name));
        let backend = match &exec_path {
            Some(ExecutionPath::DuckDbFederation { .. }) => "duckdb".to_string(),
            _ => connector.name().to_string(),
        };

        let _guard = self.app.in_flight().register_with_connector(
            request_id,
            cube_name.clone(),
            Some(backend.clone()),
            &mdx,
            connector.clone(),
        );
        let session = BTreeMap::new();
        let outcome = execute::run_mdx_for_principal(
            &model,
            connector.as_ref(),
            &mdx,
            principal,
            requested_role,
            &session,
            self.app.limits(),
            &query_id,
        )
        .await;
        drop(_guard);

        rolap_xmla::audit::record(rolap_xmla::audit::ExecuteAudit {
            sink: self.app.query_log(),
            user_id: self.app.audit_user(),
            tenant_id: self.app.audit_tenant(),
            backend: Some(backend.clone()),
            request_id,
            mdx: &mdx,
            started_at,
            started,
            outcome: outcome.as_ref(),
        })
        .await;

        let max_rows = parsed.max_rows.unwrap_or(500).clamp(1, 5_000);
        match outcome {
            Ok(res) => {
                let tabular = execute::batches_to_tabular(
                    cube_name.clone(),
                    &res.batches,
                    Some(max_rows),
                    res.sql,
                );
                self.dispatch_event(
                    &principal.username,
                    "query_cube",
                    format!("{catalog_name}.{cube_name}"),
                    EventStatus::Ok,
                    Some(request_id),
                    format!("rows={} truncated={}", tabular.row_count, tabular.truncated),
                )
                .await;
                tool_ok(
                    id,
                    json!({
                        "request_id": query_id,
                        "catalog": catalog_name,
                        "cube": cube_name,
                        "dialect": backend,
                        "mdx": mdx,
                        "sql": tabular.sql,
                        "columns": tabular.columns,
                        "rows": tabular.rows,
                        "row_count": tabular.row_count,
                        "truncated": tabular.truncated,
                    }),
                )
            }
            Err(err) => {
                let msg = sanitize_execute_error(&err);
                self.dispatch_event(
                    &principal.username,
                    "query_cube",
                    format!("{catalog_name}.{cube_name}"),
                    EventStatus::Error,
                    Some(request_id),
                    &msg,
                )
                .await;
                let code = match err {
                    ExecuteError::Parse(_)
                    | ExecuteError::Resolve(_)
                    | ExecuteError::Lower(_)
                    | ExecuteError::Governance(_) => -32602,
                    _ => -32603,
                };
                rpc_error(id, code, msg)
            }
        }
    }

    async fn tool_drillthrough_cube(
        &self,
        id: Value,
        args: Value,
        principal: &UserPrincipal,
    ) -> Value {
        let parsed: DrillthroughCubeArgs = match serde_json::from_value(args) {
            Ok(a) => a,
            Err(e) => return rpc_error(id, -32602, format!("invalid drillthrough_cube args: {e}")),
        };
        let max_rows = parsed.max_rows.unwrap_or(200).clamp(1, 2_000);
        let mdx = match build_drillthrough_mdx(&parsed, max_rows) {
            Ok(m) => m,
            Err(msg) => return rpc_error(id, -32602, msg),
        };
        let catalog_name = parsed
            .catalog
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| self.app.catalogs().primary_name());
        let Some(model) = self.app.model_for_catalog(parsed.catalog.as_deref()) else {
            return rpc_error(id, -32602, format!("unknown catalog '{catalog_name}'"));
        };
        let cube_name = match sanitize_segment(&parsed.cube, "cube") {
            Ok(c) => c,
            Err(msg) => return rpc_error(id, -32602, msg),
        };
        if model.cube(&cube_name).is_none() {
            return rpc_error(id, -32602, format!("unknown cube '{cube_name}'"));
        }

        let requested_role = parsed
            .role
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let request_id = Uuid::new_v4();
        let query_id = request_id.to_string();
        let started_at = Utc::now();
        let started = Instant::now();

        let (connector, exec_path) = self.app.resolve_execution_target(&model, Some(&cube_name));
        let backend = match &exec_path {
            Some(ExecutionPath::DuckDbFederation { .. }) => "duckdb".to_string(),
            _ => connector.name().to_string(),
        };

        let _guard = self.app.in_flight().register_with_connector(
            request_id,
            cube_name.clone(),
            Some(backend.clone()),
            &mdx,
            connector.clone(),
        );
        let session = BTreeMap::new();
        let outcome = execute::run_drillthrough_for_principal(
            &model,
            connector.as_ref(),
            &mdx,
            principal,
            requested_role,
            &session,
            self.app.limits(),
            &query_id,
        )
        .await;
        drop(_guard);

        let duration_ms = started.elapsed().as_millis() as i64;
        let audit_entry = match &outcome {
            Ok(tab) => QueryLogEntry {
                request_id,
                user_id: self.app.audit_user(),
                tenant_id: self.app.audit_tenant(),
                cube: tab.cube.clone(),
                mdx_text: mdx.clone(),
                compiled_sql: tab.sql.clone(),
                backend: Some(backend.clone()),
                started_at,
                duration_ms: Some(duration_ms),
                row_count: Some(tab.row_count as i64),
                status: QueryStatus::Success,
                error_message: None,
            },
            Err(err) => QueryLogEntry {
                request_id,
                user_id: self.app.audit_user(),
                tenant_id: self.app.audit_tenant(),
                cube: cube_name.clone(),
                mdx_text: mdx.clone(),
                compiled_sql: None,
                backend: Some(backend.clone()),
                started_at,
                duration_ms: Some(duration_ms),
                row_count: None,
                status: match err {
                    ExecuteError::Governance(_) => QueryStatus::GovernorRejected,
                    _ => QueryStatus::Error,
                },
                error_message: Some(err.to_string()),
            },
        };
        let _ = self.app.query_log().record(&audit_entry).await;

        match outcome {
            Ok(tab) => {
                self.dispatch_event(
                    &principal.username,
                    "drillthrough_cube",
                    format!("{catalog_name}.{cube_name}"),
                    EventStatus::Ok,
                    Some(request_id),
                    format!("rows={} max_rows={max_rows} truncated={}", tab.row_count, tab.truncated),
                )
                .await;
                tool_ok(
                    id,
                    json!({
                        "request_id": query_id,
                        "catalog": catalog_name,
                        "cube": tab.cube,
                        "dialect": backend,
                        "mdx": mdx,
                        "sql": tab.sql,
                        "columns": tab.columns,
                        "rows": tab.rows,
                        "row_count": tab.row_count,
                        "truncated": tab.truncated,
                        "max_rows": max_rows,
                    }),
                )
            }
            Err(err) => {
                let msg = sanitize_execute_error(&err);
                self.dispatch_event(
                    &principal.username,
                    "drillthrough_cube",
                    format!("{catalog_name}.{cube_name}"),
                    EventStatus::Error,
                    Some(request_id),
                    &msg,
                )
                .await;
                let code = match err {
                    ExecuteError::Parse(_)
                    | ExecuteError::Resolve(_)
                    | ExecuteError::Lower(_)
                    | ExecuteError::Governance(_) => -32602,
                    _ => -32603,
                };
                rpc_error(id, code, msg)
            }
        }
    }
}

fn sanitize_execute_error(err: &ExecuteError) -> String {
    match err {
        // Avoid exposing internal SQL text or predicate fields on permission denials.
        ExecuteError::Resolve(msg) if msg.to_ascii_lowercase().contains("access denied") => {
            "access denied for role".to_string()
        }
        other => other.to_string(),
    }
}

fn tool_ok(id: Value, payload: Value) -> Value {
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{ "type": "text", "text": text }],
            "structuredContent": payload,
            "isError": false
        }
    })
}

fn rpc_error(id: Value, code: i32, message: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn sanitize_segment(raw: &str, field: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed)
        .trim();
    if unbracketed.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if unbracketed.contains('[')
        || unbracketed.contains(']')
        || unbracketed.chars().any(char::is_control)
    {
        return Err(format!(
            "{field} contains forbidden bracket or control characters: '{raw}'"
        ));
    }
    Ok(unbracketed.to_string())
}

fn format_measure(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("[Measures].")
        .or_else(|| trimmed.strip_prefix("[measures]."))
        .unwrap_or(trimmed);
    let name = sanitize_segment(stripped, "measure")?;
    Ok(format!("[Measures].[{name}]"))
}

fn format_member_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("filter member must not be empty".to_string());
    }
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() < 2 {
        return Err(format!(
            "member '{raw}' must include at least dimension and member (e.g. [Dim].[Val])"
        ));
    }
    let mut formatted = Vec::with_capacity(parts.len());
    for part in parts {
        let seg = sanitize_segment(part, "filter.member")?;
        formatted.push(format!("[{seg}]"));
    }
    Ok(formatted.join("."))
}

fn build_dim_axes(dimensions: &[DimensionArg]) -> Result<Option<String>, String> {
    if dimensions.is_empty() {
        return Ok(None);
    }
    let mut dim_sets = Vec::with_capacity(dimensions.len());
    for d in dimensions {
        let dim = sanitize_segment(&d.dimension, "dimension")?;
        let level = sanitize_segment(&d.level, "level")?;
        let expr = match d.hierarchy.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(h) => {
                let hier = sanitize_segment(h, "hierarchy")?;
                format!("[{dim}].[{hier}].[{level}].Members")
            }
            None => format!("[{dim}].[{level}].Members"),
        };
        dim_sets.push(expr);
    }
    let rows_set = if dim_sets.len() == 1 {
        dim_sets.into_iter().next().unwrap()
    } else {
        format!("CrossJoin({})", dim_sets.join(", "))
    };
    Ok(Some(format!("NON EMPTY {rows_set} ON ROWS")))
}

fn build_where(filters: &[FilterArg], coordinates: &[String]) -> Result<String, String> {
    let mut members: Vec<String> = Vec::new();
    for f in filters {
        let path = format_member_path(&f.member)?;
        if !members.contains(&path) {
            members.push(path);
        }
    }
    for c in coordinates {
        let path = format_member_path(c)?;
        if !members.contains(&path) {
            members.push(path);
        }
    }
    if members.is_empty() {
        Ok(String::new())
    } else if members.len() == 1 {
        Ok(format!(" WHERE {}", members[0]))
    } else {
        Ok(format!(" WHERE ({})", members.join(", ")))
    }
}

fn build_select_mdx(args: &QueryCubeArgs) -> Result<String, String> {
    let cube = sanitize_segment(&args.cube, "cube")?;
    if args.measures.is_empty() {
        return Err("measures must contain at least one measure".to_string());
    }
    let measures: Vec<String> = args
        .measures
        .iter()
        .map(|m| format_measure(m))
        .collect::<Result<Vec<_>, _>>()?;
    let mut axes = vec![format!("{{{}}} ON COLUMNS", measures.join(", "))];
    if let Some(rows_axis) = build_dim_axes(&args.dimensions)? {
        axes.push(rows_axis);
    }
    let where_clause = build_where(&args.filters, &[])?;
    Ok(format!("SELECT {} FROM [{cube}]{where_clause}", axes.join(", ")))
}

fn build_drillthrough_mdx(args: &DrillthroughCubeArgs, max_rows: u32) -> Result<String, String> {
    let cube = sanitize_segment(&args.cube, "cube")?;
    let cols_axis = if args.measures.is_empty() {
        "{} ON COLUMNS".to_string()
    } else {
        let measures: Vec<String> = args
            .measures
            .iter()
            .map(|m| format_measure(m))
            .collect::<Result<Vec<_>, _>>()?;
        format!("{{{}}} ON COLUMNS", measures.join(", "))
    };
    let mut axes = vec![cols_axis];
    if let Some(rows_axis) = build_dim_axes(&args.dimensions)? {
        axes.push(rows_axis);
    }
    let where_clause = build_where(&args.filters, &args.coordinates)?;
    Ok(format!(
        "DRILLTHROUGH MAXROWS {max_rows} SELECT {} FROM [{cube}]{where_clause}",
        axes.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::array::{Float64Array, StringArray};
    use arrow::datatypes::{DataType, Field, Schema};
    use arrow::record_batch::RecordBatch;
    use rolap_audit::CentralAuditManager;
    use rolap_connector::{Capabilities, DatabaseConnector};
    use rolap_semantic::SemanticModel;

    struct StubConnector {
        batches: Vec<RecordBatch>,
    }

    #[async_trait::async_trait]
    impl DatabaseConnector for StubConnector {
        async fn execute(
            &self,
            _sql: &str,
        ) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            Ok(self.batches.clone())
        }

        fn capabilities(&self) -> Capabilities {
            Capabilities {
                dialect_id: "clickhouse",
                ..Capabilities::default()
            }
        }

        fn name(&self) -> &'static str {
            "clickhouse"
        }

        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    const SAMPLE_YAML: &str = r#"
cube:
  name: Sales
  datasource: ch
  fact_table: sales_fact
  grain: one row per order line
  default_measure: Unit Sales
  measures:
    - name: Unit Sales
      column: unit_sales
      aggregation: sum
      folder: Volume
    - name: Secret Helper
      column: internal_cost
      aggregation: sum
      hidden: true
  dimensions:
    - name: Time
      is_calendar: true
      hierarchies:
        - name: Time
          levels:
            - name: Year
              column: the_year
    - name: Store
      table: store
      join:
        fact_column: store_id
        dim_column: store_id
        relationship: many_to_one
      hierarchies:
        - name: Store
          levels:
            - name: Country
              column: store_country
  roles:
    - name: USOnly
      row_security:
        dimension: Store
        predicate: "[Store].[Country] = 'USA'"
"#;

    fn test_server(batches: Vec<RecordBatch>) -> (McpServer, Arc<EventDispatcher>) {
        let model = SemanticModel::load_str(SAMPLE_YAML, "test.yaml").unwrap();
        let conn: Arc<dyn DatabaseConnector + Send + Sync> = Arc::new(StubConnector { batches });
        let audit = Arc::new(CentralAuditManager::noop());
        let dispatcher = Arc::new(EventDispatcher::new(audit.clone()));
        let app = AppState::new(Arc::new(model), conn).with_query_log(audit);
        (McpServer::new(app, Some(dispatcher.clone())), dispatcher)
    }

    #[tokio::test]
    async fn initialize_and_tools_list_advertise_governed_tools() {
        let (server, _) = test_server(Vec::new());
        let init = server
            .handle_jsonrpc(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }))
            .await;
        assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);

        let listed = server
            .handle_jsonrpc(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
            .await;
        let names: Vec<&str> = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "list_cubes",
                "describe_cube",
                "query_cube",
                "drillthrough_cube"
            ]
        );
    }

    #[tokio::test]
    async fn describe_cube_filters_hidden_measures_and_surfaces_folders() {
        let (server, dispatcher) = test_server(Vec::new());
        let resp = server
            .handle_jsonrpc(json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "describe_cube",
                    "arguments": { "cube": "Sales" }
                }
            }))
            .await;

        let sc = &resp["result"]["structuredContent"];
        let measures = sc["measures"].as_array().unwrap();
        assert_eq!(measures.len(), 1);
        assert_eq!(measures[0]["name"], "Unit Sales");
        assert_eq!(measures[0]["folder"], "Volume");
        assert_eq!(sc["hidden_measure_count"], 1);
        assert_eq!(sc["dimensions"][0]["is_calendar"], true);

        let events = dispatcher.recent(10, Some("mcp_tool_called"), None);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].status, EventStatus::Ok);
    }

    #[tokio::test]
    async fn query_cube_and_drillthrough_cube_enforce_rls_and_dispatch_events() {
        let arrow_schema = Arc::new(Schema::new(vec![
            Field::new("Time_Year", DataType::Utf8, true),
            Field::new("Unit_Sales", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            arrow_schema,
            vec![
                Arc::new(StringArray::from(vec!["1997", "1998"])),
                Arc::new(Float64Array::from(vec![100.0, 220.0])),
            ],
        )
        .unwrap();

        let (server, dispatcher) = test_server(vec![batch]);
        let server = server.with_default_principal(UserPrincipal::with_role("test-agent", "USOnly"));
        let qresp = server
            .handle_jsonrpc(json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "query_cube",
                    "arguments": {
                        "cube": "Sales",
                        "role": "USOnly",
                        "measures": ["Unit Sales"],
                        "dimensions": [{ "dimension": "Time", "level": "Year" }]
                    }
                }
            }))
            .await;

        let sc = &qresp["result"]["structuredContent"];
        assert_eq!(sc["row_count"], 2);
        let sql = sc["sql"].as_str().unwrap();
        assert!(sql.contains("USA"), "USOnly role predicate must inject into SQL: {sql}");

        let dt_resp = server
            .handle_jsonrpc(json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "drillthrough_cube",
                    "arguments": {
                        "cube": "Sales",
                        "role": "USOnly",
                        "measures": ["Unit Sales"],
                        "coordinates": ["[Time].[Year].[1997]"],
                        "max_rows": 1
                    }
                }
            }))
            .await;
        let dt_sc = &dt_resp["result"]["structuredContent"];
        assert_eq!(dt_sc["row_count"], 1);
        assert_eq!(dt_sc["truncated"], true);

        let bad_resp = server
            .handle_jsonrpc(json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "query_cube",
                    "arguments": { "cube": "Nope", "measures": ["Unit Sales"] }
                }
            }))
            .await;
        assert_eq!(bad_resp["error"]["code"], -32602);

        let events = dispatcher.recent(10, Some("mcp_tool_called"), None);
        assert_eq!(events.len(), 2);
    }

    #[tokio::test]
    async fn mcp_rejects_omitted_role_and_role_escalation_on_rls_cube() {
        let (server, _) = test_server(Vec::new());
        // Anonymous/unprivileged caller omitting role on an RLS-protected cube fails closed.
        let omitted_resp = server
            .handle_jsonrpc(json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "query_cube",
                    "arguments": {
                        "cube": "Sales",
                        "measures": ["Unit Sales"]
                    }
                }
            }))
            .await;
        assert_eq!(omitted_resp["error"]["code"], -32602);

        // Restricted caller trying to claim an ungranted role fails closed.
        let restricted = UserPrincipal::with_role("bob", "OtherRole");
        let escal_resp = server
            .handle_jsonrpc_for_principal(
                json!({
                    "jsonrpc": "2.0",
                    "id": 11,
                    "method": "tools/call",
                    "params": {
                        "name": "query_cube",
                        "arguments": {
                            "cube": "Sales",
                            "role": "USOnly",
                            "measures": ["Unit Sales"]
                        }
                    }
                }),
                &restricted,
            )
            .await;
        assert_eq!(escal_resp["error"]["code"], -32602);
        let msg = escal_resp["error"]["message"].as_str().unwrap_or("");
        assert!(msg.to_ascii_lowercase().contains("access denied"), "{msg}");
    }
}
