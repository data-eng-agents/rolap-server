//! DAX AST -> OLAP-IR lowering (`ADR-0001`).
//!
//! Translates Power BI Tabular DAX queries (`SUMMARIZECOLUMNS`, `TOPN`, `FILTER`,
//! `CALCULATETABLE`, `TREATAS`, `ROW`, `DEFINE VAR/MEASURE`, `ORDER BY`) into
//! `rolap_ir::OlapIr` with role authorization & security predicate injection as
//! the outermost `OlapIr::Filter` node before relational lowering.

use std::collections::{BTreeMap, HashMap};

use rolap_ir::olap::{
    Axis, CalculatedMember, MemberRef, MemberSet, MemberSetKind, OlapIr,
};
use rolap_mdx::ast::{AxisName, OrderDirection};
use rolap_mdx::error::Span;
use rolap_semantic::rbac::{access, authorize_role, Access, UserPrincipal};
use rolap_semantic::{Cube, Dimension, Level, SemanticModel};

use crate::ast::*;

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum LowerDaxError {
    #[error("unknown cube '{0}'")]
    UnknownCube(String),
    #[error("access denied for role '{0}'")]
    AccessDenied(String),
    #[error("unknown column '{table}'[{column}]")]
    UnknownColumn { table: String, column: String },
    #[error("unknown measure '{0}'")]
    UnknownMeasure(String),
    #[error("unresolved DAX variable '{0}'")]
    UnresolvedVar(String),
    #[error("unsupported DAX construct: {0}")]
    Unsupported(String),
}

/// Output column metadata used by XMLA Tabular rowset encoder (`[Dim].[Level]`,
/// `"Alias"`, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaxOutputColumn {
    pub tabular_name: String,
    pub result_key: String,
    pub is_measure: bool,
}

#[derive(Debug, Clone)]
pub struct LoweredDax {
    pub ir: OlapIr,
    pub cube_name: String,
    pub effective_role: Option<String>,
    pub output_columns: Vec<DaxOutputColumn>,
    pub post_limit: Option<usize>,
    pub post_order_by: Vec<(String, bool)>,
}

struct LowerState<'a> {
    cube: &'a Cube,
    table_vars: HashMap<String, DaxTableExpr>,
    scalar_vars: HashMap<String, DaxExpr>,
    defined_measures: HashMap<String, DaxExpr>,
    calc_members: Vec<CalculatedMember>,
    calc_counter: usize,
    measure_refs: Vec<MemberSet>,
    output_columns: Vec<DaxOutputColumn>,
    group_cols: Vec<DaxColumnRef>,
    slicers: Vec<MemberSet>,
    dim_filters: Vec<(String, String)>, // (dim_name, "[Dim].[Lvl] op val")
    measure_filters: Vec<String>,       // "[Measures].[M] op val"
    top_n: Option<u32>,
    order_items: Vec<OrderByItem>,
}

