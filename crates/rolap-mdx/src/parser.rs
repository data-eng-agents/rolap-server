//! MDX Parser using chumsky combinators.
//!
//! Covers the v1 grammar (`docs/SPEC.md` §4) as exercised by the seed
//! corpus (`test-workspace/tests/mdx/`). Deliberate limitations (all
//! documented at the relevant rule):
//! - `WITH MEMBER` expressions: binary arithmetic over member refs only.
//! - `Filter()`: `member op literal` comparisons only.
//! - `DrilldownLevel()`: supported although absent from SPEC §4 because the
//!   corpus uses it (corpus-driven scope, `docs/TESTING.md` §2).
//! - `WITH SET`, subqueries in `FROM`: explicit out-of-scope errors.
//! - MDX keywords are case-insensitive (lexer `ignore(case)`).

use chumsky::extra::Err as ErrExtra;
use chumsky::input::IterInput;
use chumsky::prelude::*;
use chumsky::span::SimpleSpan;

use crate::ast::*;
use crate::error::Span as ErrorSpan;
use crate::lexer::{Token, TokenKind};

/// Parser error type with 'static lifetime, matching input span type.
type ParserError = Simple<'static, Token, SimpleSpan<usize, ()>>;

/// Extra type carrying the parser error.
type ParserExtra = ErrExtra<ParserError>;

/// Span type used by the parser input — zero-width byte spans.
type TokenSpan = SimpleSpan<usize, ()>;

/// Input type for parsers: wraps a token iterator with `TokenSpan` span source.
///
/// `IterInput`'s `Input` impl extracts `Token = T` from `I::Item = (T, S)`,
/// so `any()` yields owned `Token` values (not `(Token, TokenSpan)` tuples).
type ParserInput = IterInput<std::vec::IntoIter<(Token, TokenSpan)>, TokenSpan>;

/// Match a single token kind, discarding it.
fn kw(kind: TokenKind) -> impl Parser<'static, ParserInput, (), ParserExtra> + Clone {
    any::<ParserInput, ParserExtra>()
        .filter(move |t: &Token| t.kind == kind)
        .ignored()
}

/// Any identifier, as its text. Set functions without a keyword token
/// (`DrilldownLevel`, `Hierarchize`, `DIMENSION PROPERTIES`) dispatch on it.
fn ident_any() -> impl Parser<'static, ParserInput, String, ParserExtra> + Clone {
    any::<ParserInput, ParserExtra>().filter_map(|t: Token| match t.kind {
        TokenKind::Identifier(s) => Some(s),
        _ => None,
    })
}

/// An identifier matching one of `names`, case-insensitively, returning the
/// matched text as written in the query.
fn ident_named(
    names: &'static [&'static str],
) -> impl Parser<'static, ParserInput, String, ParserExtra> + Clone {
    ident_any().filter(move |s: &String| names.iter().any(|n| s.eq_ignore_ascii_case(n)))
}

/// A cell/dimension property name, as written.
///
/// Excel's `CELL PROPERTIES VALUE, FORMAT_STRING, ...` mixes plain
/// identifiers with the `FORMAT_STRING` keyword token (it is a keyword only
/// so `WITH MEMBER ... FORMAT_STRING = '...'` can be parsed), so the list
/// accepts both. A property name that lexes as a keyword is therefore not a
/// reason to fail the whole query.
fn property_name() -> impl Parser<'static, ParserInput, String, ParserExtra> + Clone {
    any::<ParserInput, ParserExtra>().filter_map(|t: Token| match t.kind {
        TokenKind::Identifier(s) => Some(s),
        TokenKind::FormatString => Some("FORMAT_STRING".to_string()),
        _ => None,
    })
}

/// A name part inside brackets: identifier, number, or quoted string.
/// Multi-word names (`[Store Sales]`) arrive as separate tokens and are
/// joined by the caller.
fn name_part() -> impl Parser<'static, ParserInput, String, ParserExtra> + Clone {
    any::<ParserInput, ParserExtra>().filter_map(|t: Token| match t.kind {
        TokenKind::Identifier(s) => Some(s),
        TokenKind::Integer(i) => Some(i.to_string()),
        TokenKind::Float(f) => Some(f.to_string()),
        TokenKind::String(s) => Some(s),
        TokenKind::SingleQuotedString(s) => Some(s),
        _ => None,
    })
}

