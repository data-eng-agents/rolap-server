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
use std::io::{Cursor, Read as _, Write as _};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use arrow::datatypes::DataType;
use rolap_audit::{EventDispatcher, EventStatus, EventType, SystemEvent};
use rolap_semantic::rbac::UserPrincipal;
use rolap_semantic::{Aggregation, Cube, SemanticModel};
use rolap_xmla::execute::{self, ExecuteError};
use rolap_xmla::routes::AppState;
use rolap_xmla::runner::{QueryRequest, QueryRunner};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlparser::ast::Statement;
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;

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
pub struct OrderBySpec {
    pub column: String,
    pub desc: bool,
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
        column_defs: Vec<PgColumnDef>,
        order_by: Vec<OrderBySpec>,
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
            let table_filter = extract_info_schema_eq(&norm, "table_name");
            let schema_filter = extract_info_schema_eq(&norm, "table_schema");
            let mut rows = Vec::new();
            for cat in self.app.catalogs().list() {
                if let Some(ref sf) = schema_filter {
                    if !cat.name.eq_ignore_ascii_case(sf) {
                        continue;
                    }
                }
                for cube in cat.model.cubes() {
                    if let Some(ref tf) = table_filter {
                        if !cube.name.eq_ignore_ascii_case(tf) {
                            continue;
                        }
                    }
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
    let mut dim_col_defs: Vec<PgColumnDef> = Vec::new();
    let mut measure_col_defs: Vec<PgColumnDef> = Vec::new();
    let mut output_aliases: Vec<String> = Vec::new();

    for item in &parsed.select_items {
        if item.expr.trim() == "*" {
            for m in cube.measures.iter().filter(|m| !m.hidden) {
                if !selected_measures.contains(&m.name) {
                    selected_measures.push(m.name.clone());
                    output_aliases.push(m.name.clone());
                    measure_col_defs.push(PgColumnDef {
                        name: m.name.clone(),
                        type_oid: measure_pg_oid(m.aggregation),
                    });
                }
            }
            continue;
        }
        if let Some(m_name) =
            resolve_measure_expr(cube, &item.expr, parsed.from_alias.as_deref())?
        {
            let out_name = item.alias.clone().unwrap_or_else(|| m_name.clone());
            if !selected_measures.contains(&m_name) {
                selected_measures.push(m_name.clone());
                let type_oid = cube
                    .measure(&m_name)
                    .map(|m| measure_pg_oid(m.aggregation))
                    .unwrap_or(701);
                measure_col_defs.push(PgColumnDef {
                    name: out_name.clone(),
                    type_oid,
                });
            }
            output_aliases.push(out_name);
        } else if let Some((dim, hier, lvl)) =
            resolve_dim_expr(cube, &item.expr, parsed.from_alias.as_deref())
        {
            let key = (dim.clone(), hier.clone(), lvl.clone());
            let out_name = item.alias.clone().unwrap_or_else(|| lvl.clone());
            if !selected_dims.contains(&key) {
                selected_dims.push(key);
                dim_col_defs.push(PgColumnDef {
                    name: out_name.clone(),
                    type_oid: 25,
                });
            }
            output_aliases.push(out_name);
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
            measure_col_defs.push(PgColumnDef {
                name: def.name.clone(),
                type_oid: measure_pg_oid(def.aggregation),
            });
        } else {
            return Err(PgError::unsupported(format!(
                "cube '{}.{}' defines no measures",
                catalog_name, cube.name
            )));
        }
    }

    let mut column_defs = dim_col_defs;
    column_defs.extend(measure_col_defs);

    let mut slicer_groups_by_key: Vec<((String, Option<String>, String), Vec<String>)> =
        Vec::new();
    for or_clause in &parsed.where_clauses {
        if or_clause.is_empty() {
            continue;
        }
        let mut group_key: Option<(String, Option<String>, String)> = None;
        let mut group: Vec<String> = Vec::new();
        for cond in or_clause {
            let resolved = resolve_dim_expr(cube, &cond.lhs, parsed.from_alias.as_deref())
                .ok_or_else(|| {
                    PgError::undefined_column(format!(
                        "WHERE filter column '{}' is not a valid dimension level on cube '{}'",
                        cond.lhs, cube.name
                    ))
                })?;
            match &group_key {
                Some(first) if *first != resolved => {
                    return Err(PgError::unsupported(format!(
                        "cross-column OR predicate ('{}.{}' vs '{}.{}') is not supported in PG-Wire; OR is supported only over values of a single dimension level",
                        first.0, first.2, resolved.0, resolved.2
                    )));
                }
                None => group_key = Some(resolved.clone()),
                _ => {}
            }
            for raw_val in &cond.values {
                let val = sanitize_mdx_segment(raw_val)?;
                let member = match &resolved.1 {
                    Some(h) if !h.eq_ignore_ascii_case(&resolved.0) => {
                        format!("[{}].[{h}].[{}].[{val}]", resolved.0, resolved.2)
                    }
                    _ => format!("[{}].[{}].[{val}]", resolved.0, resolved.2),
                };
                if !group.contains(&member) {
                    group.push(member);
                }
            }
        }
        if let Some(key) = group_key {
            if !group.is_empty() {
                if let Some((_, existing)) =
                    slicer_groups_by_key.iter_mut().find(|(k, _)| k == &key)
                {
                    existing.retain(|m| group.contains(m));
                    if existing.is_empty() {
                        return Err(PgError::unsupported(format!(
                            "conflicting AND filters on '{}.{}' leave no selectable members",
                            key.0, key.2
                        )));
                    }
                } else {
                    slicer_groups_by_key.push((key, group));
                }
            }
        }
    }
    let slicer_groups: Vec<Vec<String>> = slicer_groups_by_key
        .into_iter()
        .map(|(_, g)| g)
        .collect();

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

    let has_multi_value_slicer = slicer_groups.iter().any(|g| g.len() > 1);
    let where_clause = if slicer_groups.is_empty() {
        String::new()
    } else if !has_multi_value_slicer {
        let singles: Vec<&str> = slicer_groups.iter().map(|g| g[0].as_str()).collect();
        if singles.len() == 1 {
            format!(" WHERE {}", singles[0])
        } else {
            format!(" WHERE ({})", singles.join(", "))
        }
    } else {
        let sets: Vec<String> = slicer_groups
            .iter()
            .map(|g| format!("{{{}}}", g.join(", ")))
            .collect();
        let combined = sets
            .into_iter()
            .reduce(|acc, next| format!("CrossJoin({acc}, {next})"))
            .unwrap_or_default();
        format!(" WHERE {combined}")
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
        column_defs,
        order_by: parsed.order_by,
    })
}

fn measure_pg_oid(agg: Option<Aggregation>) -> i32 {
    match agg {
        Some(Aggregation::Count | Aggregation::CountDistinct) => 20, // INT8
        _ => 701,                                                    // FLOAT8
    }
}

/// Inspect the PostgreSQL output column metadata of a translated plan using
/// only `rolap-semantic` / `rolap-ir` metadata — **never** executing SQL
/// against the analytical backend (`AUD-P0-2`).
pub fn describe_pg_sql(app: &AppState, sql: &str) -> Result<Vec<PgColumnDef>, PgError> {
    let plan = translate_cube_sql(app, sql)?;
    Ok(match plan {
        TranslatedPlan::Noop { .. } => Vec::new(),
        TranslatedPlan::StaticResult { columns, .. } => columns,
        TranslatedPlan::CubeQuery { column_defs, .. } => column_defs,
    })
}

/// Execute a PostgreSQL query end-to-end against [`AppState`], enforcing
/// role-level RBAC fail-closed semantics.
pub async fn execute_pg_query(
    app: &AppState,
    dispatcher: Option<&Arc<EventDispatcher>>,
    sql: &str,
    role: Option<&str>,
) -> Result<PgQueryResult, PgError> {
    let principal = match role.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => UserPrincipal::with_role("pgwire", r),
        None => UserPrincipal::restricted("pgwire-anonymous", Vec::new(), None),
    };
    execute_pg_query_for_principal(app, dispatcher, sql, &principal, role).await
}

