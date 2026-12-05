//! PostgreSQL v3 Wire BI Endpoint (`ADR-0024`).
//!
//! Exposes semantic cubes as virtual read-only PostgreSQL tables/views over
//! TCP (`ROLAP_PGWIRE_BIND`), supporting both Simple Query (`'Q'`) and
//! Extended Query (`Parse` / `Describe` / `Bind` / `Execute` / `Sync`) so tools
//! like DBeaver, Grafana, Metabase, `psql`, and Superset can query OLAP cubes
//! using `SELECT ... FROM [catalog.]cube [WHERE ...] [GROUP BY ...] [LIMIT n]`.
//!
//! All analytical SQL queries translate into MDX and execute strictly through
//! `rolap-ir` (`ADR-0001` row-level security) -> `rolap-governor` ->
//! `rolap-sql` -> `CentralAuditManager` + `EventDispatcher`. Arbitrary joins,
//! subqueries, and DML/DDL outside cube scope fail closed with PostgreSQL
//! `SQLSTATE 0A000`.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use arrow::datatypes::DataType;
use chrono::Utc;
use rolap_audit::{EventDispatcher, EventStatus, EventType, SystemEvent};
use rolap_semantic::{Aggregation, Cube, SemanticModel};
use rolap_xmla::execute::{self, ExecuteError};
use rolap_xmla::routes::{AppState, ExecutionPath};
use serde_json::Value;
use sqlparser::ast::Statement;
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgError {
    pub code: &'static str,
    pub message: String,
}

impl PgError {
    pub fn unsupported(msg: impl Into<String>) -> Self {
        Self {
            code: "0A000",
            message: msg.into(),
        }
    }

    pub fn syntax(msg: impl Into<String>) -> Self {
        Self {
            code: "42601",
            message: msg.into(),
        }
    }

    pub fn undefined_table(msg: impl Into<String>) -> Self {
        Self {
            code: "42P01",
            message: msg.into(),
        }
    }

    pub fn undefined_column(msg: impl Into<String>) -> Self {
        Self {
            code: "42703",
            message: msg.into(),
        }
    }

    pub fn invalid_auth(msg: impl Into<String>) -> Self {
        Self {
            code: "28P01",
            message: msg.into(),
        }
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self {
            code: "XX000",
            message: msg.into(),
        }
    }
}

impl std::fmt::Display for PgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[SQLSTATE {}] {}", self.code, self.message)
    }
}

impl std::error::Error for PgError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgColumnDef {
    pub name: String,
    pub type_oid: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PgQueryResult {
    pub columns: Vec<PgColumnDef>,
    pub rows: Vec<Vec<Option<String>>>,
    pub command_tag: String,
    pub compiled_mdx: Option<String>,
    pub compiled_sql: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranslatedPlan {
    Noop { command_tag: String },
    StaticResult {
        columns: Vec<PgColumnDef>,
        rows: Vec<Vec<Option<String>>>,
        command_tag: String,
    },
    CubeQuery {
        catalog: String,
        cube: String,
        mdx: String,
        limit: Option<usize>,
        output_aliases: Vec<String>,
    },
}

/// Translates read-only PostgreSQL BI SQL probes and `SELECT ... FROM cube`
/// statements into governed MDX / OLAP-IR plans without ever exposing raw
/// warehouse bypasses (`ADR-0001`).
pub struct CubeSqlTranslator<'a> {
    app: &'a AppState,
}

impl<'a> CubeSqlTranslator<'a> {
    pub fn new(app: &'a AppState) -> Self {
        Self { app }
    }

    pub fn translate(&self, raw_sql: &str) -> Result<TranslatedPlan, PgError> {
        translate_cube_sql(self.app, raw_sql)
    }

    fn translate_show(&self, var: &str) -> Result<TranslatedPlan, PgError> {
        let lower = var.to_ascii_lowercase();
        let (col, val) = match lower.as_str() {
            "server_version" => ("server_version", "15.0 (OlapAssist PG-Wire)"),
            "server_encoding" | "client_encoding" => ("encoding", "UTF8"),
            "standard_conforming_strings" => ("standard_conforming_strings", "on"),
            "transaction_isolation" | "default_transaction_isolation" => {
                ("transaction_isolation", "read committed")
            }
            "integer_datetimes" => ("integer_datetimes", "on"),
            "max_identifier_length" => ("max_identifier_length", "128"),
            "timezone" => ("TimeZone", "UTC"),
            "all" => ("setting", "server_version=15.0"),
            _ => ("setting", "on"),
        };
        Ok(TranslatedPlan::StaticResult {
            columns: vec![PgColumnDef {
                name: col.to_string(),
                type_oid: 25,
            }],
            rows: vec![vec![Some(val.to_string())]],
            command_tag: "SHOW".to_string(),
        })
    }

