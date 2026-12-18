//! Field paths into JSON documents, shared by the condition language and the
//! template substitution.
//!
//! Syntax: `trigger.payload.issue.labels[0].name`, `steps.create-task.output.id`,
//! `payload.headers["x-github-event"]`. A path only ever *reads*; there are no
//! calls, no arithmetic and no wildcards.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

/// Longest accepted path, in segments. Bounds work on hostile input.
const MAX_SEGMENTS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    Key(String),
    Index(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    segments: Vec<Segment>,
}

impl Path {
    /// Parse a complete path; trailing input is an error.
    pub fn parse(src: &str) -> Result<Self, String> {
        let trimmed = src.trim();
        let (path, end) = scan_path(trimmed, 0)?;
        if end != trimmed.len() {
            return Err(format!("unexpected text after path: {:?}", &trimmed[end..]));
        }
        Ok(path)
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    /// First segment, when it is a key (it always is for parsed paths).
    pub fn root(&self) -> &str {
        match self.segments.first() {
            Some(Segment::Key(k)) => k,
            _ => "",
        }
    }

    /// The key at position `i`, if that segment is a key.
    pub fn key_at(&self, i: usize) -> Option<&str> {
        match self.segments.get(i) {
            Some(Segment::Key(k)) => Some(k),
            _ => None,
        }
    }

    /// Resolve against a document. `None` means the field is missing, which is
    /// distinct from a field that is present and `null`.
    pub fn lookup<'a>(&self, root: &'a Value) -> Option<&'a Value> {
        let mut cur = root;
        for seg in &self.segments {
            cur = match (seg, cur) {
                (Segment::Key(k), Value::Object(m)) => m.get(k)?,
                (Segment::Index(i), Value::Array(a)) => a.get(*i)?,
                // `items.0` addresses an array element too.
                (Segment::Key(k), Value::Array(a)) => a.get(k.parse::<usize>().ok()?)?,
                _ => return None,
            };
        }
        Some(cur)
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, seg) in self.segments.iter().enumerate() {
            match seg {
                Segment::Key(k) if is_plain_key(k) => {
                    if i > 0 {
                        f.write_str(".")?;
                    }
                    f.write_str(k)?;
                }
                Segment::Key(k) => write!(f, "[{}]", Value::String(k.clone()))?,
                Segment::Index(n) => write!(f, "[{n}]")?,
            }
        }
        Ok(())
    }
}

