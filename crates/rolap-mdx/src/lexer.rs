//! MDX Lexer using logos.

use logos::Logos;
use ordered_float::NotNan;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Token kinds for MDX v1 grammar.
#[derive(Logos, Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[logos(skip r"[ \t\r\n\f]+")] // skip whitespace
#[logos(skip r"--[^\n]*")] // skip single-line comments
pub enum TokenKind {
    // Keywords
    #[token("SELECT", |_| (), ignore(case))]
    Select,
    #[token("FROM", |_| (), ignore(case))]
    From,
    #[token("WHERE", |_| (), ignore(case))]
    Where,
    #[token("WITH", |_| (), ignore(case))]
    With,
    #[token("MEMBER", |_| (), ignore(case))]
    Member,
    #[token("ON", |_| (), ignore(case))]
    On,
    #[token("COLUMNS", |_| (), ignore(case))]
    Columns,
    #[token("ROWS", |_| (), ignore(case))]
    Rows,
    #[token("PAGE", |_| (), ignore(case))]
    Page,
    #[token("CHAPTER", |_| (), ignore(case))]
    Chapter,
    #[token("SECTIONS", |_| (), ignore(case))]
    Sections,
    #[token("SET", |_| (), ignore(case))]
    Set,
    #[token("AS", |_| (), ignore(case))]
    As,
    #[token("AXIS", |_| (), ignore(case))]
    Axis,
    #[token("DRILLTHROUGH", |_| (), ignore(case))]
    Drillthrough,
    #[token("MAXROWS", |_| (), ignore(case))]
    MaxRows,

    // Functions
    #[token("MEMBERS", |_| (), ignore(case))]
    Members,
    #[token("CHILDREN", |_| (), ignore(case))]
    Children,
    #[token("CROSSJOIN", |_| (), ignore(case))]
    CrossJoin,
    #[token("FILTER", |_| (), ignore(case))]
    Filter,
    #[token("ORDER", |_| (), ignore(case))]
    Order,
    #[token("TOPCOUNT", |_| (), ignore(case))]
    TopCount,
    #[token("NON", |_| (), ignore(case))]
    Non,
    #[token("EMPTY", |_| (), ignore(case))]
    Empty,
    #[token("ASC", |_| (), ignore(case))]
    Asc,
    #[token("DESC", |_| (), ignore(case))]
    Desc,
    #[token("BASC", |_| (), ignore(case))]
    BAsc,
    #[token("BDESC", |_| (), ignore(case))]
    BDesc,

    // Operators / punctuation
    #[token(",", |_| ())]
    Comma,
    #[token(".", |_| ())]
    Dot,
    #[token("(", |_| ())]
    LParen,
    #[token(")", |_| ())]
    RParen,
    #[token("{", |_| ())]
    LBrace,
    #[token("}", |_| ())]
    RBrace,
    #[token("[", |_| ())]
    LBracket,
    #[token("]", |_| ())]
    RBracket,
    #[token(":", |_| ())]
    Colon,
    #[token(";", |_| ())]
    Semicolon,
    #[token("=", |_| ())]
    Eq,
    #[token("<>", |_| ())]
    Neq,
    #[token("<", |_| ())]
    Lt,
    #[token("<=", |_| ())]
    Lte,
    #[token(">", |_| ())]
    Gt,
    #[token(">=", |_| ())]
    Gte,
    #[token("+", |_| ())]
    Plus,
    #[token("-", |_| ())]
    Minus,
    #[token("*", |_| ())]
    Star,
    #[token("/", |_| ())]
    Slash,
    #[regex(r#""([^"\\]|\\.)*""#, |lex| lex.slice().to_string())]
    String(String),
    #[regex(r"'([^'\\]|\\.)*'", |lex| lex.slice().to_string())]
    SingleQuotedString(String),
    #[regex(r"-?\d+\.\d+", |lex| NotNan::new(lex.slice().parse::<f64>().unwrap()).unwrap())]
    Float(NotNan<f64>),
    #[regex(r"-?\d+", |lex| lex.slice().parse::<i64>().unwrap())]
    Integer(i64),

    // Identifiers: [dimension].[hierarchy].[level].[member] or simple names
    #[regex(r"[A-Za-z_][A-Za-z0-9_]*", |lex| lex.slice().to_string())]
    Identifier(String),

    // Special: $ for session/user variables
    #[token("$", |_| ())]
    Dollar,

    // Cell Properties
    #[token("CELL", |_| (), ignore(case))]
    Cell,
    #[token("PROPERTIES", |_| (), ignore(case))]
    Properties,
    #[token("CELL_PROPERTIES", |_| (), ignore(case))]
    CellProperties,

    // Format string
    #[token("FORMAT_STRING", |_| (), ignore(case))]
    FormatString,

    // Solve order
    #[token("SOLVE_ORDER", |_| (), ignore(case))]
    SolveOrder,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Token {
    pub kind: TokenKind,
    pub span: (usize, usize), // (start, end) byte offsets
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.kind)
    }
}