    fn try_catalog_or_handshake(&self, sql: &str) -> Option<TranslatedPlan> {
        let norm = sql
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();

        if norm == "select 1" || norm == "select 1 as ok" || norm == "select 1 as alive" {
            return Some(TranslatedPlan::StaticResult {
                columns: vec![PgColumnDef {
                    name: "?column?".to_string(),
                    type_oid: 23,
                }],
                rows: vec![vec![Some("1".to_string())]],
                command_tag: "SELECT 1".to_string(),
            });
        }
        if norm.contains("select version()") {
            return Some(TranslatedPlan::StaticResult {
                columns: vec![PgColumnDef {
                    name: "version".to_string(),
                    type_oid: 25,
                }],
                rows: vec![vec![Some(
                    "PostgreSQL 15.0 on OlapAssist Semantic Engine".to_string(),
                )]],
                command_tag: "SELECT 1".to_string(),
            });
        }
        if norm.contains("current_database()") || norm.contains("current_schema()") {
            let primary = self.app.catalogs().primary_name();
            let col = if norm.contains("current_database") {
                "current_database"
            } else {
                "current_schema"
            };
            return Some(TranslatedPlan::StaticResult {
                columns: vec![PgColumnDef {
                    name: col.to_string(),
                    type_oid: 25,
                }],
                rows: vec![vec![Some(primary)]],
                command_tag: "SELECT 1".to_string(),
            });
        }
        if norm == "select current_user" || norm == "select user" {
            return Some(TranslatedPlan::StaticResult {
                columns: vec![PgColumnDef {
                    name: "current_user".to_string(),
                    type_oid: 25,
                }],
                rows: vec![vec![Some("rolap".to_string())]],
                command_tag: "SELECT 1".to_string(),
            });
        }

        if norm.contains("information_schema.schemata") || norm.contains("pg_namespace") {
            let rows: Vec<Vec<Option<String>>> = self
                .app
                .catalogs()
                .list()
                .into_iter()
                .map(|c| vec![Some(c.name)])
                .collect();
            let len = rows.len();
            return Some(TranslatedPlan::StaticResult {
                columns: vec![PgColumnDef {
                    name: "schema_name".to_string(),
                    type_oid: 25,
                }],
                rows,
                command_tag: format!("SELECT {len}"),
            });
        }

        if norm.contains("information_schema.tables")
            || norm.contains("pg_tables")
            || norm.contains("pg_class")
        {
            let mut rows = Vec::new();
            for cat in self.app.catalogs().list() {
                for cube in cat.model.cubes() {
                    rows.push(vec![
                        Some(cat.name.clone()),
                        Some(cube.name.clone()),
                        Some("VIEW".to_string()),
                    ]);
                }
            }
            let len = rows.len();
            return Some(TranslatedPlan::StaticResult {
                columns: vec![
                    PgColumnDef {
                        name: "table_schema".to_string(),
                        type_oid: 25,
                    },
                    PgColumnDef {
                        name: "table_name".to_string(),
                        type_oid: 25,
                    },
                    PgColumnDef {
                        name: "table_type".to_string(),
                        type_oid: 25,
                    },
                ],
                rows,
                command_tag: format!("SELECT {len}"),
            });
        }

        if norm.contains("information_schema.columns") {
            let mut rows = Vec::new();
            for cat in self.app.catalogs().list() {
                for cube in cat.model.cubes() {
                    for dim in &cube.dimensions {
                        for hier in &dim.hierarchies {
                            for lvl in &hier.levels {
                                rows.push(vec![
                                    Some(cat.name.clone()),
                                    Some(cube.name.clone()),
                                    Some(format!("{}_{}", dim.name, lvl.name)),
                                    Some("text".to_string()),
                                ]);
                            }
                        }
                    }
                    for m in cube.measures.iter().filter(|m| !m.hidden) {
                        rows.push(vec![
                            Some(cat.name.clone()),
                            Some(cube.name.clone()),
                            Some(m.name.clone()),
                            Some("double precision".to_string()),
                        ]);
                    }
                }
            }
            let len = rows.len();
            return Some(TranslatedPlan::StaticResult {
                columns: vec![
                    PgColumnDef {
                        name: "table_schema".to_string(),
                        type_oid: 25,
                    },
                    PgColumnDef {
                        name: "table_name".to_string(),
                        type_oid: 25,
                    },
                    PgColumnDef {
                        name: "column_name".to_string(),
                        type_oid: 25,
                    },
                    PgColumnDef {
                        name: "data_type".to_string(),
                        type_oid: 25,
                    },
                ],
                rows,
                command_tag: format!("SELECT {len}"),
            });
        }

        None
    }

impl<'a> CubeSqlTranslator<'a> {
    fn resolve_cube_owned(&self, table_ref: &str) -> Result<(String, Arc<SemanticModel>, String), PgError> {
        let parts: Vec<String> = table_ref
            .split('.')
            .map(unquote_ident)
            .filter(|p| !p.is_empty())
            .collect();

        let (cat_opt, cube_name) = match parts.as_slice() {
            [cube] => (None, cube.as_str()),
            [cat, cube] => (Some(cat.as_str()), cube.as_str()),
            _ => {
                return Err(PgError::undefined_table(format!(
                    "invalid cube reference '{table_ref}'"
                )))
            }
        };

        if let Some(cat) = cat_opt {
            for entry in self.app.catalogs().list() {
                if entry.name.eq_ignore_ascii_case(cat) {
                    if let Some(cube) = entry
                        .model
                        .cubes()
                        .iter()
                        .find(|c| c.name.eq_ignore_ascii_case(cube_name))
                    {
                        return Ok((entry.name, entry.model.clone(), cube.name.clone()));
                    }
                }
            }
            return Err(PgError::undefined_table(format!(
                "cube '{cat}.{cube_name}' does not exist"
            )));
        }

        let primary = self.app.catalogs().primary_name();
        if let Some(model) = self.app.model_for_catalog(Some(&primary)) {
            if let Some(cube) = model
                .cubes()
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(cube_name))
            {
                return Ok((primary, model, cube.name.clone()));
            }
        }
        for entry in self.app.catalogs().list() {
            if let Some(cube) = entry
                .model
                .cubes()
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(cube_name))
            {
                return Ok((entry.name, entry.model.clone(), cube.name.clone()));
            }
        }

        Err(PgError::undefined_table(format!(
            "relation '{cube_name}' does not exist as a semantic cube"
        )))
    }
}

