//! XMLA Execute handler (Phase 3 Step 3.4).
//!
//! MDX statement → full pipeline (parse/resolve/lower/compile/execute/
//! cellset/encode). See `PLAN.md` Step 3.4 and `SPEC.md` §1.4.
//!
//! The pipeline is the single `run_mdx` function shared with the CLI and
//! tests (SPEC §1.4 item 16). It is backend-agnostic: the connector is
//! injected, so the same code path serves ClickHouse in production and
//! DuckDB in CI (ADR-0002).

use arrow::record_batch::RecordBatch;
use rolap_connector::Capabilities;
use rolap_semantic::rbac::UserPrincipal;
use rolap_semantic::SemanticModel;

use crate::cellset::{self, Cellset};
use crate::mddataset;

/// Merge caller-supplied `$session.*` attributes with server-authoritative
/// [`UserPrincipal::session_map()`], ensuring `$user.*` claims from the
/// authenticated principal cannot be overwritten by client parameters.
pub fn merge_principal_session(
    principal: &UserPrincipal,
    extra: &std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    let mut merged = extra.clone();
    // Strip any untrusted `$user.*` injected by client parameters before applying principal claims.
    merged.retain(|k, _| !k.starts_with("$user."));
    merged.extend(principal.session_map());
    merged
}

/// Execute failures, mapped to SOAP faults by the route.
#[derive(Debug, thiserror::Error)]
pub enum ExecuteError {
    #[error("MDX parse failed: {0}")]
    Parse(String),
    #[error("resolution failed: {0}")]
    Resolve(String),
    #[error("lowering failed: {0}")]
    Lower(String),
    #[error("SQL compilation failed: {0}")]
    Compile(String),
    #[error("execution failed: {0}")]
    Execute(String),
    /// Refused by the query governor (cardinality cap or time limit). A
    /// policy decision, not a backend failure, so the route answers it as a
    /// readable SOAP fault rather than a transport 500.
    #[error("query refused: {0}")]
    Governance(String),
    #[error("materialization failed: {0}")]
    Materialize(String),
}

/// A running query: its cellset plus the backend batches (for tests and
/// `rolap query` output).
pub struct QueryResult {
    pub cellset: Cellset,
    pub batches: Vec<RecordBatch>,
    /// The ClickHouse/DuckDB statement this MDX compiled to.
    ///
    /// Retained rather than dropped so it can be surfaced: the SQL is the only
    /// way to answer "why did this return that", and it used to exist solely as a
    /// local binding between `compile` and `execute`. `None` only if a future
    /// backend supplies no text.
    pub sql: Option<String>,
}

/// Run one MDX statement end-to-end against `connector`.
///
/// `role` supplies row-security context (Phase 3 auth always passes one;
/// `None` = unrestricted, test-only). `session` binds `$user.*` /
/// `$session.*` attributes — unbound attributes fail closed in lowering.
///
/// Governor limits come from [`rolap_governor::Limits::default`] here; the
/// server passes its configured limits through [`run_mdx_with_limits`].
pub async fn run_mdx(
    model: &SemanticModel,
    connector: &dyn rolap_connector::DatabaseConnector,
    mdx: &str,
    role: Option<&str>,
    session: &std::collections::BTreeMap<String, String>,
) -> Result<QueryResult, ExecuteError> {
    let query_id = uuid::Uuid::new_v4().to_string();
    run_mdx_with_limits(
        model,
        connector,
        mdx,
        role,
        session,
        &rolap_governor::Limits::default(),
        &query_id,
    )
    .await
}

/// The full pipeline with governance applied.
///
/// `query_id` is minted by the caller (the XMLA route uses its request id, so
/// the log row, the response header and the backend's `KILL QUERY` all name
/// the same query). The cardinality cap is checked on the lowered plan,
/// before any SQL reaches the warehouse; the time limit wraps execution and
/// cancels by that id on expiry.
pub async fn run_mdx_with_limits(
    model: &SemanticModel,
    connector: &dyn rolap_connector::DatabaseConnector,
    mdx: &str,
    role: Option<&str>,
    session: &std::collections::BTreeMap<String, String>,
    limits: &rolap_governor::Limits,
    query_id: &str,
) -> Result<QueryResult, ExecuteError> {
    let ast =
        rolap_mdx::parse_mdx(mdx.trim()).map_err(|e| ExecuteError::Parse(format!("{e:?}")))?;
    let ir = rolap_ir::Resolver::new(model)
        .resolve(&ast, role)
        .map_err(|e| ExecuteError::Resolve(e.to_string()))?;
    let plan =
        rolap_ir::lower(&ir, model, session).map_err(|e| ExecuteError::Lower(e.to_string()))?;
    // Before compile: a plan past the cap must never produce SQL, let alone
    // reach the warehouse.
    rolap_governor::check_cardinality(&plan.root, limits)
        .map_err(|e| ExecuteError::Governance(e.to_string()))?;
    let caps: Capabilities = connector.capabilities();
    let sql = rolap_sql::compile(&plan.root, connector.name(), &caps)
        .map_err(|e| ExecuteError::Compile(e.to_string()))?;
    let exec_sql = if caps.supports_query_comment_tags {
        if let Ok(req_uuid) = uuid::Uuid::parse_str(query_id.trim()) {
            std::borrow::Cow::Owned(rolap_audit::tag_sql_with_request_id(&sql, req_uuid))
        } else {
            std::borrow::Cow::Borrowed(sql.as_str())
        }
    } else {
        std::borrow::Cow::Borrowed(sql.as_str())
    };
    let batches = rolap_governor::execute_governed(connector, exec_sql.as_ref(), query_id, limits)
        .await
        .map_err(|e| match e {
            rolap_governor::Error::CrossjoinCardinality { .. } => {
                ExecuteError::Governance(e.to_string())
            }
            rolap_governor::Error::Timeout(limit) => ExecuteError::Governance(format!(
                "query exceeded the {} second limit",
                limit.as_secs_f64()
            )),
            rolap_governor::Error::Execution(m) => ExecuteError::Execute(m),
        })?;
    let cellset = cellset::materialize(&plan, &batches)
        .map_err(|e| ExecuteError::Materialize(e.to_string()))?;
    Ok(QueryResult {
        cellset,
        batches,
        sql: Some(sql),
    })
}

