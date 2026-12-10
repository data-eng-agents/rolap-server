//! Capability-aware SQL compiler: Relational IR → ClickHouse / DuckDB SQL.
//!
//! Entry points: [`compile`] (SQL string) and [`explain`] (SQL + backend +
//! capabilities consulted — consumed by `rolap explain`). Same `RelNode`
//! in, dialect out: every backend difference lives in a dialect rule
//! ([`clickhouse`] / [`duckdb`]), never in an IR fork (SPEC §1.2).
//!
//! Compilation strategy: the lowering (Step 3.1) emits regular spines —
//! `Sort → Limit → Project → Aggregate → Filter* → Join* → Scan`, with
//! `Union` of such chains for mixed-level sets. One spine folds into a
//! single flat `SELECT` (no nested subqueries except union branches), which
//! is what columnar engines plan best. Anything outside those shapes — a
//! `Filter` above an `Aggregate` (would be `HAVING`), a join of non-scans,
//! nested `Project`s — is [`SqlError::UnsupportedShape`], never silently
//! miscompiled.
//!
//! Output column names always equal the plan's canonical names: references
//! split dotted names into quoted parts (`"a"."b"."c"`) while aliases quote
//! the whole name (`"a.b.c"`), so result headers match
//! [`RelPlan`](rolap_ir::RelPlan) `axis_columns` / `measure_columns`
//! exactly (the cellset layer depends on this in Step 3.4).

use rolap_connector::Capabilities;
use rolap_ir::{AggExpr, BinOp, Expr, OffsetUnit, RelNode, RelTimePart, SortDir, WindowFunc};

pub mod clickhouse;
pub mod doris;
pub mod duckdb;
pub mod starrocks;

/// SQL compilation failures: unknown backends and plan shapes outside the
/// lowering's spine grammar (see module docs).
#[derive(Debug, thiserror::Error)]
pub enum SqlError {
    /// `backend` is not `"clickhouse"`, `"doris"`, `"starrocks"`, or `"duckdb"`.
    #[error("unknown backend '{0}' (supported: 'clickhouse', 'doris', 'starrocks', 'duckdb')")]
    UnknownBackend(String),
    /// Plan shape the flat spine compiler cannot represent faithfully.
    #[error("unsupported plan shape for SQL compilation: {0}")]
    UnsupportedShape(String),
}

/// Compiled SQL plus its provenance: which backend string produced it and
/// which capability flags were consulted (SPEC §1.2 item 7).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Explained {
    pub sql: String,
    pub backend: String,
    pub capabilities_used: Vec<String>,
}

/// Compile a relational plan node to a SQL string for `backend`
/// (`"clickhouse"` | `"duckdb"`).
pub fn compile(rel: &RelNode, backend: &str, caps: &Capabilities) -> Result<String, SqlError> {
    let explained = explain(rel, backend, caps)?;
    tracing::debug!(backend, sql_len = explained.sql.len(), "compiled SQL");
    Ok(explained.sql)
}

