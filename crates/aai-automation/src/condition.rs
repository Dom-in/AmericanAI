//! The condition language: a small, safe, typed expression language evaluated
//! over JSON (the trigger payload and previous step outputs).
//!
//! ```text
//! expr     := or
//! or       := and ( ("or" | "||") and )*
//! and      := unary ( ("and" | "&&") unary )*
//! unary    := ("not" | "!") unary | comparison
//! compare  := operand ( op operand )?
//! op       := "==" | "!=" | "<" | "<=" | ">" | ">=" | "contains" | "starts_with" | "ends_with" | "in"
//! operand  := literal | list | path | "exists" "(" path ")" | "(" expr ")"
//! literal  := "double" | 'single' quoted string | number | true | false | null
//! list     := "[" ( literal ("," literal)* )? "]"
//! path     := see `crate::path`
//! ```
//!
//! There are no function calls (other than the `exists(path)` form), no
//! arithmetic, no assignment and no access to anything but the document handed
//! to [`Expr::eval`]. Evaluation is pure and total: a missing field or a type
//! mismatch makes the comparison false, it never panics or errors.
//!
//! Semantics worth knowing:
//! * A missing field compares equal to `null` (`payload.x == null` is true when
//!   `x` is absent). Use `exists(payload.x)` to tell the two apart.
//! * `<`, `<=`, `>`, `>=` are defined for number/number and string/string only.
//! * `contains`: substring for strings, membership for arrays, key presence for objects.
//! * `in` is `contains` with the operands swapped.
//! * Numbers compare by value (`1 == 1.0`); strings never coerce to numbers.
//! * In boolean position only `true` is true; any other value, or a missing one, is false.

use crate::path::{Path, scan_path, scan_quoted};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::cmp::Ordering;
use thiserror::Error;

/// Longest accepted expression source, in bytes.
pub const MAX_SOURCE_LEN: usize = 4096;
/// Deepest accepted nesting of parentheses / `not`.
const MAX_DEPTH: usize = 48;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message} (at position {position})")]
pub struct ConditionError {
    pub message: String,
    /// Byte offset into the source.
    pub position: usize,
}

fn err<T>(message: impl Into<String>, position: usize) -> Result<T, ConditionError> {
    Err(ConditionError {
        message: message.into(),
        position,
    })
}

/// A condition as stored in a workflow definition: the expression source.
///
/// It is kept as text so a definition with a broken condition can still be
/// loaded and shown by an editor; [`crate::validate`] reports the syntax error
/// at save time. The empty condition is always true.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Condition(pub String);

impl Condition {
    pub fn new(src: impl Into<String>) -> Self {
        Self(src.into())
    }

    /// The condition that always holds.
    pub fn always() -> Self {
        Self(String::new())
    }

    pub fn is_always(&self) -> bool {
        self.0.trim().is_empty()
    }

    pub fn source(&self) -> &str {
        &self.0
    }

    pub fn parse(&self) -> Result<Expr, ConditionError> {
        if self.is_always() {
            return Ok(Expr::Literal {
                value: Value::Bool(true),
            });
        }
        Expr::parse(&self.0)
    }

    /// Parse and evaluate. A condition that does not parse is an error, never "false".
    pub fn eval(&self, doc: &Value) -> Result<bool, ConditionError> {
        Ok(self.parse()?.eval(doc))
    }
}

impl From<&str> for Condition {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    StartsWith,
    EndsWith,
    In,
}

