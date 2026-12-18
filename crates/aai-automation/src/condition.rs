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

mod lexer;
mod parser;
use lexer::*;
use parser::*;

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

#[cfg(test)]
#[path = "condition_tests.rs"]
mod tests;