pub fn lower_dax(
    query: &DaxQuery,
    model: &SemanticModel,
    principal: &UserPrincipal,
    requested_role: Option<&str>,
    cube_hint: Option<&str>,
) -> Result<LoweredDax, LowerDaxError> {
    let cube = select_cube(model, query, cube_hint)?;

    let effective_role = authorize_role(cube, principal, requested_role).map_err(|_| {
        LowerDaxError::AccessDenied(
            requested_role
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("<unauthorized>")
                .to_string(),
        )
    })?;

    let security_pred = match &effective_role {
        None => None,
        Some(role) => match access(cube, role) {
            Access::Unrestricted => None,
            Access::Restricted(pred) => Some(pred),
            Access::Deny => return Err(LowerDaxError::AccessDenied(role.clone())),
        },
    };

    let mut table_vars = HashMap::new();
    let mut scalar_vars = HashMap::new();
    let mut defined_measures = HashMap::new();
    for def in &query.defines {
        match def {
            DaxDefine::Var { name, value } => match value {
                DaxVarValue::Table(t) => {
                    table_vars.insert(name.to_ascii_lowercase(), t.clone());
                }
                DaxVarValue::Expr(e) => {
                    scalar_vars.insert(name.to_ascii_lowercase(), e.clone());
                }
            },
            DaxDefine::Measure { name, expr, .. } => {
                defined_measures.insert(name.to_ascii_lowercase(), expr.clone());
            }
        }
    }

    let mut st = LowerState {
        cube,
        table_vars,
        scalar_vars,
        defined_measures,
        calc_members: Vec::new(),
        calc_counter: 0,
        measure_refs: Vec::new(),
        output_columns: Vec::new(),
        group_cols: Vec::new(),
        slicers: Vec::new(),
        dim_filters: Vec::new(),
        measure_filters: Vec::new(),
        top_n: None,
        order_items: query.order_by.clone(),
    };

    st.eval_table(&query.evaluate, 0)?;

    // Ensure at least one measure is projected (Cube default_measure fallback
    // when DAX queries e.g. `EVALUATE VALUES('Store'[Country])`).
    if st.measure_refs.is_empty() {
        let def_m = cube.default_measure().ok_or_else(|| {
            LowerDaxError::Unsupported(format!("cube '{}' has no measures", cube.name))
        })?;
        st.measure_refs.push(explicit_measure_set(&def_m.name));
    }

    let col_set = if st.measure_refs.len() == 1 {
        st.measure_refs.remove(0)
    } else {
        MemberSet {
            kind: MemberSetKind::Tuple,
            dimension: None,
            hierarchy: None,
            level: None,
            member: None,
            children: st.measure_refs.clone(),
            top_n: None,
            measure: None,
            order_dir: None,
            filter_expr: None,
        }
    };

    // Build Rows axis from group_by columns + any row-level filters/sort/topn.
    let mut axes = vec![Axis {
        name: AxisName::Columns,
        set: col_set,
        non_empty: false,
        dimension_properties: Vec::new(),
    }];

    // Resolve group-by columns into dimension MemberSets + keep track of dimension-level filters.
    let mut group_dim_sets: Vec<(String, MemberSet)> = Vec::new();
    let mut group_order_cols: BTreeMap<String, (String, String)> = BTreeMap::new(); // col_lower -> (tabular_name, result_key)
    for col in &st.group_cols {
        let (dim, _hier, lvl) = resolve_dim_level(cube, col)?;
        let tabular_name = format!("{}[{}]", dim.name, lvl.name);
        let result_key = format!("{}.{}", dim.name, lvl.name);
        group_order_cols.insert(
            format!("{}[{}]", col.table, col.column).to_ascii_lowercase(),
            (tabular_name.clone(), result_key.clone()),
        );
        group_order_cols.insert(
            lvl.name.to_ascii_lowercase(),
            (tabular_name.clone(), result_key.clone()),
        );
        st.output_columns.push(DaxOutputColumn {
            tabular_name,
            result_key,
            is_measure: false,
        });
        let ms = MemberSet {
            kind: MemberSetKind::Members,
            dimension: Some(dim.name.clone()),
            hierarchy: None,
            level: Some(lvl.name.clone()),
            member: None,
            children: Vec::new(),
            top_n: None,
            measure: None,
            order_dir: None,
            filter_expr: None,
        };
        group_dim_sets.push((dim.name.clone(), ms));
    }
    // Place measures after group-by columns in tabular output convention.
    let mut ordered_outputs = Vec::with_capacity(st.output_columns.len());
    for col in st.output_columns.iter().filter(|c| !c.is_measure) {
        ordered_outputs.push(col.clone());
    }
    for col in st.output_columns.iter().filter(|c| c.is_measure) {
        ordered_outputs.push(col.clone());
    }
    st.output_columns = ordered_outputs;

    // Determine sort measure vs post-sort column.
    let mut sort_measure: Option<(String, OrderDirection)> = None;
    let mut post_order_by = Vec::new();
    for item in &st.order_items {
        if let Some(m_unique) = st.extract_order_measure(&item.expr) {
            let dir = if item.asc {
                OrderDirection::Asc
            } else {
                OrderDirection::Desc
            };
            if sort_measure.is_none() {
                sort_measure = Some((m_unique, dir));
            }
        } else if let DaxExpr::ColumnRef(c) = &item.expr {
            if let Ok((dim, _h, lvl)) = resolve_dim_level(cube, c) {
                post_order_by.push((format!("{}.{}", dim.name, lvl.name), item.asc));
            }
        } else if let DaxExpr::MeasureRef(alias) = &item.expr {
            if let Some(col) = st
                .output_columns
                .iter()
                .find(|c| c.tabular_name.eq_ignore_ascii_case(alias))
            {
                post_order_by.push((col.result_key.clone(), item.asc));
            }
        }
    }

    // Apply dimension filters not on grouped dimensions to slicer, or wrap matching axis set.
    let mut ungrouped_filters = Vec::new();
    for (dim_name, expr_str) in &st.dim_filters {
        if let Some((_, existing_set)) = group_dim_sets.iter_mut().find(|(d, _)| d == dim_name) {
            let inner = existing_set.clone();
            *existing_set = MemberSet {
                kind: MemberSetKind::Filter,
                dimension: Some(dim_name.clone()),
                hierarchy: None,
                level: None,
                member: None,
                children: vec![inner],
                top_n: None,
                measure: None,
                order_dir: None,
                filter_expr: Some(expr_str.clone()),
            };
        } else {
            ungrouped_filters.push((dim_name.clone(), expr_str.clone()));
        }
    }

    if !group_dim_sets.is_empty() {
        let mut row_set = if group_dim_sets.len() == 1 {
            group_dim_sets.remove(0).1
        } else {
            MemberSet {
                kind: MemberSetKind::CrossJoin,
                dimension: None,
                hierarchy: None,
                level: None,
                member: None,
                children: group_dim_sets.into_iter().map(|(_, s)| s).collect(),
                top_n: None,
                measure: None,
                order_dir: None,
                filter_expr: None,
            }
        };

        for mf in &st.measure_filters {
            row_set = MemberSet {
                kind: MemberSetKind::Filter,
                dimension: None,
                hierarchy: None,
                level: None,
                member: None,
                children: vec![row_set],
                top_n: None,
                measure: None,
                order_dir: None,
                filter_expr: Some(mf.clone()),
            };
        }

        if let Some((m_unique, dir)) = &sort_measure {
            row_set = MemberSet {
                kind: MemberSetKind::Order,
                dimension: None,
                hierarchy: None,
                level: None,
                member: None,
                children: vec![row_set],
                top_n: None,
                measure: Some(m_unique.clone()),
                order_dir: Some(*dir),
                filter_expr: None,
            };
        }

        if let Some(n) = st.top_n {
            let top_measure = sort_measure
                .as_ref()
                .map(|(m, _)| m.clone())
                .or_else(|| first_measure_unique(&st.measure_refs))
                .or_else(|| {
                    cube.default_measure()
                        .map(|m| format!("[Measures].[{}]", m.name))
                });
            if let Some(m_unique) = top_measure {
                row_set = MemberSet {
                    kind: MemberSetKind::TopCount,
                    dimension: None,
                    hierarchy: None,
                    level: None,
                    member: None,
                    children: vec![row_set],
                    top_n: Some(n),
                    measure: Some(m_unique),
                    order_dir: None,
                    filter_expr: None,
                };
            }
        }

        axes.push(Axis {
            name: AxisName::Rows,
            set: row_set,
            non_empty: false,
            dimension_properties: Vec::new(),
        });
    }

    for (dim_name, expr_str) in ungrouped_filters {
        let base_members = MemberSet {
            kind: MemberSetKind::Explicit,
            dimension: Some(dim_name.clone()),
            hierarchy: None,
            level: None,
            member: Some(MemberRef {
                unique_name: format!("[{dim_name}].[All {dim_name}s]"),
                dimension: Some(dim_name.clone()),
                name: format!("All {dim_name}s"),
                span: Span::new(0, 0, 0, 0),
            }),
            children: Vec::new(),
            top_n: None,
            measure: None,
            order_dir: None,
            filter_expr: None,
        };
        st.slicers.push(MemberSet {
            kind: MemberSetKind::Filter,
            dimension: Some(dim_name),
            hierarchy: None,
            level: None,
            member: None,
            children: vec![base_members],
            top_n: None,
            measure: None,
            order_dir: None,
            filter_expr: Some(expr_str),
        });
    }

    let mut ir = OlapIr::Project {
        source: Box::new(OlapIr::CubeScan {
            cube: cube.name.clone(),
            role: effective_role.clone(),
        }),
        axes,
        cell_properties: Vec::new(),
    };

    if !st.slicers.is_empty() {
        let slicer = if st.slicers.len() == 1 {
            st.slicers.remove(0)
        } else {
            MemberSet {
                kind: MemberSetKind::Tuple,
                dimension: None,
                hierarchy: None,
                level: None,
                member: None,
                children: st.slicers,
                top_n: None,
                measure: None,
                order_dir: None,
                filter_expr: None,
            }
        };
        ir = OlapIr::Slice {
            source: Box::new(ir),
            slicer,
        };
    }

    if !st.calc_members.is_empty() {
        ir = OlapIr::With {
            members: st.calc_members,
            body: Box::new(ir),
        };
    }

    // ADR-0001: Security Filter MUST be outermost.
    if let Some(predicate) = security_pred {
        ir = OlapIr::Filter {
            source: Box::new(ir),
            predicate,
        };
    }

    Ok(LoweredDax {
        ir,
        cube_name: cube.name.clone(),
        effective_role,
        output_columns: st.output_columns,
        post_limit: st.top_n.map(|n| n as usize),
        post_order_by,
    })
}