/// Identity-bound pipeline: authorizes `requested_role` against `principal`
/// and fails closed on unauthorized escalation or omitted roles on
/// RLS-protected cubes (`AUD-P0-1`, `ADR-0001`).
pub async fn run_mdx_for_principal(
    model: &SemanticModel,
    connector: &dyn rolap_connector::DatabaseConnector,
    mdx: &str,
    principal: &UserPrincipal,
    requested_role: Option<&str>,
    session: &std::collections::BTreeMap<String, String>,
    limits: &rolap_governor::Limits,
    query_id: &str,
) -> Result<QueryResult, ExecuteError> {
    let ast =
        rolap_mdx::parse_mdx(mdx.trim()).map_err(|e| ExecuteError::Parse(format!("{e:?}")))?;
    let (ir, _effective_role) = rolap_ir::Resolver::new(model)
        .resolve_for_principal(&ast, principal, requested_role)
        .map_err(|e| ExecuteError::Resolve(e.to_string()))?;
    let merged_session = merge_principal_session(principal, session);
    let plan = rolap_ir::lower(&ir, model, &merged_session)
        .map_err(|e| ExecuteError::Lower(e.to_string()))?;
    rolap_governor::check_cardinality(&plan.root, limits)
        .map_err(|e| ExecuteError::Governance(e.to_string()))?;
    let caps: Capabilities = connector.capabilities();
    let sql = rolap_sql::compile(&plan.root, connector.name(), &caps)
        .map_err(|e| ExecuteError::Compile(e.to_string()))?;
    let exec_sql = if caps.supports_query_comment_tags {
        if let Ok(req_uuid) = uuid::Uuid::parse_str(query_id.trim()) {
            std::borrow::Cow::Owned(rolap_audit::tag_sql_with_request_id(&sql, req_uuid))
        } else {
            std::borrow::Cow::Borrowed(sql.as_str())
        }
    } else {
        std::borrow::Cow::Borrowed(sql.as_str())
    };
    let batches = rolap_governor::execute_governed(connector, exec_sql.as_ref(), query_id, limits)
        .await
        .map_err(|e| match e {
            rolap_governor::Error::CrossjoinCardinality { .. } => {
                ExecuteError::Governance(e.to_string())
            }
            rolap_governor::Error::Timeout(limit) => ExecuteError::Governance(format!(
                "query exceeded the {} second limit",
                limit.as_secs_f64()
            )),
            rolap_governor::Error::Execution(m) => ExecuteError::Execute(m),
        })?;
    let cellset = cellset::materialize(&plan, &batches)
        .map_err(|e| ExecuteError::Materialize(e.to_string()))?;
    Ok(QueryResult {
        cellset,
        batches,
        sql: Some(sql),
    })
}

/// Encode a query result as MDDataSet XML (inner `<root>` content).
pub fn encode_result(result: &QueryResult) -> String {
    mddataset::encode(&result.cellset)
}

/// Deterministic FNV-1a schema fingerprint across all cubes in `model`.
pub fn model_fingerprint(model: &SemanticModel) -> String {
    let serialized = serde_json::to_string(model.cubes()).unwrap_or_default();
    format!("{:016x}", rolap_cache::hash_mdx(&serialized))
}

/// Stable cache role partition key separating named roles, admins, and
/// unrestricted non-admin executions (`ADR-0001`).
pub fn role_cache_scope(principal: &UserPrincipal, effective_role: Option<&str>) -> String {
    match effective_role {
        Some(r) => format!("role:{r}"),
        None if principal.is_admin => "admin".to_string(),
        None => "unrestricted".to_string(),
    }
}

/// Collision-resistant FNV-1a cache hash incorporating output namespace, schema
/// fingerprint, catalog, normalized MDX, role partition, row limit, and all
/// sorted `$user.*`/`$session.*` attributes so RLS scopes never cross-contaminate.
pub fn scoped_query_hash(
    namespace: &str,
    schema_fingerprint: &str,
    catalog: &str,
    mdx: &str,
    role_scope: &str,
    limit: Option<usize>,
    session_map: &std::collections::BTreeMap<String, String>,
) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;
    let mut hash = FNV_OFFSET;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(FNV_PRIME);
        }
        hash ^= 0x1f;
        hash = hash.wrapping_mul(FNV_PRIME);
    };
    feed(namespace.as_bytes());
    feed(schema_fingerprint.as_bytes());
    feed(catalog.trim().as_bytes());
    feed(mdx.trim().as_bytes());
    feed(role_scope.as_bytes());
    if let Some(l) = limit {
        feed(l.to_string().as_bytes());
    } else {
        feed(b"nolimit");
    }
    for (k, v) in session_map {
        feed(k.as_bytes());
        feed(v.as_bytes());
    }
    hash
}