/// `[ Foo Bar ]` → `"Foo Bar"` (whitespace is not significant in MDX).
fn bracketed_name() -> impl Parser<'static, ParserInput, String, ParserExtra> + Clone {
    kw(TokenKind::LBracket)
        .ignore_then(name_part().repeated().at_least(1).collect::<Vec<_>>())
        .then_ignore(kw(TokenKind::RBracket))
        .map(|parts: Vec<String>| parts.join(" "))
}

/// Assemble segments into a canonical member ref.
/// `[A]` → dimension only; `[A].[B]` → dimension + level; longer paths
/// split hierarchy (`segments[1]`) from trailing level. Ambiguous by design —
/// the resolver (Phase 2.2) disambiguates against the semantic model.
fn build_ref(segments: Vec<String>, span: ErrorSpan) -> MemberReference {
    let unique_name = segments
        .iter()
        .map(|s| format!("[{s}]"))
        .collect::<Vec<_>>()
        .join(".");
    let name = segments.last().cloned().unwrap_or_default();
    let dimension = segments.first().cloned();
    let (hierarchy, level) = match segments.len() {
        0..=2 => (None, segments.get(1).cloned()),
        _ => (Some(segments[1].clone()), segments.last().cloned()),
    };
    MemberReference {
        unique_name,
        dimension,
        hierarchy,
        level,
        name,
        span,
    }
}

/// Byte offsets of `[` / `]` (the lexer records byte spans on every token).
/// Used to give member refs and cube names source-accurate spans for
/// resolver errors (SPEC §1.3).
fn lbrack_pos() -> impl Parser<'static, ParserInput, usize, ParserExtra> + Clone {
    any::<ParserInput, ParserExtra>()
        .filter(|t: &Token| t.kind == TokenKind::LBracket)
        .map(|t: Token| t.span.0)
}

fn rbrack_pos() -> impl Parser<'static, ParserInput, usize, ParserExtra> + Clone {
    any::<ParserInput, ParserExtra>()
        .filter(|t: &Token| t.kind == TokenKind::RBracket)
        .map(|t: Token| t.span.1)
}

/// Bracketed name plus its byte span: `[ Foo ]` → `("Foo", start, end)`.
fn bracketed_name_spanned(
) -> impl Parser<'static, ParserInput, (String, usize, usize), ParserExtra> + Clone {
    lbrack_pos()
        .then(
            name_part()
                .repeated()
                .at_least(1)
                .collect::<Vec<_>>()
                .map(|p: Vec<String>| p.join(" ")),
        )
        .then(rbrack_pos())
        .map(|((start, name), end)| (name, start, end))
}

/// `[Dim].[Hier].[Member]` → structured ref with canonical unique name
/// and source byte span.
fn member_ref() -> impl Parser<'static, ParserInput, MemberReference, ParserExtra> + Clone {
    bracketed_name_spanned()
        .then(
            kw(TokenKind::Dot)
                .ignore_then(bracketed_name_spanned())
                .repeated()
                .collect::<Vec<_>>(),
        )
        .map(|((first, start, _), rest)| {
            let mut segments = vec![first];
            let mut end = start;
            for (name, _, e) in rest {
                end = e;
                segments.push(name);
            }
            build_ref(segments, ErrorSpan::new(start, end, 0, 0))
        })
}

/// String literal (single- or double-quoted), unescaped.
fn string_lit() -> impl Parser<'static, ParserInput, String, ParserExtra> + Clone {
    any::<ParserInput, ParserExtra>().filter_map(|t: Token| match t.kind {
        TokenKind::String(s) | TokenKind::SingleQuotedString(s) => {
            let s = s.trim();
            let s = s.trim_matches(|c| c == '\'' || c == '"');
            Some(s.replace("''", "'"))
        }
        _ => None,
    })
}