impl Token {
    pub fn new(kind: TokenKind, start: usize, end: usize) -> Self {
        Self {
            kind,
            span: (start, end),
        }
    }
}

/// Lexer that produces Tokens with span information.
pub struct Lexer<'a> {
    lexer: logos::Lexer<'a, TokenKind>,
}

impl<'a> Lexer<'a> {
    pub fn new(input: &'a str) -> Self {
        Self {
            lexer: TokenKind::lexer(input),
        }
    }
}

impl<'a> Iterator for Lexer<'a> {
    type Item = Token;

    fn next(&mut self) -> Option<Self::Item> {
        self.lexer.next().map(|kind| {
            let span = self.lexer.span();
            let kind = kind.unwrap_or_else(|_| {
                // Skip invalid tokens
                TokenKind::Identifier(self.lexer.slice().to_string())
            });
            Token::new(kind, span.start, span.end)
        })
    }
}

impl TokenKind {
    /// Get the string representation for a keyword token.
    pub fn as_keyword(&self) -> Option<&'static str> {
        match self {
            TokenKind::Select => Some("SELECT"),
            TokenKind::From => Some("FROM"),
            TokenKind::Where => Some("WHERE"),
            TokenKind::With => Some("WITH"),
            TokenKind::Member => Some("MEMBER"),
            TokenKind::On => Some("ON"),
            TokenKind::Columns => Some("COLUMNS"),
            TokenKind::Rows => Some("ROWS"),
            TokenKind::Page => Some("PAGE"),
            TokenKind::Chapter => Some("CHAPTER"),
            TokenKind::Sections => Some("SECTIONS"),
            TokenKind::Set => Some("SET"),
            TokenKind::Axis => Some("AXIS"),
            TokenKind::Drillthrough => Some("DRILLTHROUGH"),
            TokenKind::MaxRows => Some("MAXROWS"),
            TokenKind::Members => Some("MEMBERS"),
            TokenKind::Children => Some("CHILDREN"),
            TokenKind::CrossJoin => Some("CROSSJOIN"),
            TokenKind::Filter => Some("FILTER"),
            TokenKind::Order => Some("ORDER"),
            TokenKind::TopCount => Some("TOPCOUNT"),
            TokenKind::Non => Some("NON"),
            TokenKind::Empty => Some("EMPTY"),
            TokenKind::Asc => Some("ASC"),
            TokenKind::Desc => Some("DESC"),
            TokenKind::BAsc => Some("BASC"),
            TokenKind::BDesc => Some("BDESC"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_keywords() {
        let input = "SELECT FROM WHERE WITH MEMBER ON COLUMNS ROWS";
        let tokens: Vec<_> = Lexer::new(input).collect();
        assert_eq!(tokens.len(), 8);
        assert_eq!(tokens[0].kind, TokenKind::Select);
        assert_eq!(tokens[1].kind, TokenKind::From);
        assert_eq!(tokens[2].kind, TokenKind::Where);
        assert_eq!(tokens[3].kind, TokenKind::With);
        assert_eq!(tokens[4].kind, TokenKind::Member);
        assert_eq!(tokens[5].kind, TokenKind::On);
        assert_eq!(tokens[6].kind, TokenKind::Columns);
        assert_eq!(tokens[7].kind, TokenKind::Rows);
    }

    #[test]
    fn test_functions() {
        let input = "MEMBERS CHILDREN CROSSJOIN FILTER ORDER TOPCOUNT NON EMPTY";
        let tokens: Vec<_> = Lexer::new(input).collect();
        assert_eq!(tokens.len(), 8);
    }

    #[test]
    fn test_identifiers() {
        let input = "[Time].[1997].[Q1] Sales Amount";
        let tokens: Vec<_> = Lexer::new(input).collect();
        // Should tokenize as identifiers and brackets
        assert!(tokens
            .iter()
            .any(|t| matches!(t.kind, TokenKind::Identifier(_))));
    }

    #[test]
    fn test_strings() {
        let input = "'hello' \"world\"";
        let tokens: Vec<_> = Lexer::new(input).collect();
        assert_eq!(tokens.len(), 2);
        assert!(matches!(tokens[0].kind, TokenKind::SingleQuotedString(_)));
        assert!(matches!(tokens[1].kind, TokenKind::String(_)));
    }

    #[test]
    fn test_numbers() {
        let input = "42 2.5 -10";
        let tokens: Vec<_> = Lexer::new(input).collect();
        assert_eq!(tokens.len(), 3);
        assert!(matches!(tokens[0].kind, TokenKind::Integer(42)));
        assert!(matches!(tokens[1].kind, TokenKind::Float(n) if n.into_inner() == 2.5));
        assert!(matches!(tokens[2].kind, TokenKind::Integer(-10)));
    }
}
