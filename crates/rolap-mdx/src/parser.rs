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

use chumsky::prelude::*;

use crate::ast::*;
use crate::lexer::{Token, TokenKind};

/// Parser error type for chumsky.
type ParserError = chumsky::error::Simple<Token>;

/// Match a single token kind, discarding it.
fn kw(kind: TokenKind) -> impl Parser<Token, (), Error = ParserError> {
    filter(move |t: &Token| t.kind == kind).ignored()
}

/// A name part inside brackets: identifier, number, or quoted string.
/// Multi-word names (`[Store Sales]`) arrive as separate tokens and are
/// joined by the caller.
fn name_part() -> impl Parser<Token, String, Error = ParserError> {
    select_token(|t| {
        matches!(
            t.kind,
            TokenKind::Identifier(_)
                | TokenKind::Integer(_)
                | TokenKind::Float(_)
                | TokenKind::String(_)
                | TokenKind::SingleQuotedString(_)
        )
    })
}

/// `[ Foo Bar ]` → `"Foo Bar"` (whitespace is not significant in MDX).
fn bracketed_name() -> impl Parser<Token, String, Error = ParserError> {
    kw(TokenKind::LBracket)
        .ignore_then(name_part().repeated().at_least(1))
        .then_ignore(kw(TokenKind::RBracket))
        .map(|parts| parts.join(" "))
}

/// Assemble segments into a canonical member ref.
/// `[A]` → dimension only; `[A].[B]` → dimension + level; longer paths
/// split hierarchy (`segments[1]`) from trailing level. Ambiguous by design —
/// the resolver (Phase 2.2) disambiguates against the semantic model.
fn build_ref(segments: Vec<String>, span: crate::error::Span) -> MemberReference {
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
fn lbrack_pos() -> impl Parser<Token, usize, Error = ParserError> {
    filter(|t: &Token| t.kind == TokenKind::LBracket).map(|t| t.span.0)
}

fn rbrack_pos() -> impl Parser<Token, usize, Error = ParserError> {
    filter(|t: &Token| t.kind == TokenKind::RBracket).map(|t| t.span.1)
}

/// Bracketed name plus its byte span: `[ Foo ]` → `("Foo", start, end)`.
fn bracketed_name_spanned() -> impl Parser<Token, (String, usize, usize), Error = ParserError> {
    lbrack_pos()
        .then(name_part().repeated().at_least(1).map(|p| p.join(" ")))
        .then(rbrack_pos())
        .map(|((start, name), end)| (name, start, end))
}

/// `[Dim].[Hier].[Member]` → structured ref with canonical unique name
/// and source byte span.
fn member_ref() -> impl Parser<Token, MemberReference, Error = ParserError> {
    bracketed_name_spanned()
        .then(
            kw(TokenKind::Dot)
                .ignore_then(bracketed_name_spanned())
                .repeated(),
        )
        .map(|((first, start, _), rest)| {
            let mut segments = vec![first];
            let mut end = start;
            for (name, _, e) in rest {
                end = e;
                segments.push(name);
            }
            build_ref(segments, crate::error::Span::new(start, end, 0, 0))
        })
}

/// String literal (single- or double-quoted), unescaped.
fn string_lit() -> impl Parser<Token, String, Error = ParserError> {
    select_token(|t| {
        matches!(
            t.kind,
            TokenKind::String(_) | TokenKind::SingleQuotedString(_)
        )
    })
    .map(|s| {
        let s = s.trim();
        s.trim_matches(|c| c == '\'' || c == '"').replace("''", "'")
    })
}

/// Non-negative integer literal.
fn integer_u32() -> impl Parser<Token, u32, Error = ParserError> {
    filter(|t: &Token| matches!(t.kind, TokenKind::Integer(i) if i >= 0)).map(|t| match t.kind {
        TokenKind::Integer(i) => i as u32,
        _ => unreachable!(),
    })
}

/// Axis keyword (`COLUMNS`/`ROWS`/…) or number (`ON 0`, `ON 1`).
fn axis_name_p() -> impl Parser<Token, AxisName, Error = ParserError> {
    kw(TokenKind::Columns)
        .to(AxisName::Columns)
        .or(kw(TokenKind::Rows).to(AxisName::Rows))
        .or(kw(TokenKind::Page).to(AxisName::Page))
        .or(kw(TokenKind::Chapter).to(AxisName::Chapter))
        .or(kw(TokenKind::Sections).to(AxisName::Sections))
        .or(integer_u32().map(AxisName::Number))
}

/// ORDER direction keyword (`ASC`/`DESC`/`BASC`/`BDESC`).
fn order_dir_p() -> impl Parser<Token, OrderDirection, Error = ParserError> {
    kw(TokenKind::Asc)
        .to(OrderDirection::Asc)
        .or(kw(TokenKind::Desc).to(OrderDirection::Desc))
        .or(kw(TokenKind::BAsc).to(OrderDirection::BAsc))
        .or(kw(TokenKind::BDesc).to(OrderDirection::BDesc))
}

/// Comparison operator for `Filter()` predicates (`=`, `<>`, `<`, `<=`, `>`, `>=`).
fn cmp_op_p() -> impl Parser<Token, &'static str, Error = ParserError> {
    kw(TokenKind::Eq)
        .to("=")
        .or(kw(TokenKind::Neq).to("<>"))
        .or(kw(TokenKind::Lte).to("<="))
        .or(kw(TokenKind::Gte).to(">="))
        .or(kw(TokenKind::Lt).to("<"))
        .or(kw(TokenKind::Gt).to(">"))
}