/// Non-negative integer literal.
fn integer_u32() -> impl Parser<'static, ParserInput, u32, ParserExtra> + Clone {
    any::<ParserInput, ParserExtra>().filter_map(|t: Token| match t.kind {
        TokenKind::Integer(i) if i >= 0 => Some(i as u32),
        _ => None,
    })
}

/// Axis keyword (`COLUMNS`/`ROWS`/…) or number (`ON 0`, `ON 1`).
fn axis_name_p() -> impl Parser<'static, ParserInput, AxisName, ParserExtra> + Clone {
    kw(TokenKind::Columns)
        .to(AxisName::Columns)
        .or(kw(TokenKind::Rows).to(AxisName::Rows))
        .or(kw(TokenKind::Page).to(AxisName::Page))
        .or(kw(TokenKind::Chapter).to(AxisName::Chapter))
        .or(kw(TokenKind::Sections).to(AxisName::Sections))
        .or(integer_u32().map(AxisName::Number))
}

/// ORDER direction keyword (`ASC`/`DESC`/`BASC`/`BDESC`).
fn order_dir_p() -> impl Parser<'static, ParserInput, OrderDirection, ParserExtra> + Clone {
    kw(TokenKind::Asc)
        .to(OrderDirection::Asc)
        .or(kw(TokenKind::Desc).to(OrderDirection::Desc))
        .or(kw(TokenKind::BAsc).to(OrderDirection::BAsc))
        .or(kw(TokenKind::BDesc).to(OrderDirection::BDesc))
}

/// Comparison operator for `Filter()` predicates (`=`, `<>`, `<`, `<=`, `>`, `>=`).
fn cmp_op_p() -> impl Parser<'static, ParserInput, &'static str, ParserExtra> + Clone {
    kw(TokenKind::Eq)
        .to("=")
        .or(kw(TokenKind::Neq).to("<>"))
        .or(kw(TokenKind::Lte).to("<="))
        .or(kw(TokenKind::Gte).to(">="))
        .or(kw(TokenKind::Lt).to("<"))
        .or(kw(TokenKind::Gt).to(">"))
}

/// WITH MEMBER right-hand side: arithmetic, literals, parentheses, and
/// analytical function calls (`YTD`, `QTD`, `MTD`, `ParallelPeriod`, `PctOfTotal`),
/// reconstructed canonically.
fn with_expr_p() -> impl Parser<'static, ParserInput, String, ParserExtra> + Clone {
    recursive(|expr| {
        let num = any::<ParserInput, ParserExtra>().filter_map(|t: Token| match t.kind {
            TokenKind::Integer(i) => Some(i.to_string()),
            TokenKind::Float(f) => Some(f.to_string()),
            _ => None,
        });
        let call = ident_any()
            .then_ignore(kw(TokenKind::LParen))
            .then(
                expr.clone()
                    .separated_by(kw(TokenKind::Comma))
                    .collect::<Vec<_>>(),
            )
            .then_ignore(kw(TokenKind::RParen))
            .map(|(name, args)| format!("{name}({})", args.join(", ")));
        let atom = call
            .or(member_ref().map(|m| m.unique_name))
            .or(num)
            .or(string_lit().map(|s| format!("'{s}'")))
            .or(kw(TokenKind::LParen)
                .ignore_then(expr)
                .then_ignore(kw(TokenKind::RParen))
                .map(|inner| format!("({inner})")));
        let factor = kw(TokenKind::Minus)
            .or_not()
            .then(atom)
            .map(|(neg, s)| if neg.is_some() { format!("-{s}") } else { s });
        let mul_op = kw(TokenKind::Star).to("*").or(kw(TokenKind::Slash).to("/"));
        let term = factor
            .clone()
            .then(mul_op.then(factor).repeated().collect::<Vec<_>>())
            .map(|(first, rest)| {
                let mut out = first;
                for (op, rhs) in rest {
                    out.push(' ');
                    out.push_str(op);
                    out.push(' ');
                    out.push_str(&rhs);
                }
                out
            });
        let add_op = kw(TokenKind::Plus).to("+").or(kw(TokenKind::Minus).to("-"));
        term.clone()
            .then(add_op.then(term).repeated().collect::<Vec<_>>())
            .map(|(first, rest)| {
                let mut out = first;
                for (op, rhs) in rest {
                    out.push(' ');
                    out.push_str(op);
                    out.push(' ');
                    out.push_str(&rhs);
                }
                out
            })
    })
}