/// Record L0 schema metadata version in `cache` if missing or changed.
pub fn touch_l0_schema(
    cache: &rolap_cache::CacheManager,
    catalog_name: &str,
    schema_fingerprint: &str,
) {
    let key = rolap_cache::SchemaCacheKey {
        catalog: catalog_name.to_string(),
    };
    let stale = cache
        .get_schema(&key)
        .as_ref()
        .is_none_or(|meta| meta.fingerprint != schema_fingerprint);
    if stale {
        cache.put_schema(
            key,
            rolap_cache::CachedSchemaMetadata {
                fingerprint: schema_fingerprint.to_string(),
                payload: Vec::new(),
            },
        );
    }
}

/// Authorized, RLS-scoped query context produced BEFORE cache lookup.
pub struct ScopedMdxAuth {
    pub cube_name: String,
    pub role_scope: String,
    pub schema_fingerprint: String,
    pub merged_session: std::collections::BTreeMap<String, String>,
    pub mdx_hash: u64,
}

/// Parse, resolve, and authorize an MDX query for `principal` before any cache
/// read, guaranteeing fail-closed RBAC and `ADR-0001` isolation.
pub fn authorize_and_scope(
    model: &SemanticModel,
    catalog_name: &str,
    mdx: &str,
    principal: &UserPrincipal,
    requested_role: Option<&str>,
    session: &std::collections::BTreeMap<String, String>,
    namespace: &str,
    limit: Option<usize>,
    cache: Option<&rolap_cache::CacheManager>,
) -> Result<(rolap_ir::OlapIr, ScopedMdxAuth), ExecuteError> {
    let ast =
        rolap_mdx::parse_mdx(mdx.trim()).map_err(|e| ExecuteError::Parse(format!("{e:?}")))?;
    let (ir, effective_role) = rolap_ir::Resolver::new(model)
        .resolve_for_principal(&ast, principal, requested_role)
        .map_err(|e| ExecuteError::Resolve(e.to_string()))?;
    let cube_name = match &ast.select.from {
        rolap_mdx::ast::FromClause::Cube { name, .. } => name.clone(),
        rolap_mdx::ast::FromClause::Subquery(_) => "subquery".to_string(),
    };
    let merged_session = merge_principal_session(principal, session);
    let role_scope = role_cache_scope(principal, effective_role.as_deref());
    let schema_fingerprint = model_fingerprint(model);
    if let Some(c) = cache {
        touch_l0_schema(c, catalog_name, &schema_fingerprint);
    }
    let mdx_hash = scoped_query_hash(
        namespace,
        &schema_fingerprint,
        catalog_name,
        mdx,
        &role_scope,
        limit,
        &merged_session,
    );
    Ok((
        ir,
        ScopedMdxAuth {
            cube_name,
            role_scope,
            schema_fingerprint,
            merged_session,
            mdx_hash,
        },
    ))
}

/// Outcome returned by [`run_mdx_for_principal_with_cache`].
pub struct CachedXmlaOutcome {
    pub cube_name: String,
    pub root_xml: String,
    pub sql: Option<String>,
    pub row_count: usize,
    pub from_cache: bool,
}

/// Execute an XMLA `SELECT` query with server-bound RBAC/RLS and L0/L2/L3 caching.
pub async fn run_mdx_for_principal_with_cache(
    model: &SemanticModel,
    catalog_name: &str,
    connector: &dyn rolap_connector::DatabaseConnector,
    mdx: &str,
    principal: &UserPrincipal,
    requested_role: Option<&str>,
    session: &std::collections::BTreeMap<String, String>,
    limits: &rolap_governor::Limits,
    query_id: &str,
    cache: Option<&rolap_cache::CacheManager>,
) -> Result<CachedXmlaOutcome, ExecuteError> {
    let (ir, scope) = authorize_and_scope(
        model,
        catalog_name,
        mdx,
        principal,
        requested_role,
        session,
        "xmla_mddataset",
        None,
        cache,
    )?;
    let backend = connector.name().to_string();
    let rkey = rolap_cache::ResultCacheKey {
        catalog: catalog_name.to_string(),
        cube: scope.cube_name.clone(),
        mdx_hash: scope.mdx_hash,
        role: scope.role_scope.clone(),
        backend: backend.clone(),
    };
    if let Some(cached) = cache.and_then(|c| c.get_result(&rkey)) {
        return Ok(CachedXmlaOutcome {
            cube_name: scope.cube_name,
            root_xml: cached.cellset_xml,
            sql: cached.sql,
            row_count: cached.row_count,
            from_cache: true,
        });
    }

    let plan = rolap_ir::lower(&ir, model, &scope.merged_session)
        .map_err(|e| ExecuteError::Lower(e.to_string()))?;
    rolap_governor::check_cardinality(&plan.root, limits)
        .map_err(|e| ExecuteError::Governance(e.to_string()))?;

    let pkey = rolap_cache::PlanCacheKey {
        catalog: catalog_name.to_string(),
        cube: scope.cube_name.clone(),
        mdx_hash: scope.mdx_hash,
        role: scope.role_scope.clone(),
        backend: backend.clone(),
    };
    let caps: Capabilities = connector.capabilities();
    let sql = if let Some(cached_plan) = cache.and_then(|c| c.get_plan(&pkey)) {
        cached_plan.sql
    } else {
        let compiled = rolap_sql::compile(&plan.root, connector.name(), &caps)
            .map_err(|e| ExecuteError::Compile(e.to_string()))?;
        if let Some(c) = cache {
            c.put_plan(
                pkey,
                rolap_cache::CachedCompiledPlan {
                    sql: compiled.clone(),
                    plan_summary: scope.cube_name.clone(),
                },
            );
        }
        compiled
    };

    let exec_sql = if caps.supports_query_comment_tags {
        if let Ok(req_uuid) = uuid::Uuid::parse_str(query_id.trim()) {
            std::borrow::Cow::Owned(rolap_audit::tag_sql_with_request_id(&sql, req_uuid))
        } else {
            std::borrow::Cow::Borrowed(sql.as_str())
        }
    } else {
        std::borrow::Cow::Borrowed(sql.as_str())
    };
    let batches = rolap_governor::execute_governed(connector, exec_sql.as_ref(), query_id, limits)
        .await
        .map_err(|e| match e {
            rolap_governor::Error::CrossjoinCardinality { .. } => {
                ExecuteError::Governance(e.to_string())
            }
            rolap_governor::Error::Timeout(limit) => ExecuteError::Governance(format!(
                "query exceeded the {} second limit",
                limit.as_secs_f64()
            )),
            rolap_governor::Error::Execution(m) => ExecuteError::Execute(m),
        })?;
    let cellset = cellset::materialize(&plan, &batches)
        .map_err(|e| ExecuteError::Materialize(e.to_string()))?;
    let row_count = cellset.cells.len();
    let root_xml = mddataset::encode(&cellset);
    if let Some(c) = cache {
        c.put_result(
            rkey,
            rolap_cache::CachedQueryResult::from_xml(
                root_xml.clone(),
                Some(sql.clone()),
                row_count,
            ),
        );
    }
    Ok(CachedXmlaOutcome {
        cube_name: scope.cube_name,
        root_xml,
        sql: Some(sql),
        row_count,
        from_cache: false,
    })
}