/// Clean owned wrapper so `translate()` does not battle lifetime borrows on `Arc<SemanticModel>`.
pub fn translate_cube_sql(app: &AppState, raw_sql: &str) -> Result<TranslatedPlan, PgError> {
    let trimmed = raw_sql.trim().trim_end_matches(';').trim();
    let translator = CubeSqlTranslator::new(app);
    if trimmed.is_empty() {
        return Ok(TranslatedPlan::Noop {
            command_tag: "EMPTY".to_string(),
        });
    }

    let upper = trimmed.to_ascii_uppercase();
    if upper.starts_with("SET ")
        || upper == "BEGIN"
        || upper.starts_with("BEGIN ")
        || upper == "START TRANSACTION"
        || upper == "COMMIT"
        || upper == "END"
        || upper == "ROLLBACK"
        || upper.starts_with("DEALLOCATE")
        || upper.starts_with("DISCARD")
        || upper.starts_with("CLOSE ")
    {
        let tag = upper.split_whitespace().next().unwrap_or("OK").to_string();
        return Ok(TranslatedPlan::Noop { command_tag: tag });
    }

    if let Some(rest) = strip_prefix_ci(trimmed, "SHOW ") {
        return translator.translate_show(rest.trim());
    }

    let dialect = PostgreSqlDialect {};
    let stmts = Parser::parse_sql(&dialect, trimmed)
        .map_err(|e| PgError::syntax(format!("PostgreSQL syntax error: {e}")))?;
    if stmts.len() != 1 {
        return Err(PgError::unsupported(
            "only a single SQL query per request is permitted",
        ));
    }
    if !matches!(stmts[0], Statement::Query(_)) {
        return Err(PgError::unsupported(
            "only read-only SELECT queries against defined semantic cubes are supported",
        ));
    }

    if let Some(static_res) = translator.try_catalog_or_handshake(trimmed) {
        return Ok(static_res);
    }

    let parsed = parse_simple_select(trimmed)?;
    if parsed.has_join || parsed.has_subquery || parsed.has_union {
        return Err(PgError::unsupported(
            "joins, subqueries, and UNIONs are outside virtual cube scope; query one semantic cube directly",
        ));
    }

    let (catalog_name, model, cube_name) = translator.resolve_cube_owned(&parsed.from_table)?;
    let cube = model
        .cube(&cube_name)
        .ok_or_else(|| PgError::undefined_table(format!("cube '{cube_name}' not found")))?;

    let mut selected_measures: Vec<String> = Vec::new();
    let mut selected_dims: Vec<(String, Option<String>, String)> = Vec::new();
    let mut output_aliases: Vec<String> = Vec::new();

    for item in &parsed.select_items {
        if item.expr.trim() == "*" {
            for m in cube.measures.iter().filter(|m| !m.hidden) {
                if !selected_measures.contains(&m.name) {
                    selected_measures.push(m.name.clone());
                    output_aliases.push(m.name.clone());
                }
            }
            continue;
        }
        if let Some(m_name) = resolve_measure_expr(cube, &item.expr) {
            if !selected_measures.contains(&m_name) {
                selected_measures.push(m_name.clone());
            }
            output_aliases.push(item.alias.clone().unwrap_or(m_name));
        } else if let Some((dim, hier, lvl)) = resolve_dim_expr(cube, &item.expr) {
            let key = (dim.clone(), hier.clone(), lvl.clone());
            if !selected_dims.contains(&key) {
                selected_dims.push(key);
            }
            output_aliases.push(item.alias.clone().unwrap_or(lvl));
        } else {
            return Err(PgError::undefined_column(format!(
                "column or measure '{}' not found on cube '{}.{}'",
                item.expr, catalog_name, cube.name
            )));
        }
    }

    if selected_measures.is_empty() {
        if let Some(def) = cube
            .default_measure
            .as_deref()
            .and_then(|n| cube.measures.iter().find(|m| m.name.eq_ignore_ascii_case(n)))
            .or_else(|| cube.measures.iter().find(|m| !m.hidden))
        {
            selected_measures.push(def.name.clone());
        } else {
            return Err(PgError::unsupported(format!(
                "cube '{}.{}' defines no measures",
                catalog_name, cube.name
            )));
        }
    }

    let mut slicer_members: Vec<String> = Vec::new();
    for cond in &parsed.where_eqs {
        let (dim, hier, lvl) = resolve_dim_expr(cube, &cond.lhs).ok_or_else(|| {
            PgError::undefined_column(format!(
                "WHERE filter column '{}' is not a valid dimension level on cube '{}'",
                cond.lhs, cube.name
            ))
        })?;
        let val = sanitize_mdx_segment(&cond.rhs)?;
        let member = match hier {
            Some(h) if !h.eq_ignore_ascii_case(&dim) => {
                format!("[{dim}].[{h}].[{lvl}].[{val}]")
            }
            _ => format!("[{dim}].[{lvl}].[{val}]"),
        };
        if !slicer_members.contains(&member) {
            slicer_members.push(member);
        }
    }

    let measure_set = selected_measures
        .iter()
        .map(|m| Ok(format!("[Measures].[{}]", sanitize_mdx_segment(m)?)))
        .collect::<Result<Vec<_>, PgError>>()?
        .join(", ");

    let mut axes = vec![format!("{{{measure_set}}} ON COLUMNS")];
    if !selected_dims.is_empty() {
        let dim_sets = selected_dims
            .iter()
            .map(|(dim, hier, lvl)| match hier {
                Some(h) if !h.eq_ignore_ascii_case(dim) => {
                    format!("[{dim}].[{h}].[{lvl}].Members")
                }
                _ => format!("[{dim}].[{lvl}].Members"),
            })
            .collect::<Vec<_>>();
        let rows_expr = if dim_sets.len() == 1 {
            dim_sets.into_iter().next().unwrap()
        } else {
            format!("CrossJoin({})", dim_sets.join(", "))
        };
        axes.push(format!("NON EMPTY {rows_expr} ON ROWS"));
    }

    let where_clause = if slicer_members.is_empty() {
        String::new()
    } else if slicer_members.len() == 1 {
        format!(" WHERE {}", slicer_members[0])
    } else {
        format!(" WHERE ({})", slicer_members.join(", "))
    };

    let cube_seg = sanitize_mdx_segment(&cube.name)?;
    let mdx = format!("SELECT {} FROM [{cube_seg}]{where_clause}", axes.join(", "));
    let _ = rolap_mdx::parse_mdx(&mdx)
        .map_err(|e| PgError::unsupported(format!("MDX synthesis failed: {e:?}")))?;

    Ok(TranslatedPlan::CubeQuery {
        catalog: catalog_name,
        cube: cube.name.clone(),
        mdx,
        limit: parsed.limit,
        output_aliases,
    })
}