/// `Filter` predicate subset: `member op literal`.
fn filter_pred_p() -> impl Parser<'static, ParserInput, String, ParserExtra> + Clone {
    member_ref()
        .then(cmp_op_p())
        .then(
            string_lit().or(any::<ParserInput, ParserExtra>().filter_map(|t: Token| {
                match t.kind {
                    TokenKind::Integer(i) => Some(i.to_string()),
                    TokenKind::Float(f) => Some(f.to_string()),
                    _ => None,
                }
            })),
        )
        .map(|((m, op), lit)| format!("{} {} {}", m.unique_name, op, lit))
}

/// Bracketed compound name for WITH MEMBER definitions
/// (`[Measures].[Profit]` → `["Measures", "Profit"]`).
fn compound_segments() -> impl Parser<'static, ParserInput, Vec<String>, ParserExtra> + Clone {
    bracketed_name()
        .then(
            kw(TokenKind::Dot)
                .ignore_then(bracketed_name())
                .repeated()
                .collect::<Vec<_>>(),
        )
        .map(|(first, rest)| {
            let mut v = vec![first];
            v.extend(rest);
            v
        })
}

/// Main parser entry: full v1 SELECT statement.
///
/// Grammar: `[WITH ...] SELECT <axes> FROM <cube> [WHERE <slicer>] [CELL PROPERTIES ...]`
/// Each axis is `[NON EMPTY] <set> ON <axis-name>`. Returns recoverable
/// errors with byte spans via `parse`.
pub fn parser() -> impl Parser<'static, ParserInput, SelectStatement, ParserExtra> + Clone {
    // Recursive set-expression core (self-reference via `recursive`).
    let set_expr = recursive(|set_expr| {
        // [Dim].[X] with optional .Children / .Members suffix.
        let suffixed = member_ref().then(
            kw(TokenKind::Dot)
                .ignore_then(
                    kw(TokenKind::Children)
                        .to(true)
                        .or(kw(TokenKind::Members).to(false)),
                )
                .or_not(),
        );

        // { ... }.
        let set_literal = kw(TokenKind::LBrace)
            .ignore_then(
                set_expr
                    .clone()
                    .separated_by(kw(TokenKind::Comma))
                    .allow_trailing()
                    .collect::<Vec<_>>(),
            )
            .then_ignore(kw(TokenKind::RBrace))
            .map(SetExpression::SetLiteral);

        // (m1, m2, ...).
        let tuple = kw(TokenKind::LParen)
            .ignore_then(
                member_ref()
                    .separated_by(kw(TokenKind::Comma))
                    .allow_trailing()
                    .at_least(1)
                    .collect::<Vec<_>>(),
            )
            .then_ignore(kw(TokenKind::RParen))
            .map(|members| {
                SetExpression::Tuple(members.into_iter().map(TupleMember::Member).collect())
            });

        // CrossJoin(s1, s2, ...).
        let crossjoin = kw(TokenKind::CrossJoin)
            .ignore_then(kw(TokenKind::LParen))
            .ignore_then(
                set_expr
                    .clone()
                    .then(
                        kw(TokenKind::Comma)
                            .ignore_then(set_expr.clone())
                            .repeated()
                            .collect::<Vec<_>>(),
                    )
                    .map(|(first, rest)| {
                        let mut v = vec![first];
                        v.extend(rest);
                        v
                    }),
            )
            .then_ignore(kw(TokenKind::RParen))
            .map(SetExpression::CrossJoin);

        // Order(set, member, DIR).
        let order = kw(TokenKind::Order)
            .ignore_then(kw(TokenKind::LParen))
            .ignore_then(
                set_expr
                    .clone()
                    .then_ignore(kw(TokenKind::Comma))
                    .then(member_ref())
                    .then_ignore(kw(TokenKind::Comma))
                    .then(order_dir_p()),
            )
            .then_ignore(kw(TokenKind::RParen))
            .map(|((set, m), dir)| SetExpression::Order {
                set: Box::new(set),
                expression: m.unique_name,
                direction: dir,
                numeric: false,
            });

        // TopCount(set, n, member).
        let topcount = kw(TokenKind::TopCount)
            .ignore_then(kw(TokenKind::LParen))
            .ignore_then(
                set_expr
                    .clone()
                    .then_ignore(kw(TokenKind::Comma))
                    .then(integer_u32())
                    .then_ignore(kw(TokenKind::Comma))
                    .then(member_ref()),
            )
            .then_ignore(kw(TokenKind::RParen))
            .map(|((set, count), m)| SetExpression::TopCount {
                set: Box::new(set),
                count,
                measure: m.unique_name,
            });

        // Filter(set, member op literal).
        let filter_fn = kw(TokenKind::Filter)
            .ignore_then(kw(TokenKind::LParen))
            .ignore_then(
                set_expr
                    .clone()
                    .then_ignore(kw(TokenKind::Comma))
                    .then(filter_pred_p()),
            )
            .then_ignore(kw(TokenKind::RParen))
            .map(|(set, pred)| SetExpression::Filter {
                set: Box::new(set),
                predicate: FilterPredicate { expression: pred },
            });

        // DrilldownLevel(set [, level-ref]). No keyword token exists, so
        // dispatch on the identifier text (case-insensitive). The one-argument
        // form (drill one level below each member's own level) is what Excel
        // sends when a field is dropped on an axis.
        let drilldown = ident_named(&["drilldownlevel"])
            .ignore_then(kw(TokenKind::LParen))
            .ignore_then(
                set_expr
                    .clone()
                    .then(kw(TokenKind::Comma).ignore_then(member_ref()).or_not()),
            )
            .then_ignore(kw(TokenKind::RParen))
            .map(|(set, level)| SetExpression::DrilldownLevel {
                set: Box::new(set),
                level,
            });

        // Hierarchize(set[, POST|RECURSIVE]) and AddCalculatedMembers(set):
        // identity wrappers, see `SetExpression::Identity`. Excel wraps every
        // axis set in both, so these are on the critical path for any
        // PivotTable refresh.
        let identity = ident_named(&["hierarchize", "addcalculatedmembers"])
            .then_ignore(kw(TokenKind::LParen))
            .then(set_expr.clone())
            // Hierarchize's optional second argument is a keyword flag
            // (POST / RECURSIVE), which carries no meaning here.
            .then(ident_any().or_not())
            .then_ignore(kw(TokenKind::RParen))
            .map(|((function, set), _flag)| SetExpression::Identity {
                function,
                set: Box::new(set),
            });

        // NonEmpty(set [, member]).
        let nonempty_fn = kw(TokenKind::Non)
            .ignore_then(kw(TokenKind::Empty))
            .ignore_then(kw(TokenKind::LParen))
            .ignore_then(
                set_expr.clone().then(
                    kw(TokenKind::Comma)
                        .ignore_then(member_ref())
                        .map(|m| m.unique_name)
                        .or_not(),
                ),
            )
            .then_ignore(kw(TokenKind::RParen))
            .map(|(set, measure)| SetExpression::NonEmpty {
                set: Box::new(set),
                measure,
            });

        // Bare member, optionally suffixed.
        let member_or_suffix = suffixed.map(|(mref, suffix)| match suffix {
            Some(true) => SetExpression::Children {
                dimension: mref.dimension.clone().unwrap_or_default(),
                hierarchy: mref.hierarchy.clone(),
                level: None,
                member: mref,
            },
            Some(false) => SetExpression::Members {
                dimension: mref.dimension.clone().unwrap_or_default(),
                hierarchy: mref.hierarchy.clone(),
                level: Some(mref.name.clone()),
            },
            None => SetExpression::Member(mref),
        });

        crossjoin
            .or(order)
            .or(topcount)
            .or(filter_fn)
            .or(drilldown)
            .or(identity)
            .or(nonempty_fn)
            .or(tuple)
            .or(set_literal)
            .or(member_or_suffix)
            .labelled("set expression")
    });

    // WITH MEMBER name AS expr [, FORMAT_STRING = '...'] [, SOLVE_ORDER = n].
    let with_member = kw(TokenKind::With)
        .ignore_then(kw(TokenKind::Member))
        .ignore_then(with_member_tail());

    let with_clause = with_member
        .then(
            kw(TokenKind::Comma)
                .ignore_then(with_member_tail())
                .repeated()
                .collect::<Vec<_>>(),
        )
        .map(|(first, rest)| {
            let mut items = vec![first];
            items.extend(rest);
            WithClause { items }
        })
        .labelled("WITH clause")
        .or_not();

    // Axis: [NON EMPTY] set [DIMENSION PROPERTIES p[, p...]] ON name.
    //
    // `DIMENSION PROPERTIES` is an identifier rather than a keyword token
    // (there is no `DIMENSION` token); Excel puts it between the set and
    // `ON COLUMNS` on every refresh, so a parser that stops at the set rejects
    // the whole query.
    let dimension_properties = ident_named(&["dimension"])
        .ignore_then(kw(TokenKind::Properties))
        .ignore_then(
            ident_any()
                .separated_by(kw(TokenKind::Comma))
                .at_least(1)
                .collect::<Vec<_>>(),
        )
        .map(|properties: Vec<String>| properties);
    let axis_spec = kw(TokenKind::Non)
        .ignore_then(kw(TokenKind::Empty))
        .to(true)
        .or_not()
        .map(|v| v.unwrap_or(false))
        .then(set_expr.clone())
        .then(dimension_properties.or_not())
        .then_ignore(kw(TokenKind::On))
        .then(axis_name_p())
        .map(
            |(((non_empty, set_expression), properties), axis_name)| AxisSpec {
                non_empty,
                set_expression,
                axis_name,
                dimension_properties: properties.unwrap_or_default(),
            },
        )
        .labelled("axis specification");

    let from_clause = bracketed_name_spanned()
        .map(|(name, start, end)| FromClause::Cube {
            name,
            span: ErrorSpan::new(start, end, 0, 0),
        })
        .labelled("FROM clause");

    let where_clause = kw(TokenKind::Where)
        .ignore_then(set_expr.clone())
        .map(|set_expression| WhereClause { set_expression })
        .labelled("WHERE slicer");

    let cell_properties = kw(TokenKind::Cell)
        .ignore_then(kw(TokenKind::Properties))
        .ignore_then(
            bracketed_name()
                .or(property_name())
                .separated_by(kw(TokenKind::Comma))
                .collect::<Vec<_>>(),
        )
        .map(|properties| CellProperties { properties });

    with_clause
        .then_ignore(kw(TokenKind::Select))
        .then(
            axis_spec
                .separated_by(kw(TokenKind::Comma))
                .allow_trailing()
                .at_least(1)
                .collect::<Vec<_>>(),
        )
        .then_ignore(kw(TokenKind::From))
        .then(from_clause)
        .then(where_clause.or_not())
        .then(cell_properties.or_not())
        .map(
            |((((with_clause, axes), from), where_clause), cell_properties)| SelectStatement {
                with_clause,
                select: SelectBody {
                    axes,
                    from,
                    where_clause,
                    cell_properties,
                },
            },
        )
}