/// The parsed form. Serialisable so an editor can render a condition as a tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "node", rename_all = "snake_case")]
pub enum Expr {
    Literal {
        value: Value,
    },
    Field {
        path: Path,
    },
    Exists {
        path: Path,
    },
    Not {
        expr: Box<Expr>,
    },
    And {
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Or {
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Compare {
        op: CmpOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
}

impl Expr {
    pub fn parse(src: &str) -> Result<Expr, ConditionError> {
        if src.len() > MAX_SOURCE_LEN {
            return err(
                format!("condition is longer than {MAX_SOURCE_LEN} bytes"),
                0,
            );
        }
        let tokens = lex(src)?;
        let mut p = Parser {
            tokens: &tokens,
            pos: 0,
            end: src.len(),
        };
        let expr = p.or(0)?;
        match p.peek() {
            None => Ok(expr),
            Some((tok, at)) => err(format!("unexpected {}", tok.describe()), *at),
        }
    }

    /// Evaluate to a truth value. Total: never panics, never errors.
    pub fn eval(&self, doc: &Value) -> bool {
        matches!(self.value(doc).as_deref(), Some(Value::Bool(true)))
    }

    /// The value of this node; `None` is "missing".
    fn value<'a>(&'a self, doc: &'a Value) -> Option<Cow<'a, Value>> {
        let b = |v: bool| Some(Cow::Owned(Value::Bool(v)));
        match self {
            Expr::Literal { value } => Some(Cow::Borrowed(value)),
            Expr::Field { path } => path.lookup(doc).map(Cow::Borrowed),
            Expr::Exists { path } => b(path.lookup(doc).is_some()),
            Expr::Not { expr } => b(!expr.eval(doc)),
            Expr::And { left, right } => b(left.eval(doc) && right.eval(doc)),
            Expr::Or { left, right } => b(left.eval(doc) || right.eval(doc)),
            Expr::Compare { op, left, right } => b(compare(
                *op,
                left.value(doc).as_deref(),
                right.value(doc).as_deref(),
            )),
        }
    }

    /// Every field path the expression reads.
    pub fn paths(&self) -> Vec<&Path> {
        let mut out = Vec::new();
        self.collect_paths(&mut out);
        out
    }

    fn collect_paths<'a>(&'a self, out: &mut Vec<&'a Path>) {
        match self {
            Expr::Literal { .. } => {}
            Expr::Field { path } | Expr::Exists { path } => out.push(path),
            Expr::Not { expr } => expr.collect_paths(out),
            Expr::And { left, right }
            | Expr::Or { left, right }
            | Expr::Compare { left, right, .. } => {
                left.collect_paths(out);
                right.collect_paths(out);
            }
        }
    }

    /// Static type problems that make (part of) the expression pointless:
    /// comparisons between literals of incompatible types, and non-boolean
    /// literals used as a truth value.
    pub fn type_problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.check_bool(&mut out);
        out
    }

    fn check_bool(&self, out: &mut Vec<String>) {
        match self {
            Expr::Literal { value } if !value.is_boolean() => out.push(format!(
                "literal {value} is used as a condition but is not true/false"
            )),
            Expr::Literal { .. } | Expr::Field { .. } | Expr::Exists { .. } => {}
            Expr::Not { expr } => expr.check_bool(out),
            Expr::And { left, right } | Expr::Or { left, right } => {
                left.check_bool(out);
                right.check_bool(out);
            }
            Expr::Compare { op, left, right } => {
                for side in [left, right] {
                    if !matches!(**side, Expr::Literal { .. } | Expr::Field { .. }) {
                        side.check_bool(out);
                    }
                }
                check_operand_types(*op, left, right, out);
            }
        }
    }
}

fn literal(e: &Expr) -> Option<&Value> {
    match e {
        Expr::Literal { value } => Some(value),
        _ => None,
    }
}

fn check_operand_types(op: CmpOp, left: &Expr, right: &Expr, out: &mut Vec<String>) {
    let (l, r) = (literal(left), literal(right));
    let orderable = |v: &Value| v.is_number() || v.is_string();
    match op {
        CmpOp::Lt | CmpOp::Le | CmpOp::Gt | CmpOp::Ge => {
            for v in [l, r].into_iter().flatten() {
                if !orderable(v) {
                    out.push(format!("ordering comparison with {v} is always false (only numbers and strings can be ordered)"));
                }
            }
            if let (Some(a), Some(b)) = (l, r)
                && orderable(a)
                && orderable(b)
                && a.is_number() != b.is_number()
            {
                out.push(format!("comparing {a} with {b} is always false (a number and a string are never ordered)"));
            }
        }
        CmpOp::StartsWith | CmpOp::EndsWith => {
            for v in [l, r].into_iter().flatten() {
                if !v.is_string() {
                    out.push(format!(
                        "starts_with/ends_with need strings, {v} is not one"
                    ));
                }
            }
        }
        CmpOp::Contains => {
            if let Some(v) = l
                && !(v.is_string() || v.is_array() || v.is_object())
            {
                out.push(format!("{v} cannot contain anything (contains needs a string, list or object on the left)"));
            }
        }
        CmpOp::In => {
            if let Some(v) = r
                && !(v.is_string() || v.is_array() || v.is_object())
            {
                out.push(format!(
                    "nothing can be `in` {v} (in needs a string, list or object on the right)"
                ));
            }
        }
        CmpOp::Eq | CmpOp::Ne => {}
    }
}

// ---------------------------------------------------------------------------
// Evaluation
// ---------------------------------------------------------------------------

fn compare(op: CmpOp, left: Option<&Value>, right: Option<&Value>) -> bool {
    match op {
        CmpOp::Eq => json_eq(left.unwrap_or(&Value::Null), right.unwrap_or(&Value::Null)),
        CmpOp::Ne => !json_eq(left.unwrap_or(&Value::Null), right.unwrap_or(&Value::Null)),
        CmpOp::Lt => order(left, right).is_some_and(Ordering::is_lt),
        CmpOp::Le => order(left, right).is_some_and(Ordering::is_le),
        CmpOp::Gt => order(left, right).is_some_and(Ordering::is_gt),
        CmpOp::Ge => order(left, right).is_some_and(Ordering::is_ge),
        CmpOp::Contains => contains(left, right),
        CmpOp::In => contains(right, left),
        CmpOp::StartsWith => both_str(left, right).is_some_and(|(a, b)| a.starts_with(b)),
        CmpOp::EndsWith => both_str(left, right).is_some_and(|(a, b)| a.ends_with(b)),
    }
}

fn both_str<'a>(l: Option<&'a Value>, r: Option<&'a Value>) -> Option<(&'a str, &'a str)> {
    Some((l?.as_str()?, r?.as_str()?))
}

