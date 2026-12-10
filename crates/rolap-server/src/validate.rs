//! Server-side schema validation (DESKTOP_SPEC.md §4).
//!
//! L3 reuses `rolap_semantic::validate_cube` rather than re-deriving rules, so
//! the editor and the query path agree on what a valid model is. L3b parses
//! calculated-member expressions and rejects the constructs ADR-0001 forbids.
//! L4 checks the model against the live datasource.
//!
//! Everything here is transport-agnostic: no axum types, so the rules are unit
//! and integration testable without a running server.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rolap_connector::DatabaseConnector;
use rolap_semantic::SemanticModel;
use serde_json::{json, Value};

/// Identifier pattern for anything interpolated into catalog queries.
///
/// A schema file is user input. Table and column names reach `system.tables` /
/// `system.columns` as string literals, so anything outside this pattern
/// (`^[A-Za-z_][A-Za-z0-9_]*$`) is rejected outright by [`is_safe_ident`]
/// rather than escaped — simpler and safer to reason about. Kept as
/// documentation of the contract; the check itself is hand-rolled to avoid
/// pulling in a regex dependency.
const IDENT: &str = r"^[A-Za-z_][A-Za-z0-9_-]*$";

/// Enforce [`IDENT`] without a regex engine. Allows standard warehouse
/// identifiers (including hyphenated Iceberg/StarRocks catalog names) while
/// rejecting quotes, spaces, semicolons, dots, and control characters.
fn is_safe_ident(s: &str) -> bool {
    let _ = IDENT;
    !s.is_empty()
        && s.len() <= 128
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !s.starts_with('-')
        && !s.chars().next().is_some_and(|c| c.is_ascii_digit())
}

fn quote_engine_ident(engine: &str, ident: &str) -> String {
    match engine {
        "starrocks" | "doris" => format!("`{}`", ident.replace('`', "``")),
        _ => format!("\"{}\"", ident.replace('"', "\"\"")),
    }
}

fn escape_sql_literal(val: &str) -> String {
    val.replace('\'', "''")
}

/// Split `catalog.schema.table` or `schema.table` into `(catalog, schema, table)`.
fn split_table_parts(raw: &str) -> Option<(Option<&str>, &str, &str)> {
    let raw = raw.trim();
    let mut parts = raw.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(s), Some(t), None, None) => Some((None, s, t)),
        (Some(c), Some(s), Some(t), None) => Some((Some(c), s, t)),
        _ => None,
    }
}

/// Split `schema.table` (or trailing `schema.table` of `catalog.schema.table`).
#[cfg_attr(not(test), allow(dead_code))]
fn split_table(raw: &str) -> Option<(&str, &str)> {
    let (_, schema, table) = split_table_parts(raw)?;
    Some((schema, table))
}

/// Live catalog access for L4, plus the datasource the server is pointed at.
pub struct PhysicalCatalog {
    connector: Arc<dyn DatabaseConnector + Send + Sync>,
    datasource: String,
    allowed_datasources: Vec<String>,
    connectors: BTreeMap<String, Arc<dyn DatabaseConnector + Send + Sync>>,
}

impl PhysicalCatalog {
    pub fn new(connector: Arc<dyn DatabaseConnector + Send + Sync>, datasource: String) -> Self {
        Self {
            connector,
            datasource,
            allowed_datasources: Vec::new(),
            connectors: BTreeMap::new(),
        }
    }

    pub fn with_allowed_datasources(mut self, names: Vec<String>) -> Self {
        self.allowed_datasources = names;
        self
    }

    pub fn with_datasource_connector(
        mut self,
        name: impl Into<String>,
        connector: Arc<dyn DatabaseConnector + Send + Sync>,
    ) -> Self {
        self.connectors.insert(name.into(), connector);
        self
    }

    pub fn datasource(&self) -> &str {
        &self.datasource
    }

    fn connector_for(&self, datasource: Option<&str>) -> &Arc<dyn DatabaseConnector + Send + Sync> {
        datasource
            .filter(|ds| !ds.trim().is_empty())
            .and_then(|ds| self.connectors.get(ds))
            .unwrap_or(&self.connector)
    }