/// Top-level MDX statement parser covering both `SELECT ...` and
/// `DRILLTHROUGH [MAXROWS N] SELECT ...`.
pub fn statement_parser(
) -> impl Parser<'static, ParserInput, MdxStatement, ParserExtra> + Clone {
    let drillthrough = kw(TokenKind::Drillthrough)
        .ignore_then(kw(TokenKind::MaxRows).ignore_then(integer_u32()).or_not())
        .then(parser())
        .map(|(max_rows, select)| {
            MdxStatement::Drillthrough(DrillthroughStatement { max_rows, select })
        });
    drillthrough.or(parser().map(MdxStatement::Select))
}

/// Shared tail of a WITH MEMBER item: `name AS expr [, FORMAT_STRING ...]
/// [, SOLVE_ORDER ...]`. Used for the first item (after WITH MEMBER) and
/// any comma-separated followers. WITH SET items are rejected outright:
/// out of v1 scope (SPEC §4).
fn with_member_tail() -> impl Parser<'static, ParserInput, WithItem, ParserExtra> + Clone {
    compound_segments()
        .map(MemberName::new)
        .then_ignore(kw(TokenKind::As))
        .then(with_expr_p())
        .then(
            kw(TokenKind::Comma)
                .ignore_then(kw(TokenKind::FormatString))
                .ignore_then(kw(TokenKind::Eq))
                .ignore_then(string_lit())
                .or_not(),
        )
        .then(
            kw(TokenKind::Comma)
                .ignore_then(kw(TokenKind::SolveOrder))
                .ignore_then(kw(TokenKind::Eq))
                .ignore_then(integer_u32())
                .map(|n| n as i32)
                .or_not(),
        )
        .map(
            |(((name, expression), format_string), solve_order)| WithItem::Member {
                name,
                expression,
                format_string,
                solve_order,
            },
        )
        .labelled("WITH MEMBER definition")
}