/// Execute a PostgreSQL query end-to-end against [`AppState`] bound to an
/// authenticated [`UserPrincipal`], enforcing `ADR-0001` row-level security
/// before any warehouse execution and dispatching [`EventType::PgWireQueryExecuted`].
pub async fn execute_pg_query_for_principal(
    app: &AppState,
    dispatcher: Option<&Arc<EventDispatcher>>,
    sql: &str,
    principal: &UserPrincipal,
    requested_role: Option<&str>,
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
            column_defs,
            order_by,
        } => {
            let model = app
                .model_for_catalog(Some(&catalog))
                .ok_or_else(|| PgError::undefined_table(format!("unknown catalog '{catalog}'")))?;
            let session = BTreeMap::new();
            let outcome = QueryRunner::new(app)
                .run_mdx(QueryRequest {
                    model: &model,
                    catalog_name: &catalog,
                    cube_hint: Some(&cube),
                    mdx: &mdx,
                    principal,
                    requested_role,
                    session: &session,
                })
                .await;

            match outcome {
                Ok(out) => {
                    let request_id = out.request_id;
                    let res = out.value;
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
                    let pre_sort_limit = if order_by.is_empty() { limit } else { None };
                    let tabular = execute::batches_to_tabular(
                        cube.clone(),
                        &res.batches,
                        pre_sort_limit,
                        res.sql,
                    );
                    let columns: Vec<PgColumnDef> = if tabular.columns.is_empty() {
                        column_defs
                    } else {
                        tabular
                            .columns
                            .into_iter()
                            .enumerate()
                            .map(|(i, name)| {
                                let planned = column_defs.get(i);
                                PgColumnDef {
                                    name: planned.map(|p| p.name.clone()).unwrap_or(name),
                                    type_oid: type_oids
                                        .get(i)
                                        .copied()
                                        .unwrap_or_else(|| planned.map(|p| p.type_oid).unwrap_or(25)),
                                }
                            })
                            .collect()
                    };
                    let mut rows: Vec<Vec<Option<String>>> = tabular
                        .rows
                        .into_iter()
                        .map(|r| r.into_iter().map(json_val_to_pg_text).collect())
                        .collect();
                    if !order_by.is_empty() {
                        sort_pg_rows(&mut rows, &columns, &order_by);
                        if let Some(n) = limit {
                            rows.truncate(n);
                        }
                    }
                    let row_count = rows.len();

                    if let Some(d) = dispatcher {
                        d.dispatch_and_persist(
                            SystemEvent::new(EventType::PgWireQueryExecuted, EventStatus::Ok)
                                .actor(format!("pgwire:{}", principal.username))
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
                    let msg = err.error.to_string();
                    if let Some(d) = dispatcher {
                        d.dispatch_and_persist(
                            SystemEvent::new(EventType::PgWireQueryExecuted, EventStatus::Error)
                                .actor(format!("pgwire:{}", principal.username))
                                .target(format!("{catalog}.{cube}"))
                                .request_id(err.request_id)
                                .detail(&msg),
                        )
                        .await;
                    }
                    Err(match err.error {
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
struct WhereFilterSpec {
    lhs: String,
    values: Vec<String>,
}

#[derive(Debug)]
struct ParsedSelect {
    select_items: Vec<SelectItemSpec>,
    from_table: String,
    from_alias: Option<String>,
    where_clauses: Vec<Vec<WhereFilterSpec>>,
    order_by: Vec<OrderBySpec>,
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

    let from_tokens: Vec<&str> = from_clause.split_whitespace().collect();
    let from_table = from_tokens.first().copied().unwrap_or("").to_string();
    let from_alias = match from_tokens.as_slice() {
        [_, kw, alias] if kw.eq_ignore_ascii_case("AS") => Some(unquote_ident(alias)),
        [_, alias] => Some(unquote_ident(alias)),
        _ => None,
    };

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

    let mut where_clauses = Vec::new();
    if let Some(wp) = where_pos {
        let end_where = [group_pos, order_pos, limit_pos]
            .into_iter()
            .flatten()
            .filter(|&p| p > wp)
            .min()
            .unwrap_or(tail.len());
        let where_body = strip_outer_parens(tail[wp + "WHERE".len()..end_where].trim());
        for raw_conjunct in split_top_level_keyword(where_body, "AND") {
            let conjunct = strip_outer_parens(&raw_conjunct);
            if find_top_level_keyword(conjunct, "AND").is_some() {
                // Re-split one nested parenthesized AND group if outer parens enclosed a full AND chain.
                for nested in split_top_level_keyword(conjunct, "AND") {
                    where_clauses.push(parse_where_disjunct(&nested, from_alias.as_deref())?);
                }
            } else {
                where_clauses.push(parse_where_disjunct(conjunct, from_alias.as_deref())?);
            }
        }
    }

    let mut order_by = Vec::new();
    if let Some(op) = order_pos {
        let end_order = limit_pos
            .filter(|&p| p > op)
            .unwrap_or(tail.len());
        let order_body = tail[op + "ORDER BY".len()..end_order].trim();
        for raw_ord in split_top_level_commas(order_body) {
            let parts: Vec<&str> = raw_ord.split_whitespace().collect();
            if parts.is_empty() {
                continue;
            }
            let desc = parts
                .get(1)
                .is_some_and(|dir| dir.eq_ignore_ascii_case("DESC"));
            let col = strip_table_alias(parts[0], from_alias.as_deref());
            order_by.push(OrderBySpec {
                column: unquote_ident(col),
                desc,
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
        from_alias,
        where_clauses,
        order_by,
        limit,
        has_join,
        has_subquery,
        has_union,
    })
}

fn parse_where_disjunct(
    raw: &str,
    from_alias: Option<&str>,
) -> Result<Vec<WhereFilterSpec>, PgError> {
    let inner = strip_outer_parens(raw);
    let branches = split_top_level_keyword(inner, "OR");
    let mut specs = Vec::with_capacity(branches.len());
    for branch in branches {
        let atom = strip_outer_parens(&branch);
        if find_top_level_keyword(atom, "AND").is_some()
            || find_top_level_keyword(atom, "OR").is_some()
        {
            return Err(PgError::unsupported(format!(
                "unsupported compound boolean nesting in WHERE '{atom}'; only parenthesized top-level AND of same-column OR / IN / = filters is supported"
            )));
        }
        specs.push(parse_where_atom(atom, from_alias)?);
    }
    Ok(specs)
}

fn parse_where_atom(clause: &str, from_alias: Option<&str>) -> Result<WhereFilterSpec, PgError> {
    if find_top_level_keyword(clause, "BETWEEN").is_some()
        || find_top_level_keyword(clause, "LIKE").is_some()
        || find_top_level_keyword(clause, "ILIKE").is_some()
    {
        return Err(PgError::unsupported(format!(
            "unsupported range or pattern operator in WHERE '{clause}'; only equality (=), IN (...), and same-column OR filters are supported"
        )));
    }
    if has_top_level_comparison_op(clause, &["!=", "<>", ">=", "<=", "<", ">"]) {
        return Err(PgError::unsupported(format!(
            "unsupported comparison operator in WHERE '{clause}'; only equality (=), IN (...), and same-column OR filters are supported"
        )));
    }
    if let Some(in_idx) = find_top_level_keyword(clause, "IN") {
        let lhs_stripped = strip_table_alias(clause[..in_idx].trim(), from_alias);
        let lhs = unquote_ident(lhs_stripped);
        let rhs = clause[in_idx + 2..].trim();
        let Some(inner) = rhs.strip_prefix('(').and_then(|s| s.strip_suffix(')')) else {
            return Err(PgError::unsupported(format!(
                "unsupported IN predicate '{clause}'; expected col IN ('a', 'b')"
            )));
        };
        let values: Vec<String> = split_top_level_commas(inner)
            .into_iter()
            .map(|v| unquote_literal(&v))
            .filter(|v| !v.is_empty())
            .collect();
        if values.is_empty() {
            return Err(PgError::unsupported(format!(
                "IN predicate '{clause}' must contain at least one value"
            )));
        }
        Ok(WhereFilterSpec { lhs, values })
    } else if let Some((lhs_raw, rhs_raw)) = split_top_level_eq(clause) {
        let lhs_stripped = strip_table_alias(lhs_raw.trim(), from_alias);
        Ok(WhereFilterSpec {
            lhs: unquote_ident(lhs_stripped),
            values: vec![unquote_literal(rhs_raw.trim())],
        })
    } else {
        Err(PgError::unsupported(format!(
            "unsupported WHERE predicate '{clause}'; only equality (col = 'val'), IN (col IN ('a', 'b')), and same-column OR filters are supported"
        )))
    }
}

fn strip_outer_parens(mut s: &str) -> &str {
    loop {
        let t = s.trim();
        if !t.starts_with('(') || !t.ends_with(')') || t.len() < 2 {
            return t;
        }
        let bytes = t.as_bytes();
        let mut depth = 0i32;
        let mut in_single = false;
        let mut in_double = false;
        let mut encloses_all = true;
        for (i, &b) in bytes.iter().enumerate() {
            if b == b'\'' && !in_double {
                in_single = !in_single;
            } else if b == b'"' && !in_single {
                in_double = !in_double;
            } else if !in_single && !in_double {
                if b == b'(' {
                    depth += 1;
                } else if b == b')' {
                    depth -= 1;
                    if depth == 0 && i + 1 < bytes.len() {
                        encloses_all = false;
                        break;
                    }
                }
            }
        }
        if encloses_all && depth == 0 {
            s = &t[1..t.len() - 1];
        } else {
            return t;
        }
    }
}

fn split_top_level_keyword(raw: &str, keyword: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = raw.trim();
    while let Some(pos) = find_top_level_keyword(rest, keyword) {
        out.push(rest[..pos].trim().to_string());
        rest = rest[pos + keyword.len()..].trim();
    }
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
}

fn split_top_level_eq(raw: &str) -> Option<(&str, &str)> {
    let bytes = raw.as_bytes();
    let mut depth = 0i32;
    let mut in_single = false;
    let mut in_double = false;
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
            } else if b == b'=' && depth == 0 {
                let prev = i.checked_sub(1).and_then(|p| bytes.get(p).copied());
                let next = bytes.get(i + 1).copied();
                if matches!(prev, Some(b'!' | b'<' | b'>')) || matches!(next, Some(b'=')) {
                    continue;
                }
                return Some((&raw[..i], &raw[i + 1..]));
            }
        }
    }
    None
}

fn has_top_level_comparison_op(raw: &str, ops: &[&str]) -> bool {
    let bytes = raw.as_bytes();
    let mut depth = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    for i in 0..bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if b == b'"' && !in_single {
            in_double = !in_double;
        } else if !in_single && !in_double {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth = (depth - 1).max(0);
            } else if depth == 0 {
                let tail = &raw[i..];
                if ops.iter().any(|op| tail.starts_with(op)) {
                    return true;
                }
            }
        }
    }
    false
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

fn extract_info_schema_eq(norm_sql: &str, col_name: &str) -> Option<String> {
    let idx = norm_sql.find(col_name)?;
    let rest = norm_sql[idx + col_name.len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let rest = rest.strip_prefix('\'')?;
    let end = rest.find('\'')?;
    let val = rest[..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

fn strip_table_alias<'a>(expr: &'a str, table_alias: Option<&str>) -> &'a str {
    let trimmed = expr.trim();
    let Some(alias) = table_alias.filter(|a| !a.is_empty()) else {
        return trimmed;
    };
    if let Some((prefix, rest)) = trimmed.split_once('.') {
        if unquote_ident(prefix).eq_ignore_ascii_case(alias) {
            return rest.trim();
        }
    }
    trimmed
}

fn sort_pg_rows(
    rows: &mut [Vec<Option<String>>],
    columns: &[PgColumnDef],
    order_by: &[OrderBySpec],
) {
    let specs: Vec<(usize, bool)> = order_by
        .iter()
        .filter_map(|spec| {
            if let Ok(ord) = spec.column.parse::<usize>() {
                if ord >= 1 && ord <= columns.len() {
                    return Some((ord - 1, spec.desc));
                }
            }
            let target = norm_key(&spec.column);
            columns
                .iter()
                .position(|c| norm_key(&c.name) == target)
                .map(|idx| (idx, spec.desc))
        })
        .collect();

    if specs.is_empty() {
        return;
    }

    rows.sort_by(|a, b| {
        for &(idx, desc) in &specs {
            let av = a.get(idx).and_then(|v| v.as_deref());
            let bv = b.get(idx).and_then(|v| v.as_deref());
            let ord = match (av, bv) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Greater, // NULLS LAST
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some(sa), Some(sb)) => match (sa.parse::<f64>(), sb.parse::<f64>()) {
                    (Ok(na), Ok(nb)) => na.total_cmp(&nb),
                    _ => sa.cmp(sb),
                },
            };
            let directed = if desc { ord.reverse() } else { ord };
            if directed != std::cmp::Ordering::Equal {
                return directed;
            }
        }
        std::cmp::Ordering::Equal
    });
}

fn resolve_measure_expr(
    cube: &Cube,
    expr: &str,
    table_alias: Option<&str>,
) -> Result<Option<String>, PgError> {
    if let Some((agg, raw_arg)) = parse_agg_call(expr) {
        let arg = unquote_ident(strip_table_alias(&raw_arg, table_alias));
        if agg == Aggregation::Count && (arg == "*" || arg == "1") {
            if let Some(m) = cube
                .measures
                .iter()
                .find(|m| m.aggregation == Some(Aggregation::Count))
            {
                return Ok(Some(m.name.clone()));
            }
            return Err(PgError::unsupported(format!(
                "COUNT(*) requires a measure with aggregation 'count' on cube '{}'",
                cube.name
            )));
        }
        let arg_norm = norm_key(&arg);
        if let Some(m) = cube.measures.iter().find(|m| {
            m.aggregation == Some(agg)
                && (norm_key(&m.name) == arg_norm
                    || m.column.as_deref().is_some_and(|c| norm_key(c) == arg_norm))
        }) {
            return Ok(Some(m.name.clone()));
        }
        if let Some(m) = cube.measures.iter().find(|m| {
            norm_key(&m.name) == arg_norm
                || m.column.as_deref().is_some_and(|c| norm_key(c) == arg_norm)
        }) {
            return Err(PgError::unsupported(format!(
                "aggregate mismatch for '{}': measure '{}' is defined as {:?}, not {:?}",
                expr.trim(),
                m.name,
                m.aggregation,
                agg
            )));
        }
        return Ok(None);
    }

    let cleaned = unquote_ident(strip_table_alias(expr, table_alias));
    let raw_norm = norm_key(&cleaned);
    Ok(cube
        .measures
        .iter()
        .find(|m| norm_key(&m.name) == raw_norm)
        .map(|m| m.name.clone()))
}

fn resolve_dim_expr(
    cube: &Cube,
    expr: &str,
    table_alias: Option<&str>,
) -> Option<(String, Option<String>, String)> {
    let cleaned = unquote_ident(strip_table_alias(expr, table_alias));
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
// Asynchronous PostgreSQL v3 Wire TCP Server (TLS + SCRAM-SHA-256 + Extended Query)
// ---------------------------------------------------------------------------

const DEFAULT_MAX_CONNECTIONS: usize = 128;
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
const SCRAM_ITERATIONS: u32 = 4096;

/// Stored credential secret for PG-Wire authentication (`AUD-P0-2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PgSecret {
    Plain(String),
    Sha256Hex(String),
}

impl PgSecret {
    fn matches(&self, candidate: &str) -> bool {
        match self {
            PgSecret::Plain(expected) => {
                constant_time_eq(candidate.as_bytes(), expected.as_bytes())
            }
            PgSecret::Sha256Hex(expected_hex) => {
                let norm = expected_hex.trim().to_ascii_lowercase();
                if norm.len() != 64 {
                    return false;
                }
                let computed = sha256_hex(candidate.as_bytes());
                constant_time_eq(computed.as_bytes(), norm.as_bytes())
            }
        }
    }
}

/// Authenticated PG-Wire user paired with a server-authoritative [`UserPrincipal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgWireUser {
    pub principal: UserPrincipal,
    pub secret: PgSecret,
}

#[derive(Clone)]
pub struct PgWireServer {
    app: AppState,
    dispatcher: Option<Arc<EventDispatcher>>,
    users: Vec<PgWireUser>,
    default_principal: Option<UserPrincipal>,
    tls_config: Option<Arc<rustls::ServerConfig>>,
    require_tls: bool,
    max_connections: usize,
    idle_timeout: Duration,
}

impl PgWireServer {
    pub fn new(
        app: AppState,
        dispatcher: Option<Arc<EventDispatcher>>,
        credentials: Option<(String, String)>,
    ) -> Self {
        let users = match credentials {
            Some((u, p)) if !u.is_empty() && !p.is_empty() => vec![PgWireUser {
                principal: legacy_env_principal(&u),
                secret: PgSecret::Plain(p),
            }],
            _ => Vec::new(),
        };
        Self {
            app,
            dispatcher,
            users,
            default_principal: None,
            tls_config: None,
            require_tls: false,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
        }
    }

    pub fn with_users(mut self, users: Vec<PgWireUser>) -> Self {
        if !users.is_empty() {
            self.users = users;
        }
        self
    }

    pub fn with_default_principal(mut self, principal: UserPrincipal) -> Self {
        self.default_principal = Some(principal);
        self
    }

    pub fn with_tls(mut self, tls_config: Arc<rustls::ServerConfig>, require_tls: bool) -> Self {
        self.tls_config = Some(tls_config);
        self.require_tls = require_tls;
        self
    }

    pub fn with_max_connections(mut self, max_connections: usize) -> Self {
        self.max_connections = max_connections.max(1);
        self
    }

    pub fn with_idle_timeout(mut self, idle_timeout: Duration) -> Self {
        self.idle_timeout = idle_timeout;
        self
    }

    pub async fn serve(self, listener: TcpListener) -> std::io::Result<()> {
        let semaphore = Arc::new(Semaphore::new(self.max_connections.max(1)));
        loop {
            let permit = match semaphore.clone().acquire_owned().await {
                Ok(p) => p,
                Err(_) => return Ok(()),
            };
            let (stream, peer) = listener.accept().await?;
            let server = self.clone();
            tokio::spawn(async move {
                let _permit = permit;
                if let Err(err) = server.handle_connection(stream).await {
                    tracing::debug!(%peer, %err, "pgwire connection closed");
                }
            });
        }
    }

    pub async fn listen(self, addr: SocketAddr) -> std::io::Result<()> {
        let listener = TcpListener::bind(addr).await?;
        tracing::info!(
            bind = %addr,
            tls = self.tls_config.is_some(),
            require_tls = self.require_tls,
            max_connections = self.max_connections,
            "rolap PG-wire BI endpoint listening"
        );
        self.serve(listener).await
    }

    fn fallback_principal(&self, connected_user: &str) -> UserPrincipal {
        if let Some(p) = &self.default_principal {
            return p.clone();
        }
        legacy_env_principal(connected_user)
    }

    async fn handle_connection(&self, tcp: TcpStream) -> std::io::Result<()> {
        let stream = PgStream::Plain(tcp);
        let (mut stream, startup_params) = match tokio::time::timeout(
            self.idle_timeout,
            read_startup(stream, self.tls_config.as_ref(), self.require_tls),
        )
        .await
        {
            Ok(res) => match res? {
                (s, Some(p)) => (s, p),
                (_, None) => return Ok(()),
            },
            Err(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "pgwire startup timed out",
                ));
            }
        };

        let connected_user = startup_params
            .get("user")
            .cloned()
            .unwrap_or_else(|| "rolap".to_string());

        let session_principal = if !self.users.is_empty() {
            match self.authenticate(&mut stream, &connected_user).await? {
                Some(p) => p,
                None => return Ok(()),
            }
        } else {
            self.fallback_principal(&connected_user)
        };

        // Optional caller-requested role — validated inside `authorize_role`
        // against `session_principal.allowed_roles` / `is_admin` (`AUD-P0-1`).
        let requested_role = startup_params
            .get("role")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        send_startup_ready(&mut stream).await?;

        let mut statements: BTreeMap<String, PreparedStatement> = BTreeMap::new();
        let mut portals: BTreeMap<String, BoundPortal> = BTreeMap::new();

        while let Some((tag, payload)) = match tokio::time::timeout(
            self.idle_timeout,
            read_frontend_msg(&mut stream),
        )
        .await
        {
            Ok(res) => res?,
            Err(_) => {
                tracing::debug!("pgwire connection idle timeout");
                return Ok(());
            }
        } {
            match tag {
                b'Q' => {
                    let sql = read_cstr(&payload).unwrap_or_default();
                    match execute_pg_query_for_principal(
                        &self.app,
                        self.dispatcher.as_ref(),
                        &sql,
                        &session_principal,
                        requested_role.as_deref(),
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
                    match parse_extended_parse_msg(&payload) {
                        Ok(stmt) => {
                            statements.insert(stmt.name.clone(), stmt);
                            send_simple_code(&mut stream, b'1').await?; // ParseComplete
                        }
                        Err(err) => {
                            send_error(&mut stream, "ERROR", err.code, &err.message).await?;
                        }
                    }
                }
                b'B' => match parse_extended_bind_msg(&payload) {
                    Ok((portal_name, stmt_name, params)) => {
                        let Some(stmt) = statements.get(&stmt_name) else {
                            send_error(
                                &mut stream,
                                "ERROR",
                                "26000",
                                &format!("prepared statement '{stmt_name}' does not exist"),
                            )
                            .await?;
                            continue;
                        };
                        match substitute_pg_params(&stmt.sql, &params) {
                            Ok(bound_sql) => {
                                portals.insert(
                                    portal_name.clone(),
                                    BoundPortal {
                                        name: portal_name,
                                        bound_sql,
                                    },
                                );
                                send_simple_code(&mut stream, b'2').await?; // BindComplete
                            }
                            Err(err) => {
                                send_error(&mut stream, "ERROR", err.code, &err.message).await?;
                            }
                        }
                    }
                    Err(err) => {
                        send_error(&mut stream, "ERROR", err.code, &err.message).await?;
                    }
                },
                b'D' => {
                    let kind = payload.first().copied().unwrap_or(0);
                    let target = read_cstr(payload.get(1..).unwrap_or(&[])).unwrap_or_default();
                    let target_sql = match kind {
                        b'S' => statements.get(&target).map(|s| s.sql.clone()),
                        b'P' => portals.get(&target).map(|p| p.bound_sql.clone()),
                        _ => {
                            send_error(&mut stream, "ERROR", "08P01", "invalid Describe target")
                                .await?;
                            continue;
                        }
                    };
                    let Some(sql) = target_sql else {
                        send_error(
                            &mut stream,
                            "ERROR",
                            "26000",
                            &format!("unknown Describe target '{target}'"),
                        )
                        .await?;
                        continue;
                    };

                    if kind == b'S' {
                        let param_count = count_pg_placeholders(&sql);
                        send_parameter_description(&mut stream, param_count).await?;
                        // Describe on statement uses dummy safe literals if parameterized
                        // so `translate_cube_sql` inspects schema types without touching the DB.
                        let preview_sql = preview_sql_for_describe(&sql, param_count);
                        match describe_pg_sql(&self.app, &preview_sql) {
                            Ok(cols) if cols.is_empty() => {
                                send_simple_code(&mut stream, b'n').await?;
                            }
                            Ok(cols) => {
                                send_row_description(&mut stream, &cols).await?;
                            }
                            Err(err) => {
                                send_error(&mut stream, "ERROR", err.code, &err.message).await?;
                            }
                        }
                    } else {
                        match describe_pg_sql(&self.app, &sql) {
                            Ok(cols) if cols.is_empty() => {
                                send_simple_code(&mut stream, b'n').await?;
                            }
                            Ok(cols) => {
                                send_row_description(&mut stream, &cols).await?;
                            }
                            Err(err) => {
                                send_error(&mut stream, "ERROR", err.code, &err.message).await?;
                            }
                        }
                    }
                }
                b'E' => {
                    let (portal_name, max_rows) = parse_extended_execute_msg(&payload);
                    let Some(portal) = portals.get(&portal_name).cloned() else {
                        send_error(
                            &mut stream,
                            "ERROR",
                            "34000",
                            &format!("portal '{portal_name}' does not exist"),
                        )
                        .await?;
                        continue;
                    };
                    match execute_pg_query_for_principal(
                        &self.app,
                        self.dispatcher.as_ref(),
                        &portal.bound_sql,
                        &session_principal,
                        requested_role.as_deref(),
                    )
                    .await
                    {
                        Ok(r) => {
                            let rows_slice = if max_rows > 0 && r.rows.len() > max_rows as usize {
                                &r.rows[..max_rows as usize]
                            } else {
                                &r.rows[..]
                            };
                            if !r.columns.is_empty() {
                                for row in rows_slice {
                                    send_data_row(&mut stream, row).await?;
                                }
                            }
                            let tag = if max_rows > 0 && r.rows.len() > max_rows as usize {
                                format!("SELECT {}", rows_slice.len())
                            } else {
                                r.command_tag
                            };
                            send_command_complete(&mut stream, &tag).await?;
                        }
                        Err(err) => {
                            send_error(&mut stream, "ERROR", err.code, &err.message).await?;
                        }
                    }
                }
                b'C' => {
                    let kind = payload.first().copied().unwrap_or(0);
                    let target = read_cstr(payload.get(1..).unwrap_or(&[])).unwrap_or_default();
                    match kind {
                        b'S' => {
                            statements.remove(&target);
                            send_simple_code(&mut stream, b'3').await?; // CloseComplete
                        }
                        b'P' => {
                            portals.remove(&target);
                            send_simple_code(&mut stream, b'3').await?; // CloseComplete
                        }
                        _ => {
                            send_error(&mut stream, "ERROR", "08P01", "invalid Close target")
                                .await?;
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
                    send_error(
                        &mut stream,
                        "ERROR",
                        "0A000",
                        "unsupported PostgreSQL wire message",
                    )
                    .await?;
                    send_ready(&mut stream).await?;
                }
            }
        }

        Ok(())
    }

    async fn authenticate(
        &self,
        stream: &mut PgStream,
        connected_user: &str,
    ) -> std::io::Result<Option<UserPrincipal>> {
        let all_plain = self
            .users
            .iter()
            .all(|u| matches!(u.secret, PgSecret::Plain(_)));
        if all_plain {
            return self.authenticate_scram(stream, connected_user).await;
        }
        self.authenticate_cleartext(stream, connected_user).await
    }

    async fn authenticate_cleartext(
        &self,
        stream: &mut PgStream,
        connected_user: &str,
    ) -> std::io::Result<Option<UserPrincipal>> {
        send_auth_cleartext(stream).await?;
        let Some((tag, payload)) = tokio::time::timeout(
            self.idle_timeout,
            read_frontend_msg(stream),
        )
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "auth timeout"))??
        else {
            return Ok(None);
        };
        if tag != b'p' {
            send_error(
                stream,
                "FATAL",
                "28P01",
                "expected password authentication message",
            )
            .await?;
            return Ok(None);
        }
        let supplied = read_cstr(&payload).unwrap_or_default();
        let mut matched: Option<UserPrincipal> = None;
        for u in &self.users {
            let u_ok = constant_time_eq(connected_user.as_bytes(), u.principal.username.as_bytes());
            let p_ok = u.secret.matches(&supplied);
            if u_ok & p_ok {
                matched = Some(u.principal.clone());
            }
        }
        if let Some(principal) = matched {
            Ok(Some(principal))
        } else {
            send_error(stream, "FATAL", "28P01", "password authentication failed").await?;
            Ok(None)
        }
    }

    async fn authenticate_scram(
        &self,
        stream: &mut PgStream,
        connected_user: &str,
    ) -> std::io::Result<Option<UserPrincipal>> {
        send_auth_sasl(stream, "SCRAM-SHA-256").await?;
        let Some((tag, payload)) = tokio::time::timeout(
            self.idle_timeout,
            read_frontend_msg(stream),
        )
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "scram timeout"))??
        else {
            return Ok(None);
        };
        if tag != b'p' {
            send_error(stream, "FATAL", "28P01", "expected SASL initial response").await?;
            return Ok(None);
        }

        let Some((mech, client_first)) = parse_sasl_initial(&payload) else {
            send_error(stream, "FATAL", "28P01", "malformed SASL initial response").await?;
            return Ok(None);
        };
        if mech != "SCRAM-SHA-256" {
            send_error(stream, "FATAL", "28P01", "unsupported SASL mechanism").await?;
            return Ok(None);
        }
        let Some((gs2_header, client_first_bare, client_nonce)) =
            parse_scram_client_first(&client_first)
        else {
            send_error(stream, "FATAL", "28P01", "invalid SCRAM client-first-message").await?;
            return Ok(None);
        };

        let s_nonce = Uuid::new_v4().simple().to_string();
        let combined_nonce = format!("{client_nonce}{s_nonce}");
        let salt = *Uuid::new_v4().as_bytes();
        let salt_b64 = base64_encode(&salt);
        let server_first = format!("r={combined_nonce},s={salt_b64},i={SCRAM_ITERATIONS}");
        send_auth_sasl_continue(stream, &server_first).await?;

        let Some((tag2, payload2)) = tokio::time::timeout(
            self.idle_timeout,
            read_frontend_msg(stream),
        )
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "scram final timeout"))??
        else {
            return Ok(None);
        };
        if tag2 != b'p' {
            send_error(stream, "FATAL", "28P01", "expected SASL client final response").await?;
            return Ok(None);
        }
        let Ok(client_final) = std::str::from_utf8(&payload2) else {
            send_error(stream, "FATAL", "28P01", "invalid UTF-8 in SCRAM response").await?;
            return Ok(None);
        };
        let Some((final_without_proof, final_chan_b64, final_nonce, client_proof_b64)) =
            parse_scram_client_final(client_final)
        else {
            send_error(stream, "FATAL", "28P01", "malformed SCRAM client-final-message").await?;
            return Ok(None);
        };
        if !constant_time_eq(final_nonce.as_bytes(), combined_nonce.as_bytes()) {
            send_error(stream, "FATAL", "28P01", "SCRAM nonce mismatch").await?;
            return Ok(None);
        }
        let expected_chan_b64 = base64_encode(gs2_header.as_bytes());
        if !constant_time_eq(final_chan_b64.as_bytes(), expected_chan_b64.as_bytes()) {
            send_error(stream, "FATAL", "28P01", "SCRAM channel binding mismatch").await?;
            return Ok(None);
        }
        let Some(client_proof) = base64_decode(&client_proof_b64) else {
            send_error(stream, "FATAL", "28P01", "invalid SCRAM client proof").await?;
            return Ok(None);
        };
        if client_proof.len() != 32 {
            send_error(stream, "FATAL", "28P01", "invalid SCRAM proof length").await?;
            return Ok(None);
        }

        // Scan users in constant time without short-circuiting.
        let mut found: Option<(UserPrincipal, String)> = None;
        for u in &self.users {
            let u_ok = constant_time_eq(connected_user.as_bytes(), u.principal.username.as_bytes());
            if u_ok {
                if let PgSecret::Plain(p) = &u.secret {
                    found = Some((u.principal.clone(), p.clone()));
                }
            }
        }

        let auth_message = format!("{client_first_bare},{server_first},{final_without_proof}");
        let (principal, secret) = match found {
            Some((p, s)) => (Some(p), s),
            None => {
                // Run equal PBKDF2 work on unknown username before failing closed.
                let _ = pbkdf2_hmac_sha256(b"dummy-timing-guard", &salt, SCRAM_ITERATIONS);
                send_error(stream, "FATAL", "28P01", "password authentication failed").await?;
                return Ok(None);
            }
        };

        let salted_password = pbkdf2_hmac_sha256(secret.as_bytes(), &salt, SCRAM_ITERATIONS);
        let client_key = hmac_sha256(&salted_password, b"Client Key");
        let stored_key: [u8; 32] = Sha256::digest(client_key).into();
        let client_sig = hmac_sha256(&stored_key, auth_message.as_bytes());

        let mut recovered_client_key = [0u8; 32];
        for i in 0..32 {
            recovered_client_key[i] = client_proof[i] ^ client_sig[i];
        }
        let computed_stored_key: [u8; 32] = Sha256::digest(recovered_client_key).into();

        if !constant_time_eq(&computed_stored_key, &stored_key) {
            send_error(stream, "FATAL", "28P01", "password authentication failed").await?;
            return Ok(None);
        }

        let server_key = hmac_sha256(&salted_password, b"Server Key");
        let server_sig = hmac_sha256(&server_key, auth_message.as_bytes());
        let server_final = format!("v={}", base64_encode(&server_sig));
        send_auth_sasl_final(stream, &server_final).await?;
        Ok(principal)
    }
}

