//! RBAC predicate model (Phase 1 Step 1.5).
//!
//! Predicates are conjunctions of attribute comparisons over dimension
//! attributes and session attributes, e.g.
//! `category = $user.category AND year >= 2020`. Anything outside that
//! grammar is a validation error — never silently dropped (fail-safe per
//! `docs/SPEC.md` §3). Enforcement happens in Phase 2 at OLAP-IR injection
//! (ADR-0001); this module only parses, validates, and resolves.

use crate::{Cube, ValidationError};
use serde::{Deserialize, Serialize};

/// A literal value in a predicate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Literal {
    Str(String),
    Num(f64),
    Bool(bool),
}

/// Left/right side of a comparison: a dimension attribute (`category`), a
/// session attribute (`$user.region`, `$session.year`), a literal, or — for
/// `IN` — a literal list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Operand {
    Attr(String),
    Session(String),
    Lit(Literal),
    List(Vec<Literal>),
}

/// Comparison operators (closed set — extending it is a grammar change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmpOp {
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    In,
}

/// A parsed row-security predicate: conjunctions only (Phase 1 scope —
/// anything richer is Phase 2 grammar work; see `PLAN.md`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Predicate {
    And(Vec<Predicate>),
    Comparison {
        left: Operand,
        op: CmpOp,
        right: Operand,
    },
    LitBool(bool),
}

/// Access resolution for one role on one cube.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Access {
    /// Role has no row-security rule: full access.
    Unrestricted,
    /// Role is restricted by a validated predicate.
    Restricted(Predicate),
    /// Unknown role, or rule that cannot be proven safe: no access.
    Deny,
}

/// Resolve what `role` may see on `cube`. Default-deny: unknown roles and
/// unparseable predicates both resolve to [`Access::Deny`].
pub fn access(cube: &Cube, role: &str) -> Access {
    let Some(r) = cube.role(role) else {
        return Access::Deny;
    };
    let Some(rs) = &r.row_security else {
        return Access::Unrestricted;
    };
    match parse_predicate(&rs.predicate) {
        Ok(pred) => Access::Restricted(pred),
        Err(_) => Access::Deny,
    }
}

/// Validate a role's predicate against its dimension: grammar plus
/// attribute scope (every `Attr` must be a level column of the rule's own
/// dimension; session attributes must be `$user.*`/`$session.*`).
pub fn validate_predicate(
    cube: &Cube,
    role_name: &str,
    dimension: &str,
    predicate: &str,
) -> Vec<ValidationError> {
    let at = format!("cube {} > role '{role_name}'", cube.name);
    let pred = match parse_predicate(predicate) {
        Ok(p) => p,
        Err(e) => {
            return vec![ValidationError::new(
                "role-predicate-valid",
                at,
                format!("predicate does not parse as conjunctions of comparisons: {e}"),
            )];
        }
    };
    let allowed: std::collections::HashSet<&str> = cube
        .dimension(dimension)
        .map(|d| {
            d.hierarchies
                .iter()
                .flat_map(|h| h.levels.iter().map(|l| l.column.as_str()))
                .collect()
        })
        .unwrap_or_default();
    let mut errors = Vec::new();
    let mut check_operand = |op: &Operand, errors: &mut Vec<ValidationError>| match op {
        Operand::Attr(a) => {
            if !allowed.contains(a.as_str()) {
                errors.push(ValidationError::new(
                    "role-predicate-valid",
                    at.clone(),
                    format!("attribute '{a}' is not a level column of dimension '{dimension}'"),
                ));
            }
        }
        Operand::Session(s) => {
            if !(s.starts_with("$user.") || s.starts_with("$session.")) {
                errors.push(ValidationError::new(
                    "role-predicate-valid",
                    at.clone(),
                    format!("session attribute '{s}' must start with $user. or $session."),
                ));
            }
        }
        Operand::List(items) => {
            if items.is_empty() {
                errors.push(ValidationError::new(
                    "role-predicate-valid",
                    at.clone(),
                    "IN lists must not be empty".to_string(),
                ));
            }
        }
        Operand::Lit(_) => {}
    };
    fn walk(
        pred: &Predicate,
        f: &mut impl FnMut(&Operand, &mut Vec<ValidationError>),
        errors: &mut Vec<ValidationError>,
    ) {
        match pred {
            Predicate::And(parts) => parts.iter().for_each(|p| walk(p, f, errors)),
            Predicate::Comparison { left, right, .. } => {
                f(left, errors);
                f(right, errors);
            }
            Predicate::LitBool(_) => {}
        }
    }
    walk(&pred, &mut check_operand, &mut errors);
    errors
}