fn order(l: Option<&Value>, r: Option<&Value>) -> Option<Ordering> {
    match (l?, r?) {
        (Value::Number(a), Value::Number(b)) => num_cmp(a, b),
        (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
        _ => None,
    }
}

fn num_cmp(a: &serde_json::Number, b: &serde_json::Number) -> Option<Ordering> {
    if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64()) {
        return Some(x.cmp(&y));
    }
    if let (Some(x), Some(y)) = (a.as_u64(), b.as_u64()) {
        return Some(x.cmp(&y));
    }
    a.as_f64()?.partial_cmp(&b.as_f64()?)
}

/// Structural equality with numbers compared by value.
fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => num_cmp(x, y) == Some(Ordering::Equal),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
        }
        _ => a == b,
    }
}

fn contains(haystack: Option<&Value>, needle: Option<&Value>) -> bool {
    let (Some(haystack), Some(needle)) = (haystack, needle) else {
        return false;
    };
    match (haystack, needle) {
        (Value::String(h), Value::String(n)) => h.contains(n.as_str()),
        (Value::Array(items), n) => items.iter().any(|i| json_eq(i, n)),
        (Value::Object(map), Value::String(key)) => map.contains_key(key),
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Op(CmpOp),
    And,
    Or,
    Not,
    Exists,
    Lit(Value),
    Field(Path),
}

impl Tok {
    fn describe(&self) -> String {
        match self {
            Tok::LParen => "'('".into(),
            Tok::RParen => "')'".into(),
            Tok::LBracket => "'['".into(),
            Tok::RBracket => "']'".into(),
            Tok::Comma => "','".into(),
            Tok::Op(_) => "comparison operator".into(),
            Tok::And => "'and'".into(),
            Tok::Or => "'or'".into(),
            Tok::Not => "'not'".into(),
            Tok::Exists => "'exists'".into(),
            Tok::Lit(v) => format!("literal {v}"),
            Tok::Field(p) => format!("field `{p}`"),
        }
    }
}

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, ConditionError> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(c) = src[pos..].chars().next() {
        if c.is_whitespace() {
            pos += c.len_utf8();
            continue;
        }
        let two = bytes.get(pos + 1).copied();
        let (tok, len) = match (c, two) {
            ('(', _) => (Tok::LParen, 1),
            (')', _) => (Tok::RParen, 1),
            ('[', _) => (Tok::LBracket, 1),
            (']', _) => (Tok::RBracket, 1),
            (',', _) => (Tok::Comma, 1),
            ('=', Some(b'=')) => (Tok::Op(CmpOp::Eq), 2),
            ('!', Some(b'=')) => (Tok::Op(CmpOp::Ne), 2),
            ('<', Some(b'=')) => (Tok::Op(CmpOp::Le), 2),
            ('>', Some(b'=')) => (Tok::Op(CmpOp::Ge), 2),
            ('<', _) => (Tok::Op(CmpOp::Lt), 1),
            ('>', _) => (Tok::Op(CmpOp::Gt), 1),
            ('!', _) => (Tok::Not, 1),
            ('&', Some(b'&')) => (Tok::And, 2),
            ('|', Some(b'|')) => (Tok::Or, 2),
            ('=', _) => return err("use '==' to compare", pos),
            ('"' | '\'', _) => {
                let (s, end) = scan_quoted(src, pos, c).map_err(|message| ConditionError {
                    message,
                    position: pos,
                })?;
                out.push((Tok::Lit(Value::String(s)), pos));
                pos = end;
                continue;
            }
            _ if c.is_ascii_digit() || c == '-' => {
                let end = src[pos + 1..]
                    .char_indices()
                    .find(|(_, ch)| !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '+' | '-')))
                    .map_or(src.len(), |(i, _)| pos + 1 + i);
                let text = &src[pos..end];
                let number = text
                    .parse::<i64>()
                    .ok()
                    .map(serde_json::Number::from)
                    .or_else(|| {
                        text.parse::<f64>()
                            .ok()
                            .and_then(serde_json::Number::from_f64)
                    });
                match number {
                    Some(n) => out.push((Tok::Lit(Value::Number(n)), pos)),
                    None => return err(format!("'{text}' is not a number"), pos),
                }
                pos = end;
                continue;
            }
            _ if c.is_ascii_alphabetic() || c == '_' => {
                let (path, end) = scan_path(src, pos).map_err(|message| ConditionError {
                    message,
                    position: pos,
                })?;
                let word = &src[pos..end];
                let tok = match word {
                    "and" => Tok::And,
                    "or" => Tok::Or,
                    "not" => Tok::Not,
                    "true" => Tok::Lit(Value::Bool(true)),
                    "false" => Tok::Lit(Value::Bool(false)),
                    "null" => Tok::Lit(Value::Null),
                    "contains" => Tok::Op(CmpOp::Contains),
                    "starts_with" => Tok::Op(CmpOp::StartsWith),
                    "ends_with" => Tok::Op(CmpOp::EndsWith),
                    "in" => Tok::Op(CmpOp::In),
                    "exists" => Tok::Exists,
                    _ => Tok::Field(path),
                };
                out.push((tok, pos));
                pos = end;
                continue;
            }
            _ => return err(format!("unexpected character '{c}'"), pos),
        };
        out.push((tok, pos));
        pos += len;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Parser (recursive descent, depth-limited)
