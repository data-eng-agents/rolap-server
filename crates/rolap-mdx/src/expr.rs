//! Minimal MDX expression parser (Phase 3 Step 3.1).
//!
//! Parses the opaque right-hand sides of `WITH MEMBER` definitions and
//! cube-level calculated-measure expressions: binary arithmetic over member
//! references and numeric literals, with parentheses. Corpus justification:
//! `test-workspace/tests/mdx/05-calculated-members/` (e.g.
//! `[Measures].[Store Sales] - [Measures].[Store Cost]`).
//!
//! Grammar (byte offsets in errors, same convention as the lexer):
//! ```text
//! expr    := term (('+' | '-') term)*
//! term    := primary (('*' | '/') primary)*
//! primary := '(' expr ')' | NUMBER | MEMBER
//! MEMBER  := '[' NAME ']' ('.' '[' NAME ']')*
//! ```
//! Anything outside this grammar is an [`ExprError`], never a silent drop —
//! `rolap-ir` lowering fails closed on unparseable expressions.

/// Binary arithmetic operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
}

/// A parsed MDX scalar expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// Canonical member reference, e.g. `[Measures].[Store Sales]`.
    Member {
        unique_name: String,
        segments: Vec<String>,
    },
    /// Function call, e.g. `YTD([Measures].[Sales])`, `ParallelPeriod([Time].[Quarter], 1, [Measures].[Sales])`.
    Call {
        name: String,
        args: Vec<Expr>,
    },
    Str(String),
    Num(f64),
    Bin {
        left: Box<Expr>,
        op: BinOp,
        right: Box<Expr>,
    },
}

/// Expression parse failure (byte offsets, like the main lexer).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExprError {
    #[error("empty expression")]
    Empty,
    #[error("unexpected character '{0}' at byte {1}")]
    UnexpectedChar(char, usize),
    #[error("unterminated '[' at byte {0}")]
    UnterminatedBracket(usize),
    #[error("expected expression at byte {0}")]
    ExpectedOperand(usize),
    #[error("expected ')' to close '(' opened at byte {0}")]
    UnbalancedParen(usize),
    #[error("trailing input after expression: '{0}'")]
    TrailingInput(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Member(Vec<String>),
    Ident(String),
    Str(String),
    Num(f64),
    Comma,
    Plus,
    Minus,
    Star,
    Slash,
    LParen,
    RParen,
}

fn tokenize(input: &str) -> Result<Vec<Tok>, ExprError> {
    let bytes = input.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '+' => {
                toks.push(Tok::Plus);
                i += 1;
            }
            '-' => {
                toks.push(Tok::Minus);
                i += 1;
            }
            '*' => {
                toks.push(Tok::Star);
                i += 1;
            }
            '/' => {
                toks.push(Tok::Slash);
                i += 1;
            }
            ',' => {
                toks.push(Tok::Comma);
                i += 1;
            }
            '(' => {
                toks.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                toks.push(Tok::RParen);
                i += 1;
            }
            '[' => {
                let (segments, next) = parse_member(input, i)?;
                toks.push(Tok::Member(segments));
                i = next;
            }
            '\'' | '"' => {
                let quote = bytes[i];
                let start = i;
                i += 1;
                let mut val = String::new();
                while i < bytes.len() {
                    if bytes[i] == quote {
                        if i + 1 < bytes.len() && bytes[i + 1] == quote {
                            val.push(quote as char);
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    val.push(bytes[i] as char);
                    i += 1;
                }
                if i >= bytes.len() {
                    return Err(ExprError::UnterminatedBracket(start));
                }
                i += 1;
                toks.push(Tok::Str(val));
            }
            '0'..='9' | '.' => {
                let start = i;
                while i < bytes.len() && ((bytes[i] as char).is_ascii_digit() || bytes[i] == b'.') {
                    i += 1;
                }
                let text = &input[start..i];
                match text.parse::<f64>() {
                    Ok(n) => toks.push(Tok::Num(n)),
                    Err(_) => {
                        return Err(ExprError::UnexpectedChar(
                            text.chars().next().unwrap_or('?'),
                            start,
                        ))
                    }
                }
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < bytes.len()
                    && ((bytes[i] as char).is_ascii_alphanumeric() || bytes[i] == '_')
                {
                    i += 1;
                }
                toks.push(Tok::Ident(input[start..i].to_string()));
            }
            other => return Err(ExprError::UnexpectedChar(other, i)),
        }
    }
    Ok(toks)
}