/// Execute a PostgreSQL query end-to-end against [`AppState`], enforcing
/// `ADR-0001` row-level security and dispatching [`EventType::PgWireQueryExecuted`].
pub async fn execute_pg_query(
    app: &AppState,
    dispatcher: Option<&Arc<EventDispatcher>>,
    sql: &str,
    role: Option<&str>,
) -> Result<PgQueryResult, PgError> {
    let plan = translate_cube_sql(app, sql)?;
    match plan {
        TranslatedPlan::Noop { command_tag } => Ok(PgQueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            command_tag,
            compiled_mdx: None,
            compiled_sql: None,
        }),
        TranslatedPlan::StaticResult {
            columns,
            rows,
            command_tag,
        } => Ok(PgQueryResult {
            columns,
            rows,
            command_tag,
            compiled_mdx: None,
            compiled_sql: None,
        }),
        TranslatedPlan::CubeQuery {
            catalog,
            cube,
            mdx,
            limit,
            output_aliases: _,
        } => {
            let model = app
                .model_for_catalog(Some(&catalog))
                .ok_or_else(|| PgError::undefined_table(format!("unknown catalog '{catalog}'")))?;
            let request_id = Uuid::new_v4();
            let query_id = request_id.to_string();
            let started_at = Utc::now();
            let started = Instant::now();

            let (connector, exec_path) = app.resolve_execution_target(&model, Some(&cube));
            let backend = match &exec_path {
                Some(ExecutionPath::DuckDbFederation { .. }) => "duckdb".to_string(),
                _ => connector.name().to_string(),
            };

            let _guard = app.in_flight().register_with_connector(
                request_id,
                cube.clone(),
                Some(backend.clone()),
                &mdx,
                connector.clone(),
            );
            let session = BTreeMap::new();
            let outcome = execute::run_mdx_with_limits(
                &model,
                connector.as_ref(),
                &mdx,
                role,
                &session,
                app.limits(),
                &query_id,
            )
            .await;
            drop(_guard);

            rolap_xmla::audit::record(rolap_xmla::audit::ExecuteAudit {
                sink: app.query_log(),
                user_id: app.audit_user(),
                tenant_id: app.audit_tenant(),
                backend: Some(backend.clone()),
                request_id,
                mdx: &mdx,
                started_at,
                started,
                outcome: outcome.as_ref(),
            })
            .await;

            match outcome {
                Ok(res) => {
                    let type_oids: Vec<i32> = res
                        .batches
                        .first()
                        .map(|b| {
                            b.schema()
                                .fields()
                                .iter()
                                .map(|f| arrow_type_to_pg_oid(f.data_type()))
                                .collect()
                        })
                        .unwrap_or_default();
                    let tabular =
                        execute::batches_to_tabular(cube.clone(), &res.batches, limit, res.sql);
                    let columns: Vec<PgColumnDef> = tabular
                        .columns
                        .into_iter()
                        .enumerate()
                        .map(|(i, name)| PgColumnDef {
                            name,
                            type_oid: type_oids.get(i).copied().unwrap_or(25),
                        })
                        .collect();
                    let rows: Vec<Vec<Option<String>>> = tabular
                        .rows
                        .into_iter()
                        .map(|r| r.into_iter().map(json_val_to_pg_text).collect())
                        .collect();
                    let row_count = rows.len();

                    if let Some(d) = dispatcher {
                        d.dispatch_and_persist(
                            SystemEvent::new(EventType::PgWireQueryExecuted, EventStatus::Ok)
                                .actor("pgwire")
                                .target(format!("{catalog}.{cube}"))
                                .request_id(request_id)
                                .detail(format!("rows={row_count}")),
                        )
                        .await;
                    }

                    Ok(PgQueryResult {
                        columns,
                        rows,
                        command_tag: format!("SELECT {row_count}"),
                        compiled_mdx: Some(mdx),
                        compiled_sql: tabular.sql,
                    })
                }
                Err(err) => {
                    let msg = err.to_string();
                    if let Some(d) = dispatcher {
                        d.dispatch_and_persist(
                            SystemEvent::new(EventType::PgWireQueryExecuted, EventStatus::Error)
                                .actor("pgwire")
                                .target(format!("{catalog}.{cube}"))
                                .request_id(request_id)
                                .detail(&msg),
                        )
                        .await;
                    }
                    Err(match err {
                        ExecuteError::Resolve(m)
                            if m.to_ascii_lowercase().contains("access denied") =>
                        {
                            PgError {
                                code: "42501",
                                message: "access denied for role".to_string(),
                            }
                        }
                        ExecuteError::Resolve(m)
                        | ExecuteError::Parse(m)
                        | ExecuteError::Lower(m) => PgError::unsupported(m),
                        ExecuteError::Governance(m) => PgError {
                            code: "54000",
                            message: m,
                        },
                        other => PgError::internal(other.to_string()),
                    })
                }
            }
        }
    }
}

fn arrow_type_to_pg_oid(dt: &DataType) -> i32 {
    match dt {
        DataType::Boolean => 16,
        DataType::Int8 | DataType::Int16 | DataType::Int32 | DataType::UInt8 | DataType::UInt16 => 23,
        DataType::Int64 | DataType::UInt32 | DataType::UInt64 => 20,
        DataType::Float32 | DataType::Float64 | DataType::Decimal128(_, _) => 701,
        _ => 25, // TEXT
    }
}