impl<'a> LowerState<'a> {
    fn eval_table(&mut self, table: &DaxTableExpr, depth: usize) -> Result<(), LowerDaxError> {
        if depth > 32 {
            return Err(LowerDaxError::Unsupported(
                "cyclic DAX variable reference".to_string(),
            ));
        }
        match table {
            DaxTableExpr::VarRef(name) => {
                let resolved = self
                    .table_vars
                    .get(&name.to_ascii_lowercase())
                    .cloned()
                    .ok_or_else(|| LowerDaxError::UnresolvedVar(name.clone()))?;
                self.eval_table(&resolved, depth + 1)
            }
            DaxTableExpr::SummarizeColumns {
                group_by,
                filters,
                projections,
            } => {
                for col in group_by {
                    if !self.group_cols.contains(col) {
                        self.group_cols.push(col.clone());
                    }
                }
                for f in filters {
                    self.apply_filter_table(f, depth + 1)?;
                }
                for (alias, expr) in projections {
                    let unique = self.lower_projection_expr(alias, expr)?;
                    let m_name = strip_measures_prefix(&unique);
                    self.measure_refs.push(explicit_measure_set(&m_name));
                    self.output_columns.push(DaxOutputColumn {
                        tabular_name: alias.clone(),
                        result_key: m_name,
                        is_measure: true,
                    });
                }
                Ok(())
            }
            DaxTableExpr::Row { projections } => {
                for (alias, expr) in projections {
                    let unique = self.lower_projection_expr(alias, expr)?;
                    let m_name = strip_measures_prefix(&unique);
                    self.measure_refs.push(explicit_measure_set(&m_name));
                    self.output_columns.push(DaxOutputColumn {
                        tabular_name: alias.clone(),
                        result_key: m_name,
                        is_measure: true,
                    });
                }
                Ok(())
            }
            DaxTableExpr::TopN {
                count,
                table,
                order_by,
            } => {
                self.top_n = Some(self.top_n.map_or(*count, |cur| cur.min(*count)));
                if !order_by.is_empty() {
                    let mut combined = order_by.clone();
                    combined.extend(self.order_items.drain(..));
                    self.order_items = combined;
                }
                self.eval_table(table, depth + 1)
            }
            DaxTableExpr::Filter { table, condition } => {
                self.eval_table(table, depth + 1)?;
                self.apply_scalar_filter(condition)
            }
            DaxTableExpr::Calculatetable { table, filters } => {
                for f in filters {
                    self.apply_filter_table(f, depth + 1)?;
                }
                self.eval_table(table, depth + 1)
            }
            DaxTableExpr::KeepFilters { inner } => self.eval_table(inner, depth + 1),
            DaxTableExpr::ColumnValues(col) => {
                if !self.group_cols.contains(col) {
                    self.group_cols.push(col.clone());
                }
                Ok(())
            }
            DaxTableExpr::TableRef(name) => {
                let Some(cube_m) = self.cube.default_measure() else {
                    return Err(LowerDaxError::Unsupported(format!(
                        "table '{name}' has no measures"
                    )));
                };
                self.measure_refs.push(explicit_measure_set(&cube_m.name));
                self.output_columns.push(DaxOutputColumn {
                    tabular_name: format!("{}[{}]", self.cube.name, cube_m.name),
                    result_key: cube_m.name.clone(),
                    is_measure: true,
                });
                Ok(())
            }
            DaxTableExpr::TreatAs { values, target } => self.apply_treatas(values, target),
            DaxTableExpr::FilterPredicate(expr) => self.apply_scalar_filter(expr),
            DaxTableExpr::TableConstructor(_) => Err(LowerDaxError::Unsupported(
                "bare table constructor cannot be evaluated at top level".to_string(),
            )),
        }
    }