/// Compile like [`compile`], also reporting provenance.
pub fn explain(rel: &RelNode, backend: &str, caps: &Capabilities) -> Result<Explained, SqlError> {
    let dialect = Dialect::parse(backend)?;
    let mut used = Vec::new();
    let sql = compile_top(rel, dialect, caps, &mut used)?;
    Ok(Explained {
        sql,
        backend: backend.to_string(),
        capabilities_used: used,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    ClickHouse,
    DuckDB,
    Doris,
    StarRocks,
}

impl Dialect {
    fn parse(backend: &str) -> Result<Self, SqlError> {
        match backend {
            "clickhouse" => Ok(Self::ClickHouse),
            "duckdb" => Ok(Self::DuckDB),
            "doris" => Ok(Self::Doris),
            "starrocks" => Ok(Self::StarRocks),
            other => Err(SqlError::UnknownBackend(other.to_string())),
        }
    }

    fn uses_backticks(self) -> bool {
        matches!(self, Self::Doris | Self::StarRocks)
    }

    fn render_agg_with_ctes(
        self,
        agg: &AggExpr,
        caps: &Capabilities,
        used: &mut Vec<String>,
        cte_names: &[String],
    ) -> Result<String, SqlError> {
        match self {
            Self::ClickHouse => clickhouse::render_agg_in_ctes(agg, caps, used, cte_names),
            Self::DuckDB => duckdb::render_agg_in_ctes(agg, cte_names),
            Self::Doris => doris::render_agg_in_ctes(agg, caps, used, cte_names),
            Self::StarRocks => starrocks::render_agg_in_ctes(agg, caps, used, cte_names),
        }
    }
}

fn mark_used(used: &mut Vec<String>, cap: &str) {
    if !used.iter().any(|c| c == cap) {
        used.push(cap.to_string());
    }
}

// ── Spine compiler ───────────────────────────────────────────────────

/// `(kind, table, on-keys)` for one join in plan order.
type JoinSpec = (rolap_ir::JoinKind, String, Vec<(String, String)>);

struct WindowSpec {
    rank_expr_sql: String,
    rank_alias_sql: String,
}

/// One flat SELECT under construction.
#[derive(Default)]
struct Select {
    select: Option<Vec<(Expr, String)>>,
    from: Option<String>,
    joins: Vec<JoinSpec>,
    wheres: Vec<(bool, String)>,
    group_by: Vec<(String, String)>,
    havings: Vec<String>,
    aggs: Vec<(String, String)>,
    agg_exprs: Vec<(String, String)>,
    aggregated: bool,
    distinct: bool,
    window: Option<WindowSpec>,
}

fn compile_body(
    node: &RelNode,
    dialect: Dialect,
    caps: &Capabilities,
    used: &mut Vec<String>,
    cte_names: &[String],
) -> Result<String, SqlError> {
    match node {
        RelNode::Union { inputs } => {
            if inputs.is_empty() {
                return Err(SqlError::UnsupportedShape("empty Union".to_string()));
            }
            let mut branches = Vec::with_capacity(inputs.len());
            for input in inputs {
                branches.push(format!(
                    "({})",
                    compile_select_with_ctes(input, dialect, caps, used, cte_names)?
                ));
            }
            Ok(branches.join("\nUNION ALL\n"))
        }
        _ => compile_select_with_ctes(node, dialect, caps, used, cte_names),
    }
}

fn compile_top(
    rel: &RelNode,
    dialect: Dialect,
    caps: &Capabilities,
    used: &mut Vec<String>,
) -> Result<String, SqlError> {
    // Top-level Sort/Limit apply above a Union or With too
    // (`WITH ... SELECT ... ORDER BY ... LIMIT ...`).
    let mut order: Option<Vec<(String, String)>> = None;
    let mut limit: Option<u32> = None;
    let mut node = rel;
    loop {
        match node {
            RelNode::Sort { source, keys } => {
                if order.is_some() {
                    return Err(SqlError::UnsupportedShape("nested Sort".to_string()));
                }
                order = Some(
                    keys.iter()
                        .map(|(c, d)| {
                            (
                                quote_alias_for(dialect, c),
                                match d {
                                    SortDir::Asc => "ASC",
                                    SortDir::Desc => "DESC",
                                }
                                .to_string(),
                            )
                        })
                        .collect(),
                );
                node = source;
            }
            RelNode::Limit { source, n } => {
                if limit.is_some() {
                    return Err(SqlError::UnsupportedShape("nested Limit".to_string()));
                }
                limit = Some(*n);
                node = source;
            }
            _ => break,
        }
    }
    let mut sql = match node {
        RelNode::With { ctes, body } => {
            if ctes.is_empty() {
                return Err(SqlError::UnsupportedShape("empty With".to_string()));
            }
            let mut defined: Vec<String> = Vec::with_capacity(ctes.len());
            let mut rendered_ctes: Vec<String> = Vec::with_capacity(ctes.len());
            for (name, sub) in ctes {
                if defined.iter().any(|d| d == name) {
                    return Err(SqlError::UnsupportedShape(format!(
                        "duplicate CTE name '{name}'"
                    )));
                }
                let cte_sql = compile_select_with_ctes(sub, dialect, caps, used, &defined)?;
                rendered_ctes.push(format!(
                    "{} AS (\n{}\n)",
                    quote_alias_for(dialect, name),
                    cte_sql
                ));
                defined.push(name.clone());
            }
            let body_sql = compile_body(body, dialect, caps, used, &defined)?;
            format!("WITH {}\n{}", rendered_ctes.join(",\n"), body_sql)
        }
        other => compile_body(other, dialect, caps, used, &[])?,
    };
    if let Some(keys) = order {
        let list = keys
            .iter()
            .map(|(c, d)| format!("{c} {d}"))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("\nORDER BY {list}"));
    }
    if let Some(n) = limit {
        sql.push_str(&format!("\nLIMIT {n}"));
    }
    // ClickHouse fills unmatched outer-join columns with *default* values
    // (0, '') unless `join_use_nulls` is on — which would make a member with
    // no facts indistinguishable from a measured zero. DuckDB already
    // follows the standard and yields NULL.
    if dialect == Dialect::ClickHouse && has_outer_join(rel) {
        sql.push_str("\nSETTINGS join_use_nulls = 1");
    }
    Ok(sql)
}

/// Does the plan contain an outer join anywhere?
fn has_outer_join(node: &RelNode) -> bool {
    match node {
        RelNode::Join {
            left, right, kind, ..
        } => {
            matches!(
                kind,
                rolap_ir::JoinKind::Left | rolap_ir::JoinKind::LeftNullSafe
            ) || has_outer_join(left)
                || has_outer_join(right)
        }
        RelNode::Filter { source, .. }
        | RelNode::Having { source, .. }
        | RelNode::Aggregate { source, .. }
        | RelNode::Project { source, .. }
        | RelNode::Sort { source, .. }
        | RelNode::Limit { source, .. }
        | RelNode::Distinct { source }
        | RelNode::Window { source, .. } => has_outer_join(source),
        RelNode::Union { inputs } => inputs.iter().any(has_outer_join),
        RelNode::With { ctes, body } => {
            ctes.iter().any(|(_, c)| has_outer_join(c)) || has_outer_join(body)
        }
        RelNode::Scan { .. } | RelNode::ScanFinal { .. } => false,
    }
}

fn compile_select_with_ctes(
    rel: &RelNode,
    dialect: Dialect,
    caps: &Capabilities,
    used: &mut Vec<String>,
    cte_names: &[String],
) -> Result<String, SqlError> {
    let mut sel = Select::default();
    walk(rel, &mut sel, dialect, caps, used, cte_names)?;
    render_select(&sel, dialect, cte_names)
}

/// Fold one spine into a [`Select`]. `Sort`/`Limit` are rejected here — they
/// live at the plan top (`compile_top`); a sort buried mid-spine would need
/// subquery semantics this flat compiler does not model.
fn walk(
    node: &RelNode,
    sel: &mut Select,
    dialect: Dialect,
    caps: &Capabilities,
    used: &mut Vec<String>,
    cte_names: &[String],
) -> Result<(), SqlError> {
    match node {
        RelNode::Sort { .. } => Err(SqlError::UnsupportedShape(
            "Sort below plan top (subquery ordering out of scope)".to_string(),
        )),
        RelNode::Limit { .. } => Err(SqlError::UnsupportedShape(
            "Limit below plan top (subquery limiting out of scope)".to_string(),
        )),
        RelNode::With { .. } => Err(SqlError::UnsupportedShape(
            "nested With below plan top".to_string(),
        )),
        RelNode::Distinct { source } => {
            if sel.distinct || sel.aggregated || sel.window.is_some() {
                return Err(SqlError::UnsupportedShape(
                    "misplaced Distinct node".to_string(),
                ));
            }
            sel.distinct = true;
            walk(source, sel, dialect, caps, used, cte_names)
        }
        RelNode::Window {
            source,
            columns,
            rank_alias,
            partition_by,
            order_by,
        } => {
            if sel.select.is_some() || sel.aggregated || sel.window.is_some() {
                return Err(SqlError::UnsupportedShape(
                    "nested Window or Project".to_string(),
                ));
            }
            if order_by.is_empty() {
                return Err(SqlError::UnsupportedShape(
                    "Window node requires non-empty ORDER BY".to_string(),
                ));
            }
            sel.select = Some(
                columns
                    .iter()
                    .map(|(alias, e)| (e.clone(), quote_alias_for(dialect, alias)))
                    .collect(),
            );
            let order_sql = order_by
                .iter()
                .map(|(c, d)| {
                    let col_sql = render_group_key_with_ctes(dialect, c, cte_names);
                    let dir = match d {
                        SortDir::Asc => "ASC",
                        SortDir::Desc => "DESC",
                    };
                    format!("{col_sql} {dir}")
                })
                .collect::<Vec<_>>()
                .join(", ");
            let over_sql = if partition_by.is_empty() {
                format!("DENSE_RANK() OVER (ORDER BY {order_sql})")
            } else {
                let part_sql = partition_by
                    .iter()
                    .map(|c| render_group_key_with_ctes(dialect, c, cte_names))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("DENSE_RANK() OVER (PARTITION BY {part_sql} ORDER BY {order_sql})")
            };
            sel.window = Some(WindowSpec {
                rank_expr_sql: over_sql,
                rank_alias_sql: quote_alias_for(dialect, rank_alias),
            });
            walk(source, sel, dialect, caps, used, cte_names)
        }
        RelNode::Project { source, columns } => {
            if sel.select.is_some() {
                return Err(SqlError::UnsupportedShape("nested Project".to_string()));
            }
            sel.select = Some(
                columns
                    .iter()
                    .map(|(alias, e)| (e.clone(), quote_alias_for(dialect, alias)))
                    .collect(),
            );
            walk(source, sel, dialect, caps, used, cte_names)
        }
        RelNode::Aggregate {
            source,
            group_by,
            measures,
        } => {
            if sel.aggregated || sel.distinct || sel.window.is_some() {
                return Err(SqlError::UnsupportedShape("nested Aggregate".to_string()));
            }
            sel.aggregated = true;
            sel.group_by = group_by
                .iter()
                .map(|c| {
                    (
                        render_group_key_with_ctes(dialect, c, cte_names),
                        group_output_alias(dialect, c, cte_names),
                    )
                })
                .collect();
            let mut aggs = Vec::with_capacity(measures.len());
            let mut agg_exprs = Vec::with_capacity(measures.len());
            for m in measures {
                let sql = dialect.render_agg_with_ctes(m, caps, used, cte_names)?;
                agg_exprs.push((m.alias.clone(), sql.clone()));
                aggs.push((sql, quote_alias_for(dialect, &m.alias)));
            }
            sel.agg_exprs = agg_exprs;
            sel.aggs = aggs;
            walk(source, sel, dialect, caps, used, cte_names)
        }
        RelNode::Having { source, predicate } => {
            walk(source, sel, dialect, caps, used, cte_names)?;
            if !sel.aggregated {
                return Err(SqlError::UnsupportedShape(
                    "Having node requires an Aggregate below it".to_string(),
                ));
            }
            sel.havings.push(render_project_expr_with_ctes(
                dialect,
                predicate,
                &sel.agg_exprs,
                cte_names,
            ));
            Ok(())
        }
        RelNode::Filter { source, predicate } => {
            sel.wheres.push((
                sel.aggregated,
                render_expr_with_ctes(dialect, predicate, cte_names),
            ));
            walk(source, sel, dialect, caps, used, cte_names)
        }
        RelNode::Scan { .. } | RelNode::ScanFinal { .. } | RelNode::Join { .. } => {
            walk_factor(node, sel, dialect, cte_names)
        }
        RelNode::Union { .. } => Err(SqlError::UnsupportedShape(
            "Union below plan top".to_string(),
        )),
    }
}

/// Fold the `Join* → Scan` chain into `FROM` + `JOIN`s. The left spine must
/// bottom out at a scan and every join input must be a scan — exactly the
/// shapes the lowering emits. A `Left` join keeps every left row, so a
/// dimension-table scan may drive `FROM` and bring the fact table in
/// optionally (members with no facts still appear, with NULL measures).
fn walk_factor(
    node: &RelNode,
    sel: &mut Select,
    dialect: Dialect,
    cte_names: &[String],
) -> Result<(), SqlError> {
    match node {
        RelNode::Scan { table } => {
            if sel.from.is_some() {
                return Err(SqlError::UnsupportedShape(
                    "multiple Scan roots".to_string(),
                ));
            }
            sel.from = Some(render_table_ref(dialect, table, cte_names));
            Ok(())
        }
        RelNode::ScanFinal { table } => {
            if sel.from.is_some() {
                return Err(SqlError::UnsupportedShape(
                    "multiple Scan roots".to_string(),
                ));
            }
            let base = render_table_ref(dialect, table, cte_names);
            let is_cte = cte_names.iter().any(|c| c == table);
            sel.from = Some(if dialect == Dialect::ClickHouse && !is_cte {
                format!("{base} FINAL")
            } else {
                base
            });
            Ok(())
        }
        RelNode::Join {
            left,
            right,
            keys,
            kind,
        } => {
            walk_factor(left, sel, dialect, cte_names)?;
            let table = match right.as_ref() {
                RelNode::Scan { table } => render_table_ref(dialect, table, cte_names),
                RelNode::ScanFinal { table } => {
                    let base = render_table_ref(dialect, table, cte_names);
                    let is_cte = cte_names.iter().any(|c| c == table);
                    if dialect == Dialect::ClickHouse && !is_cte {
                        format!("{base} FINAL")
                    } else {
                        base
                    }
                }
                _ => {
                    return Err(SqlError::UnsupportedShape(
                        "join of non-scan input".to_string(),
                    ));
                }
            };
            sel.joins.push((
                *kind,
                table,
                keys.iter()
                    .map(|(l, r)| {
                        (
                            render_col_ref(dialect, l, cte_names),
                            render_col_ref(dialect, r, cte_names),
                        )
                    })
                    .collect(),
            ));
            Ok(())
        }
        _ => Err(SqlError::UnsupportedShape(
            "non-scan node below filter/join spine".to_string(),
        )),
    }
}

fn render_select(sel: &Select, dialect: Dialect, cte_names: &[String]) -> Result<String, SqlError> {
    let mut items: Vec<String> = match (&sel.select, sel.aggregated) {
        (Some(cols), _) => cols
            .iter()
            .map(|(e, a)| {
                format!(
                    "{} AS {a}",
                    render_project_expr_with_ctes(dialect, e, &sel.agg_exprs, cte_names)
                )
            })
            .collect(),
        (None, true) => {
            let mut items: Vec<String> = sel
                .group_by
                .iter()
                .map(|(r, a)| format!("{r} AS {a}"))
                .collect();
            items.extend(sel.aggs.iter().map(|(e, a)| format!("{e} AS {a}")));
            items
        }
        (None, false) => vec!["*".to_string()],
    };
    if let Some(w) = &sel.window {
        items.push(format!("{} AS {}", w.rank_expr_sql, w.rank_alias_sql));
    }
    let from = sel
        .from
        .as_ref()
        .ok_or_else(|| SqlError::UnsupportedShape("plan without Scan".to_string()))?;
    let kw = if sel.distinct {
        "SELECT DISTINCT"
    } else {
        "SELECT"
    };
    let mut sql = format!("{kw} {}", items.join(", "));
    sql.push_str(&format!("\nFROM {from}"));
    for (kind, table, keys) in &sel.joins {
        if keys.is_empty() {
            sql.push_str(&format!("\nCROSS JOIN {table}"));
            continue;
        }
        let cond = keys
            .iter()
            .map(|(l, r)| match kind {
                rolap_ir::JoinKind::LeftNullSafe => match dialect {
                    Dialect::Doris | Dialect::StarRocks => format!("{l} <=> {r}"),
                    Dialect::DuckDB => format!("{l} IS NOT DISTINCT FROM {r}"),
                    Dialect::ClickHouse => {
                        format!("({l} = {r} OR ({l} IS NULL AND {r} IS NULL))")
                    }
                },
                rolap_ir::JoinKind::Inner | rolap_ir::JoinKind::Left => format!("{l} = {r}"),
            })
            .collect::<Vec<_>>()
            .join(" AND ");
        let join_kw = match kind {
            rolap_ir::JoinKind::Inner => "INNER JOIN",
            rolap_ir::JoinKind::Left | rolap_ir::JoinKind::LeftNullSafe => "LEFT JOIN",
        };
        sql.push_str(&format!("\n{join_kw} {table} ON {cond}"));
    }
    if !sel.wheres.is_empty() {
        if sel.aggregated && sel.wheres.iter().any(|(below, _)| !below) {
            return Err(SqlError::UnsupportedShape(
                "Filter above Aggregate (HAVING out of scope)".to_string(),
            ));
        }
        let cond = sel
            .wheres
            .iter()
            .map(|(_, w)| w.clone())
            .collect::<Vec<_>>()
            .join(" AND ");
        sql.push_str(&format!("\nWHERE {cond}"));
    }
    if sel.aggregated && !sel.group_by.is_empty() {
        let groups = sel
            .group_by
            .iter()
            .map(|(r, _)| r.clone())
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("\nGROUP BY {groups}"));
    }
    if !sel.havings.is_empty() {
        sql.push_str(&format!("\nHAVING {}", sel.havings.join(" AND ")));
    }
    Ok(sql)
}

