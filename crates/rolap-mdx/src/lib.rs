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

use chumsky::prelude::*;

pub mod ast;
pub mod error;
pub mod expr;
pub mod lexer;
pub mod parser;

pub use ast::*;
pub use error::{MdxError, MdxErrorKind, Span};
pub use lexer::{Lexer, Token, TokenKind};
pub use parser::parser;

/// Parse an MDX query string into an AST.
/// Returns a vector of errors if parsing fails (parser recovers).
pub fn parse_mdx(input: &str) -> Result<SelectStatement, Vec<MdxError>> {
    let tokens = Lexer::new(input).collect::<Vec<_>>();
    let (ast, errors) = parser().parse_recovery(tokens);
    if let Some(ast) = ast {
        if errors.is_empty() {
            Ok(ast)
        } else {
            Err(errors
                .into_iter()
                .map(|e| {
                    MdxError::custom(e.to_string(), Span::new(e.span().start, e.span().end, 0, 0))
                })
                .collect())
        }
    } else {
        Err(errors
            .into_iter()
            .map(|e| MdxError::custom(e.to_string(), Span::new(e.span().start, e.span().end, 0, 0)))
            .collect())
    }
}
