//! Error types with span tracking for MDX parser.

use serde::{Deserialize, Serialize};

/// Byte offset + line/column position in source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub column: usize,
}

impl Span {
    pub fn new(start: usize, end: usize, line: usize, column: usize) -> Self {
        Self {
            start,
            end,
            line,
            column,
        }
    }

    pub fn merge(&self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
            line: self.line.min(other.line),
            column: self.column.min(other.column),
        }
    }
}

/// Kind of parse error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MdxErrorKind {
    /// Unexpected token encountered.
    UnexpectedToken {
        expected: Vec<String>,
        found: String,
    },
    /// Unexpected end of input.
    UnexpectedEof,
    /// Invalid identifier.
    InvalidIdentifier,
    /// Invalid number literal.
    InvalidNumber,
    /// Unclosed string literal.
    UnclosedString,
    /// Unknown keyword.
    UnknownKeyword { word: String },
    /// Expected a specific token.
    ExpectedToken { expected: String, found: String },
    /// Invalid function argument count.
    InvalidArgCount {
        function: String,
        expected: usize,
        found: usize,
    },
    /// Custom message.
    Custom(String),
}

/// Parse error with span and kind.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MdxError {
    pub kind: MdxErrorKind,
    pub span: Span,
}

impl MdxError {
    pub fn new(kind: MdxErrorKind, span: Span) -> Self {
        Self { kind, span }
    }

    pub fn custom(msg: impl Into<String>, span: Span) -> Self {
        Self::new(MdxErrorKind::Custom(msg.into()), span)
    }
}

impl std::fmt::Display for MdxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{} {:?}", self.span.line, self.span.column, self.kind)
    }
}