/// Unaggregated row-level output returned by `DRILLTHROUGH [MAXROWS N]`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TabularResult {
    pub cube: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub row_count: usize,
    pub truncated: bool,
    pub sql: Option<String>,
}

/// Materialize Arrow `RecordBatch`es into JSON tabular columns and rows.
pub fn batches_to_tabular(
    cube: String,
    batches: &[RecordBatch],
    max_rows: Option<usize>,
    sql: Option<String>,
) -> TabularResult {
    let columns: Vec<String> = batches
        .first()
        .map(|b| b.schema().fields().iter().map(|f| f.name().clone()).collect())
        .unwrap_or_default();
    let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut truncated = false;
    'outer: for batch in batches {
        for r in 0..batch.num_rows() {
            if let Some(limit) = max_rows {
                if rows.len() >= limit {
                    truncated = true;
                    break 'outer;
                }
            }
            let mut row = Vec::with_capacity(batch.num_columns());
            for col_idx in 0..batch.num_columns() {
                row.push(cellset::array_cell_to_json(batch.column(col_idx).as_ref(), r));
            }
            rows.push(row);
        }
    }
    let row_count = rows.len();
    TabularResult {
        cube,
        columns,
        rows,
        row_count,
        truncated,
        sql,
    }
}

/// Run a `DRILLTHROUGH [MAXROWS N] SELECT ...` statement end-to-end with
/// `ADR-0001` row-level security and `rolap-governor` row limits enforced.
pub async fn run_drillthrough_with_limits(
    model: &SemanticModel,
    connector: &dyn rolap_connector::DatabaseConnector,
    mdx: &str,
    role: Option<&str>,
    session: &std::collections::BTreeMap<String, String>,
    limits: &rolap_governor::Limits,
    query_id: &str,
) -> Result<TabularResult, ExecuteError> {
    let trimmed = mdx.trim();
    let stmt = match rolap_mdx::parse_mdx_statement(trimmed)
        .map_err(|e| ExecuteError::Parse(format!("{e:?}")))?
    {
        rolap_mdx::MdxStatement::Drillthrough(dt) => rolap_mdx::MdxStatement::Drillthrough(dt),
        rolap_mdx::MdxStatement::Select(select) => {
            rolap_mdx::MdxStatement::Drillthrough(rolap_mdx::DrillthroughStatement {
                max_rows: Some(1_000),
                select,
            })
        }
    };
    let effective_limit = match &stmt {
        rolap_mdx::MdxStatement::Drillthrough(dt) => {
            Some(dt.max_rows.unwrap_or(1_000).clamp(1, 10_000) as usize)
        }
        _ => Some(1_000),
    };
    let ir = rolap_ir::Resolver::new(model)
        .resolve_statement(&stmt, role)
        .map_err(|e| ExecuteError::Resolve(e.to_string()))?;
    let plan =
        rolap_ir::lower(&ir, model, session).map_err(|e| ExecuteError::Lower(e.to_string()))?;
    rolap_governor::check_cardinality(&plan.root, limits)
        .map_err(|e| ExecuteError::Governance(e.to_string()))?;
    let caps: Capabilities = connector.capabilities();
    let sql = rolap_sql::compile(&plan.root, connector.name(), &caps)
        .map_err(|e| ExecuteError::Compile(e.to_string()))?;
    let exec_sql = if caps.supports_query_comment_tags {
        if let Ok(req_uuid) = uuid::Uuid::parse_str(query_id.trim()) {
            std::borrow::Cow::Owned(rolap_audit::tag_sql_with_request_id(&sql, req_uuid))
        } else {
            std::borrow::Cow::Borrowed(sql.as_str())
        }
    } else {
        std::borrow::Cow::Borrowed(sql.as_str())
    };
    let batches = rolap_governor::execute_governed(connector, exec_sql.as_ref(), query_id, limits)
        .await
        .map_err(|e| match e {
            rolap_governor::Error::CrossjoinCardinality { .. } => {
                ExecuteError::Governance(e.to_string())
            }
            rolap_governor::Error::Timeout(limit) => ExecuteError::Governance(format!(
                "query exceeded the {} second limit",
                limit.as_secs_f64()
            )),
            rolap_governor::Error::Execution(m) => ExecuteError::Execute(m),
        })?;
    Ok(batches_to_tabular(
        plan.cube_name,
        &batches,
        effective_limit,
        Some(sql),
    ))
}