    fn apply_filter_table(
        &mut self,
        filter: &DaxTableExpr,
        depth: usize,
    ) -> Result<(), LowerDaxError> {
        if depth > 32 {
            return Err(LowerDaxError::Unsupported(
                "cyclic DAX filter variable".to_string(),
            ));
        }
        match filter {
            DaxTableExpr::VarRef(name) => {
                let resolved = self
                    .table_vars
                    .get(&name.to_ascii_lowercase())
                    .cloned()
                    .ok_or_else(|| LowerDaxError::UnresolvedVar(name.clone()))?;
                self.apply_filter_table(&resolved, depth + 1)
            }
            DaxTableExpr::TreatAs { values, target } => self.apply_treatas(values, target),
            DaxTableExpr::KeepFilters { inner } => self.apply_filter_table(inner, depth + 1),
            DaxTableExpr::FilterPredicate(expr) => self.apply_scalar_filter(expr),
            DaxTableExpr::Filter { table: _, condition } => self.apply_scalar_filter(condition),
            DaxTableExpr::TableRef(_) => Ok(()),
            DaxTableExpr::Calculatetable { table, filters } => {
                self.apply_filter_table(table, depth + 1)?;
                for f in filters {
                    self.apply_filter_table(f, depth + 1)?;
                }
                Ok(())
            }
            other => Err(LowerDaxError::Unsupported(format!(
                "unsupported filter expression in DAX query: {other:?}"
            ))),
        }
    }