fn legacy_env_principal(username: &str) -> UserPrincipal {
    if let Ok(role) = std::env::var("ROLAP_XMLA_ROLE") {
        let trimmed = role.trim();
        if !trimmed.is_empty() {
            return UserPrincipal::with_role(username, trimmed);
        }
    }
    if std::env::var("ROLAP_ALLOW_UNRESTRICTED_ADMIN").is_ok_and(|v| v.trim() == "1") {
        UserPrincipal::admin(username)
    } else {
        UserPrincipal::restricted(username, Vec::new(), None)
    }
}

// ---------------------------------------------------------------------------
// Extended Query state & parameter binding (`AUD-P0-2`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct PreparedStatement {
    name: String,
    sql: String,
}

#[derive(Debug, Clone)]
struct BoundPortal {
    #[allow(dead_code)]
    name: String,
    bound_sql: String,
}

fn parse_extended_parse_msg(payload: &[u8]) -> Result<PreparedStatement, PgError> {
    let name_end = payload
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| PgError::syntax("malformed Parse message"))?;
    let name = String::from_utf8_lossy(&payload[..name_end]).to_string();
    let rest = payload.get(name_end + 1..).unwrap_or(&[]);
    let sql = read_cstr(rest).unwrap_or_default();
    Ok(PreparedStatement { name, sql })
}