fn json_val_to_pg_text(val: Value) -> Option<String> {
    match val {
        Value::Null => None,
        Value::Bool(b) => Some(if b { "t" } else { "f" }.to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s),
        other => Some(other.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Minimal SQL SELECT clause extractor (post-sqlparser AST gate)
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct SelectItemSpec {
    expr: String,
    alias: Option<String>,
}

#[derive(Debug)]
struct WhereEqSpec {
    lhs: String,
    rhs: String,
}

#[derive(Debug)]
struct ParsedSelect {
    select_items: Vec<SelectItemSpec>,
    from_table: String,
    where_eqs: Vec<WhereEqSpec>,
    limit: Option<usize>,
    has_join: bool,
    has_subquery: bool,
    has_union: bool,
}

fn find_top_level_keyword(sql: &str, keyword: &str) -> Option<usize> {
    let bytes = sql.as_bytes();
    let kw = keyword.as_bytes();
    let mut depth = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if in_single || in_double {
            i += 1;
            continue;
        }
        if b == b'(' {
            depth += 1;
            i += 1;
            continue;
        }
        if b == b')' {
            depth = (depth - 1).max(0);
            i += 1;
            continue;
        }
        if depth == 0 && i + kw.len() <= bytes.len() {
            let slice = &sql[i..i + kw.len()];
            if slice.eq_ignore_ascii_case(keyword) {
                let prev_ok = i == 0 || !is_ident_char(bytes[i - 1]);
                let next_ok =
                    i + kw.len() == bytes.len() || !is_ident_char(bytes[i + kw.len()]);
                if prev_ok && next_ok {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn split_top_level_commas(raw: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    let mut start = 0;
    let bytes = raw.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if b == b'"' && !in_single {
            in_double = !in_double;
        } else if !in_single && !in_double {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth = (depth - 1).max(0);
            } else if b == b',' && depth == 0 {
                let seg = raw[start..i].trim();
                if !seg.is_empty() {
                    parts.push(seg.to_string());
                }
                start = i + 1;
            }
        }
    }
    let tail = raw[start..].trim();
    if !tail.is_empty() {
        parts.push(tail.to_string());
    }
    parts
}

fn parse_simple_select(sql: &str) -> Result<ParsedSelect, PgError> {
    let has_union = find_top_level_keyword(sql, "UNION").is_some();
    let sel_pos = find_top_level_keyword(sql, "SELECT")
        .ok_or_else(|| PgError::unsupported("expected SELECT query"))?;
    let from_pos = find_top_level_keyword(sql, "FROM")
        .ok_or_else(|| PgError::unsupported("SELECT queries must name a cube in FROM"))?;
    if from_pos < sel_pos {
        return Err(PgError::syntax("FROM before SELECT"));
    }

    let select_body = sql[sel_pos + "SELECT".len()..from_pos].trim();
    let tail = &sql[from_pos + "FROM".len()..];

    let where_pos = find_top_level_keyword(tail, "WHERE");
    let group_pos = find_top_level_keyword(tail, "GROUP BY");
    let order_pos = find_top_level_keyword(tail, "ORDER BY");
    let limit_pos = find_top_level_keyword(tail, "LIMIT");

    let end_from = [where_pos, group_pos, order_pos, limit_pos]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(tail.len());
    let from_clause = tail[..end_from].trim();
    let has_join = find_top_level_keyword(from_clause, "JOIN").is_some()
        || !split_top_level_commas(from_clause).len().eq(&1);
    let has_subquery = from_clause.starts_with('(')
        || find_top_level_keyword(sql, "EXISTS").is_some();

    let from_table = from_clause
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string();

    let mut select_items = Vec::new();
    for raw_item in split_top_level_commas(select_body) {
        if let Some(as_idx) = find_top_level_keyword(&raw_item, "AS") {
            let expr = raw_item[..as_idx].trim().to_string();
            let alias = unquote_ident(raw_item[as_idx + 2..].trim());
            select_items.push(SelectItemSpec {
                expr,
                alias: Some(alias),
            });
        } else {
            select_items.push(SelectItemSpec {
                expr: raw_item,
                alias: None,
            });
        }
    }

    let mut where_eqs = Vec::new();
    if let Some(wp) = where_pos {
        let end_where = [group_pos, order_pos, limit_pos]
            .into_iter()
            .flatten()
            .filter(|&p| p > wp)
            .min()
            .unwrap_or(tail.len());
        let where_body = tail[wp + "WHERE".len()..end_where].trim();
        for clause in split_top_level_and(where_body) {
            let Some((lhs, rhs)) = clause.split_once('=') else {
                return Err(PgError::unsupported(format!(
                    "unsupported WHERE predicate '{clause}'; only equality filters (col = 'val') are supported"
                )));
            };
            where_eqs.push(WhereEqSpec {
                lhs: unquote_ident(lhs.trim()),
                rhs: unquote_literal(rhs.trim()),
            });
        }
    }

    let mut limit = None;
    if let Some(lp) = limit_pos {
        let limit_body = tail[lp + "LIMIT".len()..].trim();
        if let Some(tok) = limit_body.split_whitespace().next() {
            if let Ok(n) = tok.parse::<usize>() {
                limit = Some(n);
            }
        }
    }

    Ok(ParsedSelect {
        select_items,
        from_table,
        where_eqs,
        limit,
        has_join,
        has_subquery,
        has_union,
    })
}

fn split_top_level_and(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = raw.trim();
    while let Some(pos) = find_top_level_keyword(rest, "AND") {
        out.push(rest[..pos].trim().to_string());
        rest = rest[pos + 3..].trim();
    }
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
}

fn strip_prefix_ci<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    if input.len() >= prefix.len() && input[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&input[prefix.len()..])
    } else {
        None
    }
}

fn unquote_ident(raw: &str) -> String {
    let t = raw.trim();
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('`') && t.ends_with('`') && t.len() >= 2)
        || (t.starts_with('[') && t.ends_with(']') && t.len() >= 2)
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn unquote_literal(raw: &str) -> String {
    let t = raw.trim();
    if t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2 {
        t[1..t.len() - 1].replace("''", "'")
    } else {
        t.to_string()
    }
}

fn norm_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn parse_agg_call(expr: &str) -> Option<(Aggregation, String)> {
    let trimmed = expr.trim();
    let open = trimmed.find('(')?;
    let close = trimmed.rfind(')')?;
    if close <= open {
        return None;
    }
    let fname = trimmed[..open].trim().to_ascii_uppercase();
    let arg = unquote_ident(trimmed[open + 1..close].trim());
    let agg = match fname.as_str() {
        "SUM" => Aggregation::Sum,
        "COUNT" => {
            if arg.to_ascii_uppercase().starts_with("DISTINCT ") {
                Aggregation::CountDistinct
            } else {
                Aggregation::Count
            }
        }
        "MIN" => Aggregation::Min,
        "MAX" => Aggregation::Max,
        "AVG" => Aggregation::Avg,
        _ => return None,
    };
    let clean_arg = arg
        .strip_prefix("DISTINCT ")
        .or_else(|| arg.strip_prefix("distinct "))
        .unwrap_or(&arg)
        .trim()
        .to_string();
    Some((agg, clean_arg))
}

fn resolve_measure_expr(cube: &Cube, expr: &str) -> Option<String> {
    if let Some((agg, arg)) = parse_agg_call(expr) {
        let arg_norm = norm_key(&arg);
        if let Some(m) = cube.measures.iter().find(|m| {
            norm_key(&m.name) == arg_norm
                || m.column
                    .as_deref()
                    .is_some_and(|c| norm_key(c) == arg_norm && m.aggregation == Some(agg))
        }) {
            return Some(m.name.clone());
        }
        if let Some(m) = cube
            .measures
            .iter()
            .find(|m| m.column.as_deref().is_some_and(|c| norm_key(c) == arg_norm))
        {
            return Some(m.name.clone());
        }
    }

    let raw_norm = norm_key(&unquote_ident(expr));
    cube.measures
        .iter()
        .find(|m| norm_key(&m.name) == raw_norm)
        .map(|m| m.name.clone())
}

fn resolve_dim_expr(cube: &Cube, expr: &str) -> Option<(String, Option<String>, String)> {
    let cleaned = unquote_ident(expr);
    let target_norm = norm_key(&cleaned);

    // Support `Dim.Level`, `Dim_Level`, or bare `Level` / `column`.
    for dim in &cube.dimensions {
        for hier in &dim.hierarchies {
            for lvl in &hier.levels {
                let candidates = [
                    format!("{}_{}", dim.name, lvl.name),
                    format!("{}.{}", dim.name, lvl.name),
                    lvl.name.clone(),
                    lvl.column.clone(),
                ];
                if candidates.iter().any(|c| norm_key(c) == target_norm) {
                    let h = if hier.name.eq_ignore_ascii_case(&dim.name) {
                        None
                    } else {
                        Some(hier.name.clone())
                    };
                    return Some((dim.name.clone(), h, lvl.name.clone()));
                }
            }
        }
    }
    None
}

fn sanitize_mdx_segment(raw: &str) -> Result<String, PgError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('[')
        || trimmed.contains(']')
        || trimmed.chars().any(char::is_control)
    {
        return Err(PgError::syntax(format!(
            "invalid identifier or literal segment: '{raw}'"
        )));
    }
    Ok(trimmed.to_string())
}

// ---------------------------------------------------------------------------
// Asynchronous PostgreSQL v3 Wire TCP Server
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct PgWireServer {
    app: AppState,
    dispatcher: Option<Arc<EventDispatcher>>,
    credentials: Option<(String, String)>,
}

impl PgWireServer {
    pub fn new(
        app: AppState,
        dispatcher: Option<Arc<EventDispatcher>>,
        credentials: Option<(String, String)>,
    ) -> Self {
        Self {
            app,
            dispatcher,
            credentials,
        }
    }

    pub async fn serve(self, listener: TcpListener) -> std::io::Result<()> {
        loop {
            let (stream, peer) = listener.accept().await?;
            let server = self.clone();
            tokio::spawn(async move {
                if let Err(err) = server.handle_connection(stream).await {
                    tracing::debug!(%peer, %err, "pgwire connection closed");
                }
            });
        }
    }

    pub async fn listen(self, addr: SocketAddr) -> std::io::Result<()> {
        let listener = TcpListener::bind(addr).await?;
        tracing::info!(bind = %addr, "rolap PG-wire BI endpoint listening");
        self.serve(listener).await
    }

    async fn handle_connection(&self, mut stream: TcpStream) -> std::io::Result<()> {
        let startup_params = match read_startup(&mut stream).await? {
            Some(p) => p,
            None => return Ok(()),
        };
        let connected_user = startup_params
            .get("user")
            .cloned()
            .unwrap_or_else(|| "rolap".to_string());

        if let Some((expected_user, expected_pass)) = &self.credentials {
            // Request cleartext password ('R', type 3)
            send_auth_cleartext(&mut stream).await?;
            let Some((tag, payload)) = read_frontend_msg(&mut stream).await? else {
                return Ok(());
            };
            if tag != b'p' {
                send_error(&mut stream, "FATAL", "28P01", "expected password authentication message").await?;
                return Ok(());
            }
            let supplied = read_cstr(&payload).unwrap_or_default();
            if &connected_user != expected_user || &supplied != expected_pass {
                send_error(&mut stream, "FATAL", "28P01", "password authentication failed").await?;
                return Ok(());
            }
        }

        // Optional caller role when user matches a configured cube role or startup `role` param.
        let session_role = startup_params
            .get("role")
            .cloned()
            .or_else(|| {
                let primary = self.app.model_snapshot();
                let matches_cube_role = primary
                    .cubes()
                    .iter()
                    .any(|c| c.roles.iter().any(|r| r.name == connected_user));
                if matches_cube_role {
                    Some(connected_user.clone())
                } else {
                    None
                }
            })
            .or_else(|| {
                std::env::var("ROLAP_XMLA_ROLE")
                    .ok()
                    .map(|r| r.trim().to_string())
                    .filter(|r| !r.is_empty())
            });

        send_startup_ready(&mut stream).await?;

        let mut prepared_sql = String::new();
        let mut prepared_res: Option<PgQueryResult> = None;

        while let Some((tag, payload)) = read_frontend_msg(&mut stream).await? {
            match tag {
                b'Q' => {
                    let sql = read_cstr(&payload).unwrap_or_default();
                    match execute_pg_query(
                        &self.app,
                        self.dispatcher.as_ref(),
                        &sql,
                        session_role.as_deref(),
                    )
                    .await
                    {
                        Ok(res) => {
                            if !res.columns.is_empty() {
                                send_row_description(&mut stream, &res.columns).await?;
                                for row in &res.rows {
                                    send_data_row(&mut stream, row).await?;
                                }
                            }
                            send_command_complete(&mut stream, &res.command_tag).await?;
                        }
                        Err(err) => {
                            send_error(&mut stream, "ERROR", err.code, &err.message).await?;
                        }
                    }
                    send_ready(&mut stream).await?;
                }
                b'P' => {
                    // Parse: stmt_name\0 query\0 ...
                    let after_stmt = payload.iter().position(|&b| b == 0).unwrap_or(0);
                    let rest = payload.get(after_stmt + 1..).unwrap_or(&[]);
                    prepared_sql = read_cstr(rest).unwrap_or_default();
                    prepared_res = None;
                    send_simple_code(&mut stream, b'1').await?; // ParseComplete
                }
                b'B' => {
                    // Bind -> BindComplete ('2')
                    send_simple_code(&mut stream, b'2').await?;
                }
                b'D' => {
                    let res = match execute_pg_query(
                        &self.app,
                        self.dispatcher.as_ref(),
                        &prepared_sql,
                        session_role.as_deref(),
                    )
                    .await
                    {
                        Ok(r) => r,
                        Err(err) => {
                            send_error(&mut stream, "ERROR", err.code, &err.message).await?;
                            continue;
                        }
                    };
                    if payload.first() == Some(&b'S') {
                        send_simple_code(&mut stream, b't').await?; // ParameterDescription empty
                    }
                    if res.columns.is_empty() {
                        send_simple_code(&mut stream, b'n').await?; // NoData
                    } else {
                        send_row_description(&mut stream, &res.columns).await?;
                    }
                    prepared_res = Some(res);
                }
                b'E' => {
                    let res = if let Some(cached) = prepared_res.take() {
                        Ok(cached)
                    } else {
                        execute_pg_query(
                            &self.app,
                            self.dispatcher.as_ref(),
                            &prepared_sql,
                            session_role.as_deref(),
                        )
                        .await
                    };
                    match res {
                        Ok(r) => {
                            if !r.columns.is_empty() {
                                for row in &r.rows {
                                    send_data_row(&mut stream, row).await?;
                                }
                            }
                            send_command_complete(&mut stream, &r.command_tag).await?;
                        }
                        Err(err) => {
                            send_error(&mut stream, "ERROR", err.code, &err.message).await?;
                        }
                    }
                }
                b'S' => {
                    send_ready(&mut stream).await?;
                }
                b'H' => {
                    stream.flush().await?;
                }
                b'X' => break,
                _ => {
                    send_error(&mut stream, "ERROR", "0A000", "unsupported PostgreSQL wire message").await?;
                    send_ready(&mut stream).await?;
                }
            }
        }

        Ok(())
    }
}

async fn read_startup(stream: &mut TcpStream) -> std::io::Result<Option<BTreeMap<String, String>>> {
    loop {
        let mut len_buf = [0u8; 4];
        if let Err(e) = stream.read_exact(&mut len_buf).await {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                return Ok(None);
            }
            return Err(e);
        }
        let len = i32::from_be_bytes(len_buf);
        if !(8..=65536).contains(&len) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid startup length",
            ));
        }
        let mut body = vec![0u8; (len as usize) - 4];
        stream.read_exact(&mut body).await?;
        let proto = i32::from_be_bytes([body[0], body[1], body[2], body[3]]);
        if proto == 80877103 {
            // SSLRequest -> decline SSL cleanly with 'N'
            stream.write_all(b"N").await?;
            stream.flush().await?;
            continue;
        }
        if proto == 80877102 {
            // CancelRequest -> ignore
            return Ok(None);
        }
        let mut params = BTreeMap::new();
        let mut parts = body[4..].split(|&b| b == 0);
        while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
            if k.is_empty() {
                break;
            }
            params.insert(
                String::from_utf8_lossy(k).to_string(),
                String::from_utf8_lossy(v).to_string(),
            );
        }
        return Ok(Some(params));
    }
}