    fn apply_treatas(
        &mut self,
        values: &[DaxExpr],
        target: &DaxColumnRef,
    ) -> Result<(), LowerDaxError> {
        let (dim, hier, lvl) = resolve_dim_level(self.cube, target)?;
        let mut members = Vec::with_capacity(values.len());
        for val in values {
            let lit = expr_to_member_segment(val)?;
            let hier_part = hier
                .map(|h| format!("[{h}]."))
                .unwrap_or_else(|| format!("[{}].", lvl.name));
            let unique_name = format!("[{}].{hier_part}[{lit}]", dim.name);
            members.push(MemberSet {
                kind: MemberSetKind::Explicit,
                dimension: Some(dim.name.clone()),
                hierarchy: None,
                level: None,
                member: Some(MemberRef {
                    unique_name,
                    dimension: Some(dim.name.clone()),
                    name: lit,
                    span: Span::new(0, 0, 0, 0),
                }),
                children: Vec::new(),
                top_n: None,
                measure: None,
                order_dir: None,
                filter_expr: None,
            });
        }
        if members.is_empty() {
            return Ok(());
        }
        let set = if members.len() == 1 {
            members.remove(0)
        } else {
            MemberSet {
                kind: MemberSetKind::Tuple,
                dimension: None,
                hierarchy: None,
                level: None,
                member: None,
                children: members,
                top_n: None,
                measure: None,
                order_dir: None,
                filter_expr: None,
            }
        };
        self.slicers.push(set);
        Ok(())
    }