// ── Parser (hand-rolled recursive descent; no new deps) ──────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Tok {
    Ident(String),
    Session(String),
    Str(String),
    Num(f64),
    Bool(bool),
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    And,
    In,
    LParen,
    RParen,
    Comma,
}

fn tokenize(input: &str) -> Result<Vec<Tok>, String> {
    let mut toks = Vec::new();
    let mut chars = input.char_indices().peekable();
    while let Some((_, c)) = chars.peek().copied() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        if c == '(' {
            toks.push(Tok::LParen);
            chars.next();
            continue;
        }
        if c == ')' {
            toks.push(Tok::RParen);
            chars.next();
            continue;
        }
        if c == ',' {
            toks.push(Tok::Comma);
            chars.next();
            continue;
        }
        if c == '=' {
            toks.push(Tok::Eq);
            chars.next();
            continue;
        }
        if c == '!' {
            chars.next();
            if chars.peek().map(|(_, c)| *c) == Some('=') {
                chars.next();
                toks.push(Tok::NotEq);
            } else {
                return Err("expected '=' after '!'".to_string());
            }
            continue;
        }
        if c == '<' {
            chars.next();
            if chars.peek().map(|(_, c)| *c) == Some('=') {
                chars.next();
                toks.push(Tok::LtEq);
            } else {
                toks.push(Tok::Lt);
            }
            continue;
        }
        if c == '>' {
            chars.next();
            if chars.peek().map(|(_, c)| *c) == Some('=') {
                chars.next();
                toks.push(Tok::GtEq);
            } else {
                toks.push(Tok::Gt);
            }
            continue;
        }
        if c == '\'' || c == '"' {
            let quote = c;
            chars.next();
            let mut s = String::new();
            loop {
                match chars.next() {
                    Some((_, ch)) if ch == quote => break,
                    Some((_, ch)) => s.push(ch),
                    None => return Err("unterminated string literal".to_string()),
                }
            }
            toks.push(Tok::Str(s));
            continue;
        }
        if c.is_ascii_digit()
            || (c == '.'
                && chars
                    .clone()
                    .nth(1)
                    .map(|(_, d)| d.is_ascii_digit())
                    .unwrap_or(false))
        {
            let mut num = String::new();
            while let Some((_, d)) = chars.peek().copied() {
                if d.is_ascii_digit() || d == '.' {
                    num.push(d);
                    chars.next();
                } else {
                    break;
                }
            }
            toks.push(Tok::Num(
                num.parse::<f64>()
                    .map_err(|_| format!("bad number '{num}'"))?,
            ));
            continue;
        }
        if c == '$' {
            let mut name = String::new();
            while let Some((_, d)) = chars.peek().copied() {
                if d.is_alphanumeric() || d == '_' || d == '$' || d == '.' {
                    name.push(d);
                    chars.next();
                } else {
                    break;
                }
            }
            if name.is_empty() {
                return Err("bad session attribute".to_string());
            }
            toks.push(Tok::Session(name));
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let mut word = String::new();
            while let Some((_, d)) = chars.peek().copied() {
                if d.is_alphanumeric() || d == '_' {
                    word.push(d);
                    chars.next();
                } else {
                    break;
                }
            }
            match word.to_ascii_uppercase().as_str() {
                "AND" => toks.push(Tok::And),
                "IN" => toks.push(Tok::In),
                "TRUE" => toks.push(Tok::Bool(true)),
                "FALSE" => toks.push(Tok::Bool(false)),
                _ => toks.push(Tok::Ident(word)),
            }
            continue;
        }
        return Err(format!("unexpected character '{c}'"));
    }
    Ok(toks)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_pred(&mut self) -> Result<Predicate, String> {
        let mut parts = vec![self.parse_expr()?];
        while self.peek() == Some(&Tok::And) {
            self.next();
            parts.push(self.parse_expr()?);
        }
        if parts.len() == 1 {
            Ok(parts.pop().unwrap())
        } else {
            Ok(Predicate::And(parts))
        }
    }

    fn parse_expr(&mut self) -> Result<Predicate, String> {
        match self.peek().cloned() {
            Some(Tok::LParen) => {
                self.next();
                let p = self.parse_pred()?;
                match self.next() {
                    Some(Tok::RParen) => Ok(p),
                    _ => Err("expected ')'".to_string()),
                }
            }
            Some(Tok::Bool(b)) => {
                self.next();
                // A bare boolean must stand alone (or parenthesized), not
                // take part in a comparison.
                Ok(Predicate::LitBool(b))
            }
            _ => self.parse_comparison(),
        }
    }

    fn parse_operand(&mut self) -> Result<Operand, String> {
        match self.next() {
            Some(Tok::Ident(a)) => Ok(Operand::Attr(a)),
            Some(Tok::Session(s)) => Ok(Operand::Session(s)),
            Some(Tok::Str(s)) => Ok(Operand::Lit(Literal::Str(s))),
            Some(Tok::Num(n)) => Ok(Operand::Lit(Literal::Num(n))),
            Some(Tok::Bool(b)) => Ok(Operand::Lit(Literal::Bool(b))),
            other => Err(format!("expected operand, found {other:?}")),
        }
    }

    fn parse_comparison(&mut self) -> Result<Predicate, String> {
        let left = self.parse_operand()?;
        let op = match self.next() {
            Some(Tok::Eq) => CmpOp::Eq,
            Some(Tok::NotEq) => CmpOp::NotEq,
            Some(Tok::Lt) => CmpOp::Lt,
            Some(Tok::LtEq) => CmpOp::LtEq,
            Some(Tok::Gt) => CmpOp::Gt,
            Some(Tok::GtEq) => CmpOp::GtEq,
            Some(Tok::In) => CmpOp::In,
            other => return Err(format!("expected comparison operator, found {other:?}")),
        };
        if op == CmpOp::In {
            match self.next() {
                Some(Tok::LParen) => {}
                other => return Err(format!("expected '(' after IN, found {other:?}")),
            }
            let mut items = Vec::new();
            loop {
                match self.next() {
                    Some(Tok::Str(s)) => items.push(Literal::Str(s)),
                    Some(Tok::Num(n)) => items.push(Literal::Num(n)),
                    Some(Tok::Bool(b)) => items.push(Literal::Bool(b)),
                    other => return Err(format!("expected literal in IN list, found {other:?}")),
                }
                match self.next() {
                    Some(Tok::Comma) => continue,
                    Some(Tok::RParen) => break,
                    other => {
                        return Err(format!("expected ',' or ')' in IN list, found {other:?}"))
                    }
                }
            }
            return Ok(Predicate::Comparison {
                left,
                op,
                right: Operand::List(items),
            });
        }
        let right = self.parse_operand()?;
        Ok(Predicate::Comparison { left, op, right })
    }
}