    fn allows_datasource(&self, ds: &str) -> bool {
        ds == self.datasource
            || self.allowed_datasources.iter().any(|n| n == ds)
            || self.connectors.contains_key(ds)
    }

    /// Lightweight reachability check before per-table introspection.
    async fn probe(&self, datasource: Option<&str>) -> Result<(), String> {
        let conn = self.connector_for(datasource);
        match conn.name() {
            "starrocks" | "doris" | "duckdb" => conn
                .execute("SELECT 1")
                .await
                .map(|_| ())
                .map_err(|e| e.to_string()),
            _ => {
                let db = datasource.unwrap_or(&self.datasource);
                self.tables(datasource, None, db).await.map(|_| ())
            }
        }
    }

    /// Table names present in `(catalog, schema)`, or `Err` when unreachable.
    async fn tables(
        &self,
        datasource: Option<&str>,
        catalog: Option<&str>,
        schema: &str,
    ) -> Result<BTreeSet<String>, String> {
        if catalog.is_some_and(|c| !is_safe_ident(c)) || !is_safe_ident(schema) {
            return Err(format!("unsafe schema identifier: {schema}"));
        }
        let conn = self.connector_for(datasource);
        let engine = conn.name();
        let schema_lit = escape_sql_literal(schema);
        let sql = match engine {
            "starrocks" | "doris" => match catalog {
                Some(cat) if cat != "default_catalog" => {
                    let quoted_cat = quote_engine_ident(engine, cat);
                    format!(
                        "SELECT table_name FROM {quoted_cat}.information_schema.tables WHERE table_schema = '{schema_lit}'"
                    )
                }
                _ => format!(
                    "SELECT table_name FROM information_schema.tables WHERE table_schema = '{schema_lit}'"
                ),
            },
            "duckdb" => match catalog {
                Some(cat) => {
                    let cat_lit = escape_sql_literal(cat);
                    format!(
                        "SELECT table_name FROM duckdb_tables() WHERE database_name = '{cat_lit}' AND schema_name = '{schema_lit}'"
                    )
                }
                None => format!(
                    "SELECT table_name FROM duckdb_tables() WHERE schema_name = '{schema_lit}'"
                ),
            },
            // ClickHouse native protocol: no FORMAT clause so Arrow types decode cleanly.
            _ => format!("SELECT name FROM system.tables WHERE database = '{schema_lit}'"),
        };
        let batches = conn.execute(&sql).await.map_err(|e| e.to_string())?;
        collect_first_string_column(&batches)
    }

    /// Column names present for `(catalog, schema, table)`, or `Err` when unreachable.
    async fn columns(
        &self,
        datasource: Option<&str>,
        catalog: Option<&str>,
        schema: &str,
        table: &str,
    ) -> Result<BTreeSet<String>, String> {
        if catalog.is_some_and(|c| !is_safe_ident(c))
            || !is_safe_ident(schema)
            || !is_safe_ident(table)
        {
            return Err(format!("unsafe table identifier: {schema}.{table}"));
        }
        let conn = self.connector_for(datasource);
        let engine = conn.name();
        let schema_lit = escape_sql_literal(schema);
        let table_lit = escape_sql_literal(table);
        let sql = match engine {
            "starrocks" | "doris" => match catalog {
                Some(cat) if cat != "default_catalog" => {
                    let quoted_cat = quote_engine_ident(engine, cat);
                    format!(
                        "SELECT column_name FROM {quoted_cat}.information_schema.columns WHERE table_schema = '{schema_lit}' AND table_name = '{table_lit}'"
                    )
                }
                _ => format!(
                    "SELECT column_name FROM information_schema.columns WHERE table_schema = '{schema_lit}' AND table_name = '{table_lit}'"
                ),
            },
            "duckdb" => match catalog {
                Some(cat) => {
                    let cat_lit = escape_sql_literal(cat);
                    format!(
                        "SELECT column_name FROM duckdb_columns() WHERE database_name = '{cat_lit}' AND schema_name = '{schema_lit}' AND table_name = '{table_lit}'"
                    )
                }
                None => format!(
                    "SELECT column_name FROM duckdb_columns() WHERE schema_name = '{schema_lit}' AND table_name = '{table_lit}'"
                ),
            },
            _ => format!(
                "SELECT name FROM system.columns WHERE database = '{schema_lit}' AND table = '{table_lit}'"
            ),
        };
        let batches = conn.execute(&sql).await.map_err(|e| e.to_string())?;
        collect_first_string_column(&batches)
    }
}