fn read_be_i16(bytes: &[u8], offset: &mut usize) -> Result<i16, PgError> {
    let slice = bytes
        .get(*offset..*offset + 2)
        .ok_or_else(|| PgError::syntax("truncated wire int16"))?;
    *offset += 2;
    Ok(i16::from_be_bytes([slice[0], slice[1]]))
}

fn read_be_i32(bytes: &[u8], offset: &mut usize) -> Result<i32, PgError> {
    let slice = bytes
        .get(*offset..*offset + 4)
        .ok_or_else(|| PgError::syntax("truncated wire int32"))?;
    *offset += 4;
    Ok(i32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_wire_cstr(bytes: &[u8], offset: &mut usize) -> Result<String, PgError> {
    let tail = bytes
        .get(*offset..)
        .ok_or_else(|| PgError::syntax("truncated wire string"))?;
    let nul = tail
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| PgError::syntax("unterminated wire string"))?;
    let s = String::from_utf8_lossy(&tail[..nul]).to_string();
    *offset += nul + 1;
    Ok(s)
}

fn parse_extended_bind_msg(payload: &[u8]) -> Result<(String, String, Vec<Option<String>>), PgError> {
    let mut off = 0usize;
    let portal_name = read_wire_cstr(payload, &mut off)?;
    let stmt_name = read_wire_cstr(payload, &mut off)?;

    let num_fmt = read_be_i16(payload, &mut off)?.max(0) as usize;
    let mut fmt_codes = Vec::with_capacity(num_fmt);
    for _ in 0..num_fmt {
        fmt_codes.push(read_be_i16(payload, &mut off)?);
    }

    let num_params = read_be_i16(payload, &mut off)?.max(0) as usize;
    let mut params = Vec::with_capacity(num_params);
    for idx in 0..num_params {
        let len = read_be_i32(payload, &mut off)?;
        if len < 0 {
            params.push(None);
            continue;
        }
        let ulen = len as usize;
        let raw = payload
            .get(off..off + ulen)
            .ok_or_else(|| PgError::syntax("truncated bind parameter value"))?;
        off += ulen;
        let fmt = if fmt_codes.len() == 1 {
            fmt_codes[0]
        } else {
            fmt_codes.get(idx).copied().unwrap_or(0)
        };
        let text = if fmt == 1 {
            match raw.len() {
                4 => i32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]).to_string(),
                8 => i64::from_be_bytes([
                    raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
                ])
                .to_string(),
                1 => {
                    if raw[0] != 0 {
                        "true".to_string()
                    } else {
                        "false".to_string()
                    }
                }
                _ => String::from_utf8_lossy(raw).to_string(),
            }
        } else {
            std::str::from_utf8(raw)
                .map_err(|_| PgError::syntax("bind parameter is not valid UTF-8"))?
                .to_string()
        };
        params.push(Some(text));
    }

    Ok((portal_name, stmt_name, params))
}