async fn read_frontend_msg(stream: &mut TcpStream) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0u8; 5];
    match stream.read_exact(&mut head).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let tag = head[0];
    let len = i32::from_be_bytes([head[1], head[2], head[3], head[4]]);
    if len < 4 || len > 16 * 1024 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid message length",
        ));
    }
    let mut payload = vec![0u8; (len as usize) - 4];
    stream.read_exact(&mut payload).await?;
    Ok(Some((tag, payload)))
}

fn read_cstr(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    Some(String::from_utf8_lossy(&bytes[..end]).to_string())
}

async fn send_packet(stream: &mut TcpStream, tag: u8, body: &[u8]) -> std::io::Result<()> {
    let total_len = (body.len() + 4) as i32;
    let mut frame = Vec::with_capacity(1 + 4 + body.len());
    frame.push(tag);
    frame.extend_from_slice(&total_len.to_be_bytes());
    frame.extend_from_slice(body);
    stream.write_all(&frame).await?;
    Ok(())
}

async fn send_simple_code(stream: &mut TcpStream, tag: u8) -> std::io::Result<()> {
    send_packet(stream, tag, &[]).await?;
    stream.flush().await
}

async fn send_auth_cleartext(stream: &mut TcpStream) -> std::io::Result<()> {
    send_packet(stream, b'R', &3i32.to_be_bytes()).await?;
    stream.flush().await
}