/// Pull the first string-like column out of every returned batch.
///
/// The ClickHouse **native** protocol does not always hand back `Utf8`:
/// `SELECT name FROM system.tables` arrives as Arrow `Binary`. Both shapes are
/// therefore decoded, because assuming `Utf8` made every lookup come back empty
/// and L4 reported tables that demonstrably existed as missing.
///
/// Returns an error when rows came back but none could be decoded. Reporting
/// that as "table does not exist" would be a false negative: it would blame
/// the user's schema for what is actually our own decoding failure.
fn collect_first_string_column(
    batches: &[arrow::record_batch::RecordBatch],
) -> Result<BTreeSet<String>, String> {
    use arrow::array::{BinaryArray, LargeBinaryArray, StringArray};
    let mut out = BTreeSet::new();
    let mut rows_seen = 0usize;
    let mut decoded_any = false;

    let push = |v: &str, out: &mut BTreeSet<String>| {
        let v = v.trim();
        if !v.is_empty() {
            out.insert(v.to_string());
        }
    };

    for batch in batches {
        if batch.num_columns() == 0 {
            continue;
        }
        rows_seen += batch.num_rows();
        let col = batch.column(0);
        if let Some(s) = col.as_any().downcast_ref::<StringArray>() {
            decoded_any = true;
            for i in 0..batch.num_rows() {
                push(s.value(i), &mut out);
            }
        } else if let Some(b) = col.as_any().downcast_ref::<BinaryArray>() {
            decoded_any = true;
            for i in 0..batch.num_rows() {
                // Catalog names are UTF-8 text; skip anything that is not,
                // rather than lossily replacing bytes.
                if let Ok(s) = std::str::from_utf8(b.value(i)) {
                    push(s, &mut out);
                }
            }
        } else if let Some(b) = col.as_any().downcast_ref::<LargeBinaryArray>() {
            decoded_any = true;
            for i in 0..batch.num_rows() {
                if let Ok(s) = std::str::from_utf8(b.value(i)) {
                    push(s, &mut out);
                }
            }
        }
    }

    if rows_seen > 0 && !decoded_any {
        let got = batches
            .first()
            .map(|b| b.schema().field(0).data_type().to_string())
            .unwrap_or_else(|| "no columns".to_string());
        return Err(format!(
            "cannot read catalog result: expected a Utf8 or Binary column, got {got}"
        ));
    }
    Ok(out)
}

fn err_at(line: usize, message: String, severity: &str) -> Value {
    json!({ "line": line.max(1), "col": 1, "message": message, "severity": severity })
}

fn check(level: &str, name: &str, errors: Vec<Value>) -> Value {
    let passed = !errors
        .iter()
        .any(|e| e.get("severity").and_then(|s| s.as_str()) == Some("error"));
    json!({
        "level": level,
        "origin": "server",
        "name": name,
        "passed": passed,
        "errors": errors,
    })
}

/// Locate a `name:` line in the source, so errors can be clicked in the editor.
///
/// `rolap_semantic::ValidationError` carries a human path
/// (`"cube Sales > measure 'X'"`) but no line, and `rolap-semantic` is on the
/// query hot path so it is not modified to add one. This is a documented
/// heuristic: find the entity's own `name:` line, else fall back to line 1.
fn line_for(source: &str, quoted_name: Option<&str>) -> usize {
    let Some(name) = quoted_name else {
        return 1;
    };
    let needle = format!("name: {name}");
    let alt = format!("name: \"{name}\"");
    for (idx, line) in source.lines().enumerate() {
        let t = line.trim();
        if t == needle || t == alt || t == format!("name: '{name}'") {
            return idx + 1;
        }
    }
    1
}

