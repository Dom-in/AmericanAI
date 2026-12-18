//! The condition lexer.

use super::*;

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Tok {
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
    pub(super) fn describe(&self) -> String {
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

pub(super) fn lex(src: &str) -> Result<Vec<(Tok, usize)>, ConditionError> {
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