    fn apply_scalar_filter(&mut self, expr: &DaxExpr) -> Result<(), LowerDaxError> {
        match expr {
            DaxExpr::Bin {
                left,
                op: DaxBinOp::And,
                right,
            } => {
                self.apply_scalar_filter(left)?;
                self.apply_scalar_filter(right)
            }
            DaxExpr::Call { name, args } if name.eq_ignore_ascii_case("KEEPFILTERS") => {
                for a in args {
                    self.apply_scalar_filter(a)?;
                }
                Ok(())
            }
            DaxExpr::Call { name, args } if name.eq_ignore_ascii_case("AND") && args.len() == 2 => {
                self.apply_scalar_filter(&args[0])?;
                self.apply_scalar_filter(&args[1])
            }
            DaxExpr::In { lhs, rhs } => {
                let DaxExpr::ColumnRef(col) = lhs.as_ref() else {
                    return Err(LowerDaxError::Unsupported(
                        "DAX IN filter requires a 'Dim'[Level] column on the LHS".to_string(),
                    ));
                };
                self.apply_treatas(rhs, col)
            }
            DaxExpr::Bin { left, op, right } => {
                let op_str = match op {
                    DaxBinOp::Eq => "=",
                    DaxBinOp::Neq => "<>",
                    DaxBinOp::Lt => "<",
                    DaxBinOp::LtEq => "<=",
                    DaxBinOp::Gt => ">",
                    DaxBinOp::GtEq => ">=",
                    other => {
                        return Err(LowerDaxError::Unsupported(format!(
                            "unsupported operator {other:?} in DAX filter"
                        )))
                    }
                };
                let rhs_lit = expr_to_filter_literal(right)?;
                match left.as_ref() {
                    DaxExpr::ColumnRef(col) => {
                        let (dim, _h, lvl) = resolve_dim_level(self.cube, col)?;
                        self.dim_filters.push((
                            dim.name.clone(),
                            format!("[{}].[{}] {} {}", dim.name, lvl.name, op_str, rhs_lit),
                        ));
                        Ok(())
                    }
                    DaxExpr::MeasureRef(mname) => {
                        let resolved = self.resolve_measure_unique_name(mname)?;
                        self.measure_filters
                            .push(format!("{resolved} {op_str} {rhs_lit}"));
                        Ok(())
                    }
                    _ => Err(LowerDaxError::Unsupported(
                        "DAX filter LHS must reference a column or measure".to_string(),
                    )),
                }
            }
            other => Err(LowerDaxError::Unsupported(format!(
                "unsupported filter predicate shape: {other:?}"
            ))),
        }
    }

    fn lower_projection_expr(
        &mut self,
        alias: &str,
        expr: &DaxExpr,
    ) -> Result<String, LowerDaxError> {
        match expr {
            DaxExpr::MeasureRef(name) => self.resolve_measure_unique_name(name),
            DaxExpr::ColumnRef(col) if self.cube.measure(&col.column).is_some() => {
                Ok(format!("[Measures].[{}]", col.column))
            }
            other => {
                let mdx_expr = self.to_mdx_expr(other, 0)?;
                let synth_name = if self.cube.measure(alias).is_some() {
                    self.calc_counter += 1;
                    format!("{alias}_{}", self.calc_counter)
                } else {
                    alias.to_string()
                };
                let unique = format!("[Measures].[{synth_name}]");
                self.calc_members.push(CalculatedMember {
                    name: unique.clone(),
                    expression: mdx_expr,
                    format_string: None,
                });
                Ok(unique)
            }
        }
    }