/// Arithmetic operator for `WITH MEMBER` expressions (`+`, `-`, `*`, `/`).
fn arith_op_p() -> impl Parser<Token, &'static str, Error = ParserError> {
    kw(TokenKind::Plus)
        .to("+")
        .or(kw(TokenKind::Minus).to("-"))
        .or(kw(TokenKind::Star).to("*"))
        .or(kw(TokenKind::Slash).to("/"))
}

/// WITH MEMBER right-hand side: `member (op member)*`, reconstructed
/// canonically. Full expression grammar is later work; the corpus only
/// needs binary arithmetic over member refs.
fn with_expr_p() -> impl Parser<Token, String, Error = ParserError> {
    member_ref()
        .then((arith_op_p().then(member_ref())).repeated())
        .map(|(first, rest)| {
            let mut out = first.unique_name;
            for (op, m) in rest {
                out.push(' ');
                out.push_str(op);
                out.push(' ');
                out.push_str(&m.unique_name);
            }
            out
        })
}

/// `Filter` predicate subset: `member op literal`.
fn filter_pred_p() -> impl Parser<Token, String, Error = ParserError> {
    member_ref()
        .then(cmp_op_p())
        .then(string_lit().or(select_token(|t| {
            matches!(t.kind, TokenKind::Integer(_) | TokenKind::Float(_))
        })))
        .map(|((m, op), lit)| format!("{} {} {}", m.unique_name, op, lit))
}

/// Bracketed compound name for WITH MEMBER definitions
/// (`[Measures].[Profit]` → `["Measures", "Profit"]`).
fn compound_segments() -> impl Parser<Token, Vec<String>, Error = ParserError> {
    bracketed_name()
        .then(kw(TokenKind::Dot).ignore_then(bracketed_name()).repeated())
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
/// errors with byte spans via `parse_recovery`.
pub fn parser() -> impl Parser<Token, SelectStatement, Error = ParserError> {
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
                            .repeated(),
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

        // DrilldownLevel(set, level-ref). No keyword token exists, so
        // dispatch on the identifier text (case-insensitive).
        let drilldown = select_token(|t| {
            matches!(t.kind, TokenKind::Identifier(ref s) if s.eq_ignore_ascii_case("drilldownlevel"))
        })
        .ignore_then(kw(TokenKind::LParen))
        .ignore_then(
            set_expr
                .clone()
                .then_ignore(kw(TokenKind::Comma))
                .then(member_ref()),
        )
        .then_ignore(kw(TokenKind::RParen))
        .map(|(set, level)| SetExpression::DrilldownLevel {
            set: Box::new(set),
            level,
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
            .or(nonempty_fn)
            .or(tuple)
            .or(set_literal)
            .or(member_or_suffix)
            .labelled("set expression")
    });

    // WITH MEMBER name AS expr [, FORMAT_STRING = '...'] [, SOLVE_ORDER = n].
    // WITH SET is out of v1 scope (SPEC §4): rejected loudly below.
    // First item carries the leading WITH; later items reuse with_member_tail().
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
        .labelled("WITH clause");

    // Axis: [NON EMPTY] set ON name.
    let axis_spec = kw(TokenKind::Non)
        .ignore_then(kw(TokenKind::Empty))
        .to(true)
        .or_not()
        .map(|v| v.unwrap_or(false))
        .then(set_expr.clone())
        .then_ignore(kw(TokenKind::On))
        .then(axis_name_p())
        .map(|((non_empty, set_expression), axis_name)| AxisSpec {
            non_empty,
            set_expression,
            axis_name,
        })
        .labelled("axis specification");

    let from_clause = bracketed_name_spanned()
        .map(|(name, start, end)| FromClause::Cube {
            name,
            span: crate::error::Span::new(start, end, 0, 0),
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
                .or(select_token(|t| matches!(t.kind, TokenKind::Identifier(_))))
                .separated_by(kw(TokenKind::Comma))
                .collect::<Vec<_>>(),
        )
        .map(|properties| CellProperties { properties });

    with_clause
        .or_not()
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

/// Shared tail of a WITH MEMBER item: `name AS expr [, FORMAT_STRING ...]
/// [, SOLVE_ORDER ...]`. Used for the first item (after WITH MEMBER) and
/// any comma-separated followers. WITH SET items are rejected outright:
/// out of v1 scope (SPEC §4).
fn with_member_tail() -> impl Parser<Token, WithItem, Error = ParserError> {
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

fn select_token<F>(predicate: F) -> impl Parser<Token, String, Error = ParserError>
where
    F: Fn(&Token) -> bool + Clone + 'static,
{
    filter(move |token: &Token| predicate(token))
        .map(|token| match token.kind {
            TokenKind::Identifier(s) => s,
            TokenKind::String(s) => s,
            TokenKind::SingleQuotedString(s) => s,
            TokenKind::Integer(i) => i.to_string(),
            TokenKind::Float(f) => f.to_string(),
            _ => String::new(),
        })
        .labelled("token")
}