// ── Shared rendering ─────────────────────────────────────────────────

fn split_cte_col<'a>(name: &'a str, cte_names: &[String]) -> Option<(&'a str, &'a str)> {
    let mut best: Option<(&'a str, &'a str)> = None;
    for cte in cte_names {
        if let Some(rest) = name.strip_prefix(cte.as_str()).and_then(|s| s.strip_prefix('.')) {
            if best.is_none_or(|(b, _)| cte.len() > b.len()) {
                best = Some((cte.as_str(), rest));
            }
        }
    }
    best
}

pub(crate) fn render_col_ref(dialect: Dialect, name: &str, cte_names: &[String]) -> String {
    if let Some((cte, col)) = split_cte_col(name, cte_names) {
        format!(
            "{}.{}",
            quote_alias_for(dialect, cte),
            quote_alias_for(dialect, col)
        )
    } else {
        quote_ref_for(dialect, name)
    }
}

fn render_table_ref(dialect: Dialect, table: &str, cte_names: &[String]) -> String {
    if cte_names.iter().any(|c| c == table) {
        quote_alias_for(dialect, table)
    } else {
        quote_ref_for(dialect, table)
    }
}

fn group_output_alias(dialect: Dialect, key: &str, cte_names: &[String]) -> String {
    if let Some((_, col)) = split_cte_col(key, cte_names) {
        quote_alias_for(dialect, col)
    } else {
        quote_alias_for(dialect, key)
    }
}

