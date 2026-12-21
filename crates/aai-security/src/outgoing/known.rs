//! The credentials stored in the app, to recognise them in outgoing text
//! whatever their format is.

use crate::redact::{Confidence, Finding, Sensitivity, sensitivity_of_name};
use serde_json::Value;
use std::collections::HashSet;
use std::fmt;
use zeroize::Zeroizing;

/// [`Finding::kind`] of a credential stored in the app.
pub const STORED_CREDENTIAL: &str = "stored_credential";

/// Length of a piece that is recognised on its own.
const PIECE: usize = 16;
/// Letters at the start of a credential that say its kind, not its value.
const PREFIX: usize = 16;
/// The same for a PEM key, whose first lines are the same for every key.
const PEM_PREFIX: usize = 96;
/// Shorter values are words and numbers more often than secrets.
const MIN_LEN: usize = 8;

/// The stored credentials in a form for searching. Kept in memory only, and
/// wiped when dropped, except the pieces.
#[derive(Clone, Default)]
pub struct KnownSecrets {
    /// Found only exactly as they are.
    short: Vec<Zeroizing<String>>,
    /// Letters and digits only, found with anything in between.
    whole: Vec<Zeroizing<Vec<u8>>>,
    pieces: HashSet<[u8; PIECE]>,
}

impl fmt::Debug for KnownSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "KnownSecrets({} values)",
            self.short.len() + self.whole.len()
        )
    }
}

impl KnownSecrets {
    pub fn new<S: AsRef<str>>(values: impl IntoIterator<Item = S>) -> Self {
        let mut out = Self::default();
        for v in values {
            out.add(v.as_ref().trim());
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.short.is_empty() && self.whole.is_empty()
    }

    fn add(&mut self, value: &str) {
        // A sign-in is kept as a document with several tokens in it.
        if value.starts_with(['{', '['])
            && let Ok(doc) = serde_json::from_str::<Value>(value)
        {
            self.add_document(&doc);
            return;
        }
        // A web address with the secret in its last part.
        let value = match value.split_once("://") {
            Some((_, rest)) if !value.contains(char::is_whitespace) => {
                rest.rsplit('/').next().unwrap_or(rest)
            }
            _ => value,
        };
        let pem = value.contains("-----BEGIN");
        if value.len() < MIN_LEN || (!pem && value.contains(char::is_whitespace)) {
            return;
        }
        let bare: Zeroizing<Vec<u8>> = Zeroizing::new(alphanumeric(value));
        if bare.len() < PIECE {
            self.short.push(Zeroizing::new(value.to_string()));
            return;
        }
        // The first two parts of a signed token say who and when, and other
        // tokens share them. The last one is the secret.
        let secret_part = match value.split('.').collect::<Vec<_>>()[..] {
            [head, _, signature] if head.starts_with("eyJ") => alphanumeric(signature),
            _ => bare.to_vec(),
        };
        let secret_part = Zeroizing::new(secret_part);
        let skip = if pem { PEM_PREFIX } else { PREFIX };
        for w in secret_part.get(skip..).unwrap_or_default().windows(PIECE) {
            if let Ok(piece) = <[u8; PIECE]>::try_from(w)
                && varied(&piece)
            {
                self.pieces.insert(piece);
            }
        }
        self.whole.push(bare);
    }

    fn add_document(&mut self, doc: &Value) {
        match doc {
            Value::Object(map) => {
                for (name, v) in map {
                    match v {
                        Value::String(s) if sensitivity_of_name(name) != Sensitivity::None => {
                            self.add(s.trim());
                        }
                        Value::String(_) => {}
                        other => self.add_document(other),
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|v| self.add_document(v)),
            _ => {}
        }
    }

    pub(super) fn find(&self, text: &str) -> Vec<Finding> {
        if self.is_empty() {
            return Vec::new();
        }
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for s in &self.short {
            for (at, _) in text.match_indices(s.as_str()) {
                let end = at + s.len();
                let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
                if edge(text[..at].chars().next_back()) && edge(text[end..].chars().next()) {
                    spans.push((at, end));
                }
            }
        }
        if !self.whole.is_empty() {
            self.find_long(text, &mut spans);
        }
        spans.sort_unstable();
        let mut out: Vec<Finding> = Vec::new();
        for (start, end) in spans {
            match out.last_mut() {
                Some(last) if start <= last.end => last.end = last.end.max(end),
                _ => out.push(Finding {
                    kind: STORED_CREDENTIAL,
                    confidence: Confidence::High,
                    start,
                    end,
                }),
            }
        }
        out
    }

    fn find_long(&self, text: &str, spans: &mut Vec<(usize, usize)>) {
        let mut hay = Zeroizing::new(Vec::with_capacity(text.len()));
        let mut at = Vec::with_capacity(text.len());
        for (i, b) in text.bytes().enumerate() {
            if b.is_ascii_alphanumeric() {
                hay.push(b);
                at.push(i);
            }
        }
        let mut add = |from: usize, to: usize| {
            if let (Some(start), Some(end)) = (at.get(from), at.get(to - 1)) {
                spans.push(widen(text, *start, end + 1));
            }
        };
        for w in &self.whole {
            for from in starts_of(&hay, w) {
                add(from, from + w.len());
            }
        }
        if !self.pieces.is_empty() {
            for (i, w) in hay.windows(PIECE).enumerate() {
                if let Ok(piece) = <&[u8; PIECE]>::try_from(w)
                    && self.pieces.contains(piece)
                {
                    add(i, i + PIECE);
                }
            }
        }
    }
}

/// Every place where `needle` begins in `hay`.
fn starts_of(hay: &[u8], needle: &[u8]) -> Vec<usize> {
    let Some(first) = needle.first() else {
        return Vec::new();
    };
    hay.iter()
        .enumerate()
        .filter(|(i, b)| *b == first && hay[*i..].starts_with(needle))
        .map(|(i, _)| i)
        .collect()
}

fn alphanumeric(value: &str) -> Vec<u8> {
    value.bytes().filter(u8::is_ascii_alphanumeric).collect()
}

/// Not `aaaaaaaa...`, and not a run of words.
fn varied(piece: &[u8; PIECE]) -> bool {
    let mut seen = [false; 256];
    piece.iter().for_each(|b| seen[usize::from(*b)] = true);
    seen.iter().filter(|s| **s).count() >= 7 && piece.iter().any(u8::is_ascii_digit)
}

/// The whole token around a piece, so that the rest of it is hidden too.
fn widen(text: &str, start: usize, end: usize) -> (usize, usize) {
    let b = text.as_bytes();
    let part = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b'+' | b'/');
    let mut s = start;
    while s > 0 && part(b[s - 1]) {
        s -= 1;
    }
    let mut e = end;
    while e < b.len() && (part(b[e]) || b[e] == b'=') {
        e += 1;
    }
    (s, e)
}
