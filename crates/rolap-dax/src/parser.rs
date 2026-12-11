//! Recursive-descent DAX query parser over `logos` tokens.

use crate::ast::*;
use crate::lexer::{lex, DaxSpan, LexError, Token, TokenKind};

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum ParseError {
    #[error("{0}")]
    Lex(#[from] LexError),
    #[error("empty DAX query")]
    Empty,
    #[error("DAX syntax error at byte {offset}: {message}")]
    Syntax { offset: usize, message: String },
}

pub fn parse_dax(input: &str) -> Result<DaxQuery, ParseError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(ParseError::Empty);
    }
    let tokens = lex(trimmed)?;
    if tokens.is_empty() {
        return Err(ParseError::Empty);
    }
    let mut p = Parser {
        tokens,
        pos: 0,
        end_offset: trimmed.len(),
    };
    let query = p.parse_query()?;
    if let Some(tok) = p.peek() {
        return Err(ParseError::Syntax {
            offset: tok.span.start,
            message: format!("unexpected trailing token {:?}", tok.kind),
        });
    }
    Ok(query)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    end_offset: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_kind(&self) -> Option<&TokenKind> {
        self.peek().map(|t| &t.kind)
    }

    fn peek_n_kind(&self, n: usize) -> Option<&TokenKind> {
        self.tokens.get(self.pos + n).map(|t| &t.kind)
    }

    fn current_offset(&self) -> usize {
        self.peek().map_or(self.end_offset, |t| t.span.start)
    }

    fn bump(&mut self) -> Option<Token> {
        if self.pos < self.tokens.len() {
            let tok = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(tok)
        } else {
            None
        }
    }

    fn err(&self, message: impl Into<String>) -> ParseError {
        ParseError::Syntax {
            offset: self.current_offset(),
            message: message.into(),
        }
    }

    fn expect_kind(&mut self, want: &TokenKind, label: &str) -> Result<DaxSpan, ParseError> {
        match self.peek() {
            Some(tok) if &tok.kind == want => {
                let span = tok.span;
                self.pos += 1;
                Ok(span)
            }
            Some(tok) => Err(ParseError::Syntax {
                offset: tok.span.start,
                message: format!("expected {label}, found {:?}", tok.kind),
            }),
            None => Err(ParseError::Syntax {
                offset: self.end_offset,
                message: format!("expected {label}, reached end of input"),
            }),
        }
    }

    fn eat(&mut self, want: &TokenKind) -> bool {
        if self.peek_kind() == Some(want) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_query(&mut self) -> Result<DaxQuery, ParseError> {
        let mut defines = Vec::new();
        if self.eat(&TokenKind::Define) {
            while matches!(self.peek_kind(), Some(TokenKind::Var | TokenKind::Measure)) {
                defines.push(self.parse_define()?);
            }
        }
        self.expect_kind(&TokenKind::Evaluate, "EVALUATE")?;
        let evaluate = self.parse_table_expr()?;
        let mut order_by = Vec::new();
        if self.eat(&TokenKind::Order) {
            self.expect_kind(&TokenKind::By, "BY")?;
            loop {
                let expr = self.parse_expr()?;
                let asc = if self.eat(&TokenKind::Desc) {
                    false
                } else {
                    let _ = self.eat(&TokenKind::Asc);
                    true
                };
                order_by.push(OrderByItem { expr, asc });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        Ok(DaxQuery {
            defines,
            evaluate,
            order_by,
        })
    }

    fn parse_define(&mut self) -> Result<DaxDefine, ParseError> {
        if self.eat(&TokenKind::Var) {
            let name = match self.bump().map(|t| t.kind) {
                Some(TokenKind::Ident(s)) => s,
                _ => return Err(self.err("expected variable identifier after VAR")),
            };
            self.expect_kind(&TokenKind::Eq, "'='")?;
            let value = if self.looks_like_table_expr() {
                DaxVarValue::Table(self.parse_table_expr()?)
            } else {
                DaxVarValue::Expr(self.parse_expr()?)
            };
            return Ok(DaxDefine::Var { name, value });
        }

        self.expect_kind(&TokenKind::Measure, "MEASURE")?;
        let table = match self.bump().map(|t| t.kind) {
            Some(TokenKind::QuotedTable(t)) | Some(TokenKind::Ident(t)) => t,
            _ => return Err(self.err("expected table name in DEFINE MEASURE")),
        };
        let name = match self.bump().map(|t| t.kind) {
            Some(TokenKind::BracketIdent(m)) => m,
            _ => return Err(self.err("expected [MeasureName] in DEFINE MEASURE")),
        };
        self.expect_kind(&TokenKind::Eq, "'='")?;
        let expr = self.parse_expr()?;
        Ok(DaxDefine::Measure { table, name, expr })
    }

    fn looks_like_table_expr(&self) -> bool {
        match self.peek_kind() {
            Some(TokenKind::LBrace) | Some(TokenKind::QuotedTable(_)) => true,
            Some(TokenKind::Ident(name)) => {
                let u = name.to_ascii_uppercase();
                matches!(
                    u.as_str(),
                    "SUMMARIZECOLUMNS"
                        | "TOPN"
                        | "FILTER"
                        | "CALCULATETABLE"
                        | "TREATAS"
                        | "KEEPFILTERS"
                        | "ROW"
                        | "VALUES"
                        | "ALL"
                ) && matches!(self.peek_n_kind(1), Some(TokenKind::LParen))
            }
            _ => false,
        }
    }

    fn parse_table_expr(&mut self) -> Result<DaxTableExpr, ParseError> {
        if self.eat(&TokenKind::LBrace) {
            let mut items = Vec::new();
            if !matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                loop {
                    if self.eat(&TokenKind::LParen) {
                        items.push(self.parse_expr()?);
                        self.expect_kind(&TokenKind::RParen, "')'")?;
                    } else {
                        items.push(self.parse_expr()?);
                    }
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
            }
            self.expect_kind(&TokenKind::RBrace, "'}'")?;
            return Ok(DaxTableExpr::TableConstructor(items));
        }

        if let Some(TokenKind::QuotedTable(t)) = self.peek_kind().cloned() {
            if !matches!(self.peek_n_kind(1), Some(TokenKind::BracketIdent(_))) {
                self.pos += 1;
                return Ok(DaxTableExpr::TableRef(t));
            }
        }

        if let Some(TokenKind::Ident(name)) = self.peek_kind().cloned() {
            if matches!(self.peek_n_kind(1), Some(TokenKind::LParen)) {
                let upper = name.to_ascii_uppercase();
                return match upper.as_str() {
                    "SUMMARIZECOLUMNS" => self.parse_summarize_columns(),
                    "TOPN" => self.parse_topn(),
                    "FILTER" => self.parse_filter_table(),
                    "CALCULATETABLE" => self.parse_calculatetable(),
                    "TREATAS" => self.parse_treatas(),
                    "KEEPFILTERS" => self.parse_keepfilters(),
                    "ROW" => self.parse_row(),
                    "VALUES" | "ALL" => self.parse_values_or_all(),
                    _ => Err(self.err(format!("unsupported DAX table function '{name}'"))),
                };
            }
            // Bare variable reference or unquoted table name
            if !matches!(self.peek_n_kind(1), Some(TokenKind::BracketIdent(_))) {
                self.pos += 1;
                return Ok(DaxTableExpr::VarRef(name));
            }
        }

        Err(self.err("expected DAX table expression"))
    }

    fn parse_summarize_columns(&mut self) -> Result<DaxTableExpr, ParseError> {
        self.pos += 1; // SUMMARIZECOLUMNS
        self.expect_kind(&TokenKind::LParen, "'('")?;
        let mut group_by = Vec::new();
        let mut filters = Vec::new();
        let mut projections = Vec::new();

        if !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            loop {
                // 1. "Alias", <expr>
                if let Some(TokenKind::Str(alias)) = self.peek_kind().cloned() {
                    if matches!(self.peek_n_kind(1), Some(TokenKind::Comma)) {
                        self.pos += 2; // string + comma
                        let expr = self.parse_expr()?;
                        projections.push((alias, expr));
                    } else {
                        let expr = self.parse_expr()?;
                        filters.push(DaxTableExpr::FilterPredicate(expr));
                    }
                } else if self.is_standalone_col_ref_arg() {
                    // 2. 'Table'[Column] followed directly by ',' or ')'
                    let col = self.parse_col_ref()?;
                    group_by.push(col);
                } else if self.looks_like_table_expr() {
                    // 3. Filter table (TREATAS / FILTER / CALCULATETABLE / KEEPFILTERS / VALUES / ALL)
                    filters.push(self.parse_table_expr()?);
                } else if matches!(self.peek_kind(), Some(TokenKind::Ident(_)))
                    && matches!(self.peek_n_kind(1), Some(TokenKind::Comma | TokenKind::RParen))
                {
                    // 4. VAR filter table reference (e.g. __DS0FilterTable)
                    if let Some(Token {
                        kind: TokenKind::Ident(var),
                        ..
                    }) = self.bump()
                    {
                        filters.push(DaxTableExpr::VarRef(var));
                    }
                } else {
                    // 5. Boolean predicate expression
                    let expr = self.parse_expr()?;
                    filters.push(DaxTableExpr::FilterPredicate(expr));
                }

                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect_kind(&TokenKind::RParen, "')'")?;
        Ok(DaxTableExpr::SummarizeColumns {
            group_by,
            filters,
            projections,
        })
    }

    fn is_standalone_col_ref_arg(&self) -> bool {
        matches!(
            self.peek_kind(),
            Some(TokenKind::QuotedTable(_) | TokenKind::Ident(_))
        ) && matches!(self.peek_n_kind(1), Some(TokenKind::BracketIdent(_)))
            && matches!(self.peek_n_kind(2), Some(TokenKind::Comma | TokenKind::RParen))
    }

    fn parse_topn(&mut self) -> Result<DaxTableExpr, ParseError> {
        self.pos += 1; // TOPN
        self.expect_kind(&TokenKind::LParen, "'('")?;
        let count_expr = self.parse_expr()?;
        let count = match count_expr {
            DaxExpr::Num(n) if n >= 0.0 => n as u32,
            _ => return Err(self.err("TOPN count must be a non-negative integer")),
        };
        self.expect_kind(&TokenKind::Comma, "','")?;
        let table = self.parse_table_expr()?;
        let mut order_by = Vec::new();
        while self.eat(&TokenKind::Comma) {
            let expr = self.parse_expr()?;
            let mut asc = true;
            if self.eat(&TokenKind::Comma) {
                match self.peek_kind().cloned() {
                    Some(TokenKind::Asc) => {
                        self.pos += 1;
                        asc = true;
                    }
                    Some(TokenKind::Desc) => {
                        self.pos += 1;
                        asc = false;
                    }
                    Some(TokenKind::Integer(0)) => {
                        self.pos += 1;
                        asc = false;
                    }
                    Some(TokenKind::Integer(1)) => {
                        self.pos += 1;
                        asc = true;
                    }
                    Some(TokenKind::False) => {
                        self.pos += 1;
                        asc = false;
                    }
                    Some(TokenKind::True) => {
                        self.pos += 1;
                        asc = true;
                    }
                    _ => {
                        // Omitted direction — next comma starts another order expression
                        let _ = self.pos;
                    }
                }
            }
            order_by.push(OrderByItem { expr, asc });
        }
        self.expect_kind(&TokenKind::RParen, "')'")?;
        Ok(DaxTableExpr::TopN {
            count,
            table: Box::new(table),
            order_by,
        })
    }

    fn parse_filter_table(&mut self) -> Result<DaxTableExpr, ParseError> {
        self.pos += 1; // FILTER
        self.expect_kind(&TokenKind::LParen, "'('")?;
        let table = self.parse_table_expr()?;
        self.expect_kind(&TokenKind::Comma, "','")?;
        let condition = self.parse_expr()?;
        self.expect_kind(&TokenKind::RParen, "')'")?;
        Ok(DaxTableExpr::Filter {
            table: Box::new(table),
            condition,
        })
    }

    fn parse_calculatetable(&mut self) -> Result<DaxTableExpr, ParseError> {
        self.pos += 1; // CALCULATETABLE
        self.expect_kind(&TokenKind::LParen, "'('")?;
        let table = self.parse_table_expr()?;
        let mut filters = Vec::new();
        while self.eat(&TokenKind::Comma) {
            if self.looks_like_table_expr() {
                filters.push(self.parse_table_expr()?);
            } else if matches!(self.peek_kind(), Some(TokenKind::Ident(_)))
                && matches!(self.peek_n_kind(1), Some(TokenKind::Comma | TokenKind::RParen))
            {
                if let Some(Token {
                    kind: TokenKind::Ident(var),
                    ..
                }) = self.bump()
                {
                    filters.push(DaxTableExpr::VarRef(var));
                }
            } else {
                filters.push(DaxTableExpr::FilterPredicate(self.parse_expr()?));
            }
        }
        self.expect_kind(&TokenKind::RParen, "')'")?;
        Ok(DaxTableExpr::Calculatetable {
            table: Box::new(table),
            filters,
        })
    }

    fn parse_treatas(&mut self) -> Result<DaxTableExpr, ParseError> {
        self.pos += 1; // TREATAS
        self.expect_kind(&TokenKind::LParen, "'('")?;
        let values = match self.parse_table_expr()? {
            DaxTableExpr::TableConstructor(v) => v,
            DaxTableExpr::FilterPredicate(e) => vec![e],
            _ => return Err(self.err("TREATAS expects a {...} value list")),
        };
        self.expect_kind(&TokenKind::Comma, "','")?;
        let target = self.parse_col_ref()?;
        self.expect_kind(&TokenKind::RParen, "')'")?;
        Ok(DaxTableExpr::TreatAs { values, target })
    }

    fn parse_keepfilters(&mut self) -> Result<DaxTableExpr, ParseError> {
        self.pos += 1; // KEEPFILTERS
        self.expect_kind(&TokenKind::LParen, "'('")?;
        let inner = if self.looks_like_table_expr() {
            self.parse_table_expr()?
        } else {
            DaxTableExpr::FilterPredicate(self.parse_expr()?)
        };
        self.expect_kind(&TokenKind::RParen, "')'")?;
        Ok(DaxTableExpr::KeepFilters {
            inner: Box::new(inner),
        })
    }

    fn parse_row(&mut self) -> Result<DaxTableExpr, ParseError> {
        self.pos += 1; // ROW
        self.expect_kind(&TokenKind::LParen, "'('")?;
        let mut projections = Vec::new();
        if !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            loop {
                let alias = match self.bump().map(|t| t.kind) {
                    Some(TokenKind::Str(s)) => s,
                    _ => return Err(self.err("ROW expects quoted column alias string")),
                };
                self.expect_kind(&TokenKind::Comma, "','")?;
                let expr = self.parse_expr()?;
                projections.push((alias, expr));
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect_kind(&TokenKind::RParen, "')'")?;
        Ok(DaxTableExpr::Row { projections })
    }

    fn parse_values_or_all(&mut self) -> Result<DaxTableExpr, ParseError> {
        self.pos += 1; // VALUES | ALL
        self.expect_kind(&TokenKind::LParen, "'('")?;
        let res = if matches!(self.peek_n_kind(1), Some(TokenKind::BracketIdent(_))) {
            DaxTableExpr::ColumnValues(self.parse_col_ref()?)
        } else {
            let tbl = match self.bump().map(|t| t.kind) {
                Some(TokenKind::QuotedTable(t)) | Some(TokenKind::Ident(t)) => t,
                _ => return Err(self.err("VALUES/ALL expects table or column reference")),
            };
            DaxTableExpr::TableRef(tbl)
        };
        self.expect_kind(&TokenKind::RParen, "')'")?;
        Ok(res)
    }

    fn parse_col_ref(&mut self) -> Result<DaxColumnRef, ParseError> {
        let table = match self.bump().map(|t| t.kind) {
            Some(TokenKind::QuotedTable(t)) | Some(TokenKind::Ident(t)) => t,
            _ => return Err(self.err("expected table name before [Column]")),
        };
        let column = match self.bump().map(|t| t.kind) {
            Some(TokenKind::BracketIdent(c)) => c,
            _ => return Err(self.err("expected [Column] name")),
        };
        Ok(DaxColumnRef { table, column })
    }

    // ── Scalar Expressions ───────────────────────────────────────────────

    fn parse_expr(&mut self) -> Result<DaxExpr, ParseError> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<DaxExpr, ParseError> {
        let mut left = self.parse_and()?;
        while matches!(self.peek_kind(), Some(TokenKind::OrOr | TokenKind::OrKw)) {
            self.pos += 1;
            let right = self.parse_and()?;
            left = DaxExpr::Bin {
                left: Box::new(left),
                op: DaxBinOp::Or,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<DaxExpr, ParseError> {
        let mut left = self.parse_cmp()?;
        while matches!(self.peek_kind(), Some(TokenKind::AndAnd | TokenKind::AndKw)) {
            self.pos += 1;
            let right = self.parse_cmp()?;
            left = DaxExpr::Bin {
                left: Box::new(left),
                op: DaxBinOp::And,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_cmp(&mut self) -> Result<DaxExpr, ParseError> {
        let mut left = self.parse_add()?;
        loop {
            if self.eat(&TokenKind::In) {
                self.expect_kind(&TokenKind::LBrace, "'{'")?;
                let mut rhs = Vec::new();
                if !matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                    loop {
                        rhs.push(self.parse_expr()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.expect_kind(&TokenKind::RBrace, "'}'")?;
                left = DaxExpr::In {
                    lhs: Box::new(left),
                    rhs,
                };
                continue;
            }
            let op = match self.peek_kind() {
                Some(TokenKind::Eq) => DaxBinOp::Eq,
                Some(TokenKind::Neq | TokenKind::BangEq) => DaxBinOp::Neq,
                Some(TokenKind::Lt) => DaxBinOp::Lt,
                Some(TokenKind::LtEq) => DaxBinOp::LtEq,
                Some(TokenKind::Gt) => DaxBinOp::Gt,
                Some(TokenKind::GtEq) => DaxBinOp::GtEq,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_add()?;
            left = DaxExpr::Bin {
                left: Box::new(left),
                op,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_add(&mut self) -> Result<DaxExpr, ParseError> {
        let mut left = self.parse_mul()?;
        loop {
            let op = match self.peek_kind() {
                Some(TokenKind::Plus) => DaxBinOp::Add,
                Some(TokenKind::Minus) => DaxBinOp::Sub,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_mul()?;
            left = DaxExpr::Bin {
                left: Box::new(left),
                op,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<DaxExpr, ParseError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek_kind() {
                Some(TokenKind::Star) => DaxBinOp::Mul,
                Some(TokenKind::Slash) => DaxBinOp::Div,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_unary()?;
            left = DaxExpr::Bin {
                left: Box::new(left),
                op,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<DaxExpr, ParseError> {
        if self.eat(&TokenKind::NotKw) {
            return Ok(DaxExpr::UnaryNot(Box::new(self.parse_unary()?)));
        }
        if self.eat(&TokenKind::Minus) {
            let inner = self.parse_unary()?;
            return match inner {
                DaxExpr::Num(n) => Ok(DaxExpr::Num(-n)),
                other => Ok(DaxExpr::UnaryNeg(Box::new(other))),
            };
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<DaxExpr, ParseError> {
        let tok = match self.peek().cloned() {
            Some(t) => t,
            None => return Err(self.err("expected DAX expression")),
        };
        match tok.kind {
            TokenKind::LParen => {
                self.pos += 1;
                let inner = self.parse_expr()?;
                self.expect_kind(&TokenKind::RParen, "')'")?;
                Ok(inner)
            }
            TokenKind::True => {
                self.pos += 1;
                Ok(DaxExpr::Bool(true))
            }
            TokenKind::False => {
                self.pos += 1;
                Ok(DaxExpr::Bool(false))
            }
            TokenKind::Str(s) => {
                self.pos += 1;
                Ok(DaxExpr::Str(s))
            }
            TokenKind::Integer(n) => {
                self.pos += 1;
                Ok(DaxExpr::Num(n as f64))
            }
            TokenKind::Float(f) => {
                self.pos += 1;
                Ok(DaxExpr::Num(f.into_inner()))
            }
            TokenKind::BracketIdent(name) => {
                self.pos += 1;
                Ok(DaxExpr::MeasureRef(name))
            }
            TokenKind::QuotedTable(table) => {
                self.pos += 1;
                let col = match self.bump().map(|t| t.kind) {
                    Some(TokenKind::BracketIdent(c)) => c,
                    _ => return Err(self.err("expected [Column] after quoted table name")),
                };
                Ok(DaxExpr::ColumnRef(DaxColumnRef { table, column: col }))
            }
            TokenKind::Ident(name) => {
                self.pos += 1;
                if self.eat(&TokenKind::LParen) {
                    let mut args = Vec::new();
                    if !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                        loop {
                            args.push(self.parse_expr()?);
                            if !self.eat(&TokenKind::Comma) {
                                break;
                            }
                        }
                    }
                    self.expect_kind(&TokenKind::RParen, "')'")?;
                    Ok(DaxExpr::Call { name, args })
                } else if let Some(TokenKind::BracketIdent(col)) = self.peek_kind().cloned() {
                    self.pos += 1;
                    Ok(DaxExpr::ColumnRef(DaxColumnRef {
                        table: name,
                        column: col,
                    }))
                } else {
                    Ok(DaxExpr::VarRef(name))
                }
            }
            other => Err(ParseError::Syntax {
                offset: tok.span.start,
                message: format!("unexpected token {:?} in scalar expression", other),
            }),
        }
    }
}