/// Parse `[A].[B]...` starting at `input[start] == '['`. Returns the
/// segments and the byte offset just past the last `]`.
fn parse_member(input: &str, start: usize) -> Result<(Vec<String>, usize), ExprError> {
    let bytes = input.as_bytes();
    let mut segments = Vec::new();
    let mut i = start;
    loop {
        debug_assert_eq!(bytes[i], b'[');
        i += 1;
        let name_start = i;
        while i < bytes.len() && bytes[i] != b']' {
            i += 1;
        }
        if i >= bytes.len() {
            return Err(ExprError::UnterminatedBracket(start));
        }
        segments.push(input[name_start..i].trim().to_string());
        i += 1; // past ']'
                // Another `.` + `[` continues the compound name.
        let mut j = i;
        while j < bytes.len() && (bytes[j] as char).is_whitespace() {
            j += 1;
        }
        if j < bytes.len() && bytes[j] == b'.' {
            // Look ahead past the dot for '['.
            let mut k = j + 1;
            while k < bytes.len() && (bytes[k] as char).is_whitespace() {
                k += 1;
            }
            if k < bytes.len() && bytes[k] == b'[' {
                i = k;
                continue;
            }
        }
        return Ok((segments, i));
    }
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn parse_expr(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.parse_term()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Plus) => BinOp::Add,
                Some(Tok::Minus) => BinOp::Sub,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_term()?;
            left = Expr::Bin {
                left: Box::new(left),
                op,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_term(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.parse_primary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Star) => BinOp::Mul,
                Some(Tok::Slash) => BinOp::Div,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_primary()?;
            left = Expr::Bin {
                left: Box::new(left),
                op,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_primary(&mut self) -> Result<Expr, ExprError> {
        match self.peek().cloned() {
            Some(Tok::Minus) => {
                self.pos += 1;
                let inner = self.parse_primary()?;
                match inner {
                    Expr::Num(n) => Ok(Expr::Num(-n)),
                    other => Ok(Expr::Bin {
                        left: Box::new(Expr::Num(0.0)),
                        op: BinOp::Sub,
                        right: Box::new(other),
                    }),
                }
            }
            Some(Tok::Member(segments)) => {
                self.pos += 1;
                let unique_name = segments
                    .iter()
                    .map(|s| format!("[{s}]"))
                    .collect::<Vec<_>>()
                    .join(".");
                Ok(Expr::Member {
                    unique_name,
                    segments,
                })
            }
            Some(Tok::Ident(name)) => {
                self.pos += 1;
                if !matches!(self.peek(), Some(Tok::LParen)) {
                    return Err(ExprError::ExpectedOperand(self.pos));
                }
                let open_pos = self.pos;
                self.pos += 1; // consume '('
                let mut args = Vec::new();
                if !matches!(self.peek(), Some(Tok::RParen)) {
                    loop {
                        args.push(self.parse_expr()?);
                        match self.peek() {
                            Some(Tok::Comma) => {
                                self.pos += 1;
                            }
                            Some(Tok::RParen) => break,
                            _ => return Err(ExprError::UnbalancedParen(open_pos)),
                        }
                    }
                }
                match self.peek() {
                    Some(Tok::RParen) => {
                        self.pos += 1;
                        Ok(Expr::Call { name, args })
                    }
                    _ => Err(ExprError::UnbalancedParen(open_pos)),
                }
            }
            Some(Tok::Str(s)) => {
                self.pos += 1;
                Ok(Expr::Str(s))
            }
            Some(Tok::Num(n)) => {
                self.pos += 1;
                Ok(Expr::Num(n))
            }
            Some(Tok::LParen) => {
                let open_pos = self.pos;
                self.pos += 1;
                let inner = self.parse_expr()?;
                match self.peek() {
                    Some(Tok::RParen) => {
                        self.pos += 1;
                        Ok(inner)
                    }
                    _ => Err(ExprError::UnbalancedParen(open_pos)),
                }
            }
            _ => Err(ExprError::ExpectedOperand(self.pos)),
        }
    }
}

/// Parse an MDX scalar expression (see module docs for the grammar).
pub fn parse(input: &str) -> Result<Expr, ExprError> {
    if input.trim().is_empty() {
        return Err(ExprError::Empty);
    }
    let toks = tokenize(input)?;
    let mut p = Parser { toks, pos: 0 };
    let expr = p.parse_expr()?;
    if p.pos != p.toks.len() {
        let rest: Vec<String> = p.toks[p.pos..].iter().map(|t| format!("{t:?}")).collect();
        return Err(ExprError::TrailingInput(rest.join(" ")));
    }
    Ok(expr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_member() {
        let e = parse("[Measures].[Store Sales]").unwrap();
        match e {
            Expr::Member {
                unique_name,
                segments,
            } => {
                assert_eq!(unique_name, "[Measures].[Store Sales]");
                assert_eq!(segments, vec!["Measures", "Store Sales"]);
            }
            other => panic!("expected Member, got {other:?}"),
        }
    }

    #[test]
    fn parses_profit_expression() {
        // The exact WITH expression from simple-arithmetic.mdx.
        let e = parse("[Measures].[Store Sales] - [Measures].[Store Cost]").unwrap();
        match e {
            Expr::Bin { op, .. } => assert_eq!(op, BinOp::Sub),
            other => panic!("expected Bin(Sub), got {other:?}"),
        }
    }

    #[test]
    fn mul_binds_tighter_than_add() {
        let e = parse("[Measures].[A] + [Measures].[B] * 2").unwrap();
        match e {
            Expr::Bin {
                op: BinOp::Add,
                right,
                ..
            } => match *right {
                Expr::Bin { op: BinOp::Mul, .. } => {}
                other => panic!("expected Mul on the right, got {other:?}"),
            },
            other => panic!("expected Bin(Add), got {other:?}"),
        }
    }

    #[test]
    fn parens_override_precedence() {
        let e = parse("([Measures].[A] - [Measures].[B]) / [Measures].[C]").unwrap();
        match e {
            Expr::Bin {
                op: BinOp::Div,
                left,
                ..
            } => match *left {
                Expr::Bin { op: BinOp::Sub, .. } => {}
                other => panic!("expected Sub on the left, got {other:?}"),
            },
            other => panic!("expected Bin(Div), got {other:?}"),
        }
    }

    #[test]
    fn rejects_garbage() {
        assert!(matches!(parse(""), Err(ExprError::Empty)));
        assert!(matches!(parse("   "), Err(ExprError::Empty)));
        assert!(parse("[Measures].[A] +").is_err());
        assert!(parse("([Measures].[A]").is_err());
        assert!(parse("[Measures].[A] [Measures].[B]").is_err());
        assert!(parse("[Measures]").is_ok()); // single segment is fine
        assert!(parse("1 +").is_err());
    }

    #[test]
    fn parses_time_intelligence_function_calls() {
        let ytd = parse("YTD([Measures].[Sales Amount])").unwrap();
        assert!(matches!(ytd, Expr::Call { ref name, ref args } if name == "YTD" && args.len() == 1));

        let lag = parse("ParallelPeriod([Time].[Quarter], -1, [Measures].[Sales Amount])").unwrap();
        match lag {
            Expr::Call { name, args } => {
                assert_eq!(name, "ParallelPeriod");
                assert_eq!(args.len(), 3);
                assert_eq!(args[1], Expr::Num(-1.0));
            }
            other => panic!("expected Call, got {other:?}"),
        }

        let share = parse("PctOfTotal([Measures].[Sales Amount]) * 100").unwrap();
        assert!(matches!(share, Expr::Bin { op: BinOp::Mul, .. }));
    }
}