#[cfg(test)]
mod tests {
    use super::SetExpression;
    use crate::{parse_mdx, AxisName};

    /// Excel's PivotTable refresh statement, verbatim from
    /// `app.log.2026-11-07` (a failing pivot-cache refresh against
    /// rolap-server). It is also the corpus case
    /// `test-workspace/tests/mdx/04-functions/hierarchize-addcalculatedmembers.mdx`.
    const EXCEL_PIVOT_STATEMENT: &str = "SELECT NON EMPTY Hierarchize(AddCalculatedMembers({DrilldownLevel({[Product].[All Products]})})) DIMENSION PROPERTIES PARENT_UNIQUE_NAME ON COLUMNS FROM [Sales] CELL PROPERTIES VALUE, FORMAT_STRING, LANGUAGE, BACK_COLOR, FORE_COLOR, FONT_FLAGS";

    #[test]
    fn parses_excels_pivot_refresh_statement() {
        let ast = parse_mdx(EXCEL_PIVOT_STATEMENT).expect("parse Excel's statement");
        let axis = &ast.select.axes[0];
        assert!(axis.non_empty, "NON EMPTY must be recognized");
        assert_eq!(axis.axis_name, AxisName::Columns);
        assert_eq!(
            axis.dimension_properties,
            vec!["PARENT_UNIQUE_NAME".to_string()],
            "DIMENSION PROPERTIES must be parsed, not skipped"
        );
        assert!(ast.select.cell_properties.is_some());
    }