async fn send_startup_ready(stream: &mut TcpStream) -> std::io::Result<()> {
    // AuthenticationOk
    send_packet(stream, b'R', &0i32.to_be_bytes()).await?;
    for (k, v) in [
        ("server_version", "15.0 (OlapAssist PG-Wire)"),
        ("client_encoding", "UTF8"),
        ("server_encoding", "UTF8"),
        ("standard_conforming_strings", "on"),
        ("TimeZone", "UTC"),
    ] {
        let mut body = Vec::new();
        body.extend_from_slice(k.as_bytes());
        body.push(0);
        body.extend_from_slice(v.as_bytes());
        body.push(0);
        send_packet(stream, b'S', &body).await?;
    }
    let mut key_data = Vec::with_capacity(8);
    key_data.extend_from_slice(&1i32.to_be_bytes());
    key_data.extend_from_slice(&1i32.to_be_bytes());
    send_packet(stream, b'K', &key_data).await?;
    send_ready(stream).await
}

async fn send_ready(stream: &mut TcpStream) -> std::io::Result<()> {
    send_packet(stream, b'Z', b"I").await?;
    stream.flush().await
}

async fn send_row_description(stream: &mut TcpStream, cols: &[PgColumnDef]) -> std::io::Result<()> {
    let mut body = Vec::new();
    body.extend_from_slice(&(cols.len() as i16).to_be_bytes());
    for col in cols {
        body.extend_from_slice(col.name.as_bytes());
        body.push(0);
        body.extend_from_slice(&0i32.to_be_bytes()); // table oid
        body.extend_from_slice(&0i16.to_be_bytes()); // attnum
        body.extend_from_slice(&col.type_oid.to_be_bytes());
        body.extend_from_slice(&(-1i16).to_be_bytes()); // typlen
        body.extend_from_slice(&(-1i32).to_be_bytes()); // typmod
        body.extend_from_slice(&0i16.to_be_bytes()); // format = text
    }
    send_packet(stream, b'T', &body).await
}

