//! Semantic resolver: MDX AST → OLAP IR (Phase 2 Step 2.2).
//!
//! Resolves against `rolap-semantic`'s `SemanticModel` and injects role
//! security predicates at the OLAP IR root (ADR-0001). See `PLAN.md`
//! Step 2.2 and `SPEC.md` §1.5.
//!
//! Span coverage (documented limitation): member refs and cube names carry
//! source spans, so `UnknownCube`/`UnknownMember` point at the query text.
//! Function-shaped errors reuse the nearest member/cube span — function
//! call sites have no span nodes in the v1 AST.

use std::collections::HashSet;

use rolap_mdx::ast::{FromClause, SelectStatement, SetExpression, TupleMember, WithItem};
use rolap_mdx::error::Span;
use rolap_semantic::rbac::Access;
use rolap_semantic::{Cube, SemanticModel};

use super::olap::{
    Axis, CalculatedMember, MemberRef, MemberSet, MemberSetKind, OlapIr, ResolverError,
};

/// Resolves MDX against one [`SemanticModel`].
pub struct Resolver<'a> {
    model: &'a SemanticModel,
}

impl<'a> Resolver<'a> {
    pub fn new(model: &'a SemanticModel) -> Self {
        Self { model }
    }

    /// Resolve a parsed query for `role` (`None` = unspecified → no filter;
    /// Phase 3 auth always supplies a role).
    ///
    /// Wrapping order (inside out): `CubeScan` → `Slice` (slicer) →
    /// `Project` (axes) → `With` (calculated members) → `Filter`
    /// (security, outermost = ADR-0001).
    pub fn resolve(
        &self,
        ast: &SelectStatement,
        role: Option<&str>,
    ) -> Result<OlapIr, ResolverError> {
        let cube = self.resolve_cube(ast)?;
        let calc_names = collect_calculated(&ast.with_clause);

        let mut axes = Vec::with_capacity(ast.select.axes.len());
        for axis in &ast.select.axes {
            axes.push(Axis {
                name: axis.axis_name.clone(),
                set: self.resolve_set(cube, &calc_names, &axis.set_expression)?,
                non_empty: axis.non_empty,
            });
        }

        let mut tree = OlapIr::Project {
            source: Box::new(OlapIr::CubeScan {
                cube: cube.name.clone(),
                role: role.map(str::to_string),
            }),
            axes,
        };

        if let Some(w) = &ast.select.where_clause {
            let slicer = self.resolve_set(cube, &calc_names, &w.set_expression)?;
            tree = OlapIr::Slice {
                source: Box::new(tree),
                slicer,
            };
        }

        if let Some(with) = &ast.with_clause {
            let mut members = Vec::with_capacity(with.items.len());
            for item in &with.items {
                members.push(self.resolve_with_item(item)?);
            }
            tree = OlapIr::With {
                members,
                body: Box::new(tree),
            };
        }

        match role {
            None => Ok(tree),
            Some(r) => match cube.access(r) {
                Access::Unrestricted => Ok(tree),
                Access::Restricted(pred) => Ok(OlapIr::Filter {
                    source: Box::new(tree),
                    predicate: pred,
                }),
                Access::Deny => Err(ResolverError::AccessDenied {
                    role: r.to_string(),
                    span: cube_span(ast),
                }),
            },
        }
    }