/// Quote a dotted reference part-by-part (`"a"."b"."c"` for ClickHouse/DuckDB,
/// `` `a`.`b`.`c` `` for Doris/StarRocks).
pub(crate) fn quote_ref_for(dialect: Dialect, name: &str) -> String {
    if dialect.uses_backticks() {
        name.split('.')
            .map(|part| format!("`{}`", part.replace('`', "``")))
            .collect::<Vec<_>>()
            .join(".")
    } else {
        quote_ref(name)
    }
}

/// Quote an output alias as one identifier.
pub(crate) fn quote_alias_for(dialect: Dialect, name: &str) -> String {
    if dialect.uses_backticks() {
        format!("`{}`", name.replace('`', "``"))
    } else {
        quote_alias(name)
    }
}

/// Quote a dotted reference part-by-part: `a.b.c` → `"a"."b"."c"`.
fn quote_ref(name: &str) -> String {
    name.split('.')
        .map(|part| format!("\"{}\"", part.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(".")
}

/// Quote an output alias as one identifier: `a.b` → `"a.b"`, so result
/// headers equal the plan's canonical names exactly.
fn quote_alias(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn render_time_part_for(dialect: Dialect, part: RelTimePart, col_sql: &str) -> String {
    match (dialect, part) {
        (Dialect::ClickHouse, RelTimePart::Year) => format!("toYear({col_sql})"),
        (Dialect::ClickHouse, RelTimePart::Quarter) => {
            format!("concat('Q', toString(toQuarter({col_sql})))")
        }
        (Dialect::ClickHouse, RelTimePart::Month) => {
            format!("formatDateTime({col_sql}, '%Y-%m')")
        }
        (Dialect::ClickHouse, RelTimePart::Day) => {
            format!("formatDateTime({col_sql}, '%Y-%m-%d')")
        }
        (Dialect::DuckDB, RelTimePart::Year) => {
            format!("CAST(EXTRACT(YEAR FROM {col_sql}) AS INTEGER)")
        }
        (Dialect::DuckDB, RelTimePart::Quarter) => {
            format!("concat('Q', CAST(EXTRACT(QUARTER FROM {col_sql}) AS VARCHAR))")
        }
        (Dialect::DuckDB, RelTimePart::Month) => format!("strftime({col_sql}, '%Y-%m')"),
        (Dialect::DuckDB, RelTimePart::Day) => format!("strftime({col_sql}, '%Y-%m-%d')"),
        (Dialect::Doris | Dialect::StarRocks, RelTimePart::Year) => format!("YEAR({col_sql})"),
        (Dialect::Doris | Dialect::StarRocks, RelTimePart::Quarter) => {
            format!("CONCAT('Q', QUARTER({col_sql}))")
        }
        (Dialect::Doris | Dialect::StarRocks, RelTimePart::Month) => {
            format!("DATE_FORMAT({col_sql}, '%Y-%m')")
        }
        (Dialect::Doris | Dialect::StarRocks, RelTimePart::Day) => {
            format!("DATE_FORMAT({col_sql}, '%Y-%m-%d')")
        }
    }
}

fn render_date_add_for(dialect: Dialect, amount: i32, unit: OffsetUnit, expr_sql: &str) -> String {
    match dialect {
        Dialect::ClickHouse => {
            let fn_name = match unit {
                OffsetUnit::Year => "addYears",
                OffsetUnit::Quarter => "addQuarters",
                OffsetUnit::Month => "addMonths",
                OffsetUnit::Week => "addWeeks",
                OffsetUnit::Day => "addDays",
            };
            format!("{fn_name}({expr_sql}, {amount})")
        }
        Dialect::DuckDB => {
            let unit_word = match unit {
                OffsetUnit::Year => "year",
                OffsetUnit::Quarter => "quarter",
                OffsetUnit::Month => "month",
                OffsetUnit::Week => "week",
                OffsetUnit::Day => "day",
            };
            let op = if amount < 0 { "-" } else { "+" };
            let abs_n = amount.unsigned_abs();
            format!("({expr_sql} {op} INTERVAL '{abs_n} {unit_word}')")
        }
        Dialect::Doris | Dialect::StarRocks => {
            let unit_kw = match unit {
                OffsetUnit::Year => "YEAR",
                OffsetUnit::Quarter => "QUARTER",
                OffsetUnit::Month => "MONTH",
                OffsetUnit::Week => "WEEK",
                OffsetUnit::Day => "DAY",
            };
            let fn_name = if amount < 0 { "DATE_SUB" } else { "DATE_ADD" };
            let abs_n = amount.unsigned_abs();
            format!("{fn_name}({expr_sql}, INTERVAL {abs_n} {unit_kw})")
        }
    }
}

pub(crate) fn render_group_key_for(dialect: Dialect, key: &str) -> String {
    render_group_key_with_ctes(dialect, key, &[])
}

fn render_group_key_with_ctes(dialect: Dialect, key: &str, cte_names: &[String]) -> String {
    if let Some((cte, col)) = split_cte_col(key, cte_names) {
        return format!(
            "{}.{}",
            quote_alias_for(dialect, cte),
            quote_alias_for(dialect, col)
        );
    }
    let (base, part) = RelTimePart::split_key(key);
    let col_sql = quote_ref_for(dialect, base);
    match part {
        Some(p) => render_time_part_for(dialect, p, &col_sql),
        None => col_sql,
    }
}

fn render_expr(e: &Expr) -> String {
    render_expr_with_ctes(Dialect::ClickHouse, e, &[])
}

fn render_window_agg_sql(
    dialect: Dialect,
    func: WindowFunc,
    arg_sql: &str,
    partition_by: &[String],
    order_by: &[(String, SortDir)],
    cte_names: &[String],
) -> String {
    let part_clause = if partition_by.is_empty() {
        String::new()
    } else {
        let cols = partition_by
            .iter()
            .map(|c| render_group_key_with_ctes(dialect, c, cte_names))
            .collect::<Vec<_>>()
            .join(", ");
        format!("PARTITION BY {cols}")
    };
    let order_clause = if order_by.is_empty() {
        String::new()
    } else {
        let cols = order_by
            .iter()
            .map(|(c, d)| {
                let col_sql = render_group_key_with_ctes(dialect, c, cte_names);
                let dir = match d {
                    SortDir::Asc => "ASC",
                    SortDir::Desc => "DESC",
                };
                format!("{col_sql} {dir}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("ORDER BY {cols}")
    };
    let over_inner = match (part_clause.is_empty(), order_clause.is_empty()) {
        (true, true) => String::new(),
        (false, true) => part_clause,
        (true, false) => order_clause,
        (false, false) => format!("{part_clause} {order_clause}"),
    };
    match func {
        WindowFunc::RunningSum => {
            let spec = if over_inner.is_empty() {
                "ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW".to_string()
            } else {
                format!("{over_inner} ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW")
            };
            format!("SUM({arg_sql}) OVER ({spec})")
        }
        WindowFunc::Lag { offset } => format!("LAG({arg_sql}, {offset}) OVER ({over_inner})"),
        WindowFunc::ShareOfTotal => {
            let over_part = if partition_by.is_empty() {
                String::new()
            } else {
                let cols = partition_by
                    .iter()
                    .map(|c| render_group_key_with_ctes(dialect, c, cte_names))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("PARTITION BY {cols}")
            };
            format!("(({arg_sql} * 1.0) / NULLIF(SUM({arg_sql}) OVER ({over_part}), 0))")
        }
    }
}

fn render_expr_with_ctes(dialect: Dialect, e: &Expr, cte_names: &[String]) -> String {
    match e {
        Expr::Column(c) => render_col_ref(dialect, c, cte_names),
        Expr::TimePart { part, expr } => {
            let inner = render_expr_with_ctes(dialect, expr, cte_names);
            render_time_part_for(dialect, *part, &inner)
        }
        Expr::IsNotNull(inner) => {
            format!("({} IS NOT NULL)", render_expr_with_ctes(dialect, inner, cte_names))
        }
        Expr::DateAdd { amount, unit, expr } => {
            let inner = render_expr_with_ctes(dialect, expr, cte_names);
            render_date_add_for(dialect, *amount, *unit, &inner)
        }
        Expr::WindowAgg {
            func,
            arg,
            partition_by,
            order_by,
        } => {
            let inner = render_expr_with_ctes(dialect, arg, cte_names);
            render_window_agg_sql(dialect, *func, &inner, partition_by, order_by, cte_names)
        }
        Expr::Str(s) => format!("'{}'", s.replace('\'', "''")),
        Expr::Num(n) => format!("{n}"),
        Expr::Bool(b) => format!("{b}"),
        Expr::Null => "NULL".to_string(),
        Expr::List(items) => {
            let inner = items
                .iter()
                .map(|x| render_expr_with_ctes(dialect, x, cte_names))
                .collect::<Vec<_>>()
                .join(", ");
            format!("({inner})")
        }
        Expr::Binary { left, op, right } => {
            let l = render_expr_with_ctes(dialect, left, cte_names);
            let r = render_expr_with_ctes(dialect, right, cte_names);
            if *op == BinOp::In {
                format!("({l} IN {r})")
            } else {
                format!("({l} {} {r})", render_binop(*op))
            }
        }
        Expr::Paren(inner) => format!("({})", render_expr_with_ctes(dialect, inner, cte_names)),
    }
}

/// Render a `Project` expression, expanding measure aliases to the aggregate
/// SQL the `Aggregate` below it computes.
fn render_project_expr_with_ctes(
    dialect: Dialect,
    e: &Expr,
    aggs: &[(String, String)],
    cte_names: &[String],
) -> String {
    match e {
        Expr::Column(c) => match aggs.iter().find(|(alias, _)| alias == c) {
            Some((_, sql)) => sql.clone(),
            None => render_group_key_with_ctes(dialect, c, cte_names),
        },
        Expr::TimePart { part, expr } => {
            let inner = render_project_expr_with_ctes(dialect, expr, aggs, cte_names);
            render_time_part_for(dialect, *part, &inner)
        }
        Expr::IsNotNull(inner) => format!(
            "({} IS NOT NULL)",
            render_project_expr_with_ctes(dialect, inner, aggs, cte_names)
        ),
        Expr::DateAdd { amount, unit, expr } => {
            let inner = render_project_expr_with_ctes(dialect, expr, aggs, cte_names);
            render_date_add_for(dialect, *amount, *unit, &inner)
        }
        Expr::WindowAgg {
            func,
            arg,
            partition_by,
            order_by,
        } => {
            let inner = render_project_expr_with_ctes(dialect, arg, aggs, cte_names);
            render_window_agg_sql(dialect, *func, &inner, partition_by, order_by, cte_names)
        }
        Expr::Binary { left, op, right } => {
            let l = render_project_expr_with_ctes(dialect, left, aggs, cte_names);
            let r = render_project_expr_with_ctes(dialect, right, aggs, cte_names);
            if *op == BinOp::In {
                format!("({l} IN {r})")
            } else {
                format!("({l} {} {r})", render_binop(*op))
            }
        }
        Expr::Paren(inner) => format!(
            "({})",
            render_project_expr_with_ctes(dialect, inner, aggs, cte_names)
        ),
        // Scalars and lists carry no column references.
        other => render_expr_with_ctes(dialect, other, cte_names),
    }
}

fn render_binop(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Eq => "=",
        BinOp::NotEq => "<>",
        BinOp::Lt => "<",
        BinOp::LtEq => "<=",
        BinOp::Gt => ">",
        BinOp::GtEq => ">=",
        BinOp::And => "AND",
        BinOp::Or => "OR",
        BinOp::In => "IN",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rolap_ir::{AggExpr, Aggregation, JoinKind, RelNode};

    fn caps_exact() -> Capabilities {
        Capabilities {
            exact_distinct_count: true,
            ..Default::default()
        }
    }

    fn caps_approx() -> Capabilities {
        Capabilities {
            exact_distinct_count: false,
            approx_aggregations: true,
            ..Default::default()
        }
    }

    fn scan_agg_plan() -> RelNode {
        RelNode::Aggregate {
            source: Box::new(RelNode::Filter {
                source: Box::new(RelNode::Scan {
                    table: "foodmart.sales_fact_1997".to_string(),
                }),
                predicate: Expr::Binary {
                    left: Box::new(Expr::Column("the_year".to_string())),
                    op: BinOp::Eq,
                    right: Box::new(Expr::Num(1997.0)),
                },
            }),
            group_by: vec!["foodmart.time_by_day.the_year".to_string()],
            measures: vec![AggExpr {
                alias: "Unit Sales".to_string(),
                aggregation: Aggregation::Sum,
                column: Some("foodmart.sales_fact_1997.unit_sales".to_string()),
            }],
        }
    }

    #[test]
    fn quoting_splits_refs_but_not_aliases() {
        assert_eq!(quote_ref("a.b.c"), "\"a\".\"b\".\"c\"");
        assert_eq!(quote_alias("a.b.c"), "\"a.b.c\"");
        assert_eq!(quote_alias("Store Sales"), "\"Store Sales\"");
        assert_eq!(quote_ref("we\"ird.x"), "\"we\"\"ird\".\"x\"");
    }

    #[test]
    fn project_above_aggregate_inlines_measure_aliases() {
        // `WITH MEMBER [Measures].[Profit] AS [Measures].[Store Sales] -
        // [Measures].[Store Cost]` lowers to a Project over an Aggregate
        // whose output aliases are the two measure names. A flat SELECT
        // cannot reference those aliases from a sibling expression (ClickHouse
        // rejects it with "Unknown expression identifier `Store Sales`"), so
        // the project expression must inline the aggregate SQL.
        let plan = RelNode::Project {
            source: Box::new(RelNode::Aggregate {
                source: Box::new(RelNode::Scan {
                    table: "foodmart.sales_fact_1997".to_string(),
                }),
                group_by: vec!["foodmart.time_by_day.quarter".to_string()],
                measures: vec![
                    AggExpr {
                        alias: "Store Sales".to_string(),
                        aggregation: Aggregation::Sum,
                        column: Some("foodmart.sales_fact_1997.store_sales".to_string()),
                    },
                    AggExpr {
                        alias: "Store Cost".to_string(),
                        aggregation: Aggregation::Sum,
                        column: Some("foodmart.sales_fact_1997.store_cost".to_string()),
                    },
                ],
            }),
            columns: vec![
                (
                    "foodmart.time_by_day.quarter".to_string(),
                    Expr::Column("foodmart.time_by_day.quarter".to_string()),
                ),
                (
                    "Store Sales".to_string(),
                    Expr::Column("Store Sales".to_string()),
                ),
                (
                    "Profit".to_string(),
                    Expr::Binary {
                        left: Box::new(Expr::Column("Store Sales".to_string())),
                        op: BinOp::Sub,
                        right: Box::new(Expr::Column("Store Cost".to_string())),
                    },
                ),
            ],
        };
        let sql =
            compile(&plan, "clickhouse", &caps_exact()).expect("calc-member plan must compile");
        assert!(
            sql.contains(
                "sum(\"foodmart\".\"sales_fact_1997\".\"store_sales\") AS \"Store Sales\""
            ),
            "{sql}"
        );
        assert!(
            sql.contains(
                "(sum(\"foodmart\".\"sales_fact_1997\".\"store_sales\") \
                 - sum(\"foodmart\".\"sales_fact_1997\".\"store_cost\")) AS \"Profit\""
            ),
            "measure aliases must inline their aggregate SQL: {sql}"
        );
        assert!(
            !sql.contains(" AS \"Store Sales\" - "),
            "a bare measure-alias reference leaked into the projection: {sql}"
        );
        // The dimension column is a plain reference, not substituted.
        assert!(
            sql.contains(
                "\"foodmart\".\"time_by_day\".\"quarter\" AS \"foodmart.time_by_day.quarter\""
            ),
            "{sql}"
        );
    }

    #[test]
    fn left_join_keeps_the_dimension_as_the_driving_table() {
        // Dimension-spine plan: the axis members are enumerated from the
        // dimension table, and the fact table comes in optionally, so a
        // member with no sales still yields a row (with a NULL measure).
        let plan = RelNode::Aggregate {
            source: Box::new(RelNode::Join {
                left: Box::new(RelNode::Scan {
                    table: "foodmart.time_by_day".to_string(),
                }),
                right: Box::new(RelNode::Scan {
                    table: "foodmart.sales_fact_1997".to_string(),
                }),
                keys: vec![(
                    "foodmart.time_by_day.time_id".to_string(),
                    "foodmart.sales_fact_1997.time_id".to_string(),
                )],
                kind: JoinKind::Left,
            }),
            group_by: vec!["foodmart.time_by_day.quarter".to_string()],
            measures: vec![AggExpr {
                alias: "Unit Sales".to_string(),
                aggregation: Aggregation::Sum,
                column: Some("foodmart.sales_fact_1997.unit_sales".to_string()),
            }],
        };
        let sql = compile(&plan, "clickhouse", &caps_exact()).unwrap();
        assert!(
            sql.contains("FROM \"foodmart\".\"time_by_day\""),
            "dimension must drive FROM: {sql}"
        );
        assert!(
            sql.contains(
                "LEFT JOIN \"foodmart\".\"sales_fact_1997\" \
                 ON \"foodmart\".\"time_by_day\".\"time_id\" = \
                 \"foodmart\".\"sales_fact_1997\".\"time_id\""
            ),
            "{sql}"
        );
        assert!(!sql.contains("INNER JOIN"), "{sql}");
        assert!(
            sql.contains("GROUP BY \"foodmart\".\"time_by_day\".\"quarter\""),
            "{sql}"
        );
        // ClickHouse defaults to filling unmatched outer-join columns with
        // 0/'' instead of NULL, which would make "no sales" look like a
        // measured zero. The query must ask for standard join semantics.
        assert!(sql.ends_with("SETTINGS join_use_nulls = 1"), "{sql}");
        // DuckDB is already standard here — no session setting needed.
        let duck = compile(&plan, "duckdb", &caps_exact()).unwrap();
        assert!(!duck.contains("SETTINGS"), "{duck}");
    }

    #[test]
    fn inner_join_plans_do_not_set_join_use_nulls() {
        let sql = compile(&scan_agg_plan(), "clickhouse", &caps_exact()).unwrap();
        assert!(!sql.contains("join_use_nulls"), "{sql}");
    }

    #[test]
    fn string_literals_escape_quotes() {
        assert_eq!(render_expr(&Expr::Str("O'Brien".to_string())), "'O''Brien'");
    }

    #[test]
    fn aggregate_plan_compiles_both_dialects() {
        let plan = scan_agg_plan();
        for backend in ["clickhouse", "duckdb"] {
            let sql = compile(&plan, backend, &caps_exact()).unwrap();
            assert!(
                sql.contains("FROM \"foodmart\".\"sales_fact_1997\""),
                "{sql}"
            );
            assert!(
                sql.contains("GROUP BY \"foodmart\".\"time_by_day\".\"the_year\""),
                "{sql}"
            );
            assert!(
                sql.contains("sum(\"foodmart\".\"sales_fact_1997\".\"unit_sales\")"),
                "{sql}"
            );
            assert!(sql.contains("WHERE (\"the_year\" = 1997)"), "{sql}");
        }
    }

    #[test]
    fn output_aliases_match_plan_names() {
        let sql = compile(&scan_agg_plan(), "clickhouse", &caps_exact()).unwrap();
        assert!(
            sql.contains("AS \"foodmart.time_by_day.the_year\""),
            "{sql}"
        );
        assert!(sql.contains("AS \"Unit Sales\""), "{sql}");
    }

    #[test]
    fn count_star_differs_by_dialect() {
        let plan = RelNode::Aggregate {
            source: Box::new(RelNode::Scan {
                table: "f".to_string(),
            }),
            group_by: vec![],
            measures: vec![AggExpr {
                alias: "N".to_string(),
                aggregation: Aggregation::Count,
                column: None,
            }],
        };
        let ch = compile(&plan, "clickhouse", &caps_exact()).unwrap();
        assert!(ch.contains("count()"), "{ch}");
        let dd = compile(&plan, "duckdb", &caps_exact()).unwrap();
        assert!(dd.contains("count(*)"), "{dd}");
    }

    #[test]
    fn distinct_count_exact_vs_approx() {
        let plan = RelNode::Aggregate {
            source: Box::new(RelNode::Scan {
                table: "foodmart.sales_fact_1997".to_string(),
            }),
            group_by: vec![],
            measures: vec![AggExpr {
                alias: "Customer Count".to_string(),
                aggregation: Aggregation::CountDistinct,
                column: Some("foodmart.sales_fact_1997.customer_id".to_string()),
            }],
        };
        let exact = compile(&plan, "clickhouse", &caps_exact()).unwrap();
        assert!(exact.contains("uniqExact("), "{exact}");
        let approx = compile(&plan, "clickhouse", &caps_approx()).unwrap();
        assert!(approx.contains("uniq("), "{approx}");
        assert!(!approx.contains("uniqExact("), "{approx}");
        let dd = compile(&plan, "duckdb", &caps_exact()).unwrap();
        assert!(dd.contains("count(DISTINCT "), "{dd}");
    }

    #[test]
    fn explain_reports_capabilities_used() {
        let plan = RelNode::Aggregate {
            source: Box::new(RelNode::Scan {
                table: "f".to_string(),
            }),
            group_by: vec![],
            measures: vec![AggExpr {
                alias: "C".to_string(),
                aggregation: Aggregation::CountDistinct,
                column: Some("f.c".to_string()),
            }],
        };
        let exact = explain(&plan, "clickhouse", &caps_exact()).unwrap();
        assert_eq!(exact.backend, "clickhouse");
        assert_eq!(exact.capabilities_used, vec!["exact_distinct_count"]);
        let approx = explain(&plan, "clickhouse", &caps_approx()).unwrap();
        assert_eq!(approx.capabilities_used, vec!["approx_aggregations"]);
        let plain = explain(&scan_agg_plan(), "clickhouse", &caps_exact()).unwrap();
        assert!(plain.capabilities_used.is_empty(), "{plain:?}");
    }

    #[test]
    fn unknown_backend_is_an_error() {
        let err = compile(&scan_agg_plan(), "snowflake", &caps_exact()).unwrap_err();
        assert!(matches!(err, SqlError::UnknownBackend(_)));
    }

    #[test]
    fn doris_and_starrocks_use_backticks_and_mysql_aggregates() {
        let plan = scan_agg_plan();
        for backend in ["doris", "starrocks"] {
            let sql = compile(&plan, backend, &caps_exact()).unwrap();
            assert!(
                sql.contains("FROM `foodmart`.`sales_fact_1997`"),
                "{backend}: {sql}"
            );
            assert!(
                sql.contains("AS `foodmart.time_by_day.the_year`"),
                "{backend}: {sql}"
            );
            assert!(
                sql.contains("sum(`foodmart`.`sales_fact_1997`.`unit_sales`) AS `Unit Sales`"),
                "{backend}: {sql}"
            );
            let mysql = sqlparser::dialect::MySqlDialect {};
            sqlparser::parser::Parser::parse_sql(&mysql, &sql)
                .unwrap_or_else(|e| panic!("unparsable {backend} SQL: {e}\n{sql}"));
        }

        let distinct_plan = RelNode::Aggregate {
            source: Box::new(RelNode::Scan {
                table: "f".to_string(),
            }),
            group_by: vec![],
            measures: vec![AggExpr {
                alias: "C".to_string(),
                aggregation: Aggregation::CountDistinct,
                column: Some("f.c".to_string()),
            }],
        };
        let doris_exact = compile(&distinct_plan, "doris", &caps_exact()).unwrap();
        assert!(doris_exact.contains("count(DISTINCT `f`.`c`)"), "{doris_exact}");
        let doris_approx = compile(&distinct_plan, "doris", &caps_approx()).unwrap();
        assert!(
            doris_approx.contains("approx_count_distinct(`f`.`c`)"),
            "{doris_approx}"
        );
        let sr_approx = compile(&distinct_plan, "starrocks", &caps_approx()).unwrap();
        assert!(
            sr_approx.contains("approx_count_distinct(`f`.`c`)"),
            "{sr_approx}"
        );
    }

    #[test]
    fn union_sort_limit_layout() {
        let branch = |group: &str| RelNode::Project {
            source: Box::new(RelNode::Aggregate {
                source: Box::new(RelNode::Scan {
                    table: "f".to_string(),
                }),
                group_by: vec![group.to_string()],
                measures: vec![],
            }),
            columns: vec![(group.to_string(), Expr::Column(group.to_string()))],
        };
        let plan = RelNode::Limit {
            source: Box::new(RelNode::Sort {
                source: Box::new(RelNode::Union {
                    inputs: vec![branch("a"), branch("b")],
                }),
                keys: vec![("a".to_string(), SortDir::Desc)],
            }),
            n: 10,
        };
        let sql = compile(&plan, "duckdb", &caps_exact()).unwrap();
        assert!(sql.contains("UNION ALL"), "{sql}");
        let order_pos = sql.find("ORDER BY").expect("ORDER BY");
        let union_pos = sql.find("UNION ALL").expect("UNION ALL");
        assert!(order_pos > union_pos, "{sql}");
        assert!(sql.contains("LIMIT 10"), "{sql}");
    }

    #[test]
    fn misplaced_nodes_fail_closed() {
        // Filter above Aggregate (would need HAVING).
        let having = RelNode::Filter {
            source: Box::new(scan_agg_plan()),
            predicate: Expr::Bool(true),
        };
        assert!(compile(&having, "clickhouse", &caps_exact()).is_err());
        // Join of non-scans.
        let bad_join = RelNode::Join {
            left: Box::new(scan_agg_plan()),
            right: Box::new(scan_agg_plan()),
            keys: vec![],
            kind: JoinKind::Inner,
        };
        assert!(compile(&bad_join, "clickhouse", &caps_exact()).is_err());
    }

    #[test]
    fn emitted_sql_parses() {
        // Self-check: representative outputs must be syntactically valid SQL.
        let dialect = sqlparser::dialect::GenericDialect {};
        for sql in [
            compile(&scan_agg_plan(), "clickhouse", &caps_exact()).unwrap(),
            compile(&scan_agg_plan(), "duckdb", &caps_exact()).unwrap(),
        ] {
            sqlparser::parser::Parser::parse_sql(&dialect, &sql)
                .unwrap_or_else(|e| panic!("unparsable SQL: {e}\n{sql}"));
        }
    }

    #[test]
    fn derived_time_part_levels_compile_across_all_four_dialects() {
        let plan = RelNode::Aggregate {
            source: Box::new(RelNode::Filter {
                source: Box::new(RelNode::Scan {
                    table: "lake.sales.orders".to_string(),
                }),
                predicate: Expr::Binary {
                    left: Box::new(Expr::TimePart {
                        part: RelTimePart::Year,
                        expr: Box::new(Expr::Column("lake.sales.orders.order_ts".to_string())),
                    }),
                    op: BinOp::Eq,
                    right: Box::new(Expr::Num(2026.0)),
                },
            }),
            group_by: vec![
                "lake.sales.orders.order_ts@quarter".to_string(),
                "lake.sales.orders.order_ts@month".to_string(),
            ],
            measures: vec![AggExpr {
                alias: "Gross Sales".to_string(),
                aggregation: Aggregation::Sum,
                column: Some("lake.sales.orders.line_total".to_string()),
            }],
        };

        let ch = compile(&plan, "clickhouse", &caps_exact()).unwrap();
        assert!(ch.contains("toYear(\"lake\".\"sales\".\"orders\".\"order_ts\") = 2026"), "{ch}");
        assert!(ch.contains("formatDateTime(\"lake\".\"sales\".\"orders\".\"order_ts\", '%Y-%m')"), "{ch}");

        let dd = compile(&plan, "duckdb", &caps_exact()).unwrap();
        assert!(dd.contains("CAST(EXTRACT(YEAR FROM \"lake\".\"sales\".\"orders\".\"order_ts\") AS INTEGER) = 2026"), "{dd}");
        assert!(dd.contains("strftime(\"lake\".\"sales\".\"orders\".\"order_ts\", '%Y-%m')"), "{dd}");

        let sr = compile(&plan, "starrocks", &caps_exact()).unwrap();
        assert!(sr.contains("YEAR(`lake`.`sales`.`orders`.`order_ts`) = 2026"), "{sr}");
        assert!(sr.contains("DATE_FORMAT(`lake`.`sales`.`orders`.`order_ts`, '%Y-%m')"), "{sr}");
        let mysql = sqlparser::dialect::MySqlDialect {};
        sqlparser::parser::Parser::parse_sql(&mysql, &sr)
            .unwrap_or_else(|e| panic!("unparsable starrocks SQL: {e}\n{sr}"));
    }

    #[test]
    fn with_cte_window_distinct_and_date_add_compile_across_all_dialects() {
        let plan = RelNode::With {
            ctes: vec![
                (
                    "cte_0".to_string(),
                    RelNode::Window {
                        source: Box::new(RelNode::Scan {
                            table: "analytics.fact_daily".to_string(),
                        }),
                        columns: vec![
                            (
                                "analytics.fact_daily.order_date@month".to_string(),
                                Expr::TimePart {
                                    part: RelTimePart::Month,
                                    expr: Box::new(Expr::Column(
                                        "analytics.fact_daily.order_date".to_string(),
                                    )),
                                },
                            ),
                            (
                                "Closing Stock".to_string(),
                                Expr::Column("analytics.fact_daily.on_hand_qty".to_string()),
                            ),
                        ],
                        rank_alias: "_rn".to_string(),
                        partition_by: vec!["analytics.fact_daily.order_date@month".to_string()],
                        order_by: vec![("analytics.fact_daily.order_date".to_string(), SortDir::Desc)],
                    },
                ),
                (
                    "cte_1".to_string(),
                    RelNode::Distinct {
                        source: Box::new(RelNode::Project {
                            source: Box::new(RelNode::Scan {
                                table: "analytics.fact_daily".to_string(),
                            }),
                            columns: vec![(
                                "prior_date".to_string(),
                                Expr::DateAdd {
                                    expr: Box::new(Expr::Column(
                                        "analytics.fact_daily.order_date".to_string(),
                                    )),
                                    amount: -1,
                                    unit: OffsetUnit::Year,
                                },
                            )],
                        }),
                    },
                ),
            ],
            body: Box::new(RelNode::Aggregate {
                source: Box::new(RelNode::Join {
                    left: Box::new(RelNode::Scan {
                        table: "cte_0".to_string(),
                    }),
                    right: Box::new(RelNode::Scan {
                        table: "cte_1".to_string(),
                    }),
                    keys: vec![],
                    kind: JoinKind::Inner,
                }),
                group_by: vec!["cte_0.analytics.fact_daily.order_date@month".to_string()],
                measures: vec![AggExpr {
                    alias: "Closing Stock".to_string(),
                    aggregation: Aggregation::Sum,
                    column: Some("cte_0.Closing Stock".to_string()),
                }],
            }),
        };

        for backend in ["clickhouse", "duckdb", "doris", "starrocks"] {
            let sql = compile(&plan, backend, &caps_exact()).unwrap();
            assert!(sql.starts_with("WITH "), "{backend}: {sql}");
            assert!(sql.contains("DENSE_RANK() OVER"), "{backend}: {sql}");
            assert!(sql.contains("SELECT DISTINCT"), "{backend}: {sql}");
            assert!(sql.contains("CROSS JOIN"), "{backend}: {sql}");
            let parse_res = match backend {
                "doris" | "starrocks" => sqlparser::parser::Parser::parse_sql(
                    &sqlparser::dialect::MySqlDialect {},
                    &sql,
                ),
                _ => sqlparser::parser::Parser::parse_sql(
                    &sqlparser::dialect::GenericDialect {},
                    sql.strip_suffix("\nSETTINGS join_use_nulls = 1").unwrap_or(&sql),
                ),
            };
            parse_res.unwrap_or_else(|e| panic!("unparsable {backend} SQL: {e}\n{sql}"));
        }
    }

    #[test]
    fn scan_final_having_and_window_agg_compile_across_dialects() {
        let plan = RelNode::Project {
            source: Box::new(RelNode::Having {
                source: Box::new(RelNode::Aggregate {
                    source: Box::new(RelNode::ScanFinal {
                        table: "dw.orders".to_string(),
                    }),
                    group_by: vec!["dw.orders.month".to_string()],
                    measures: vec![AggExpr {
                        alias: "Sales".to_string(),
                        aggregation: Aggregation::Sum,
                        column: Some("dw.orders.amount".to_string()),
                    }],
                }),
                predicate: Expr::Binary {
                    left: Box::new(Expr::Column("Sales".to_string())),
                    op: BinOp::Gt,
                    right: Box::new(Expr::Num(100.0)),
                },
            }),
            columns: vec![
                (
                    "dw.orders.month".to_string(),
                    Expr::Column("dw.orders.month".to_string()),
                ),
                (
                    "YTD Sales".to_string(),
                    Expr::WindowAgg {
                        func: WindowFunc::RunningSum,
                        arg: Box::new(Expr::Column("Sales".to_string())),
                        partition_by: vec![],
                        order_by: vec![("dw.orders.month".to_string(), SortDir::Asc)],
                    },
                ),
            ],
        };

        let ch = compile(&plan, "clickhouse", &caps_exact()).unwrap();
        assert!(ch.contains("FROM \"dw\".\"orders\" FINAL"), "{ch}");
        assert!(ch.contains("HAVING (sum(\"dw\".\"orders\".\"amount\") > 100)"), "{ch}");
        assert!(ch.contains("ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW"), "{ch}");

        for backend in ["duckdb", "doris", "starrocks"] {
            let sql = compile(&plan, backend, &caps_exact()).unwrap();
            assert!(!sql.contains(" FINAL"), "{backend} must not emit ClickHouse FINAL: {sql}");
            assert!(sql.contains("HAVING (sum("), "{backend}: {sql}");
            assert!(sql.contains("OVER (ORDER BY"), "{backend}: {sql}");
        }
    }
}
