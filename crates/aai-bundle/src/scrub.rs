//! Detecting and removing what must never leave the installation: secret
//! values, local filesystem paths and ids of the source installation.
//!
//! Secret detection reuses `aai_security`'s detectors (known credential
//! formats and `name=value` pairs). Only findings of medium or high
//! confidence count; the low-confidence entropy heuristic would flag every
//! id and hash.

use crate::model::{Placeholder, PlaceholderKind};
use aai_security::{Confidence, find_secrets, is_sensitive_name};

/// Shown in free text where a secret was removed.
pub const SECRET_REMOVED: &str = "[secret removed]";
/// Shown in free text where a local path was removed.
pub const PATH_REMOVED: &str = "[local path removed]";

/// True when `s` contains something that looks like a credential.
pub fn looks_secret(s: &str) -> bool {
    find_secrets(s)
        .iter()
        .any(|f| f.confidence >= Confidence::Medium)
}

/// Stricter test for values with no context, such as a positional program
/// argument or a URL path segment: any detector finding (including the
/// low-confidence entropy one) or an opaque token (16+ characters, letters
/// and digits, no spaces, high character entropy) counts. False positives
/// only cost the importer a value to fill in.
pub fn looks_secret_strict(s: &str) -> bool {
    !find_secrets(s).is_empty() || looks_opaque_token(s)
}

fn looks_opaque_token(s: &str) -> bool {
    let t = s.trim();
    t.chars().count() >= 16
        && !t.contains(char::is_whitespace)
        && t.chars().any(|c| c.is_ascii_digit())
        && t.chars().any(|c| c.is_ascii_alphabetic())
        && entropy(t) >= 3.5
}

/// Shannon entropy of the characters, in bits per character.
fn entropy(s: &str) -> f64 {
    let mut counts = std::collections::HashMap::new();
    let mut n = 0usize;
    for c in s.chars() {
        *counts.entry(c).or_insert(0usize) += 1;
        n += 1;
    }
    if n == 0 {
        return 0.0;
    }
    let len = n as f64;
    counts
        .values()
        .map(|&k| {
            let p = k as f64 / len;
            -p * p.log2()
        })
        .sum()
}

/// True when a field or variable name says its value is a secret.
pub fn sensitive_name(name: &str) -> bool {
    is_sensitive_name(name)
}

/// True when `s` (one token) looks like a path on the local machine.
/// Package names such as `@scope/server` and URLs are not paths.
pub fn looks_like_local_path(s: &str) -> bool {
    let t = s.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';'
        )
    });
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("file:") {
        return true;
    }
    if lower.contains("://") {
        return false;
    }
    let b = t.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
    {
        return true;
    }
    if t.starts_with("\\\\") || t.starts_with("~/") || t.starts_with("~\\") {
        return true;
    }
    if ["./", "../", ".\\", "..\\"]
        .iter()
        .any(|p| t.starts_with(p))
    {
        return true;
    }
    if t.starts_with('/') && t.len() > 1 && !t.starts_with("//") {
        return true;
    }
    [
        "%userprofile%",
        "%appdata%",
        "%localappdata%",
        "%homepath%",
        "%programdata%",
        "$home",
        "${home}",
        "\\users\\",
        "/users/",
        "/home/",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Free text with every credential replaced by a visible notice, and how
/// many there were.
pub(crate) fn strip_secrets(text: &str) -> (String, usize) {
    let findings: Vec<_> = find_secrets(text)
        .into_iter()
        .filter(|f| f.confidence >= Confidence::Medium)
        .collect();
    let mut out = String::with_capacity(text.len());
    let (mut pos, mut found) = (0, 0);
    for f in &findings {
        if f.start < pos || f.end > text.len() {
            continue;
        }
        out.push_str(&text[pos..f.start]);
        out.push_str(SECRET_REMOVED);
        pos = f.end;
        found += 1;
    }
    out.push_str(&text[pos..]);
    (out, found)
}

/// Free text with secrets and local paths replaced by visible notices.
/// Returns the cleaned text and whether anything was removed.
pub fn clean_text(text: &str) -> (String, bool) {
    let (without_secrets, found) = strip_secrets(text);
    let mut changed = found > 0;

    let mut out = String::with_capacity(without_secrets.len());
    for piece in without_secrets.split_inclusive(char::is_whitespace) {
        let token = piece.trim_end_matches(char::is_whitespace);
        let trailing = &piece[token.len()..];
        if !token.is_empty() && looks_like_local_path(token) {
            out.push_str(PATH_REMOVED);
            changed = true;
        } else {
            out.push_str(token);
        }
        out.push_str(trailing);
    }
    (out, changed)
}

/// Collects the placeholders created during one export.
#[derive(Debug, Default)]
pub(crate) struct PlaceholderSet {
    items: Vec<Placeholder>,
}

impl PlaceholderSet {
    /// Register a placeholder owned by the record `owner` and return its key.
    pub fn add(
        &mut self,
        owner: &str,
        kind: PlaceholderKind,
        description: impl Into<String>,
        required: bool,
    ) -> String {
        let key = format!("{owner}.p{}", self.items.len() + 1);
        self.items.push(Placeholder {
            key: key.clone(),
            kind,
            description: description.into(),
            required,
        });
        key
    }

    pub fn into_vec(self) -> Vec<Placeholder> {
        self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_local_paths() {
        for p in [
            r"C:\Users\dom\repo",
            "D:/work",
            r"\\server\share",
            "~/code",
            "./data",
            "/home/dom/x",
            "%APPDATA%\\x",
            "file:///c:/x",
            "\"C:\\quoted\",",
        ] {
            assert!(looks_like_local_path(p), "{p}");
        }
        for p in [
            "@modelcontextprotocol/server-github",
            "https://example.com/mcp",
            "npx",
            "-y",
            "claude-sonnet-4-5",
            "a/b",
        ] {
            assert!(!looks_like_local_path(p), "{p}");
        }
    }

    #[test]
    fn strict_check_catches_unformatted_tokens_but_not_package_names() {
        for secret in [
            "x9Fq2LmZ7pR4tW8yK3vB",
            "hunter2-but-much-longer-9f8e7d6c",
            "a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6",
        ] {
            assert!(looks_secret_strict(secret), "{secret}");
        }
        for plain in [
            "@modelcontextprotocol/server-github",
            "-y",
            "npx",
            "--port",
            "8080",
            "stdio",
        ] {
            assert!(!looks_secret_strict(plain), "{plain}");
        }
    }

    #[test]
    fn clean_text_removes_paths_and_keys_but_keeps_prose() {
        let (t, changed) = clean_text(
            "Work in C:\\Users\\dom\\repo daily.\nUse token ghp_abcdefghijklmnopqrstuvwxyz0123456789 now",
        );
        assert!(changed);
        assert!(!t.contains("dom\\repo"), "{t}");
        assert!(!t.contains("ghp_"), "{t}");
        assert!(
            t.starts_with("Work in [local path removed] daily.\n"),
            "{t}"
        );
        let (same, changed) = clean_text("Write clear release notes.");
        assert!(!changed);
        assert_eq!(same, "Write clear release notes.");
    }
}