/// Parse a predicate string into its AST.
pub fn parse_predicate(input: &str) -> Result<Predicate, String> {
    let toks = tokenize(input)?;
    if toks.is_empty() {
        return Err("empty predicate".to_string());
    }
    let mut p = Parser { toks, pos: 0 };
    let pred = p.parse_pred()?;
    if p.pos != p.toks.len() {
        return Err(format!(
            "trailing tokens after predicate: {:?}",
            &p.toks[p.pos..]
        ));
    }
    Ok(pred)
}

/// Authenticated user identity and server-bound role/session claims resolved
/// by the transport authentication layer (`ROLAP_USERS_JSON`, `[[users]]`,
/// bearer JWT, PG-Wire user table, or legacy `ROLAP_USERNAME` + `ROLAP_XMLA_ROLE`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPrincipal {
    pub username: String,
    pub allowed_roles: Vec<String>,
    pub default_role: Option<String>,
    pub is_admin: bool,
    pub session_attrs: std::collections::BTreeMap<String, String>,
}

impl UserPrincipal {
    /// Construct an unrestricted administrative principal.
    pub fn admin(username: impl Into<String>) -> Self {
        Self {
            username: username.into(),
            allowed_roles: Vec::new(),
            default_role: None,
            is_admin: true,
            session_attrs: std::collections::BTreeMap::new(),
        }
    }