// ---------------------------------------------------------------------------

struct Parser<'a> {
    tokens: &'a [(Tok, usize)],
    pos: usize,
    end: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&(Tok, usize)> {
        self.tokens.get(self.pos)
    }

    fn at(&self) -> usize {
        self.peek().map_or(self.end, |(_, p)| *p)
    }

    fn eat(&mut self, want: &Tok) -> bool {
        if self.peek().is_some_and(|(t, _)| t == want) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, want: &Tok) -> Result<(), ConditionError> {
        if self.eat(want) {
            Ok(())
        } else {
            err(format!("expected {}", want.describe()), self.at())
        }
    }

    fn or(&mut self, depth: usize) -> Result<Expr, ConditionError> {
        let mut left = self.and(depth)?;
        while self.eat(&Tok::Or) {
            let right = self.and(depth)?;
            left = Expr::Or {
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn and(&mut self, depth: usize) -> Result<Expr, ConditionError> {
        let mut left = self.unary(depth)?;
        while self.eat(&Tok::And) {
            let right = self.unary(depth)?;
            left = Expr::And {
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn unary(&mut self, depth: usize) -> Result<Expr, ConditionError> {
        if depth > MAX_DEPTH {
            return err("condition is nested too deeply", self.at());
        }
        if self.eat(&Tok::Not) {
            return Ok(Expr::Not {
                expr: Box::new(self.unary(depth + 1)?),
            });
        }
        self.comparison(depth)
    }

    fn comparison(&mut self, depth: usize) -> Result<Expr, ConditionError> {
        let left = self.operand(depth)?;
        if let Some((Tok::Op(op), _)) = self.peek() {
            let op = *op;
            self.pos += 1;
            let right = self.operand(depth)?;
            if let Some((Tok::Op(_), at)) = self.peek() {
                return err(
                    "comparisons cannot be chained; combine them with 'and'",
                    *at,
                );
            }
            return Ok(Expr::Compare {
                op,
                left: Box::new(left),
                right: Box::new(right),
            });
        }
        Ok(left)
    }

    fn operand(&mut self, depth: usize) -> Result<Expr, ConditionError> {
        let at = self.at();
        let Some((tok, _)) = self.peek().cloned() else {
            return err("expected a value, a field or '('", at);
        };
        self.pos += 1;
        match tok {
            Tok::Lit(value) => Ok(Expr::Literal { value }),
            Tok::Field(path) => Ok(Expr::Field { path }),
            Tok::LParen => {
                let inner = self.or(depth + 1)?;
                self.expect(&Tok::RParen)?;
                Ok(inner)
            }
            Tok::LBracket => {
                let mut items = Vec::new();
                if !self.eat(&Tok::RBracket) {
                    loop {
                        match self.peek().cloned() {
                            Some((Tok::Lit(v), _)) => {
                                self.pos += 1;
                                items.push(v);
                            }
                            _ => return err("lists may only contain literal values", self.at()),
                        }
                        if self.eat(&Tok::RBracket) {
                            break;
                        }
                        self.expect(&Tok::Comma)?;
                    }
                }
                Ok(Expr::Literal {
                    value: Value::Array(items),
                })
            }
            Tok::Exists => {
                self.expect(&Tok::LParen)?;
                let path = match self.peek().cloned() {
                    Some((Tok::Field(p), _)) => {
                        self.pos += 1;
                        p
                    }
                    _ => return err("exists(...) takes a field path", self.at()),
                };
                self.expect(&Tok::RParen)?;
                Ok(Expr::Exists { path })
            }
            other => err(format!("unexpected {}", other.describe()), at),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc() -> Value {
        json!({
            "trigger": {"kind": "event"},
            "payload": {
                "action": "opened",
                "number": 42,
                "ratio": 0.5,
                "draft": false,
                "urgent": true,
                "title": "Crash on startup",
                "labels": ["bug", "p1"],
                "nums": [1, 2.0, 3],
                "user": {"login": "octo", "site_admin": null},
                "empty": "",
                "when": "2026-12-17T09:00:00Z"
            },
            "steps": {"build-it": {"output": {"exit_code": 1, "log": "error: linker failed"}}}
        })
    }

    fn t(src: &str) -> bool {
        Expr::parse(src)
            .unwrap_or_else(|e| panic!("{src}: {e}"))
            .eval(&doc())
    }

    #[test]
    fn equality_and_inequality() {
        assert!(t(r#"payload.action == "opened""#));
        assert!(t("payload.action == 'opened'"));
        assert!(!t(r#"payload.action == "closed""#));
        assert!(t(r#"payload.action != "closed""#));
        assert!(t("payload.number == 42"));
        assert!(t("payload.number == 42.0"));
        assert!(t("payload.draft == false"));
        assert!(t("payload.user.site_admin == null"));
        assert!(t(r#"payload.labels == ["bug", "p1"]"#));
        assert!(t("payload.nums == [1, 2, 3]"));
        assert!(t(r#""a" == "a""#));
    }

    #[test]
    fn ordering() {
        assert!(t("payload.number > 41"));
        assert!(t("payload.number >= 42"));
        assert!(t("payload.number < 42.5"));
        assert!(t("payload.number <= 42"));
        assert!(!t("payload.number < 42"));
        assert!(t("payload.ratio < 1"));
        assert!(t("-1 < payload.ratio"));
        assert!(t(r#"payload.when > "2026-01-01T00:00:00Z""#));
        assert!(t("1e3 > payload.number"));
    }

    #[test]
    fn string_and_collection_operators() {
        assert!(t(r#"payload.title contains "Crash""#));
        assert!(!t(r#"payload.title contains "crash""#));
        assert!(t(r#"payload.title starts_with "Crash""#));
        assert!(t(r#"payload.title ends_with "startup""#));
        assert!(t(r#"payload.labels contains "bug""#));
        assert!(!t(r#"payload.labels contains "feature""#));
        assert!(t("payload.nums contains 2"));
        assert!(t(r#"payload.user contains "login""#));
        assert!(t(r#"payload.action in ["opened", "reopened"]"#));
        assert!(!t(r#"payload.action in ["closed"]"#));
        assert!(t(r#""bug" in payload.labels"#));
        assert!(t(r#""ash" in payload.title"#));
        assert!(!t("payload.action in []"));
        assert!(t(r#"steps.build-it.output.log contains "linker""#));
    }

    #[test]
    fn exists_and_boolean_logic() {
        assert!(t("exists(payload.user.login)"));
        assert!(
            t("exists(payload.user.site_admin)"),
            "present-but-null exists"
        );
        assert!(!t("exists(payload.user.email)"));
        assert!(t("not exists(payload.user.email)"));
        assert!(t("payload.urgent"));
        assert!(!t("payload.draft"));
        assert!(t("!payload.draft && payload.urgent"));
        assert!(t(
            r#"payload.action == "opened" and (payload.labels contains "bug" or payload.labels contains "security")"#
        ));
        assert!(t(
            r#"payload.action == "closed" or payload.number > 40 and payload.urgent"#
        ));
        assert!(!t(
            r#"(payload.action == "closed" or payload.number > 40) and payload.draft"#
        ));
        assert!(t("not not payload.urgent"));
        assert!(t("true or false"));
        assert!(t("(payload.number > 1) == true"));
    }

    #[test]
    fn missing_fields_never_panic_and_are_false_or_null() {
        assert!(!t("payload.nope > 1"));
        assert!(!t("payload.nope < 1"));
        assert!(!t(r#"payload.nope contains "x""#));
        assert!(!t(r#"payload.nope starts_with "x""#));
        assert!(!t(r#""x" in payload.nope"#));
        assert!(!t("payload.nope"));
        assert!(t("not payload.nope"));
        assert!(t("payload.nope == null"));
        assert!(!t("payload.nope != null"));
        assert!(t(r#"payload.nope != "x""#));
        assert!(!t("payload.a.b.c.d[3].e == 1"));
        assert!(!t("payload.labels[10] == \"bug\""));
    }

    #[test]
    fn type_mismatches_are_false_not_errors() {
        assert!(!t(r#"payload.number == "42""#), "no string/number coercion");
        assert!(t(r#"payload.number != "42""#));
        assert!(!t(r#"payload.number > "41""#));
        assert!(!t(r#"payload.title > 3"#));
        assert!(!t("payload.labels > 1"));
        assert!(!t("payload.user < payload.user"));
        assert!(!t("payload.number contains 4"));
        assert!(!t(r#"payload.number starts_with "4""#));
        assert!(!t(r#"payload.draft in "false""#));
        assert!(!t("payload.title"), "a non-boolean is not truthy");
        assert!(!t("payload.number and payload.urgent"));
        assert!(!t("null > null"));
        assert!(!t("true > false"));
    }

    #[test]
    fn evaluation_against_non_object_documents_is_safe() {
        for d in [Value::Null, json!(5), json!("s"), json!([1, 2])] {
            assert!(!Expr::parse("payload.x == 1").unwrap().eval(&d));
            assert!(Expr::parse("payload.x == null").unwrap().eval(&d));
        }
    }

    #[test]
    fn syntax_errors_are_reported_with_a_position() {
        let cases = [
            "",
            "payload.a ==",
            "== 1",
            "payload.a = 1",
            "payload.a == 1 == 2",
            "(payload.a == 1",
            "payload.a == 1)",
            "payload.a and",
            "payload.a == [payload.b]",
            "payload.a == [1,",
            "exists(1)",
            "exists payload.a",
            "payload.a == \"unterminated",
            "payload.a == 12abc",
            "payload.a @ 3",
            "payload.a + 1 == 2",
            "system(\"rm -rf /\")",
            "payload.a; drop",
            "payload..a == 1",
            "len(payload.a) > 1",
            "payload.a == - ",
        ];
        for src in cases {
            assert!(Expr::parse(src).is_err(), "{src:?} should not parse");
        }
        let e = Expr::parse("payload.a == 1 )").unwrap_err();
        assert_eq!(e.position, 15);
    }

    #[test]
    fn hostile_input_is_bounded() {
        let deep = format!("{}true{}", "(".repeat(1500), ")".repeat(1500));
        assert!(Expr::parse(&deep).is_err());
        let nots = format!("{} true", "not ".repeat(200));
        assert!(Expr::parse(&nots).is_err());
        let long = format!("payload.a == \"{}\"", "x".repeat(MAX_SOURCE_LEN));
        assert!(Expr::parse(&long).is_err());
        // Just inside the limits still works.
        let ok = format!("{}true{}", "(".repeat(20), ")".repeat(20));
        assert!(Expr::parse(&ok).unwrap().eval(&Value::Null));
    }

    #[test]
    fn empty_condition_is_always_true_but_garbage_is_an_error() {
        assert!(Condition::always().eval(&Value::Null).unwrap());
        assert!(Condition::new("   ").eval(&Value::Null).unwrap());
        assert!(Condition::new("payload ==").eval(&Value::Null).is_err());
    }

    #[test]
    fn paths_and_static_type_problems() {
        let e = Expr::parse(
            r#"payload.a == 1 and (exists(steps.x.output) or trigger.kind in ["event"])"#,
        )
        .unwrap();
        assert_eq!(
            e.paths().iter().map(|p| p.to_string()).collect::<Vec<_>>(),
            ["payload.a", "steps.x.output", "trigger.kind"]
        );
        assert!(e.type_problems().is_empty());

        for bad in [
            "5",
            r#""yes""#,
            "payload.a > true",
            r#"1 < "2""#,
            "payload.a starts_with 3",
            "5 contains 1",
            "payload.a in 7",
            "payload.a == 1 and null",
        ] {
            assert!(
                !Expr::parse(bad).unwrap().type_problems().is_empty(),
                "{bad:?} should be flagged"
            );
        }
    }

    #[test]
    fn ast_serialises_for_editors() {
        let e = Expr::parse("payload.n > 1").unwrap();
        let j = serde_json::to_value(&e).unwrap();
        assert_eq!(
            j,
            json!({"node": "compare", "op": "gt", "left": {"node": "field", "path": "payload.n"}, "right": {"node": "literal", "value": 1}})
        );
        assert_eq!(serde_json::from_value::<Expr>(j).unwrap(), e);
    }
}