/// Identity-bound `DRILLTHROUGH [MAXROWS N]` pipeline with `ADR-0001` RLS
/// enforced for the authenticated `principal`.
pub async fn run_drillthrough_for_principal(
    model: &SemanticModel,
    connector: &dyn rolap_connector::DatabaseConnector,
    mdx: &str,
    principal: &UserPrincipal,
    requested_role: Option<&str>,
    session: &std::collections::BTreeMap<String, String>,
    limits: &rolap_governor::Limits,
    query_id: &str,
) -> Result<TabularResult, ExecuteError> {
    let trimmed = mdx.trim();
    let stmt = match rolap_mdx::parse_mdx_statement(trimmed)
        .map_err(|e| ExecuteError::Parse(format!("{e:?}")))?
    {
        rolap_mdx::MdxStatement::Drillthrough(dt) => rolap_mdx::MdxStatement::Drillthrough(dt),
        rolap_mdx::MdxStatement::Select(select) => {
            rolap_mdx::MdxStatement::Drillthrough(rolap_mdx::DrillthroughStatement {
                max_rows: Some(1_000),
                select,
            })
        }
    };
    let effective_limit = match &stmt {
        rolap_mdx::MdxStatement::Drillthrough(dt) => {
            Some(dt.max_rows.unwrap_or(1_000).clamp(1, 10_000) as usize)
        }
        _ => Some(1_000),
    };
    let (ir, _effective_role) = rolap_ir::Resolver::new(model)
        .resolve_statement_for_principal(&stmt, principal, requested_role)
        .map_err(|e| ExecuteError::Resolve(e.to_string()))?;
    let merged_session = merge_principal_session(principal, session);
    let plan = rolap_ir::lower(&ir, model, &merged_session)
        .map_err(|e| ExecuteError::Lower(e.to_string()))?;
    rolap_governor::check_cardinality(&plan.root, limits)
        .map_err(|e| ExecuteError::Governance(e.to_string()))?;
    let caps: Capabilities = connector.capabilities();
    let sql = rolap_sql::compile(&plan.root, connector.name(), &caps)
        .map_err(|e| ExecuteError::Compile(e.to_string()))?;
    let exec_sql = if caps.supports_query_comment_tags {
        if let Ok(req_uuid) = uuid::Uuid::parse_str(query_id.trim()) {
            std::borrow::Cow::Owned(rolap_audit::tag_sql_with_request_id(&sql, req_uuid))
        } else {
            std::borrow::Cow::Borrowed(sql.as_str())
        }
    } else {
        std::borrow::Cow::Borrowed(sql.as_str())
    };
    let batches = rolap_governor::execute_governed(connector, exec_sql.as_ref(), query_id, limits)
        .await
        .map_err(|e| match e {
            rolap_governor::Error::CrossjoinCardinality { .. } => {
                ExecuteError::Governance(e.to_string())
            }
            rolap_governor::Error::Timeout(limit) => ExecuteError::Governance(format!(
                "query exceeded the {} second limit",
                limit.as_secs_f64()
            )),
            rolap_governor::Error::Execution(m) => ExecuteError::Execute(m),
        })?;
    Ok(batches_to_tabular(
        plan.cube_name,
        &batches,
        effective_limit,
        Some(sql),
    ))
}