    fn resolve_measure_unique_name(&mut self, name: &str) -> Result<String, LowerDaxError> {
        if let Some(m) = self.cube.measure(name) {
            return Ok(format!("[Measures].[{}]", m.name));
        }
        let lower = name.to_ascii_lowercase();
        if let Some(def_expr) = self.defined_measures.get(&lower).cloned() {
            if let Some(existing) = self
                .calc_members
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&format!("[Measures].[{name}]")))
            {
                return Ok(existing.name.clone());
            }
            let mdx_expr = self.to_mdx_expr(&def_expr, 0)?;
            let unique = format!("[Measures].[{name}]");
            self.calc_members.push(CalculatedMember {
                name: unique.clone(),
                expression: mdx_expr,
                format_string: None,
            });
            return Ok(unique);
        }
        Err(LowerDaxError::UnknownMeasure(name.to_string()))
    }

    fn to_mdx_expr(&mut self, expr: &DaxExpr, depth: usize) -> Result<String, LowerDaxError> {
        if depth > 32 {
            return Err(LowerDaxError::Unsupported(
                "cyclic DAX scalar expression".to_string(),
            ));
        }
        match expr {
            DaxExpr::Num(n) => Ok(n.to_string()),
            DaxExpr::Str(s) => Ok(format!("'{}'", s.replace('\'', "''"))),
            DaxExpr::Bool(b) => Ok(if *b { "1" } else { "0" }.to_string()),
            DaxExpr::MeasureRef(m) => self.resolve_measure_unique_name(m),
            DaxExpr::VarRef(v) => {
                let inner = self
                    .scalar_vars
                    .get(&v.to_ascii_lowercase())
                    .cloned()
                    .ok_or_else(|| LowerDaxError::UnresolvedVar(v.clone()))?;
                self.to_mdx_expr(&inner, depth + 1)
            }
            DaxExpr::ColumnRef(c) => {
                if let Some(m) = self.cube.measure(&c.column) {
                    Ok(format!("[Measures].[{}]", m.name))
                } else {
                    Err(LowerDaxError::UnknownMeasure(format!(
                        "'{}'[{}]",
                        c.table, c.column
                    )))
                }
            }
            DaxExpr::UnaryNeg(inner) => {
                let s = self.to_mdx_expr(inner, depth + 1)?;
                Ok(format!("(0 - ({s}))"))
            }
            DaxExpr::Bin { left, op, right } => {
                let l = self.to_mdx_expr(left, depth + 1)?;
                let r = self.to_mdx_expr(right, depth + 1)?;
                let sym = match op {
                    DaxBinOp::Add => "+",
                    DaxBinOp::Sub => "-",
                    DaxBinOp::Mul => "*",
                    DaxBinOp::Div => "/",
                    other => {
                        return Err(LowerDaxError::Unsupported(format!(
                            "operator {other:?} unsupported in calculated measure expression"
                        )))
                    }
                };
                Ok(format!("({l} {sym} {r})"))
            }
            DaxExpr::Call { name, args } => {
                let u = name.to_ascii_uppercase();
                match u.as_str() {
                    "DIVIDE" if args.len() >= 2 => {
                        let num = self.to_mdx_expr(&args[0], depth + 1)?;
                        let den = self.to_mdx_expr(&args[1], depth + 1)?;
                        Ok(format!("(({num}) / ({den}))"))
                    }
                    "SUM" | "SUMX" | "CALCULATE" if !args.is_empty() => {
                        self.to_mdx_expr(&args[0], depth + 1)
                    }
                    "TOTALYTD" | "YTD" if !args.is_empty() => {
                        let m = self.to_mdx_expr(&args[0], depth + 1)?;
                        Ok(format!("YTD({m})"))
                    }
                    "TOTALQTD" | "QTD" if !args.is_empty() => {
                        let m = self.to_mdx_expr(&args[0], depth + 1)?;
                        Ok(format!("QTD({m})"))
                    }
                    "TOTALMTD" | "MTD" if !args.is_empty() => {
                        let m = self.to_mdx_expr(&args[0], depth + 1)?;
                        Ok(format!("MTD({m})"))
                    }
                    "SAMEPERIODLASTYEAR" if !args.is_empty() => {
                        let m = self.to_mdx_expr(&args[0], depth + 1)?;
                        Ok(format!("ParallelPeriod([Time].[Quarter], 1, {m})"))
                    }
                    other => Err(LowerDaxError::Unsupported(format!(
                        "unsupported DAX function '{other}()'"
                    ))),
                }
            }
            DaxExpr::UnaryNot(_) | DaxExpr::In { .. } => Err(LowerDaxError::Unsupported(
                "boolean operators unsupported inside scalar projection".to_string(),
            )),
        }
    }

    fn extract_order_measure(&self, expr: &DaxExpr) -> Option<String> {
        match expr {
            DaxExpr::MeasureRef(name) => {
                if let Some(col) = self
                    .output_columns
                    .iter()
                    .find(|c| c.is_measure && c.tabular_name.eq_ignore_ascii_case(name))
                {
                    return Some(format!("[Measures].[{}]", col.result_key));
                }
                self.cube
                    .measure(name)
                    .map(|m| format!("[Measures].[{}]", m.name))
            }
            _ => None,
        }
    }
}