async fn send_data_row(stream: &mut TcpStream, cells: &[Option<String>]) -> std::io::Result<()> {
    let mut body = Vec::new();
    body.extend_from_slice(&(cells.len() as i16).to_be_bytes());
    for cell in cells {
        match cell {
            None => body.extend_from_slice(&(-1i32).to_be_bytes()),
            Some(s) => {
                let bytes = s.as_bytes();
                body.extend_from_slice(&(bytes.len() as i32).to_be_bytes());
                body.extend_from_slice(bytes);
            }
        }
    }
    send_packet(stream, b'D', &body).await
}

async fn send_command_complete(stream: &mut TcpStream, tag: &str) -> std::io::Result<()> {
    let mut body = tag.as_bytes().to_vec();
    body.push(0);
    send_packet(stream, b'C', &body).await
}

async fn send_error(
    stream: &mut TcpStream,
    severity: &str,
    code: &str,
    message: &str,
) -> std::io::Result<()> {
    let mut body = Vec::new();
    body.push(b'S');
    body.extend_from_slice(severity.as_bytes());
    body.push(0);
    body.push(b'C');
    body.extend_from_slice(code.as_bytes());
    body.push(0);
    body.push(b'M');
    body.extend_from_slice(message.as_bytes());
    body.push(0);
    body.push(0);
    send_packet(stream, b'E', &body).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::array::{Float64Array, StringArray};
    use arrow::datatypes::{Field, Schema};
    use arrow::record_batch::RecordBatch;
    use rolap_audit::CentralAuditManager;
    use rolap_connector::{Capabilities, DatabaseConnector};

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
  dimensions:
    - name: Time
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

    fn test_app(batches: Vec<RecordBatch>) -> (AppState, Arc<EventDispatcher>) {
        let model = SemanticModel::load_str(SAMPLE_YAML, "test.yaml").unwrap();
        let conn: Arc<dyn DatabaseConnector + Send + Sync> = Arc::new(StubConnector { batches });
        let audit = Arc::new(CentralAuditManager::noop());
        let dispatcher = Arc::new(EventDispatcher::new(audit.clone()));
        let app = AppState::new(Arc::new(model), conn).with_query_log(audit);
        (app, dispatcher)
    }

    #[test]
    fn translates_virtual_cube_select_to_governed_mdx_and_rejects_joins() {
        let (app, _) = test_app(Vec::new());
        let plan = translate_cube_sql(
            &app,
            "SELECT Time.Year, SUM(unit_sales) AS total_units FROM FoodMart.Sales WHERE Country = 'USA' GROUP BY Time.Year LIMIT 20",
        )
        .expect("cube select translates");
        match plan {
            TranslatedPlan::CubeQuery {
                catalog,
                cube,
                mdx,
                limit,
                ..
            } => {
                assert_eq!(catalog, "FoodMart");
                assert_eq!(cube, "Sales");
                assert_eq!(limit, Some(20));
                assert!(mdx.contains("[Measures].[Unit Sales] ON COLUMNS"), "{mdx}");
                assert!(mdx.contains("[Time].[Year].Members ON ROWS"), "{mdx}");
                assert!(mdx.contains("WHERE [Store].[Country].[USA]"), "{mdx}");
            }
            other => panic!("expected CubeQuery, got {other:?}"),
        }

        let join_err = translate_cube_sql(
            &app,
            "SELECT * FROM Sales JOIN store ON Sales.store_id = store.store_id",
        )
        .expect_err("joins must fail closed");
        assert_eq!(join_err.code, "0A000");

        let dml_err = translate_cube_sql(&app, "DELETE FROM Sales")
            .expect_err("DML must fail closed");
        assert_eq!(dml_err.code, "0A000");
    }

    #[tokio::test]
    async fn pgwire_execution_enforces_rls_and_dispatches_event() {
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

        let (app, dispatcher) = test_app(vec![batch]);
        let res = execute_pg_query(
            &app,
            Some(&dispatcher),
            "SELECT Year, SUM(unit_sales) FROM Sales GROUP BY Year LIMIT 1",
            Some("USOnly"),
        )
        .await
        .expect("pg query succeeds");

        assert_eq!(res.command_tag, "SELECT 1");
        assert_eq!(res.rows.len(), 1);
        assert!(res.compiled_sql.unwrap().contains("USA"));

        let events = dispatcher.recent(10, Some("pg_wire_query_executed"), None);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].status, EventStatus::Ok);
    }

    #[tokio::test]
    async fn pgwire_tcp_handshake_and_simple_query_round_trip() {
        let (app, dispatcher) = test_app(Vec::new());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = PgWireServer::new(app, Some(dispatcher), None);
        tokio::spawn(async move {
            let _ = server.serve(listener).await;
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        // Send StartupMessage (v3, user=rolap)
        let mut body = Vec::new();
        body.extend_from_slice(&196608i32.to_be_bytes());
        body.extend_from_slice(b"user\0rolap\0\0");
        let len = (body.len() + 4) as i32;
        client.write_all(&len.to_be_bytes()).await.unwrap();
        client.write_all(&body).await.unwrap();
        client.flush().await.unwrap();

        // Read until ReadyForQuery ('Z')
        loop {
            let (tag, _) = read_frontend_msg(&mut client).await.unwrap().unwrap();
            if tag == b'Z' {
                break;
            }
        }

        // Send Simple Query: SELECT 1
        let q = b"SELECT 1\0";
        let qlen = (q.len() + 4) as i32;
        client.write_all(&[b'Q']).await.unwrap();
        client.write_all(&qlen.to_be_bytes()).await.unwrap();
        client.write_all(q).await.unwrap();
        client.flush().await.unwrap();

        let mut saw_row = false;
        loop {
            let (tag, payload) = read_frontend_msg(&mut client).await.unwrap().unwrap();
            if tag == b'D' {
                saw_row = true;
            } else if tag == b'Z' {
                break;
            } else if tag == b'E' {
                panic!("unexpected error: {}", String::from_utf8_lossy(&payload));
            }
        }
        assert!(saw_row);

        // Terminate cleanly
        client.write_all(&[b'X', 0, 0, 0, 4]).await.unwrap();
    }
}