/// Identity-bound Tabular DAX pipeline (`P3.2`, `ADR-0001`): parses DAX,
/// enforces RBAC/RLS at outermost `OlapIr::Filter`, compiles and executes via
/// governed backend connector, and returns projected tabular rows.
pub async fn run_dax_for_principal(
    model: &SemanticModel,
    connector: &dyn rolap_connector::DatabaseConnector,
    dax: &str,
    principal: &UserPrincipal,
    requested_role: Option<&str>,
    cube_hint: Option<&str>,
    session: &std::collections::BTreeMap<String, String>,
    limits: &rolap_governor::Limits,
    query_id: &str,
) -> Result<TabularResult, ExecuteError> {
    let ast = rolap_dax::parse_dax(dax.trim()).map_err(|e| ExecuteError::Parse(e.to_string()))?;
    let lowered = rolap_dax::lower_dax(&ast, model, principal, requested_role, cube_hint)
        .map_err(|e| match e {
            rolap_dax::LowerDaxError::Unsupported(m) => ExecuteError::Lower(m),
            other => ExecuteError::Resolve(other.to_string()),
        })?;
    let merged_session = merge_principal_session(principal, session);
    let plan = rolap_ir::lower(&lowered.ir, model, &merged_session)
        .map_err(|e| ExecuteError::Lower(e.to_string()))?;
    rolap_governor::check_cardinality(&plan.root, limits)
        .map_err(|e| ExecuteError::Governance(e.to_string()))?;
    let caps: Capabilities = connector.capabilities();
    let sql = rolap_sql::compile(&plan.root, connector.name(), &caps)
        .map_err(|e| ExecuteError::Compile(e.to_string()))?;
    let exec_sql = if caps.supports_query_comment_tags {
        if let Ok(req_uuid) = uuid::Uuid::parse_str(query_id.trim()) {
            std::borrow::Cow::Owned(rolap_audit::tag_sql_with_request_id(&sql, req_uuid))
        } else {
            std::borrow::Cow::Borrowed(sql.as_str())
        }
    } else {
        std::borrow::Cow::Borrowed(sql.as_str())
    };
    let batches = rolap_governor::execute_governed(connector, exec_sql.as_ref(), query_id, limits)
        .await
        .map_err(|e| match e {
            rolap_governor::Error::CrossjoinCardinality { .. } => {
                ExecuteError::Governance(e.to_string())
            }
            rolap_governor::Error::Timeout(limit) => ExecuteError::Governance(format!(
                "query exceeded the {} second limit",
                limit.as_secs_f64()
            )),
            rolap_governor::Error::Execution(m) => ExecuteError::Execute(m),
        })?;
    Ok(project_dax_batches(
        lowered.cube_name,
        &lowered.output_columns,
        &lowered.post_order_by,
        lowered.post_limit,
        &batches,
        Some(sql),
    ))
}

fn project_dax_batches(
    cube: String,
    output_columns: &[rolap_dax::DaxOutputColumn],
    post_order_by: &[(String, bool)],
    post_limit: Option<usize>,
    batches: &[RecordBatch],
    sql: Option<String>,
) -> TabularResult {
    if output_columns.is_empty() {
        return batches_to_tabular(cube, batches, post_limit, sql);
    }

    let columns: Vec<String> = output_columns
        .iter()
        .map(|c| c.tabular_name.clone())
        .collect();
    let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
    for batch in batches {
        let schema = batch.schema();
        let col_indices: Vec<Option<usize>> = output_columns
            .iter()
            .map(|c| {
                schema
                    .fields()
                    .iter()
                    .position(|f| f.name() == &c.result_key || f.name() == &c.tabular_name)
            })
            .collect();
        for r in 0..batch.num_rows() {
            let mut row = Vec::with_capacity(output_columns.len());
            for idx_opt in &col_indices {
                let val = match idx_opt {
                    Some(idx) => cellset::array_cell_to_json(batch.column(*idx).as_ref(), r),
                    None => serde_json::Value::Null,
                };
                row.push(val);
            }
            rows.push(row);
        }
    }

    if !post_order_by.is_empty() && !rows.is_empty() {
        let sort_specs: Vec<(usize, bool)> = post_order_by
            .iter()
            .filter_map(|(key, asc)| {
                output_columns
                    .iter()
                    .position(|c| &c.result_key == key || &c.tabular_name == key)
                    .map(|idx| (idx, *asc))
            })
            .collect();
        if !sort_specs.is_empty() {
            rows.sort_by(|a, b| {
                for &(idx, asc) in &sort_specs {
                    let ord = cmp_json_values(&a[idx], &b[idx]);
                    if ord != std::cmp::Ordering::Equal {
                        return if asc { ord } else { ord.reverse() };
                    }
                }
                std::cmp::Ordering::Equal
            });
        }
    }

    let mut truncated = false;
    if let Some(limit) = post_limit {
        if rows.len() > limit {
            rows.truncate(limit);
            truncated = true;
        }
    }
    let row_count = rows.len();
    TabularResult {
        cube,
        columns,
        rows,
        row_count,
        truncated,
        sql,
    }
}

fn cmp_json_values(a: &serde_json::Value, b: &serde_json::Value) -> std::cmp::Ordering {
    match (a.as_f64(), b.as_f64()) {
        (Some(fa), Some(fb)) => fa.partial_cmp(&fb).unwrap_or(std::cmp::Ordering::Equal),
        _ => a.to_string().cmp(&b.to_string()),
    }
}