fn parse_extended_execute_msg(payload: &[u8]) -> (String, i32) {
    let mut off = 0usize;
    let portal = read_wire_cstr(payload, &mut off).unwrap_or_default();
    let max_rows = read_be_i32(payload, &mut off).unwrap_or(0);
    (portal, max_rows)
}

fn count_pg_placeholders(sql: &str) -> usize {
    let bytes = sql.as_bytes();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut max_idx = 0usize;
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
        if !in_single && !in_double && b == b'$' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > start {
                if let Ok(idx) = sql[start..end].parse::<usize>() {
                    max_idx = max_idx.max(idx);
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    max_idx
}

fn preview_sql_for_describe(sql: &str, count: usize) -> String {
    if count == 0 {
        return sql.to_string();
    }
    let dummy: Vec<Option<String>> = (1..=count).map(|i| Some(i.to_string())).collect();
    substitute_pg_params(sql, &dummy).unwrap_or_else(|_| sql.to_string())
}

fn substitute_pg_params(sql: &str, params: &[Option<String>]) -> Result<String, PgError> {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
            out.push('\'');
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            out.push('"');
            i += 1;
            continue;
        }
        if !in_single && !in_double && b == b'$' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > start {
                let idx = sql[start..end]
                    .parse::<usize>()
                    .map_err(|_| PgError::syntax("invalid parameter placeholder"))?;
                if idx == 0 || idx > params.len() {
                    return Err(PgError::syntax(format!(
                        "bind parameter ${idx} has no value (bound={})",
                        params.len()
                    )));
                }
                match &params[idx - 1] {
                    None => out.push_str("NULL"),
                    Some(v) => {
                        if v.contains('\0') {
                            return Err(PgError::syntax("bind parameter contains NUL byte"));
                        }
                        let preceded_by_limit = out
                            .trim_end()
                            .to_ascii_uppercase()
                            .ends_with("LIMIT");
                        if preceded_by_limit && v.chars().all(|c| c.is_ascii_digit()) {
                            out.push_str(v);
                        } else {
                            out.push('\'');
                            out.push_str(&v.replace('\'', "''"));
                            out.push('\'');
                        }
                    }
                }
                i = end;
                continue;
            }
        }
        let ch = sql[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Stream abstraction (Plain TCP <-> rustls TLS on SSLRequest 'S')
// ---------------------------------------------------------------------------

struct PgTlsStream {
    tcp: TcpStream,
    conn: rustls::ServerConnection,
}

enum PgStream {
    Plain(TcpStream),
    Tls(Box<PgTlsStream>),
}

impl PgStream {
    fn is_tls(&self) -> bool {
        matches!(self, PgStream::Tls(_))
    }

    async fn upgrade_to_tls(self, cfg: Arc<rustls::ServerConfig>) -> std::io::Result<Self> {
        let PgStream::Plain(mut tcp) = self else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "connection is already encrypted with TLS",
            ));
        };
        let mut conn = rustls::ServerConnection::new(cfg)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

        while conn.is_handshaking() {
            drain_tls_writes(&mut tcp, &mut conn).await?;
            if !conn.is_handshaking() {
                break;
            }
            if conn.wants_read() {
                let mut tmp = [0u8; 8192];
                let r = tcp.read(&mut tmp).await?;
                if r == 0 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "TLS handshake EOF",
                    ));
                }
                let mut cursor = Cursor::new(&tmp[..r]);
                while (cursor.position() as usize) < r {
                    let n = conn.read_tls(&mut cursor)?;
                    if n == 0 {
                        break;
                    }
                    if let Err(err) = conn.process_new_packets() {
                        let _ = drain_tls_writes(&mut tcp, &mut conn).await;
                        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, err));
                    }
                }
            }
        }
        drain_tls_writes(&mut tcp, &mut conn).await?;
        tcp.flush().await?;
        Ok(PgStream::Tls(Box::new(PgTlsStream { tcp, conn })))
    }

    async fn read_exact(&mut self, buf: &mut [u8]) -> std::io::Result<()> {
        match self {
            PgStream::Plain(tcp) => tcp.read_exact(buf).await.map(|_| ()),
            PgStream::Tls(tls) => {
                let mut filled = 0usize;
                while filled < buf.len() {
                    match tls.conn.reader().read(&mut buf[filled..]) {
                        Ok(0) => {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::UnexpectedEof,
                                "TLS stream closed",
                            ));
                        }
                        Ok(n) => {
                            filled += n;
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            drain_tls_writes(&mut tls.tcp, &mut tls.conn).await?;
                            let mut tmp = [0u8; 8192];
                            let r = tls.tcp.read(&mut tmp).await?;
                            if r == 0 {
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::UnexpectedEof,
                                    "TLS peer disconnected",
                                ));
                            }
                            let mut cursor = Cursor::new(&tmp[..r]);
                            while (cursor.position() as usize) < r {
                                let n = tls.conn.read_tls(&mut cursor)?;
                                if n == 0 {
                                    break;
                                }
                                if let Err(err) = tls.conn.process_new_packets() {
                                    let _ = drain_tls_writes(&mut tls.tcp, &mut tls.conn).await;
                                    return Err(std::io::Error::new(
                                        std::io::ErrorKind::InvalidData,
                                        err,
                                    ));
                                }
                            }
                        }
                        Err(e) => return Err(e),
                    }
                }
                Ok(())
            }
        }
    }

    async fn write_all(&mut self, data: &[u8]) -> std::io::Result<()> {
        match self {
            PgStream::Plain(tcp) => tcp.write_all(data).await,
            PgStream::Tls(tls) => {
                tls.conn.writer().write_all(data)?;
                drain_tls_writes(&mut tls.tcp, &mut tls.conn).await
            }
        }
    }

    async fn flush(&mut self) -> std::io::Result<()> {
        match self {
            PgStream::Plain(tcp) => tcp.flush().await,
            PgStream::Tls(tls) => {
                drain_tls_writes(&mut tls.tcp, &mut tls.conn).await?;
                tls.tcp.flush().await
            }
        }
    }
}

async fn drain_tls_writes(
    tcp: &mut TcpStream,
    conn: &mut rustls::ServerConnection,
) -> std::io::Result<()> {
    let mut out = Vec::new();
    while conn.wants_write() {
        out.clear();
        conn.write_tls(&mut out)?;
        if !out.is_empty() {
            tcp.write_all(&out).await?;
        }
    }
    Ok(())
}

async fn read_startup(
    mut stream: PgStream,
    tls_config: Option<&Arc<rustls::ServerConfig>>,
    require_tls: bool,
) -> std::io::Result<(PgStream, Option<BTreeMap<String, String>>)> {
    loop {
        let mut len_buf = [0u8; 4];
        if let Err(e) = stream.read_exact(&mut len_buf).await {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                return Ok((stream, None));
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
            // SSLRequest
            if stream.is_tls() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "duplicate SSLRequest inside active TLS session",
                ));
            }
            if let Some(cfg) = tls_config {
                stream.write_all(b"S").await?;
                stream.flush().await?;
                stream = stream.upgrade_to_tls(cfg.clone()).await?;
                continue;
            }
            stream.write_all(b"N").await?;
            stream.flush().await?;
            if require_tls {
                return Ok((stream, None));
            }
            continue;
        }
        if proto == 80877102 {
            // CancelRequest -> ignore
            return Ok((stream, None));
        }
        if require_tls && !stream.is_tls() {
            send_error(
                &mut stream,
                "FATAL",
                "08006",
                "TLS connection is required on non-loopback PG-Wire bind",
            )
            .await?;
            stream.flush().await?;
            return Ok((stream, None));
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
        return Ok((stream, Some(params)));
    }
}