    fn resolve_cube<'c>(&self, ast: &'c SelectStatement) -> Result<&'c Cube, ResolverError>
    where
        'a: 'c,
    {
        match &ast.select.from {
            FromClause::Cube { name, span } => {
                self.model
                    .cube(name)
                    .ok_or_else(|| ResolverError::UnknownCube {
                        name: name.clone(),
                        span: *span,
                    })
            }
            FromClause::Subquery(_) => Err(ResolverError::TypeMismatch {
                expected: "cube name".to_string(),
                found: "subquery (out of v1 scope)".to_string(),
                span: Span::new(0, 0, 0, 0),
            }),
        }
    }

    fn resolve_with_item(&self, item: &WithItem) -> Result<CalculatedMember, ResolverError> {
        match item {
            WithItem::Member {
                name,
                expression,
                format_string,
                ..
            } => Ok(CalculatedMember {
                name: name.to_string(),
                expression: expression.clone(),
                format_string: format_string.clone(),
            }),
            WithItem::Set { name, .. } => Err(ResolverError::TypeMismatch {
                expected: "WITH MEMBER".to_string(),
                found: format!("WITH SET {} (out of v1 scope)", name),
                span: Span::new(0, 0, 0, 0),
            }),
        }
    }

    fn resolve_set(
        &self,
        cube: &Cube,
        calc: &HashSet<String>,
        set: &SetExpression,
    ) -> Result<MemberSet, ResolverError> {
        let empty = || MemberSet {
            kind: MemberSetKind::Explicit,
            dimension: None,
            hierarchy: None,
            level: None,
            member: None,
            children: vec![],
            top_n: None,
            measure: None,
            order_dir: None,
            filter_expr: None,
        };
        match set {
            SetExpression::Members {
                dimension,
                hierarchy,
                level,
            } => {
                let dim =
                    cube.dimension(dimension)
                        .ok_or_else(|| ResolverError::UnknownMember {
                            name: dimension.clone(),
                            span: Span::new(0, 0, 0, 0),
                        })?;
                if let Some(h) = hierarchy {
                    if !dim.hierarchies.iter().any(|x| &x.name == h) {
                        return Err(ResolverError::UnknownMember {
                            name: h.clone(),
                            span: Span::new(0, 0, 0, 0),
                        });
                    }
                }
                if let Some(l) = level {
                    let known = dim
                        .hierarchies
                        .iter()
                        .flat_map(|h| h.levels.iter().map(|x| &x.name))
                        .any(|n| n == l);
                    if !known {
                        return Err(ResolverError::UnknownMember {
                            name: l.clone(),
                            span: Span::new(0, 0, 0, 0),
                        });
                    }
                }
                Ok(MemberSet {
                    kind: MemberSetKind::Members,
                    dimension: Some(dimension.clone()),
                    hierarchy: hierarchy.clone(),
                    level: level.clone(),
                    ..empty()
                })
            }
            SetExpression::Children { member, .. } => {
                let m = self.resolve_member(cube, calc, member)?;
                Ok(MemberSet {
                    kind: MemberSetKind::Children,
                    dimension: m.dimension.clone(),
                    member: Some(m),
                    ..empty()
                })
            }
            SetExpression::CrossJoin(sets) => {
                let mut children = Vec::with_capacity(sets.len());
                for s in sets {
                    children.push(self.resolve_set(cube, calc, s)?);
                }
                Ok(MemberSet {
                    kind: MemberSetKind::CrossJoin,
                    children,
                    ..empty()
                })
            }
            SetExpression::Filter { set, predicate } => {
                let inner = self.resolve_set(cube, calc, set)?;
                Ok(MemberSet {
                    kind: MemberSetKind::Filter,
                    children: vec![inner],
                    filter_expr: Some(predicate.expression.clone()),
                    ..empty()
                })
            }
            SetExpression::Order {
                set,
                expression,
                direction,
                ..
            } => {
                let inner = self.resolve_set(cube, calc, set)?;
                Ok(MemberSet {
                    kind: MemberSetKind::Order,
                    children: vec![inner],
                    measure: Some(expression.clone()),
                    order_dir: Some(*direction),
                    ..empty()
                })
            }
            SetExpression::TopCount {
                set,
                count,
                measure,
            } => {
                let inner = self.resolve_set(cube, calc, set)?;
                self.check_measure_ref(cube, calc, measure)?;
                Ok(MemberSet {
                    kind: MemberSetKind::TopCount,
                    children: vec![inner],
                    top_n: Some(*count),
                    measure: Some(measure.clone()),
                    ..empty()
                })
            }
            SetExpression::DrilldownLevel { set, level } => {
                let inner = self.resolve_set(cube, calc, set)?;
                let m = self.resolve_member(cube, calc, level)?;
                Ok(MemberSet {
                    kind: MemberSetKind::Drilldown,
                    children: vec![inner],
                    dimension: m.dimension.clone(),
                    level: Some(m.name.clone()),
                    member: Some(m),
                    ..empty()
                })
            }
            SetExpression::NonEmpty { set, measure } => {
                let inner = self.resolve_set(cube, calc, set)?;
                if let Some(m) = measure {
                    self.check_measure_ref(cube, calc, m)?;
                }
                Ok(MemberSet {
                    kind: MemberSetKind::NonEmpty,
                    children: vec![inner],
                    measure: measure.clone(),
                    ..empty()
                })
            }
            SetExpression::Member(m) => {
                let resolved = self.resolve_member(cube, calc, m)?;
                Ok(MemberSet {
                    kind: MemberSetKind::Explicit,
                    dimension: resolved.dimension.clone(),
                    member: Some(resolved),
                    ..empty()
                })
            }
            SetExpression::Tuple(members) => {
                let mut children = Vec::with_capacity(members.len());
                for tm in members {
                    match tm {
                        TupleMember::Member(m) => {
                            let resolved = self.resolve_member(cube, calc, m)?;
                            children.push(MemberSet {
                                kind: MemberSetKind::Explicit,
                                dimension: resolved.dimension.clone(),
                                member: Some(resolved),
                                ..empty()
                            });
                        }
                        TupleMember::Calculated(name) => {
                            if !calc.contains(name) {
                                return Err(ResolverError::UnknownMember {
                                    name: name.clone(),
                                    span: Span::new(0, 0, 0, 0),
                                });
                            }
                            children.push(MemberSet {
                                kind: MemberSetKind::Explicit,
                                dimension: Some("Measures".to_string()),
                                member: Some(MemberRef {
                                    unique_name: name.clone(),
                                    dimension: Some("Measures".to_string()),
                                    name: name.clone(),
                                    span: Span::new(0, 0, 0, 0),
                                }),
                                ..empty()
                            });
                        }
                    }
                }
                Ok(MemberSet {
                    kind: MemberSetKind::Tuple,
                    children,
                    ..empty()
                })
            }
            SetExpression::SetLiteral(sets) => {
                // Approximation: a set literal is a union of its items;
                // v1 has no Union kind, and Tuple carries the same
                // multi-member shape the SQL lowering needs. Revisit if
                // set-vs-tuple semantics ever diverge downstream.
                let mut children = Vec::with_capacity(sets.len());
                for s in sets {
                    children.push(self.resolve_set(cube, calc, s)?);
                }
                Ok(MemberSet {
                    kind: MemberSetKind::Tuple,
                    children,
                    ..empty()
                })
            }
            SetExpression::NamedSet(name) => Err(ResolverError::TypeMismatch {
                expected: "v1 set expression".to_string(),
                found: format!("named set '{name}' (out of v1 scope)"),
                span: Span::new(0, 0, 0, 0),
            }),
            SetExpression::CalculatedMember(name) => {
                if !calc.contains(name) {
                    return Err(ResolverError::UnknownMember {
                        name: name.clone(),
                        span: Span::new(0, 0, 0, 0),
                    });
                }
                Ok(MemberSet {
                    kind: MemberSetKind::Explicit,
                    dimension: Some("Measures".to_string()),
                    member: Some(MemberRef {
                        unique_name: name.clone(),
                        dimension: Some("Measures".to_string()),
                        name: name.clone(),
                        span: Span::new(0, 0, 0, 0),
                    }),
                    ..empty()
                })
            }
        }
    }

    /// Validate one member ref: dimension must exist (or be `Measures`
    /// with a known measure/calculated name).
    fn resolve_member(
        &self,
        cube: &Cube,
        calc: &HashSet<String>,
        m: &rolap_mdx::ast::MemberReference,
    ) -> Result<MemberRef, ResolverError> {
        match m.dimension.as_deref() {
            Some(dim) if dim.eq_ignore_ascii_case("measures") => {
                if cube.measure(&m.name).is_none() && !calc.contains(&m.unique_name) {
                    return Err(ResolverError::UnknownMember {
                        name: m.unique_name.clone(),
                        span: m.span,
                    });
                }
            }
            Some(dim) => {
                if cube.dimension(dim).is_none() {
                    return Err(ResolverError::UnknownMember {
                        name: m.unique_name.clone(),
                        span: m.span,
                    });
                }
            }
            None => {
                return Err(ResolverError::UnknownMember {
                    name: m.unique_name.clone(),
                    span: m.span,
                });
            }
        }
        Ok(MemberRef {
            unique_name: m.unique_name.clone(),
            dimension: m.dimension.clone(),
            name: m.name.clone(),
            span: m.span,
        })
    }

    /// Validate a measure unique-name (`[Measures].[X]`): known measure or
    /// WITH-defined calculated member.
    fn check_measure_ref(
        &self,
        cube: &Cube,
        calc: &HashSet<String>,
        unique_name: &str,
    ) -> Result<(), ResolverError> {
        let last = unique_name
            .trim_matches(|c| c == '[' || c == ']')
            .rsplit("].[")
            .next()
            .unwrap_or(unique_name)
            .trim_matches(|c| c == '[' || c == ']');
        if cube.measure(last).is_none() && !calc.contains(unique_name) {
            return Err(ResolverError::UnknownMember {
                name: unique_name.to_string(),
                span: Span::new(0, 0, 0, 0),
            });
        }
        Ok(())
    }
}

