//! MDX Parser using chumsky combinators.

use chumsky::prelude::*;
use logos::Logos;

use crate::ast::*;
use crate::error::{MdxError, MdxErrorKind, Span};
use crate::lexer::{Token, TokenKind};

/// Parser error type for chumsky.
type ParserError = chumsky::error::Simple<Token>;

/// Main parser entry point.
pub fn parser() -> impl Parser<Token, SelectStatement, Error = ParserError> {
    // Keywords using filter to match on token kind
    let select_kw = filter::<Token, _, ParserError>(|t: &Token| matches!(t.kind, TokenKind::Select)).ignored();
    let from_kw = filter::<Token, _, ParserError>(|t: &Token| matches!(t.kind, TokenKind::From)).ignored();
    let comma = filter::<Token, _, ParserError>(|t: &Token| matches!(t.kind, TokenKind::Comma)).ignored();

    // Literals
    let integer = select_token(|t| matches!(t.kind, TokenKind::Integer(_)));
    let ident = select_token(|t| matches!(t.kind, TokenKind::Identifier(_)));

    // Minimal SELECT: SELECT 1 FROM [Cube]
    let select_stmt = filter::<Token, _, ParserError>(|t: &Token| matches!(t.kind, TokenKind::Select)).ignored()
        .then(integer)
        .then_ignore(filter::<Token, _, ParserError>(|t: &Token| matches!(t.kind, TokenKind::From)).ignored())
        .then(select_token(|t| matches!(t.kind, TokenKind::Identifier(_))))
        .map(|tuple| {
            let (int_val, cube) = tuple;
            SelectStatement {
                with_clause: None,
                select: SelectBody {
                    axes: vec![],
                    from: FromClause::Cube(cube),
                    where_clause: None,
                    cell_properties: None,
                },
            }
        });

    select_stmt
}

fn select_token<F>(predicate: F) -> impl Parser<Token, String, Error = ParserError>
where
    F: Fn(&Token) -> bool + Clone + 'static,
{
    filter(move |token: &Token| predicate(token))
        .map(|token| match token.kind {
            TokenKind::Identifier(s) => s,
            TokenKind::String(s) => s,
            TokenKind::Integer(i) => i.to_string(),
            TokenKind::Float(f) => f.to_string(),
            _ => String::new(),
        })
        .labelled("token")
}
