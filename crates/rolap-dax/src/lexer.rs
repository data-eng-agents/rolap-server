//! DAX Lexer using logos.

use logos::Logos;
use ordered_float::NotNan;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DaxSpan {
    pub start: usize,
    pub end: usize,
}

#[derive(Logos, Debug, Clone, PartialEq, Eq, Hash)]
#[logos(skip r"[ \t\r\n\f]+")]
#[logos(skip r"--[^\n]*")]
#[logos(skip r"//[^\n]*")]
pub enum TokenKind {
    // Keywords (case-insensitive)
    #[token("DEFINE", |_| (), ignore(case))]
    Define,
    #[token("MEASURE", |_| (), ignore(case))]
    Measure,
    #[token("VAR", |_| (), ignore(case))]
    Var,
    #[token("EVALUATE", |_| (), ignore(case))]
    Evaluate,
    #[token("ORDER", |_| (), ignore(case))]
    Order,
    #[token("BY", |_| (), ignore(case))]
    By,
    #[token("ASC", |_| (), ignore(case))]
    Asc,
    #[token("DESC", |_| (), ignore(case))]
    Desc,
    #[token("TRUE", |_| (), ignore(case))]
    True,
    #[token("FALSE", |_| (), ignore(case))]
    False,
    #[token("AND", |_| (), ignore(case))]
    AndKw,
    #[token("OR", |_| (), ignore(case))]
    OrKw,
    #[token("NOT", |_| (), ignore(case))]
    NotKw,
    #[token("IN", |_| (), ignore(case))]
    In,

    // Punctuation & operators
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
    #[token("&&", |_| ())]
    AndAnd,
    #[token("||", |_| ())]
    OrOr,
    #[token("<>", |_| ())]
    Neq,
    #[token("!=", |_| ())]
    BangEq,
    #[token("<=", |_| ())]
    LtEq,
    #[token(">=", |_| ())]
    GtEq,
    #[token("=", |_| ())]
    Eq,
    #[token("<", |_| ())]
    Lt,
    #[token(">", |_| ())]
    Gt,
    #[token("+", |_| ())]
    Plus,
    #[token("-", |_| ())]
    Minus,
    #[token("*", |_| ())]
    Star,
    #[token("/", |_| ())]
    Slash,

    // Quoted table name: 'Store' or 'Sales Fact''s'
    #[regex(r"'([^']|'')*'", |lex| {
        let s = lex.slice();
        s[1..s.len() - 1].replace("''", "'")
    })]
    QuotedTable(String),

    // Bracketed column or measure name: [Unit Sales] or [Col]]Name]
    #[regex(r"\[([^\]]|\]\])*\]", |lex| {
        let s = lex.slice();
        s[1..s.len() - 1].replace("]]", "]")
    })]
    BracketIdent(String),

    // Double-quoted DAX string literal: "USA"
    #[regex(r#""([^"]|"")*""#, |lex| {
        let s = lex.slice();
        s[1..s.len() - 1].replace("\"\"", "\"")
    })]
    Str(String),

    // Numeric literals
    #[regex(r"[0-9]+\.[0-9]+", |lex| lex.slice().parse::<f64>().ok().and_then(|v| NotNan::new(v).ok()))]
    Float(NotNan<f64>),

    #[regex(r"[0-9]+", |lex| lex.slice().parse::<u64>().ok())]
    Integer(u64),

    // Identifiers & function names
    #[regex(r"[A-Za-z_][A-Za-z0-9_]*", |lex| lex.slice().to_string())]
    Ident(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: DaxSpan,
}

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
#[error("unexpected DAX token '{text}' at byte {start}")]
pub struct LexError {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

pub fn lex(input: &str) -> Result<Vec<Token>, LexError> {
    let mut lexer = TokenKind::lexer(input);
    let mut out = Vec::new();
    while let Some(res) = lexer.next() {
        let r = lexer.span();
        match res {
            Ok(kind) => out.push(Token {
                kind,
                span: DaxSpan {
                    start: r.start,
                    end: r.end,
                },
            }),
            Err(()) => {
                return Err(LexError {
                    start: r.start,
                    end: r.end,
                    text: input[r.start..r.end].to_string(),
                });
            }
        }
    }
    Ok(out)
}