async fn read_frontend_msg(stream: &mut PgStream) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut tag = [0u8; 1];
    if let Err(e) = stream.read_exact(&mut tag).await {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            return Ok(None);
        }
        return Err(e);
    }
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf).await?;
    let len = i32::from_be_bytes(len_buf);
    if !(4..=16 * 1024 * 1024).contains(&len) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid pgwire message length",
        ));
    }
    let mut body = vec![0u8; (len as usize) - 4];
    stream.read_exact(&mut body).await?;
    Ok(Some((tag[0], body)))
}

fn read_cstr(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    Some(String::from_utf8_lossy(&bytes[..end]).to_string())
}

async fn send_packet(stream: &mut PgStream, tag: u8, body: &[u8]) -> std::io::Result<()> {
    let len = (body.len() + 4) as i32;
    let mut out = Vec::with_capacity(5 + body.len());
    out.push(tag);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(body);
    stream.write_all(&out).await
}

async fn send_simple_code(stream: &mut PgStream, tag: u8) -> std::io::Result<()> {
    send_packet(stream, tag, &[]).await
}

async fn send_auth_cleartext(stream: &mut PgStream) -> std::io::Result<()> {
    send_packet(stream, b'R', &3i32.to_be_bytes()).await
}

async fn send_auth_sasl(stream: &mut PgStream, mechanism: &str) -> std::io::Result<()> {
    let mut body = Vec::new();
    body.extend_from_slice(&10i32.to_be_bytes());
    body.extend_from_slice(mechanism.as_bytes());
    body.push(0);
    body.push(0); // terminates mechanism list
    send_packet(stream, b'R', &body).await
}

async fn send_auth_sasl_continue(stream: &mut PgStream, data: &str) -> std::io::Result<()> {
    let mut body = Vec::with_capacity(4 + data.len());
    body.extend_from_slice(&11i32.to_be_bytes());
    body.extend_from_slice(data.as_bytes());
    send_packet(stream, b'R', &body).await
}

async fn send_auth_sasl_final(stream: &mut PgStream, data: &str) -> std::io::Result<()> {
    let mut body = Vec::with_capacity(4 + data.len());
    body.extend_from_slice(&12i32.to_be_bytes());
    body.extend_from_slice(data.as_bytes());
    send_packet(stream, b'R', &body).await
}

async fn send_parameter_description(stream: &mut PgStream, count: usize) -> std::io::Result<()> {
    let mut body = Vec::with_capacity(2 + count * 4);
    body.extend_from_slice(&(count as i16).to_be_bytes());
    for _ in 0..count {
        body.extend_from_slice(&25i32.to_be_bytes()); // TEXT OID
    }
    send_packet(stream, b't', &body).await
}

async fn send_startup_ready(stream: &mut PgStream) -> std::io::Result<()> {
    // AuthenticationOk
    send_packet(stream, b'R', &0i32.to_be_bytes()).await?;
    for (k, v) in [
        ("server_version", "15.0"),
        ("server_encoding", "UTF8"),
        ("client_encoding", "UTF8"),
        ("DateStyle", "ISO, MDY"),
        ("TimeZone", "UTC"),
    ] {
        let mut body = Vec::new();
        body.extend_from_slice(k.as_bytes());
        body.push(0);
        body.extend_from_slice(v.as_bytes());
        body.push(0);
        send_packet(stream, b'S', &body).await?;
    }
    send_ready(stream).await
}

async fn send_ready(stream: &mut PgStream) -> std::io::Result<()> {
    send_packet(stream, b'Z', b"I").await?;
    stream.flush().await
}

async fn send_row_description(stream: &mut PgStream, cols: &[PgColumnDef]) -> std::io::Result<()> {
    let mut body = Vec::new();
    body.extend_from_slice(&(cols.len() as i16).to_be_bytes());
    for c in cols {
        body.extend_from_slice(c.name.as_bytes());
        body.push(0);
        body.extend_from_slice(&0i32.to_be_bytes()); // table OID
        body.extend_from_slice(&0i16.to_be_bytes()); // column attr num
        body.extend_from_slice(&c.type_oid.to_be_bytes());
        body.extend_from_slice(&(-1i16).to_be_bytes()); // type size
        body.extend_from_slice(&(-1i32).to_be_bytes()); // type modifier
        body.extend_from_slice(&0i16.to_be_bytes()); // format: text
    }
    send_packet(stream, b'T', &body).await
}

async fn send_data_row(stream: &mut PgStream, row: &[Option<String>]) -> std::io::Result<()> {
    let mut body = Vec::new();
    body.extend_from_slice(&(row.len() as i16).to_be_bytes());
    for cell in row {
        match cell {
            None => body.extend_from_slice(&(-1i32).to_be_bytes()),
            Some(v) => {
                let bytes = v.as_bytes();
                body.extend_from_slice(&(bytes.len() as i32).to_be_bytes());
                body.extend_from_slice(bytes);
            }
        }
    }
    send_packet(stream, b'D', &body).await
}

async fn send_command_complete(stream: &mut PgStream, tag: &str) -> std::io::Result<()> {
    let mut body = Vec::with_capacity(tag.len() + 1);
    body.extend_from_slice(tag.as_bytes());
    body.push(0);
    send_packet(stream, b'C', &body).await
}

async fn send_error(
    stream: &mut PgStream,
    severity: &str,
    code: &str,
    message: &str,
) -> std::io::Result<()> {
    let mut body = Vec::new();
    body.push(b'S');
    body.extend_from_slice(severity.as_bytes());
    body.push(0);
    body.push(b'V');
    body.extend_from_slice(severity.as_bytes());
    body.push(0);
    body.push(b'C');
    body.extend_from_slice(code.as_bytes());
    body.push(0);
    body.push(b'M');
    body.extend_from_slice(message.as_bytes());
    body.push(0);
    body.push(0);
    send_packet(stream, b'E', &body).await?;
    stream.flush().await
}

// ---------------------------------------------------------------------------
// SCRAM-SHA-256 / Constant-time crypto / Base64 helpers (`AUD-P0-2`)
// ---------------------------------------------------------------------------

fn parse_sasl_initial(payload: &[u8]) -> Option<(String, String)> {
    let nul = payload.iter().position(|&b| b == 0)?;
    let mech = std::str::from_utf8(&payload[..nul]).ok()?.to_string();
    let mut off = nul + 1;
    let len_bytes = payload.get(off..off + 4)?;
    off += 4;
    let data_len = i32::from_be_bytes([len_bytes[0], len_bytes[1], len_bytes[2], len_bytes[3]]);
    if data_len < 0 {
        return None;
    }
    let data = payload.get(off..off + (data_len as usize))?;
    let client_first = std::str::from_utf8(data).ok()?.to_string();
    Some((mech, client_first))
}

fn parse_scram_client_first(msg: &str) -> Option<(String, String, String)> {
    let first_comma = msg.find(',')?;
    let second_comma = msg[first_comma + 1..].find(',')? + first_comma + 1;
    let gs2_header = msg[..=second_comma].to_string();
    let bare = msg[second_comma + 1..].to_string();
    let mut client_nonce = None;
    for part in bare.split(',') {
        if let Some(val) = part.strip_prefix("r=") {
            if !val.is_empty() {
                client_nonce = Some(val.to_string());
            }
        }
    }
    Some((gs2_header, bare, client_nonce?))
}

fn parse_scram_client_final(msg: &str) -> Option<(String, String, String, String)> {
    let trimmed = msg.trim_end_matches('\0');
    let p_idx = trimmed.rfind(",p=")?;
    let without_proof = trimmed[..p_idx].to_string();
    let proof_b64 = trimmed[p_idx + 3..].to_string();
    if proof_b64.is_empty() {
        return None;
    }
    let mut chan_b64 = None;
    let mut nonce = None;
    for part in without_proof.split(',') {
        if let Some(c) = part.strip_prefix("c=") {
            chan_b64 = Some(c.to_string());
        } else if let Some(r) = part.strip_prefix("r=") {
            nonce = Some(r.to_string());
        }
    }
    Some((without_proof, chan_b64?, nonce?, proof_b64))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max_len = a.len().max(b.len());
    let mut diff: u8 = if a.len() == b.len() { 0 } else { 1 };
    for i in 0..max_len {
        let ba = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= ba ^ bb;
    }
    diff == 0
}