    #[test]
    fn hierarchize_and_addcalculated_members_wrap_the_inner_set() {
        let ast = parse_mdx(
            "SELECT Hierarchize(AddCalculatedMembers({[Product].[Brand].Members})) ON COLUMNS FROM [Sales]",
        )
        .expect("parse");
        let inner = match &ast.select.axes[0].set_expression {
            SetExpression::Identity { function, set } => {
                assert_eq!(function, "Hierarchize");
                set.as_ref().clone()
            }
            other => panic!("expected Hierarchize wrapper, got {other:?}"),
        };
        match inner {
            SetExpression::Identity { function, set } => {
                assert_eq!(function, "AddCalculatedMembers");
                match set.as_ref() {
                    SetExpression::SetLiteral(inner_sets) => {
                        assert_eq!(inner_sets.len(), 1, "one wrapped set: {inner_sets:?}");
                        assert!(
                            matches!(inner_sets[0], SetExpression::Members { .. }),
                            "AddCalculatedMembers wraps the member set: {:?}",
                            inner_sets[0]
                        );
                    }
                    other => panic!("expected a set literal, got {other:?}"),
                }
            }
            other => panic!("expected AddCalculatedMembers wrapper, got {other:?}"),
        }
    }

    #[test]
    fn drilldownlevel_accepts_one_argument() {
        // The two-argument corpus form still parses.
        let two = parse_mdx(
            "SELECT DrilldownLevel({[Product].[Product Family].Members}, [Product].[Product Department]) ON ROWS FROM [Sales]",
        )
        .expect("two-argument form");
        match &two.select.axes[0].set_expression {
            SetExpression::DrilldownLevel { level, .. } => {
                assert!(level.is_some(), "level must be carried")
            }
            other => panic!("expected DrilldownLevel, got {other:?}"),
        }
        // ... and so does the one-argument form Excel sends.
        let one =
            parse_mdx("SELECT DrilldownLevel({[Product].[All Products]}) ON ROWS FROM [Sales]")
                .expect("one-argument form");
        match &one.select.axes[0].set_expression {
            SetExpression::DrilldownLevel { level, .. } => {
                assert!(level.is_none(), "one-argument form has no level")
            }
            other => panic!("expected DrilldownLevel, got {other:?}"),
        }
    }