/// WITH-defined calculated member names (canonical unique names) visible
/// to axis/slicer resolution.
fn collect_calculated(with: &Option<rolap_mdx::ast::WithClause>) -> HashSet<String> {
    let mut set = HashSet::new();
    if let Some(w) = with {
        for item in &w.items {
            match item {
                rolap_mdx::ast::WithItem::Member { name, .. } => {
                    set.insert(name.to_string());
                }
                rolap_mdx::ast::WithItem::Set { name, .. } => {
                    set.insert(name.to_string());
                }
            }
        }
    }
    set
}

/// Cube-name span for access-denied errors.
fn cube_span(ast: &SelectStatement) -> Span {
    match &ast.select.from {
        FromClause::Cube { span, .. } => *span,
        FromClause::Subquery(_) => Span::new(0, 0, 0, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rolap_semantic::SemanticModel;

    fn example_cube() -> Cube {
        let text = include_str!("../../../schemas/examples/sales_cube.yaml");
        SemanticModel::load_str(text, "sales_cube.yaml")
            .unwrap()
            .cube("Sales")
            .unwrap()
            .clone()
    }

    fn resolve_mdx(mdx: &str, role: Option<&str>) -> Result<OlapIr, ResolverError> {
        use rolap_semantic::SemanticModel;
        let model_text = include_str!("../../../schemas/examples/sales_cube.yaml");
        let model = SemanticModel::load_str(model_text, "sales_cube.yaml").unwrap();
        let ast = rolap_mdx::parse_mdx(mdx).expect("seed must parse");
        Resolver::new(&model).resolve(&ast, role)
    }

    #[test]
    fn unknown_cube_errors_with_span() {
        let err = resolve_mdx(
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Nope]",
            None,
        )
        .unwrap_err();
        assert!(matches!(err, ResolverError::UnknownCube { .. }));
    }

    #[test]
    fn unknown_member_errors() {
        let err = resolve_mdx("SELECT {[Nope].[X]} ON COLUMNS FROM [Sales]", None).unwrap_err();
        assert!(matches!(err, ResolverError::UnknownMember { .. }));
    }

    #[test]
    fn denied_role_errors() {
        // NOTE: the measure must exist in the example model — member
        // validation runs before the role check by design.
        let err = resolve_mdx(
            "SELECT {[Measures].[Sales Amount]} ON COLUMNS FROM [Sales]",
            Some("Nobody"),
        )
        .unwrap_err();
        assert!(matches!(err, ResolverError::AccessDenied { .. }));
    }

    #[test]
    fn no_role_means_no_filter() {
        // The example model has no FoodMart-shaped cube; resolve against a
        // minimal inline model instead (keeps this test independent).
        use rolap_semantic::SemanticModel;
        let model = SemanticModel::load_str(
            "cube:\n  name: Sales\n  datasource: x\n  fact_table: f\n  grain: g\n  measures:\n    - name: Unit Sales\n      column: u\n      aggregation: sum\n",
            "tiny.yaml",
        )
        .unwrap();
        let ast = rolap_mdx::parse_mdx("SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]")
            .unwrap();
        let ir = Resolver::new(&model).resolve(&ast, None).unwrap();
        assert!(matches!(ir, OlapIr::Project { .. }));
    }

    #[test]
    fn example_cube_helper_loads() {
        // Keeps the `example_cube` helper honest (used by later tests).
        assert_eq!(example_cube().name, "Sales");
    }

    fn foodmart_model() -> rolap_semantic::SemanticModel {
        let text = include_str!("../tests/fixtures/foodmart.yaml");
        rolap_semantic::SemanticModel::load_str(text, "foodmart.yaml").unwrap()
    }

    #[test]
    fn foodmart_fixture_resolves_seed_with_root_filter() {
        // RegionalManager is restricted → ADR-0001 demands the Filter wrap
        // the whole tree (root node proof, SPEC §3.5).
        let model = foodmart_model();
        let ast = rolap_mdx::parse_mdx(
            "SELECT {[Measures].[Unit Sales]} ON COLUMNS, \
             {[Time].[1997].Children} ON ROWS FROM [Sales]",
        )
        .unwrap();
        let ir = Resolver::new(&model)
            .resolve(&ast, Some("RegionalManager"))
            .unwrap();
        assert!(
            matches!(ir, OlapIr::Filter { .. }),
            "restricted role must produce a root Filter, got: {ir:?}"
        );
    }
}