fn sha256_hex(input: &[u8]) -> String {
    let digest = Sha256::digest(input);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK_LEN: usize = 64;
    let mut k_block = [0u8; BLOCK_LEN];
    if key.len() > BLOCK_LEN {
        let h = Sha256::digest(key);
        k_block[..32].copy_from_slice(&h);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }

    let mut o_key_pad = [0x5cu8; BLOCK_LEN];
    let mut i_key_pad = [0x36u8; BLOCK_LEN];
    for i in 0..BLOCK_LEN {
        o_key_pad[i] ^= k_block[i];
        i_key_pad[i] ^= k_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(i_key_pad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(o_key_pad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut msg = Vec::with_capacity(salt.len() + 4);
    msg.extend_from_slice(salt);
    msg.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &msg);
    let mut out = u;
    for _ in 1..iterations.max(1) {
        u = hmac_sha256(password, &u);
        for j in 0..32 {
            out[j] ^= u[j];
        }
    }
    out
}

const B64_TABLE: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };
        out.push(B64_TABLE[(b0 >> 2) as usize] as char);
        out.push(B64_TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if i + 1 < input.len() {
            out.push(B64_TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if i + 2 < input.len() {
            out.push(B64_TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        i += 3;
    }
    out
}

fn b64_val(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.trim().as_bytes();
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for chunk in bytes.chunks_exact(4) {
        let pad1 = chunk[2] == b'=';
        let pad2 = chunk[3] == b'=';
        let a = b64_val(chunk[0])?;
        let b = b64_val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if !pad1 {
            let c = b64_val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if !pad2 {
                let d = b64_val(chunk[3])?;
                out.push((c << 6) | d);
            }
        } else if !pad2 {
            return None;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::array::{Float64Array, StringArray};
    use arrow::datatypes::{DataType, Field, Schema};
    use arrow::record_batch::RecordBatch;
    use async_trait::async_trait;
    use rolap_connector::{Capabilities, DatabaseConnector};
    use rolap_governor::Limits;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct StubConnector {
        batches: Vec<RecordBatch>,
        execute_calls: Arc<AtomicUsize>,
    }

    impl StubConnector {
        fn new(batches: Vec<RecordBatch>) -> Self {
            Self {
                batches,
                execute_calls: Arc::new(AtomicUsize::new(0)),
            }
        }
    }

    #[async_trait]
    impl DatabaseConnector for StubConnector {
        fn name(&self) -> &'static str {
            "clickhouse"
        }

        fn capabilities(&self) -> Capabilities {
            Capabilities {
                dialect_id: "clickhouse",
                ..Capabilities::default()
            }
        }

        async fn execute(
            &self,
            _sql: &str,
        ) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            self.execute_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.batches.clone())
        }

        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    const RLS_SCHEMA: &str = r#"
cube:
  name: Sales
  datasource: clickhouse_prod
  fact_table: fact_sales
  grain: one row per order line
  measures:
    - name: Store Sales
      column: store_sales
      aggregation: sum
    - name: Store Count
      column: store_id
      aggregation: count_distinct
  dimensions:
    - name: Region
      hierarchies:
        - name: Region
          levels:
            - name: Country
              column: country
    - name: Time
      is_calendar: true
      hierarchies:
        - name: Time
          levels:
            - name: Year
              column: yr
  roles:
    - name: USOnly
      row_security:
        dimension: Region
        predicate: "country = 'USA'"
    - name: FinanceAdmin
"#;

    fn test_app(connector: Arc<dyn DatabaseConnector>) -> AppState {
        let model = SemanticModel::load_str(RLS_SCHEMA, "sales.yaml").expect("valid schema");
        AppState::new(Arc::new(model), connector)
            .with_catalog_name("SalesModel")
            .with_limits(Limits::default())
    }

    fn sample_batch() -> RecordBatch {
        let schema = Arc::new(Schema::new(vec![
            Field::new("country", DataType::Utf8, true),
            Field::new("store_sales", DataType::Float64, true),
        ]));
        RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec!["USA"])),
                Arc::new(Float64Array::from(vec![1234.5])),
            ],
        )
        .unwrap()
    }

    #[test]
    fn rejects_unsupported_join_and_dml_queries() {
        let app = test_app(Arc::new(StubConnector::new(vec![])));
        let err = translate_cube_sql(
            &app,
            "SELECT * FROM Sales a JOIN Customers b ON a.id = b.id",
        )
        .expect_err("joins must fail closed");
        assert_eq!(err.code, "0A000");

        let err2 = translate_cube_sql(&app, "DELETE FROM Sales")
            .expect_err("DML must fail closed");
        assert_eq!(err2.code, "0A000");
    }

    #[test]
    fn translates_simple_cube_sql_with_aliases_into_mdx() {
        let app = test_app(Arc::new(StubConnector::new(vec![])));
        let plan = translate_cube_sql(
            &app,
            "SELECT Region.Country AS country_name, SUM(store_sales) AS total_sales FROM Sales WHERE Region.Country = 'USA' LIMIT 25",
        )
        .expect("cube SQL translates");
        match plan {
            TranslatedPlan::CubeQuery {
                catalog,
                cube,
                mdx,
                limit,
                output_aliases,
                column_defs,
                ..
            } => {
                assert_eq!(catalog, "SalesModel");
                assert_eq!(cube, "Sales");
                assert_eq!(limit, Some(25));
                assert_eq!(output_aliases, vec!["country_name", "total_sales"]);
                assert_eq!(
                    column_defs
                        .iter()
                        .map(|c| c.name.as_str())
                        .collect::<Vec<_>>(),
                    vec!["country_name", "total_sales"]
                );
                assert!(mdx.contains("[Measures].[Store Sales]"), "{mdx}");
                assert!(mdx.contains("[Region].[Country].Members"), "{mdx}");
                assert!(mdx.contains("WHERE [Region].[Country].[USA]"), "{mdx}");
            }
            other => panic!("unexpected plan: {other:?}"),
        }
    }

    #[test]
    fn translates_parenthesized_same_column_or_and_rejects_cross_column_or_and_range() {
        let app = test_app(Arc::new(StubConnector::new(vec![])));
        let plan = translate_cube_sql(
            &app,
            "SELECT s.country, SUM(s.store_sales) FROM Sales s WHERE (s.country = 'USA' OR Region.Country = 'Canada')",
        )
        .expect("same-column OR with alias must translate");
        match plan {
            TranslatedPlan::CubeQuery { mdx, .. } => {
                assert!(
                    mdx.contains("WHERE {[Region].[Country].[USA], [Region].[Country].[Canada]}"),
                    "expected multi-member set slicer, got {mdx}"
                );
            }
            other => panic!("unexpected plan: {other:?}"),
        }

        // Cross-column OR across distinct dimension levels fails closed with 0A000.
        let cross_err = translate_cube_sql(
            &app,
            "SELECT country, SUM(store_sales) FROM Sales WHERE country = 'USA' OR yr = '1997'",
        )
        .expect_err("cross-column OR must fail closed");
        assert_eq!(cross_err.code, "0A000", "{cross_err:?}");

        // Explicit range/inequality operators fail closed with readable 0A000 error.
        for bad_sql in [
            "SELECT country, SUM(store_sales) FROM Sales WHERE country >= 'A'",
            "SELECT country, SUM(store_sales) FROM Sales WHERE country BETWEEN 'A' AND 'Z'",
            "SELECT country, SUM(store_sales) FROM Sales WHERE country <> 'Canada'",
        ] {
            let err = translate_cube_sql(&app, bad_sql)
                .expect_err(&format!("expected failure for {bad_sql}"));
            assert_eq!(err.code, "0A000", "{err:?}");
        }
    }

    #[tokio::test]
    async fn pgwire_principal_prevents_role_escalation_and_fails_closed() {
        let conn = Arc::new(StubConnector::new(vec![sample_batch()]));
        let app = test_app(conn.clone());

        let alice = UserPrincipal::restricted("alice", vec!["USOnly".to_string()], None);
        // Omitting role on an RLS cube fails closed instead of running Unrestricted.
        let err_omit = execute_pg_query_for_principal(
            &app,
            None,
            "SELECT Region.Country, SUM(store_sales) FROM Sales",
            &alice,
            None,
        )
        .await
        .expect_err("missing role must fail closed on RLS cube");
        assert_eq!(err_omit.code, "42501");

        // Escalating to ungranted FinanceAdmin fails closed.
        let err_escalate = execute_pg_query_for_principal(
            &app,
            None,
            "SELECT Region.Country, SUM(store_sales) FROM Sales",
            &alice,
            Some("FinanceAdmin"),
        )
        .await
        .expect_err("ungranted role must fail closed");
        assert_eq!(err_escalate.code, "42501");
        assert_eq!(conn.execute_calls.load(Ordering::SeqCst), 0);

        // Granted role USOnly succeeds.
        let ok = execute_pg_query_for_principal(
            &app,
            None,
            "SELECT Region.Country, SUM(store_sales) FROM Sales",
            &alice,
            Some("USOnly"),
        )
        .await
        .expect("granted role succeeds");
        assert_eq!(ok.rows.len(), 1);
        assert_eq!(conn.execute_calls.load(Ordering::SeqCst), 1);
    }

    async fn read_wire_packet(stream: &mut TcpStream) -> (u8, Vec<u8>) {
        let mut hdr = [0u8; 5];
        stream.read_exact(&mut hdr).await.unwrap();
        let len = i32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
        let mut body = vec![0u8; len - 4];
        stream.read_exact(&mut body).await.unwrap();
        (hdr[0], body)
    }

    async fn write_wire_msg(stream: &mut TcpStream, tag: u8, body: &[u8]) {
        let len = (body.len() + 4) as i32;
        let mut out = Vec::with_capacity(5 + body.len());
        out.push(tag);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(body);
        stream.write_all(&out).await.unwrap();
    }

    async fn send_startup_packet(stream: &mut TcpStream, user: &str, role: Option<&str>) {
        let mut body = Vec::new();
        body.extend_from_slice(&196608i32.to_be_bytes()); // v3.0
        body.extend_from_slice(b"user\0");
        body.extend_from_slice(user.as_bytes());
        body.push(0);
        if let Some(r) = role {
            body.extend_from_slice(b"role\0");
            body.extend_from_slice(r.as_bytes());
            body.push(0);
        }
        body.push(0);
        let total = (body.len() + 4) as i32;
        stream.write_all(&total.to_be_bytes()).await.unwrap();
        stream.write_all(&body).await.unwrap();
        stream.flush().await.unwrap();
    }

    async fn client_scram_handshake(
        stream: &mut TcpStream,
        user: &str,
        password: &str,
    ) -> Result<(), (String, String)> {
        let (tag, body) = read_wire_packet(stream).await;
        assert_eq!(tag, b'R');
        assert_eq!(i32::from_be_bytes([body[0], body[1], body[2], body[3]]), 10);

        let gs2 = "n,,";
        let c_nonce = "testclientnonce01";
        let c_first_bare = format!("n={user},r={c_nonce}");
        let c_first = format!("{gs2}{c_first_bare}");

        let mut init_body = Vec::new();
        init_body.extend_from_slice(b"SCRAM-SHA-256\0");
        init_body.extend_from_slice(&(c_first.len() as i32).to_be_bytes());
        init_body.extend_from_slice(c_first.as_bytes());
        write_wire_msg(stream, b'p', &init_body).await;
        stream.flush().await.unwrap();

        let (tag2, body2) = read_wire_packet(stream).await;
        assert_eq!(tag2, b'R');
        assert_eq!(
            i32::from_be_bytes([body2[0], body2[1], body2[2], body2[3]]),
            11
        );
        let s_first = std::str::from_utf8(&body2[4..]).unwrap().to_string();
        let mut srv_nonce = "";
        let mut salt_b64 = "";
        let mut iters = 0u32;
        for part in s_first.split(',') {
            if let Some(r) = part.strip_prefix("r=") {
                srv_nonce = r;
            } else if let Some(s) = part.strip_prefix("s=") {
                salt_b64 = s;
            } else if let Some(i) = part.strip_prefix("i=") {
                iters = i.parse().unwrap();
            }
        }
        let salt = base64_decode(salt_b64).unwrap();
        let salted = pbkdf2_hmac_sha256(password.as_bytes(), &salt, iters);
        let client_key = hmac_sha256(&salted, b"Client Key");
        let stored_key: [u8; 32] = Sha256::digest(client_key).into();
        let c_final_wo_proof = format!("c={},r={srv_nonce}", base64_encode(gs2.as_bytes()));
        let auth_msg = format!("{c_first_bare},{s_first},{c_final_wo_proof}");
        let client_sig = hmac_sha256(&stored_key, auth_msg.as_bytes());
        let mut proof = [0u8; 32];
        for i in 0..32 {
            proof[i] = client_key[i] ^ client_sig[i];
        }
        let c_final = format!("{c_final_wo_proof},p={}", base64_encode(&proof));
        write_wire_msg(stream, b'p', c_final.as_bytes()).await;
        stream.flush().await.unwrap();

        let (tag3, body3) = read_wire_packet(stream).await;
        if tag3 == b'E' {
            let text = String::from_utf8_lossy(&body3).to_string();
            return Err(("28P01".to_string(), text));
        }
        assert_eq!(tag3, b'R');
        assert_eq!(
            i32::from_be_bytes([body3[0], body3[1], body3[2], body3[3]]),
            12
        );
        let server_key = hmac_sha256(&salted, b"Server Key");
        let server_sig = hmac_sha256(&server_key, auth_msg.as_bytes());
        let expected_final = format!("v={}", base64_encode(&server_sig));
        assert_eq!(std::str::from_utf8(&body3[4..]).unwrap(), expected_final);

        // Drain AuthenticationOk + ParameterStatus + ReadyForQuery
        loop {
            let (t, _) = read_wire_packet(stream).await;
            if t == b'Z' {
                break;
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn pgwire_scram_sha256_auth_and_rejects_bad_password() {
        let app = test_app(Arc::new(StubConnector::new(vec![])));
        let server = PgWireServer::new(app, None, None).with_users(vec![PgWireUser {
            principal: UserPrincipal::restricted("alice", vec!["USOnly".to_string()], None),
            secret: PgSecret::Plain("s3cr3t!".to_string()),
        }]);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = server.serve(listener).await;
        });

        // 1. Valid password completes SCRAM-SHA-256 and serves SELECT 1.
        let mut client = TcpStream::connect(addr).await.unwrap();
        send_startup_packet(&mut client, "alice", Some("USOnly")).await;
        client_scram_handshake(&mut client, "alice", "s3cr3t!")
            .await
            .expect("valid SCRAM password must succeed");

        write_wire_msg(&mut client, b'Q', b"SELECT 1\0").await;
        client.flush().await.unwrap();
        let (row_desc, _) = read_wire_packet(&mut client).await;
        assert_eq!(row_desc, b'T');
        let (data_row, _) = read_wire_packet(&mut client).await;
        assert_eq!(data_row, b'D');
        let (cmd_done, _) = read_wire_packet(&mut client).await;
        assert_eq!(cmd_done, b'C');
        let (ready, _) = read_wire_packet(&mut client).await;
        assert_eq!(ready, b'Z');

        // 2. Wrong password returns FATAL 28P01.
        let mut bad = TcpStream::connect(addr).await.unwrap();
        send_startup_packet(&mut bad, "alice", Some("USOnly")).await;
        let err = client_scram_handshake(&mut bad, "alice", "wrong-pass")
            .await
            .expect_err("wrong password must fail");
        assert_eq!(err.0, "28P01");
        assert!(err.1.contains("28P01"), "{}", err.1);
    }

    #[tokio::test]
    async fn pgwire_extended_query_describe_executes_zero_sql_and_binds_params() {
        let conn = Arc::new(StubConnector::new(vec![sample_batch()]));
        let app = test_app(conn.clone());
        let server = PgWireServer::new(app, None, None).with_users(vec![PgWireUser {
            principal: UserPrincipal::restricted("alice", vec!["USOnly".to_string()], None),
            secret: PgSecret::Plain("pw".to_string()),
        }]);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = server.serve(listener).await;
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        send_startup_packet(&mut client, "alice", Some("USOnly")).await;
        client_scram_handshake(&mut client, "alice", "pw")
            .await
            .unwrap();

        // Parse named statement `s1` with parameter `$1`.
        let mut parse = Vec::new();
        parse.extend_from_slice(b"s1\0");
        parse.extend_from_slice(
            b"SELECT Region.Country AS region_out, SUM(store_sales) AS total_out FROM Sales WHERE Region.Country = $1\0",
        );
        parse.extend_from_slice(&0i16.to_be_bytes());
        write_wire_msg(&mut client, b'P', &parse).await;

        // Describe statement `s1` BEFORE Execute -> must execute ZERO SQL against DB!
        let mut desc_stmt = vec![b'S'];
        desc_stmt.extend_from_slice(b"s1\0");
        write_wire_msg(&mut client, b'D', &desc_stmt).await;

        // Bind named portal `p1` with injected quote value in $1 (neutralized into MDX literal).
        let mut bind = Vec::new();
        bind.extend_from_slice(b"p1\0s1\0");
        bind.extend_from_slice(&0i16.to_be_bytes()); // text formats
        bind.extend_from_slice(&1i16.to_be_bytes()); // 1 param
        let param_val = b"USA";
        bind.extend_from_slice(&(param_val.len() as i32).to_be_bytes());
        bind.extend_from_slice(param_val);
        bind.extend_from_slice(&0i16.to_be_bytes()); // result formats
        write_wire_msg(&mut client, b'B', &bind).await;

        // Parse a second statement `s2` with SQL-injection-looking param test; verify `p1` is not clobbered!
        let mut parse2 = Vec::new();
        parse2.extend_from_slice(b"s2\0SELECT 1\0");
        parse2.extend_from_slice(&0i16.to_be_bytes());
        write_wire_msg(&mut client, b'P', &parse2).await;

        // Describe portal `p1`.
        let mut desc_portal = vec![b'P'];
        desc_portal.extend_from_slice(b"p1\0");
        write_wire_msg(&mut client, b'D', &desc_portal).await;

        write_wire_msg(&mut client, b'S', &[]).await; // Sync
        client.flush().await.unwrap();

        let (t1, _) = read_wire_packet(&mut client).await;
        assert_eq!(t1, b'1'); // ParseComplete s1
        let (t_param, p_desc) = read_wire_packet(&mut client).await;
        assert_eq!(t_param, b't'); // ParameterDescription
        assert_eq!(i16::from_be_bytes([p_desc[0], p_desc[1]]), 1);
        let (t_row1, row_desc_1) = read_wire_packet(&mut client).await;
        assert_eq!(t_row1, b'T');
        assert!(String::from_utf8_lossy(&row_desc_1).contains("region_out"));
        assert!(String::from_utf8_lossy(&row_desc_1).contains("total_out"));
        let (t_bind, _) = read_wire_packet(&mut client).await;
        assert_eq!(t_bind, b'2'); // BindComplete
        let (t2, _) = read_wire_packet(&mut client).await;
        assert_eq!(t2, b'1'); // ParseComplete s2
        let (t_row2, _) = read_wire_packet(&mut client).await;
        assert_eq!(t_row2, b'T'); // Describe portal p1
        let (t_sync, _) = read_wire_packet(&mut client).await;
        assert_eq!(t_sync, b'Z');

        // Critical invariant (`AUD-P0-2`): zero backend queries during Parse/Describe/Bind!
        assert_eq!(conn.execute_calls.load(Ordering::SeqCst), 0);

        // Execute portal `p1` -> triggers exactly 1 backend execution.
        let mut exec = Vec::new();
        exec.extend_from_slice(b"p1\0");
        exec.extend_from_slice(&0i32.to_be_bytes());
        write_wire_msg(&mut client, b'E', &exec).await;
        write_wire_msg(&mut client, b'S', &[]).await;
        client.flush().await.unwrap();

        let (d_row, _) = read_wire_packet(&mut client).await;
        assert_eq!(d_row, b'D');
        let (c_done, _) = read_wire_packet(&mut client).await;
        assert_eq!(c_done, b'C');
        let (z_done, _) = read_wire_packet(&mut client).await;
        assert_eq!(z_done, b'Z');
        assert_eq!(conn.execute_calls.load(Ordering::SeqCst), 1);

        // Adversarial SQL injection attempt in bind parameter fails closed during Execute.
        let mut bind_bad = Vec::new();
        bind_bad.extend_from_slice(b"p_bad\0s1\0");
        bind_bad.extend_from_slice(&0i16.to_be_bytes());
        bind_bad.extend_from_slice(&1i16.to_be_bytes());
        let inj = b"USA]; DROP TABLE sales; --";
        bind_bad.extend_from_slice(&(inj.len() as i32).to_be_bytes());
        bind_bad.extend_from_slice(inj);
        bind_bad.extend_from_slice(&0i16.to_be_bytes());
        write_wire_msg(&mut client, b'B', &bind_bad).await;
        let mut exec_bad = Vec::new();
        exec_bad.extend_from_slice(b"p_bad\0");
        exec_bad.extend_from_slice(&0i32.to_be_bytes());
        write_wire_msg(&mut client, b'E', &exec_bad).await;
        write_wire_msg(&mut client, b'S', &[]).await;
        client.flush().await.unwrap();

        let (t_b2, _) = read_wire_packet(&mut client).await;
        assert_eq!(t_b2, b'2');
        let (t_err, err_body) = read_wire_packet(&mut client).await;
        assert_eq!(t_err, b'E');
        assert!(String::from_utf8_lossy(&err_body).contains("42601"));
        let (t_z2, _) = read_wire_packet(&mut client).await;
        assert_eq!(t_z2, b'Z');
        // No additional DB execution after invalid identifier!
        assert_eq!(conn.execute_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn pgwire_require_tls_rejects_plaintext_startup() {
        let app = test_app(Arc::new(StubConnector::new(vec![])));
        let mut server = PgWireServer::new(app, None, None);
        server.require_tls = true;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = server.serve(listener).await;
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        send_startup_packet(&mut client, "alice", Some("USOnly")).await;
        let (tag, body) = read_wire_packet(&mut client).await;
        assert_eq!(tag, b'E');
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("08006"), "{text}");
    }

    #[tokio::test]
    async fn pgwire_semaphore_bounds_connections() {
        let app = test_app(Arc::new(StubConnector::new(vec![])));
        let server = PgWireServer::new(app, None, None)
            .with_max_connections(1)
            .with_users(vec![PgWireUser {
                principal: UserPrincipal::restricted("alice", vec!["USOnly".to_string()], None),
                secret: PgSecret::Plain("pw".to_string()),
            }]);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = server.serve(listener).await;
        });

        let mut c1 = TcpStream::connect(addr).await.unwrap();
        send_startup_packet(&mut c1, "alice", Some("USOnly")).await;
        client_scram_handshake(&mut c1, "alice", "pw")
            .await
            .unwrap();

        // While c1 holds the single permit, c2 connects to TCP backlog but does
        // not receive the SCRAM challenge until c1 closes.
        let mut c2 = TcpStream::connect(addr).await.unwrap();
        send_startup_packet(&mut c2, "alice", Some("USOnly")).await;
        let blocked = tokio::time::timeout(
            Duration::from_millis(80),
            read_wire_packet(&mut c2),
        )
        .await;
        assert!(blocked.is_err(), "second connection must wait for semaphore");

        // Closing c1 releases the permit and c2 completes auth cleanly.
        write_wire_msg(&mut c1, b'X', &[]).await;
        let _ = c1.flush().await;
        drop(c1);
        client_scram_handshake(&mut c2, "alice", "pw")
            .await
            .unwrap();
    }
}