    #[test]
    fn identity_sets_round_trip_through_display() {
        let ast = parse_mdx(EXCEL_PIVOT_STATEMENT).expect("parse");
        // The set literal keeps its braces, so the round trip is the query
        // the client actually sent.
        assert_eq!(
            ast.select.axes[0].to_string(),
            "NON EMPTY Hierarchize(AddCalculatedMembers({DrilldownLevel({[Product].[All \
             Products]})})) DIMENSION PROPERTIES PARENT_UNIQUE_NAME ON COLUMNS"
        );
    }

    #[test]
    fn drillthrough_statement_parses_with_and_without_maxrows() {
        let with_max = crate::parse_mdx_statement(
            "DRILLTHROUGH MAXROWS 250 SELECT {[Measures].[Sales Amount]} ON COLUMNS FROM [Sales] WHERE ([Product].[Category].[Drink])",
        )
        .expect("parse drillthrough with MAXROWS");
        match with_max {
            crate::MdxStatement::Drillthrough(dt) => {
                assert_eq!(dt.max_rows, Some(250));
                assert!(dt.to_string().starts_with("DRILLTHROUGH MAXROWS 250 SELECT"));
            }
            other => panic!("expected Drillthrough, got {other:?}"),
        }

        let no_max = crate::parse_mdx_statement(
            "DRILLTHROUGH SELECT {[Measures].[Sales Amount]} ON COLUMNS FROM [Sales]",
        )
        .expect("parse drillthrough without MAXROWS");
        assert!(matches!(
            no_max,
            crate::MdxStatement::Drillthrough(crate::DrillthroughStatement { max_rows: None, .. })
        ));
    }

    #[test]
    fn with_member_accepts_time_intelligence_and_scalar_expressions() {
        let ast = parse_mdx(
            "WITH MEMBER [Measures].[YTD Sales] AS YTD([Measures].[Unit Sales]), MEMBER [Measures].[Prev Qtr] AS ParallelPeriod([Time].[Quarter], 1, [Measures].[Unit Sales]) SELECT {[Measures].[YTD Sales], [Measures].[Prev Qtr]} ON COLUMNS, {[Time].[Month].Members} ON ROWS FROM [Sales]",
        )
        .expect("parse WITH time intelligence");
        let items = ast.with_clause.expect("with clause").items;
        assert_eq!(items.len(), 2);
        match &items[0] {
            crate::ast::WithItem::Member { expression, .. } => {
                assert_eq!(expression, "YTD([Measures].[Unit Sales])");
            }
        }
        match &items[1] {
            crate::ast::WithItem::Member { expression, .. } => {
                assert_eq!(
                    expression,
                    "ParallelPeriod([Time].[Quarter], 1, [Measures].[Unit Sales])"
                );
            }
        }
    }
}