fn select_cube<'a>(
    model: &'a SemanticModel,
    query: &DaxQuery,
    cube_hint: Option<&str>,
) -> Result<&'a Cube, LowerDaxError> {
    if let Some(hint) = cube_hint.map(str::trim).filter(|s| !s.is_empty()) {
        return model
            .cube(hint)
            .ok_or_else(|| LowerDaxError::UnknownCube(hint.to_string()));
    }
    if let DaxTableExpr::TableRef(name) = &query.evaluate {
        if let Some(c) = model.cube(name) {
            return Ok(c);
        }
    }
    model
        .cubes()
        .first()
        .ok_or_else(|| LowerDaxError::UnknownCube("no cubes in semantic model".to_string()))
}

fn resolve_dim_level<'a>(
    cube: &'a Cube,
    col: &DaxColumnRef,
) -> Result<(&'a Dimension, Option<&'a str>, &'a Level), LowerDaxError> {
    for dim in &cube.dimensions {
        let table_matches = dim.name.eq_ignore_ascii_case(&col.table)
            || dim
                .effective_table(&cube.fact_table)
                .eq_ignore_ascii_case(&col.table)
            || cube.name.eq_ignore_ascii_case(&col.table);
        if !table_matches {
            continue;
        }
        for hier in &dim.hierarchies {
            if let Some(lvl) = hier
                .levels
                .iter()
                .find(|l| l.name.eq_ignore_ascii_case(&col.column) || l.column.eq_ignore_ascii_case(&col.column))
            {
                let h_name = if dim.hierarchies.len() > 1 {
                    Some(hier.name.as_str())
                } else {
                    None
                };
                return Ok((dim, h_name, lvl));
            }
        }
    }
    Err(LowerDaxError::UnknownColumn {
        table: col.table.clone(),
        column: col.column.clone(),
    })
}

fn explicit_measure_set(name: &str) -> MemberSet {
    MemberSet {
        kind: MemberSetKind::Explicit,
        dimension: Some("Measures".to_string()),
        hierarchy: None,
        level: None,
        member: Some(MemberRef {
            unique_name: format!("[Measures].[{name}]"),
            dimension: Some("Measures".to_string()),
            name: name.to_string(),
            span: Span::new(0, 0, 0, 0),
        }),
        children: Vec::new(),
        top_n: None,
        measure: None,
        order_dir: None,
        filter_expr: None,
    }
}

fn strip_measures_prefix(unique: &str) -> String {
    unique
        .trim_start_matches("[Measures].[")
        .trim_end_matches(']')
        .to_string()
}

fn first_measure_unique(sets: &[MemberSet]) -> Option<String> {
    sets.iter()
        .find_map(|s| s.member.as_ref().map(|m| m.unique_name.clone()))
}

fn expr_to_member_segment(expr: &DaxExpr) -> Result<String, LowerDaxError> {
    match expr {
        DaxExpr::Str(s) => Ok(s.clone()),
        DaxExpr::Num(n) => Ok(n.to_string()),
        DaxExpr::Bool(b) => Ok(b.to_string()),
        other => Err(LowerDaxError::Unsupported(format!(
            "TREATAS element must be a literal value, got {other:?}"
        ))),
    }
}

fn expr_to_filter_literal(expr: &DaxExpr) -> Result<String, LowerDaxError> {
    match expr {
        DaxExpr::Str(s) => Ok(format!("'{}'", s.replace('\'', "''"))),
        DaxExpr::Num(n) => Ok(n.to_string()),
        DaxExpr::Bool(b) => Ok(b.to_string()),
        other => Err(LowerDaxError::Unsupported(format!(
            "filter RHS must be a literal, got {other:?}"
        ))),
    }
}