/// Encode tabular `DRILLTHROUGH` rows into an XMLA rowset `<root>` element.
pub fn encode_tabular_rowset(res: &TabularResult) -> String {
    fn esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }
    let mut out = String::from(
        "<root xmlns=\"urn:schemas-microsoft-com:xml-analysis:rowset\" \
xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" \
xmlns:sql=\"urn:schemas-microsoft-com:xml-sql\">\n",
    );
    out.push_str("<xsd:schema targetNamespace=\"urn:schemas-microsoft-com:xml-analysis:rowset\" elementFormDefault=\"qualified\"><xsd:element name=\"root\"><xsd:complexType><xsd:sequence><xsd:element name=\"row\" type=\"row\" minOccurs=\"0\" maxOccurs=\"unbounded\"/></xsd:sequence></xsd:complexType></xsd:element><xsd:complexType name=\"row\"><xsd:sequence>");
    for (idx, col) in res.columns.iter().enumerate() {
        let field_name = format!("c{idx}");
        let safe_label = esc(col);
        out.push_str(&format!(
            "<xsd:element sql:field=\"{safe_label}\" name=\"{field_name}\" type=\"xsd:string\" minOccurs=\"0\"/>"
        ));
    }
    out.push_str("</xsd:sequence></xsd:complexType></xsd:schema>\n");
    for row in &res.rows {
        out.push_str("<row>");
        for (idx, val) in row.iter().enumerate() {
            if val.is_null() {
                continue;
            }
            let text = match val {
                serde_json::Value::String(s) => esc(s),
                other => esc(&other.to_string()),
            };
            out.push_str(&format!("<c{idx}>{text}</c{idx}>"));
        }
        out.push_str("</row>\n");
    }
    out.push_str("</root>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rolap_connector::Capabilities;
    use std::collections::BTreeMap;

    struct FakeConnector;

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for FakeConnector {
        async fn execute(&self, _sql: &str) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            Err(rolap_connector::Error::NotImplemented("fake"))
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Err(rolap_connector::Error::NotImplemented("fake"))
        }
    }

    fn model() -> SemanticModel {
        let text = include_str!("../../../crates/rolap-ir/tests/fixtures/foodmart.yaml");
        SemanticModel::load_str(text, "foodmart.yaml").unwrap()
    }

    /// A connector that records what the governor did to it.
    struct GovernedConnector {
        delay: std::time::Duration,
        executes: std::sync::atomic::AtomicUsize,
        cancelled: tokio::sync::Mutex<Vec<String>>,
    }

    impl GovernedConnector {
        fn new(delay: std::time::Duration) -> Self {
            Self {
                delay,
                executes: std::sync::atomic::AtomicUsize::new(0),
                cancelled: tokio::sync::Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for GovernedConnector {
        async fn execute(&self, _sql: &str) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            self.executes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            tokio::time::sleep(self.delay).await;
            Ok(Vec::new())
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        async fn cancel(&self, query_id: &str) -> Result<(), rolap_connector::Error> {
            self.cancelled.lock().await.push(query_id.to_string());
            Ok(())
        }
    }

    fn limits(cardinality: u64, millis: u64) -> rolap_governor::Limits {
        rolap_governor::Limits {
            max_crossjoin_cardinality: cardinality,
            max_execution_time: std::time::Duration::from_millis(millis),
        }
    }

    const VALID_MDX: &str = "SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]";

    /// The cardinality cap is checked on the lowered plan, so a refused query
    /// never reaches the warehouse. `max_crossjoin_cardinality: 0` refuses
    /// every plan, which is the simplest way to prove the check is on the path
    /// at all.
    #[tokio::test]
    async fn cardinality_cap_refuses_before_touching_the_backend() {
        let connector = GovernedConnector::new(std::time::Duration::ZERO);
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx_with_limits(
            &model(),
            &connector,
            VALID_MDX,
            None,
            &session,
            &limits(0, 30_000),
            "QID-cardinality",
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Governance(_)), "{err:?}");
        assert_eq!(
            connector.executes.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "a refused plan must not execute"
        );
    }

    /// The time limit cancels exactly the query it started, by the id the
    /// caller supplied (the XMLA request id).
    #[tokio::test]
    async fn time_limit_cancels_the_request_id() {
        let connector = GovernedConnector::new(std::time::Duration::from_secs(30));
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx_with_limits(
            &model(),
            &connector,
            VALID_MDX,
            None,
            &session,
            &limits(1_000_000, 10),
            "QID-timeout",
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Governance(_)), "{err:?}");
        assert_eq!(
            *connector.cancelled.lock().await,
            vec!["QID-timeout".to_string()],
            "the backend must be killed under the id the governor used"
        );
    }

    // ── Row-level security, end to end (SPEC §3 item 5) ─────────────────
    //
    // RLS is proven at the IR/compile level by the harness's
    // sql_compiler.rs; this is the behavioural half: the compiled SQL
    // carries the RegionalManager predicate, and a calculated member cannot
    // reconstruct a value the predicate removed (ADR-0001, structural).

    /// A connector that records the SQL it was handed and returns nothing,
    /// so the test can assert on the predicate without a live backend.
    struct RecordingConnector {
        sql: std::sync::Mutex<String>,
    }

    impl RecordingConnector {
        fn new() -> Self {
            Self {
                sql: std::sync::Mutex::new(String::new()),
            }
        }
        fn captured(&self) -> String {
            self.sql.lock().unwrap().clone()
        }
    }

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for RecordingConnector {
        async fn execute(&self, sql: &str) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            *self.sql.lock().unwrap() = sql.to_string();
            Ok(Vec::new())
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    /// RegionalManager's rule binds `$user.store_country`. With the attribute
    /// present the predicate lands in the compiled SQL; without it the plan
    /// cannot be built at all (fail closed), which is the same test the
    /// harness runs and the only honest answer to an unbound attribute.
    #[tokio::test]
    async fn regional_manager_predicate_reaches_the_compiled_sql() {
        let connector = RecordingConnector::new();
        let session = BTreeMap::from([("$user.store_country".to_string(), "USA".to_string())]);
        run_mdx(
            &model(),
            &connector,
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]",
            Some("RegionalManager"),
            &session,
        )
        .await
        .expect("a RegionalManager query with its session attribute must run");
        assert!(
            connector.captured().contains("store_country"),
            "the RegionalManager predicate must be in the SQL: {}",
            connector.captured()
        );
    }

    /// A calculated member is built from already-lowered measures, so it can
    /// never observe the rows the security filter removed. Proving this means
    /// lowering a query that *references* the restricted column through an
    /// expression and confirming the plan still carries the root Filter
    /// (the predicate is applied to the base rows, not to the expression).
    #[tokio::test]
    async fn calculated_member_cannot_rebuild_filtered_values() {
        let connector = RecordingConnector::new();
        let session = BTreeMap::from([("$user.store_country".to_string(), "USA".to_string())]);
        run_mdx(
            &model(),
            &connector,
            "WITH MEMBER [Measures].[Ratio] AS [Measures].[Unit Sales] / [Measures].[Store Sales] \
             SELECT {[Measures].[Ratio]} ON COLUMNS FROM [Sales]",
            Some("RegionalManager"),
            &session,
        )
        .await
        .expect("a calculated member over lowered measures must run");
        let sql = connector.captured();
        assert!(
            sql.contains("store_country"),
            "the predicate survives into the calculated-member plan: {sql}"
        );
        // The expression is arithmetic over measures, so the SQL must not
        // reference the restricted column as a value source.
        assert!(
            !sql.contains("store_country AS"),
            "the predicate must filter rows, not be projected as a column: {sql}"
        );
    }

    /// An unknown role is a configuration error, not a silent pass: the
    // query must not run with no restriction applied.
    #[tokio::test]
    async fn unknown_role_is_a_resolve_fault() {
        let connector = RecordingConnector::new();
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx(
            &model(),
            &connector,
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]",
            Some("Nobody"),
            &session,
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Resolve(_)), "{err:?}");
    }

    #[tokio::test]
    async fn bad_mdx_surfaces_parse_error() {
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx(
            &model(),
            &FakeConnector,
            "SELECT FROM WHERE",
            None,
            &session,
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Parse(_)), "{err:?}");
    }

    #[tokio::test]
    async fn unknown_cube_surfaces_resolve_error() {
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx(
            &model(),
            &FakeConnector,
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Nope]",
            None,
            &session,
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Resolve(_)), "{err:?}");
    }

    #[tokio::test]
    async fn unbound_session_attr_fails_closed() {
        // RegionalManager's rule binds $user.store_country; an empty
        // session must fail in lowering, never produce an unfiltered plan.
        let session: BTreeMap<String, String> = BTreeMap::new();
        let err = run_mdx(
            &model(),
            &FakeConnector,
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]",
            Some("RegionalManager"),
            &session,
        )
        .await
        .map(|_| ())
        .unwrap_err();
        assert!(matches!(err, ExecuteError::Lower(_)), "{err:?}");
    }

    struct TaggingConnector {
        sql: std::sync::Mutex<String>,
    }

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for TaggingConnector {
        async fn execute(&self, sql: &str) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            *self.sql.lock().unwrap() = sql.to_string();
            Ok(Vec::new())
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                supports_query_comment_tags: true,
                ..Capabilities::default()
            }
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn tags_backend_sql_when_supported_without_mutating_reported_sql() {
        let connector = TaggingConnector {
            sql: std::sync::Mutex::new(String::new()),
        };
        let session = BTreeMap::new();
        let req_id = uuid::Uuid::new_v4();
        let result = run_mdx_with_limits(
            &model(),
            &connector,
            VALID_MDX,
            None,
            &session,
            &rolap_governor::Limits::default(),
            &req_id.to_string(),
        )
        .await
        .expect("tagged execution must succeed");

        let sent = connector.sql.lock().unwrap().clone();
        assert!(
            sent.starts_with(&format!("/* rolap_request_id={req_id} */")),
            "backend must receive tagged SQL: {sent}"
        );
        let reported = result.sql.expect("reported SQL must be present");
        assert!(
            !reported.starts_with("/* rolap_request_id="),
            "QueryResult.sql must remain untagged for UI/audit clarity: {reported}"
        );
    }

    #[tokio::test]
    async fn drillthrough_enforces_rls_predicate_and_returns_tabular_rows() {
        let connector = RecordingConnector::new();
        let session = BTreeMap::from([("$user.store_country".to_string(), "USA".to_string())]);
        let res = run_drillthrough_with_limits(
            &model(),
            &connector,
            "DRILLTHROUGH MAXROWS 50 SELECT {[Measures].[Unit Sales]} ON COLUMNS, {[Time].[1997]} ON ROWS FROM [Sales]",
            Some("RegionalManager"),
            &session,
            &rolap_governor::Limits::default(),
            "QID-drillthrough",
        )
        .await
        .expect("drillthrough must succeed");
        let sql = connector.captured();
        assert!(
            sql.contains("store_country") && sql.contains("LIMIT 50"),
            "drillthrough SQL must include RLS filter and LIMIT 50: {sql}"
        );
        assert_eq!(res.cube, "Sales");
    }

    #[tokio::test]
    async fn dax_pipeline_enforces_rls_and_limit() {
        let connector = RecordingConnector::new();
        let mgr = UserPrincipal::with_role("alice", "RegionalManager")
            .with_session_attr("store_country", "USA");
        let dax = r#"
EVALUATE
  TOPN(5, SUMMARIZECOLUMNS('Time'[Year], "Unit Sales", [Unit Sales]), [Unit Sales], 0)
"#;
        let res = run_dax_for_principal(
            &model(),
            &connector,
            dax,
            &mgr,
            Some("RegionalManager"),
            Some("Sales"),
            &BTreeMap::new(),
            &rolap_governor::Limits::default(),
            "QID-dax",
        )
        .await
        .expect("authorized DAX query must succeed");
        let sql = connector.captured();
        assert!(sql.contains("USA"), "DAX SQL must enforce RLS: {sql}");
        assert!(sql.contains("LIMIT 5"), "DAX SQL must carry TOPN limit: {sql}");
        assert_eq!(res.columns, vec!["Time[Year]", "Unit Sales"]);
    }
}
