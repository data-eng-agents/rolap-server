//! MDX lexer/parser (logos + chumsky) for v1 grammar.
//!
//! Grammar scope per `docs/SPEC.md` §4:
//! ```text
//! SELECT <axis_spec> [, <axis_spec>...] FROM <cube> [WHERE <slicer>]
//! Members, Children
//! CrossJoin, Filter, Order, TopCount, NonEmpty
//! WITH MEMBER (basic calculated measures)
//! NON EMPTY
//! ```

use chumsky::input::IterInput;
use chumsky::prelude::*;
use chumsky::span::SimpleSpan;

pub mod ast;
pub mod error;
pub mod expr;
pub mod lexer;
pub mod parser;

pub use ast::*;
pub use error::{MdxError, MdxErrorKind, Span};
pub use lexer::{Lexer, Token, TokenKind};
pub use parser::{parser, statement_parser};

/// Parse an MDX SELECT query string into a [`SelectStatement`].
pub fn parse_mdx(input: &str) -> Result<SelectStatement, Vec<MdxError>> {
    let tokens = Lexer::new(input)
        .map(|t| {
            let span = SimpleSpan::new((), t.span.0..t.span.1);
            (t, span)
        })
        .collect::<Vec<_>>();
    let input = IterInput::new(tokens.into_iter(), SimpleSpan::new((), 0..0));
    let result = parser().parse(input);
    match result.into_result() {
        Ok(ast) => Ok(ast),
        Err(errors) => Err(errors
            .into_iter()
            .map(|e| {
                let span = e.span();
                MdxError::custom(e.to_string(), Span::new(span.start, span.end, 0, 0))
            })
            .collect()),
    }
}

/// Parse an MDX `SELECT` or `DRILLTHROUGH [MAXROWS N] SELECT ...` statement.
pub fn parse_mdx_statement(input: &str) -> Result<MdxStatement, Vec<MdxError>> {
    let tokens = Lexer::new(input)
        .map(|t| {
            let span = SimpleSpan::new((), t.span.0..t.span.1);
            (t, span)
        })
        .collect::<Vec<_>>();
    let input = IterInput::new(tokens.into_iter(), SimpleSpan::new((), 0..0));
    let result = statement_parser().parse(input);
    match result.into_result() {
        Ok(ast) => Ok(ast),
        Err(errors) => Err(errors
            .into_iter()
            .map(|e| {
                let span = e.span();
                MdxError::custom(e.to_string(), Span::new(span.start, span.end, 0, 0))
            })
            .collect()),
    }
}