    /// Construct a non-admin principal locked to a single role.
    pub fn with_role(username: impl Into<String>, role: impl Into<String>) -> Self {
        let role = role.into();
        Self {
            username: username.into(),
            allowed_roles: vec![role.clone()],
            default_role: Some(role),
            is_admin: false,
            session_attrs: std::collections::BTreeMap::new(),
        }
    }

    /// Construct a non-admin principal with an explicit allowlist and optional default role.
    pub fn restricted(
        username: impl Into<String>,
        allowed_roles: Vec<String>,
        default_role: Option<String>,
    ) -> Self {
        Self {
            username: username.into(),
            allowed_roles,
            default_role,
            is_admin: false,
            session_attrs: std::collections::BTreeMap::new(),
        }
    }

    /// Attach a server-bound user session attribute (prefixed with `$user.` in [`Self::session_map`]).
    pub fn with_session_attr(
        mut self,
        key: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        self.session_attrs.insert(key.into(), value.into());
        self
    }

    /// Return the authoritative `$user.*` attribute map for IR lowering.
    pub fn session_map(&self) -> std::collections::BTreeMap<String, String> {
        let mut out = std::collections::BTreeMap::new();
        for (k, v) in &self.session_attrs {
            let trimmed = k.trim();
            if trimmed.is_empty() {
                continue;
            }
            let key = if trimmed.starts_with("$user.") {
                trimmed.to_string()
            } else {
                format!("$user.{trimmed}")
            };
            out.insert(key, v.clone());
        }
        out
    }
}