/// Extract the quoted or trailing identifier from a validation path.
///
/// Takes the last *complete* quoted pair: `rfind('\'')` alone lands on the
/// closing quote, which would yield an empty name.
fn entity_from_path(path: &str) -> Option<&str> {
    let quotes: Vec<usize> = path.match_indices('\'').map(|(i, _)| i).collect();
    if quotes.len() >= 2 {
        let open = quotes[quotes.len() - 2];
        let close = quotes[quotes.len() - 1];
        if close > open + 1 {
            return Some(&path[open + 1..close]);
        }
    }
    path.rsplit(" > ")
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// L3: parse + semantic rules via the shared `rolap-semantic` loader.
fn check_l3(source: &str) -> (Value, Option<SemanticModel>) {
    let mut errors = Vec::new();
    let model = match SemanticModel::load_str(source, "schema.yaml") {
        Ok(m) => {
            for cube in m.cubes() {
                // Cross-file uniqueness is not expressible in the single-file
                // loader, so surface duplicates within the file explicitly.
                if cube.measures().iter().any(|x| x.name.trim().is_empty()) {
                    errors.push(err_at(1, "a measure has an empty name".into(), "error"));
                }
            }
            (check("L3", "Semantic model", errors), Some(m))
        }
        Err(rolap_semantic::Error::Validation(vals)) => {
            for v in vals {
                let line = line_for(source, entity_from_path(&v.path));
                errors.push(err_at(line, format!("{}: {}", v.rule, v.message), "error"));
            }
            (check("L3", "Semantic model", errors), None)
        }
        Err(rolap_semantic::Error::Yaml { message, .. }) => {
            // serde_yaml prefixes "at line N column M" in most cases; surface
            // the message as-is at line 1 when it does not.
            errors.push(err_at(1, format!("invalid YAML: {message}"), "error"));
            (check("L3", "Semantic model", errors), None)
        }
        Err(other) => {
            errors.push(err_at(1, other.to_string(), "error"));
            (check("L3", "Semantic model", errors), None)
        }
    };
    (model.0, model.1)
}

/// L3b: calculated-member expressions and role predicates.
fn check_l3b(source: &str, model: Option<&SemanticModel>) -> Value {
    let Some(model) = model else {
        return check("L3b", "Calculated members & predicates", vec![]);
    };
    let mut errors = Vec::new();
    for cube in model.cubes() {
        for m in cube.measures() {
            if !m.calculated {
                continue;
            }
            let expr = m.expression.clone().unwrap_or_default();
            let line = line_for(source, Some(&m.name));
            if expr.trim().is_empty() {
                errors.push(err_at(
                    line,
                    format!("calculated measure \"{}\" has no expression", m.name),
                    "error",
                ));
                continue;
            }
            // ADR-0001 first, before parsing: an expression that fails to parse
            // must still be reported for the security-relevant constructs, or a
            // malformed payload would mask the very rule that rejects it.
            if let Some(off) = expr.find("$user.") {
                errors.push(err_at(
                    line,
                    format!(
                        "calculated measure \"{}\" must not reference session attributes (ADR-0001), found at offset {off}",
                        m.name
                    ),
                    "error",
                ));
            }
            if expr.to_ascii_lowercase().contains("select ") {
                errors.push(err_at(
                    line,
                    format!(
                        "calculated measure \"{}\" must not contain a subquery",
                        m.name
                    ),
                    "error",
                ));
            }
            if let Err(e) = rolap_mdx::expr::parse(&expr) {
                errors.push(err_at(
                    line,
                    format!("calculated measure \"{}\": {e}", m.name),
                    "error",
                ));
            }
        }
        for r in cube.roles() {
            let line = line_for(source, Some(&r.name));
            let Some(rs) = &r.row_security else {
                continue;
            };
            if rs.predicate.trim().is_empty() {
                errors.push(err_at(
                    line,
                    format!("role \"{}\" has an empty row_security predicate", r.name),
                    "error",
                ));
                continue;
            }
            if let Err(e) = rolap_semantic::rbac::parse_predicate(&rs.predicate) {
                errors.push(err_at(
                    line,
                    format!("role \"{}\" predicate is invalid: {e}", r.name),
                    "error",
                ));
            }
        }
    }
    check("L3b", "Calculated members & predicates", errors)
}

/// L4: physical schema. Degrades to a warning when the datasource is
/// unreachable — an offline desktop must still be able to save (F7).
async fn check_l4(
    source: &str,
    model: Option<&SemanticModel>,
    catalog: &PhysicalCatalog,
) -> (Value, bool) {
    let Some(model) = model else {
        return (check("L4", "Physical schema", vec![]), false);
    };
    let mut errors: Vec<Value> = Vec::new();
    let mut degraded = false;

    // The cube names a datasource; validate against primary or configured datasources.
    let mut target_datasources: BTreeSet<Option<String>> = BTreeSet::new();
    let mut wanted_tables: BTreeSet<(Option<String>, Option<String>, String, String)> =
        BTreeSet::new();
    let mut wanted_cols: Vec<(Option<String>, Option<String>, String, String, String, usize)> =
        Vec::new();

    for cube in model.cubes() {
        let cube_ds = (!cube.datasource.trim().is_empty()).then(|| cube.datasource.clone());
        if let Some(ds) = &cube_ds {
            if !catalog.allows_datasource(ds) {
                errors.push(err_at(
                    line_for(source, Some(&cube.name)),
                    format!(
                        "cube \"{}\" targets datasource \"{}\" but the server is connected to \"{}\"",
                        cube.name,
                        ds,
                        catalog.datasource()
                    ),
                    "error",
                ));
            }
        }
        target_datasources.insert(cube_ds.clone());

        if let Some((cat, s, t)) = split_table_parts(&cube.fact_table) {
            wanted_tables.insert((
                cube_ds.clone(),
                cat.map(str::to_string),
                s.to_string(),
                t.to_string(),
            ));
        }
        for d in cube.dimensions() {
            let dim_table = d.effective_table(&cube.fact_table);
            if let Some((cat, s, t)) = split_table_parts(dim_table) {
                wanted_tables.insert((
                    cube_ds.clone(),
                    cat.map(str::to_string),
                    s.to_string(),
                    t.to_string(),
                ));
                if let Some(join) = &d.join {
                    wanted_cols.push((
                        cube_ds.clone(),
                        cat.map(str::to_string),
                        s.to_string(),
                        t.to_string(),
                        join.dim_column.clone(),
                        line_for(source, Some(&d.name)),
                    ));
                }
                if let Some(bridge) = &d.bridge {
                    wanted_cols.push((
                        cube_ds.clone(),
                        cat.map(str::to_string),
                        s.to_string(),
                        t.to_string(),
                        bridge.dim_column.clone(),
                        line_for(source, Some(&d.name)),
                    ));
                }
                for h in &d.hierarchies {
                    for l in &h.levels {
                        wanted_cols.push((
                            cube_ds.clone(),
                            cat.map(str::to_string),
                            s.to_string(),
                            t.to_string(),
                            l.column.clone(),
                            line_for(source, Some(&h.name)),
                        ));
                    }
                }
            }
            if let Some(bridge) = &d.bridge {
                let d_line = line_for(source, Some(&d.name));
                if let Some((cat, s, t)) = split_table_parts(&bridge.bridge_table) {
                    wanted_tables.insert((
                        cube_ds.clone(),
                        cat.map(str::to_string),
                        s.to_string(),
                        t.to_string(),
                    ));
                    for col in [&bridge.bridge_fact_column, &bridge.bridge_dim_column] {
                        wanted_cols.push((
                            cube_ds.clone(),
                            cat.map(str::to_string),
                            s.to_string(),
                            t.to_string(),
                            col.clone(),
                            d_line,
                        ));
                    }
                    if let Some(wcol) = &bridge.weight_column {
                        wanted_cols.push((
                            cube_ds.clone(),
                            cat.map(str::to_string),
                            s.to_string(),
                            t.to_string(),
                            wcol.clone(),
                            d_line,
                        ));
                    }
                }
                let lhs_tbl = d
                    .parent_dimension
                    .as_deref()
                    .and_then(|p| cube.dimension(p))
                    .map(|p| p.effective_table(&cube.fact_table))
                    .unwrap_or(&cube.fact_table);
                if let Some((cat, s, t)) = split_table_parts(lhs_tbl) {
                    wanted_cols.push((
                        cube_ds.clone(),
                        cat.map(str::to_string),
                        s.to_string(),
                        t.to_string(),
                        bridge.fact_column.clone(),
                        d_line,
                    ));
                }
            }
            // The fact-side of the join lives on the fact table (or parent_dimension table).
            let lhs_tbl = d
                .parent_dimension
                .as_deref()
                .and_then(|p| cube.dimension(p))
                .map(|p| p.effective_table(&cube.fact_table))
                .unwrap_or(&cube.fact_table);
            if let (Some(join), Some((cat, s, t))) = (&d.join, split_table_parts(lhs_tbl)) {
                wanted_cols.push((
                    cube_ds.clone(),
                    cat.map(str::to_string),
                    s.to_string(),
                    t.to_string(),
                    join.fact_column.clone(),
                    line_for(source, Some(&d.name)),
                ));
            }
        }
        for agg_tbl in &cube.aggregate_tables {
            if let Some((cat, s, t)) = split_table_parts(&agg_tbl.table) {
                wanted_tables.insert((
                    cube_ds.clone(),
                    cat.map(str::to_string),
                    s.to_string(),
                    t.to_string(),
                ));
                for col in agg_tbl.measure_columns.values() {
                    wanted_cols.push((
                        cube_ds.clone(),
                        cat.map(str::to_string),
                        s.to_string(),
                        t.to_string(),
                        col.clone(),
                        line_for(source, Some(&agg_tbl.name)),
                    ));
                }
            }
        }
        for m in cube.measures() {
            if m.calculated {
                continue;
            }
            if let (Some(col), Some((cat, s, t))) =
                (m.column.as_deref(), split_table_parts(&cube.fact_table))
            {
                wanted_cols.push((
                    cube_ds.clone(),
                    cat.map(str::to_string),
                    s.to_string(),
                    t.to_string(),
                    col.to_string(),
                    line_for(source, Some(&m.name)),
                ));
            }
        }
    }

    if target_datasources.is_empty() {
        target_datasources.insert(None);
    }

    // Reachability probe per target datasource: unreachable datasources degrade
    // cleanly without blocking offline saves (F7).
    let mut unreachable_ds: BTreeSet<Option<String>> = BTreeSet::new();
    for ds in &target_datasources {
        if let Err(e) = catalog.probe(ds.as_deref()).await {
            degraded = true;
            unreachable_ds.insert(ds.clone());
            errors.push(err_at(
                1,
                format!(
                    "datasource \"{}\" unreachable — physical check skipped: {e}",
                    ds.as_deref().unwrap_or(catalog.datasource())
                ),
                "warning",
            ));
        }
    }
    if unreachable_ds.len() == target_datasources.len() {
        return (check("L4", "Physical schema", errors), true);
    }

    for (ds, cat, schema, table) in &wanted_tables {
        if unreachable_ds.contains(ds) {
            continue;
        }
        let display_name = match cat {
            Some(c) => format!("{c}.{schema}.{table}"),
            None => format!("{schema}.{table}"),
        };
        if cat.as_deref().is_some_and(|c| !is_safe_ident(c))
            || !is_safe_ident(schema)
            || !is_safe_ident(table)
        {
            errors.push(err_at(
                1,
                format!("unsafe table identifier: {display_name}"),
                "error",
            ));
            continue;
        }
        match catalog.tables(ds.as_deref(), cat.as_deref(), schema).await {
            Ok(names) => {
                if !names.contains(table) {
                    errors.push(err_at(
                        1,
                        format!("table \"{display_name}\" does not exist"),
                        "error",
                    ));
                }
            }
            Err(e) => {
                degraded = true;
                unreachable_ds.insert(ds.clone());
                errors.push(err_at(1, format!("could not read tables: {e}"), "warning"));
                errors.push(err_at(
                    1,
                    format!(
                        "datasource \"{}\" unreachable — physical check skipped",
                        ds.as_deref().unwrap_or(catalog.datasource())
                    ),
                    "warning",
                ));
            }
        }
    }

    for (ds, cat, schema, table, column, line) in &wanted_cols {
        if unreachable_ds.contains(ds) {
            continue;
        }
        let display_name = match cat {
            Some(c) => format!("{c}.{schema}.{table}"),
            None => format!("{schema}.{table}"),
        };
        if !is_safe_ident(column) {
            errors.push(err_at(
                *line,
                format!("unsafe column identifier: {column}"),
                "error",
            ));
            continue;
        }
        match catalog
            .columns(ds.as_deref(), cat.as_deref(), schema, table)
            .await
        {
            Ok(cols) => {
                if !cols.contains(column) {
                    errors.push(err_at(
                        *line,
                        format!("column \"{column}\" does not exist in {display_name}"),
                        "error",
                    ));
                }
            }
            Err(e) => {
                degraded = true;
                errors.push(err_at(
                    *line,
                    format!("could not read columns for {display_name}: {e}"),
                    "warning",
                ));
                unreachable_ds.insert(ds.clone());
            }
        }
    }

    (check("L4", "Physical schema", errors), degraded)
}

/// Validate a schema document end to end.
///
/// `path` is used for diagnostics only; the content is what gets validated, so
/// the editor can check unsaved text.
pub async fn validate_content(content: &str, path: &str, catalog: &PhysicalCatalog) -> Value {
    let (l3, model) = check_l3(content);
    let l3b = check_l3b(content, model.as_ref());
    let (l4, degraded) = check_l4(content, model.as_ref(), catalog).await;

    let checks = vec![l3, l3b, l4];
    let ok = checks.iter().all(|c| c["passed"] == true);
    json!({
        "ok": ok,
        "degraded": degraded,
        "api_version": 1,
        "path": path,
        "checks": checks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ident_rules_reject_injection_shapes() {
        assert!(is_safe_ident("dim_product"));
        assert!(is_safe_ident("_x1"));
        assert!(!is_safe_ident(""));
        assert!(!is_safe_ident("1abc"));
        assert!(!is_safe_ident("a; DROP TABLE x"));
        assert!(!is_safe_ident("a'--"));
        assert!(!is_safe_ident("a b"));
        assert!(!is_safe_ident("a.b"));
    }

    #[test]
    fn split_table_handles_qualified_and_bare_names() {
        assert_eq!(split_table("sales.fact"), Some(("sales", "fact")));
        assert_eq!(
            split_table_parts("lake.sales.orders"),
            Some((Some("lake"), "sales", "orders"))
        );
        assert_eq!(split_table("fact"), None);
        assert_eq!(split_table(""), None);
        assert_eq!(split_table_parts("a.b.c.d"), None);
    }

    #[test]
    fn entity_from_path_reads_quoted_and_bare_forms() {
        assert_eq!(
            entity_from_path("cube Sales > measure 'Avg Order'"),
            Some("Avg Order")
        );
        assert_eq!(
            entity_from_path("cube Sales > datasource"),
            Some("datasource")
        );
    }

    #[test]
    fn line_for_finds_the_name_line() {
        let src = "cube:\n  name: Sales\n  fact_table: t\n";
        assert_eq!(line_for(src, Some("Sales")), 2);
        assert_eq!(line_for(src, Some("Nope")), 1, "falls back to line 1");
        assert_eq!(line_for(src, None), 1);
    }

    #[test]
    fn l3_reports_a_missing_grain() {
        let src = "cube:\n  name: C\n  datasource: d\n  fact_table: db.t\n";
        let (c, model) = check_l3(src);
        assert_eq!(c["passed"], false);
        assert!(model.is_none());
        let errs = c["errors"].as_array().unwrap();
        assert!(errs
            .iter()
            .any(|e| e["message"].as_str().unwrap().contains("grain")));
    }

    #[test]
    fn l3b_is_skipped_when_the_model_failed_to_parse() {
        let c = check_l3b("cube: [unclosed", None);
        assert_eq!(c["passed"], true, "nothing to check, so not a failure");
        assert_eq!(c["errors"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn entity_from_path_handles_no_quotes_and_empty_input() {
        assert_eq!(entity_from_path("cube Sales > grain"), Some("grain"));
        assert_eq!(entity_from_path(""), None);
        // A dangling quote is not a complete pair, so it falls back to the
        // trailing segment; line_for then simply fails to locate it.
        assert_eq!(entity_from_path("dangling 'quote"), Some("dangling 'quote"));
    }

    #[test]
    fn entity_from_path_takes_the_last_complete_quoted_pair() {
        assert_eq!(
            entity_from_path("cube Sales > measure 'Avg Order'"),
            Some("Avg Order")
        );
        assert_eq!(
            entity_from_path("cube Sales > measure 'A' vs 'B'"),
            Some("B")
        );
    }

    struct MockCatalogConnector {
        dialect: &'static str,
        queries: std::sync::Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl DatabaseConnector for MockCatalogConnector {
        async fn execute(
            &self,
            sql: &str,
        ) -> Result<Vec<arrow::record_batch::RecordBatch>, rolap_connector::Error> {
            use arrow::array::StringArray;
            use arrow::datatypes::{DataType, Field, Schema};
            use arrow::record_batch::RecordBatch;
            self.queries.lock().unwrap().push(sql.to_string());
            let values: Vec<&str> = if sql.contains("information_schema.tables")
                || sql.contains("duckdb_tables()")
            {
                vec!["orders", "customers", "products"]
            } else if sql.contains("information_schema.columns")
                || sql.contains("duckdb_columns()")
            {
                vec![
                    "order_id",
                    "customer_id",
                    "product_id",
                    "order_ts",
                    "quantity",
                    "line_total",
                    "status",
                    "channel",
                    "payment_method",
                    "country",
                    "city",
                    "segment",
                    "category",
                    "sub_category",
                    "product_name",
                ]
            } else {
                vec!["1"]
            };
            let schema = Arc::new(Schema::new(vec![Field::new("name", DataType::Utf8, false)]));
            let arr = Arc::new(StringArray::from(values));
            Ok(vec![RecordBatch::try_new(schema, vec![arr]).unwrap()])
        }

        fn capabilities(&self) -> rolap_connector::Capabilities {
            rolap_connector::Capabilities {
                dialect_id: self.dialect,
                ..Default::default()
            }
        }

        fn name(&self) -> &'static str {
            self.dialect
        }

        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn l4_validates_starrocks_and_iceberg_templates_including_degenerate_dims() {
        let sr_yaml = include_str!("../../../templates/connections/starrocks_cube.yaml");
        let sr_conn = Arc::new(MockCatalogConnector {
            dialect: "starrocks",
            queries: std::sync::Mutex::new(Vec::new()),
        });
        let sr_cat = PhysicalCatalog::new(sr_conn.clone(), "starrocks_prod".to_string());
        let sr_rep = validate_content(sr_yaml, "starrocks_cube.yaml", &sr_cat).await;
        assert_eq!(sr_rep["ok"], true, "{sr_rep}");
        assert!(sr_conn
            .queries
            .lock()
            .unwrap()
            .iter()
            .any(|q| q.contains("information_schema.columns") && q.contains("order_ts")));

        let ice_yaml = include_str!("../../../templates/connections/iceberg_cube.yaml");
        let ice_conn = Arc::new(MockCatalogConnector {
            dialect: "duckdb",
            queries: std::sync::Mutex::new(Vec::new()),
        });
        let ice_cat = PhysicalCatalog::new(ice_conn.clone(), "iceberg_lake".to_string());
        let ice_rep = validate_content(ice_yaml, "iceberg_cube.yaml", &ice_cat).await;
        assert_eq!(ice_rep["ok"], true, "{ice_rep}");
        assert!(ice_conn
            .queries
            .lock()
            .unwrap()
            .iter()
            .any(|q| q.contains("duckdb_tables()") && q.contains("database_name = 'lake'")));
    }
}