impl Serialize for Path {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Path {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Path::parse(&s).map_err(serde::de::Error::custom)
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn is_plain_key(k: &str) -> bool {
    let mut chars = k.chars();
    chars
        .next()
        .is_some_and(|c| is_ident_continue(c) && c != '-')
        && chars.all(is_ident_continue)
}

/// Scan a path starting at byte offset `start`; returns the path and the offset
/// just past it. The first segment must be an identifier.
pub(crate) fn scan_path(src: &str, start: usize) -> Result<(Path, usize), String> {
    let bytes = src.as_bytes();
    let mut pos = start;
    let mut segments = Vec::new();

    let first_end = scan_while(src, pos, is_ident_continue);
    if first_end == pos || !src[pos..].chars().next().is_some_and(is_ident_start) {
        return Err(format!("expected a field name at position {pos}"));
    }
    segments.push(Segment::Key(src[pos..first_end].to_string()));
    pos = first_end;

    loop {
        if segments.len() > MAX_SEGMENTS {
            return Err(format!("path is deeper than {MAX_SEGMENTS} segments"));
        }
        match bytes.get(pos) {
            Some(b'.') => {
                let end = scan_while(src, pos + 1, is_ident_continue);
                if end == pos + 1 {
                    return Err(format!("expected a field name after '.' at position {pos}"));
                }
                segments.push(Segment::Key(src[pos + 1..end].to_string()));
                pos = end;
            }
            Some(b'[') => {
                let inner = pos + 1;
                match bytes.get(inner) {
                    Some(q @ (b'"' | b'\'')) => {
                        let (key, after) = scan_quoted(src, inner, *q as char)?;
                        if bytes.get(after) != Some(&b']') {
                            return Err(format!("expected ']' at position {after}"));
                        }
                        segments.push(Segment::Key(key));
                        pos = after + 1;
                    }
                    _ => {
                        let end = scan_while(src, inner, |c| c.is_ascii_digit());
                        if end == inner || bytes.get(end) != Some(&b']') {
                            return Err(format!(
                                "expected an index or quoted key inside '[...]' at position {inner}"
                            ));
                        }
                        let idx = src[inner..end]
                            .parse::<usize>()
                            .map_err(|_| format!("index out of range at position {inner}"))?;
                        segments.push(Segment::Index(idx));
                        pos = end + 1;
                    }
                }
            }
            _ => break,
        }
    }
    Ok((Path { segments }, pos))
}

fn scan_while(src: &str, start: usize, pred: impl Fn(char) -> bool) -> usize {
    src[start..]
        .char_indices()
        .find(|(_, c)| !pred(*c))
        .map_or(src.len(), |(i, _)| start + i)
}

/// Scan a quoted string whose opening quote is at `start`. Returns the
/// unescaped contents and the offset just past the closing quote.
pub(crate) fn scan_quoted(src: &str, start: usize, quote: char) -> Result<(String, usize), String> {
    let mut out = String::new();
    let mut chars = src[start + 1..].char_indices();
    while let Some((i, c)) = chars.next() {
        if c == quote {
            return Ok((out, start + 1 + i + c.len_utf8()));
        }
        if c == '\\' {
            match chars.next() {
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, 'r')) => out.push('\r'),
                Some((_, e @ ('\\' | '"' | '\''))) => out.push(e),
                Some((j, other)) => {
                    return Err(format!(
                        "unknown escape '\\{other}' at position {}",
                        start + 1 + j
                    ));
                }
                None => break,
            }
        } else {
            out.push(c);
        }
    }
    Err(format!("unterminated string starting at position {start}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_keys_indexes_and_quoted_keys() {
        let p = Path::parse(r#"payload.items[2].labels["x-y z"].0"#).unwrap();
        assert_eq!(
            p.segments(),
            &[
                Segment::Key("payload".into()),
                Segment::Key("items".into()),
                Segment::Index(2),
                Segment::Key("labels".into()),
                Segment::Key("x-y z".into()),
                Segment::Key("0".into()),
            ]
        );
        assert_eq!(p.root(), "payload");
    }

    #[test]
    fn display_roundtrips() {
        for src in [
            "a.b[0].c",
            r#"a["has space"].d"#,
            "steps.create-task.output.id",
        ] {
            let p = Path::parse(src).unwrap();
            assert_eq!(Path::parse(&p.to_string()).unwrap(), p, "{src}");
        }
    }

    #[test]
    fn rejects_malformed_paths() {
        for bad in [
            "",
            ".a",
            "a.",
            "a..b",
            "a[",
            "a[x]",
            "a[1",
            "1a",
            "a b",
            "a['x",
            "a[99999999999999999999999]",
        ] {
            assert!(Path::parse(bad).is_err(), "{bad:?} should be rejected");
        }
        let deep = vec!["a"; 40].join(".");
        assert!(Path::parse(&deep).is_err());
    }

    #[test]
    fn lookup_distinguishes_missing_from_null() {
        let doc = json!({"a": {"b": null, "list": [10, {"k": "v"}]}});
        assert_eq!(Path::parse("a.b").unwrap().lookup(&doc), Some(&Value::Null));
        assert_eq!(Path::parse("a.c").unwrap().lookup(&doc), None);
        assert_eq!(
            Path::parse("a.list[1].k").unwrap().lookup(&doc),
            Some(&json!("v"))
        );
        assert_eq!(
            Path::parse("a.list.0").unwrap().lookup(&doc),
            Some(&json!(10))
        );
        assert_eq!(Path::parse("a.list[5]").unwrap().lookup(&doc), None);
        // Descending through a scalar is "missing", never a panic.
        assert_eq!(Path::parse("a.b.c.d").unwrap().lookup(&doc), None);
        assert_eq!(Path::parse("a[0]").unwrap().lookup(&doc), None);
    }
}