/// Resolve and authorize the effective cube role for `principal`.
///
/// Security invariants (`AUD-P0-1`, `ADR-0001`):
/// - A client-requested role is never trusted for non-admin principals unless
///   it is present in `principal.allowed_roles` (case-insensitive).
/// - Both admin and non-admin callers are rejected if an explicit
///   `requested_role` does not exist on `cube.roles`.
/// - When `requested_role` is absent:
///   - Admins execute with `Ok(None)` (unrestricted).
///   - Restricted principals resolve `principal.default_role` (if in `allowed_roles`)
///     or the sole/first permitted role in `principal.allowed_roles`.
///   - If a restricted principal has no permitted role and `cube.roles` is non-empty,
///     authorization **fails closed** with `Err`.
///   - On a cube declaring zero roles (`cube.roles.is_empty()`), a restricted
///     principal with no role grant runs with `Ok(None)`.
pub fn authorize_role(
    cube: &Cube,
    principal: &UserPrincipal,
    requested_role: Option<&str>,
) -> Result<Option<String>, String> {
    let canonical_cube_role = |candidate: &str| -> Option<String> {
        cube.roles
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(candidate))
            .map(|r| r.name.clone())
    };

    let req = requested_role.map(str::trim).filter(|s| !s.is_empty());

    if let Some(req_name) = req {
        if !principal.is_admin
            && !principal
                .allowed_roles
                .iter()
                .any(|r| r.eq_ignore_ascii_case(req_name))
        {
            return Err(format!(
                "principal '{}' is not permitted to assume role '{}'",
                principal.username, req_name
            ));
        }
        let canon = canonical_cube_role(req_name).ok_or_else(|| {
            format!(
                "role '{}' is not defined on cube '{}'",
                req_name, cube.name
            )
        })?;
        return Ok(Some(canon));
    }

    if principal.is_admin {
        return Ok(None);
    }

    let default_candidate = principal
        .default_role
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let chosen = if let Some(def) = default_candidate {
        if !principal
            .allowed_roles
            .iter()
            .any(|r| r.eq_ignore_ascii_case(def))
        {
            return Err(format!(
                "principal '{}' default role '{}' is not in allowed_roles",
                principal.username, def
            ));
        }
        Some(def)
    } else if principal.allowed_roles.len() == 1 {
        Some(principal.allowed_roles[0].as_str())
    } else {
        principal
            .allowed_roles
            .first()
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };

    if let Some(role_name) = chosen {
        let canon = canonical_cube_role(role_name).ok_or_else(|| {
            format!(
                "role '{}' granted to '{}' is not defined on cube '{}'",
                role_name, principal.username, cube.name
            )
        })?;
        return Ok(Some(canon));
    }

    if !cube.roles.is_empty() {
        return Err(format!(
            "principal '{}' has no authorized role for RLS-protected cube '{}'",
            principal.username, cube.name
        ));
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_equality_with_session_attr() {
        let p = parse_predicate("category = $user.category").unwrap();
        assert_eq!(
            p,
            Predicate::Comparison {
                left: Operand::Attr("category".to_string()),
                op: CmpOp::Eq,
                right: Operand::Session("$user.category".to_string()),
            }
        );
    }

    #[test]
    fn parses_conjunction_and_in_list() {
        let p = parse_predicate("year >= 2020 AND region IN ('East', 'West')").unwrap();
        match p {
            Predicate::And(parts) => {
                assert_eq!(parts.len(), 2);
                assert!(matches!(
                    parts[1],
                    Predicate::Comparison { op: CmpOp::In, .. }
                ));
            }
            other => panic!("expected And, got {other:?}"),
        }
    }

    #[test]
    fn parses_bool_literal() {
        assert_eq!(parse_predicate("true").unwrap(), Predicate::LitBool(true));
    }

    #[test]
    fn rejects_disjunction_and_garbage() {
        assert!(parse_predicate("a = 1 OR b = 2").is_err());
        assert!(parse_predicate("").is_err());
        assert!(parse_predicate("category ==").is_err());
        assert!(parse_predicate("region IN ()").is_err());
    }

    fn test_cube_with_roles() -> Cube {
        let yaml = r#"
cube:
  name: Sales
  datasource: ch
  fact_table: fact_sales
  grain: order_line
  dimensions:
    - name: Store
      table: dim_store
      join:
        fact_column: store_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Store
          levels:
            - name: Country
              column: country
  measures:
    - name: NetSales
      column: net_sales
      aggregation: sum
  roles:
    - name: WestManager
      row_security:
        dimension: Store
        predicate: "country = 'USA'"
"#;
        let model = crate::SemanticModel::load_str(yaml, "inline").unwrap();
        model.cubes()[0].clone()
    }

    #[test]
    fn authorize_role_prevents_escalation_and_fails_closed() {
        let cube = test_cube_with_roles();
        let locked = UserPrincipal::with_role("alice", "WestManager");

        // Caller omitting role gets locked default role
        assert_eq!(
            authorize_role(&cube, &locked, None).unwrap().as_deref(),
            Some("WestManager")
        );
        // Caller matching case-insensitive gets canonical role name
        assert_eq!(
            authorize_role(&cube, &locked, Some("westmanager"))
                .unwrap()
                .as_deref(),
            Some("WestManager")
        );
        // Caller trying to escalate to another role is rejected
        assert!(authorize_role(&cube, &locked, Some("Admin")).is_err());

        // Non-admin with empty grants fails closed on a cube defining roles
        let unprivileged = UserPrincipal::restricted("bob", Vec::new(), None);
        assert!(authorize_role(&cube, &unprivileged, None).is_err());

        // Admin may omit role or pick a declared role, but still rejects unknown roles
        let admin = UserPrincipal::admin("root");
        assert_eq!(authorize_role(&cube, &admin, None).unwrap(), None);
        assert_eq!(
            authorize_role(&cube, &admin, Some("WestManager"))
                .unwrap()
                .as_deref(),
            Some("WestManager")
        );
        assert!(authorize_role(&cube, &admin, Some("NoSuchRole")).is_err());

        // Unrestricted cube allows non-admin with empty grants when no role is requested
        let mut open_cube = cube;
        open_cube.roles.clear();
        assert_eq!(authorize_role(&open_cube, &unprivileged, None).unwrap(), None);
        assert!(authorize_role(&open_cube, &admin, Some("NoSuchRole")).is_err());
    }
}
