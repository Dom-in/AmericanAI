//! Secrets in text that is about to leave this computer.
//!
//! [`crate::redact`] hides everything that might be a secret, because a lost
//! identifier in a log is cheap. Holding an employee's work for a person is
//! not cheap, so this module asks the same scanner and keeps only what is
//! very probably a credential:
//!
//! * the known formats, without documentation placeholders and look-alikes;
//! * a value whose *name* says it is a secret, when the value looks like one;
//! * any credential stored in the app ([`KnownSecrets`]), whole or in part.
//!
//! Long random-looking tokens alone ([`crate::looks_random`]) do not count:
//! checksums and identifiers are everywhere in ordinary work.
//!
//! Two simple disguises are undone first: a secret written as base64, hex or
//! percent-encoding, and one cut into pieces by quotes, `+`, line
//! continuations or invisible characters. Anything more elaborate (encryption,
//! compression, one letter at a time) is not found. This is a check against
//! accidents and simple theft, not a wall.

mod known;
mod transform;

pub use known::{KnownSecrets, STORED_CREDENTIAL};
pub use transform::FIELD_BREAK;

use crate::redact::Sensitivity;
use crate::redact::{
    Confidence, Finding, PATTERNS, find_secrets, looks_random, sensitivity_of_name, shannon_entropy,
};
use std::borrow::Cow;

/// Layers of encoding that are undone.
const MAX_LAYERS: usize = 2;

/// What in `text` must not leave without a person's decision. Sorted by
/// position; findings do not overlap. The secret is never copied into them.
pub fn find_outgoing_secrets(text: &str, known: &KnownSecrets) -> Vec<Finding> {
    let mut out = known.find(text);
    direct(text, &mut out);
    joined(text, &mut out);
    encoded(text, known, MAX_LAYERS, &mut out);
    merge(out)
}

/// Whether a value that is alone in a field called `name` is a credential:
/// the `{"api_key": "..."}` of a tool call.
pub fn is_named_secret(name: &str, value: &str) -> bool {
    sensitivity_of_name(name) != Sensitivity::None
        && !is_harmless_name(name)
        && looks_like_a_value(value.trim())
}

fn finding(kind: &'static str, start: usize, end: usize) -> Finding {
    Finding {
        kind,
        confidence: Confidence::High,
        start,
        end,
    }
}

/// Sort, and join what overlaps. The earlier (known) kind wins.
fn merge(mut found: Vec<Finding>) -> Vec<Finding> {
    found.sort_by_key(|f| (f.start, f.kind != STORED_CREDENTIAL));
    let mut out: Vec<Finding> = Vec::with_capacity(found.len());
    for f in found {
        match out.last_mut() {
            Some(last) if f.start < last.end => {
                if f.kind == STORED_CREDENTIAL {
                    last.kind = f.kind;
                }
                last.end = last.end.max(f.end);
            }
            _ => out.push(f),
        }
    }
    out
}

/// The shared scanner's findings that count.
fn direct(text: &str, out: &mut Vec<Finding>) {
    let text = without_bare_pem_headers(text);
    for f in find_secrets(&text) {
        if f.kind == "named_value"
            && let Some(real) = value_of_typed(&text, &f)
        {
            // `key: Ed25519Key = "…"`: the value, not its type.
            if let Some((start, end)) = real {
                out.push(finding(f.kind, start, end));
            }
        } else if counts(&f, &text) {
            out.push(finding(f.kind, f.start, f.end));
        }
    }
}

/// `text` with the PEM headers that no key follows blanked out: code that
/// only mentions one. A PEM block without an end line covers the rest of the
/// text, so such a mention would hide everything behind it.
fn without_bare_pem_headers(text: &str) -> Cow<'_, str> {
    const OPEN: &str = "-----BEGIN ";
    const DASHES: &str = "-----";
    let mut out = String::new();
    let mut from = 0;
    for (at, _) in text.match_indices(OPEN) {
        let label = text.as_bytes()[at + OPEN.len()..]
            .iter()
            .take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || **b == b' ')
            .take(64)
            .count();
        let len = OPEN.len() + label + DASHES.len();
        if !text[at..at + OPEN.len() + label].ends_with("PRIVATE KEY")
            || !text[at + OPEN.len() + label..].starts_with(DASHES)
        {
            continue;
        }
        if at >= from && !has_key_body(&text[at + len..]) {
            out.push_str(&text[from..at]);
            out.extend(std::iter::repeat_n(' ', len));
            from = at + len;
        }
    }
    if from == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[from..]);
    Cow::Owned(out)
}

/// Whether key material follows a PEM header, before the next PEM line.
fn has_key_body(after: &str) -> bool {
    let mut run = 0;
    let mut dashes = 0;
    // An escaped line break (`\n` in a JSON or source string) is two
    // characters: the backslash ends a run, the `n` joins the next one.
    for b in after.bytes().take(600) {
        dashes = if b == b'-' { dashes + 1 } else { 0 };
        if dashes == 5 {
            return false;
        }
        if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=') {
            run += 1;
            if run >= 40 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

fn counts(f: &Finding, text: &str) -> bool {
    let value = &text[f.start..f.end];
    if is_placeholder(value) {
        return false;
    }
    match f.kind {
        "private_key_pem" => true,
        // Low confidence: checksums, identifiers, encoded pictures.
        "high_entropy" => false,
        "named_value" => {
            // `token = decode64(x)` is a call.
            let name = name_before(text, f.start);
            !text[f.end..].starts_with('(')
                && !is_harmless_name(name)
                && !is_file_checksum(name, value)
                && looks_like_a_value(value)
        }
        "authorization_value" => value.len() >= 20 && looks_random(value),
        "url_password" => is_real_url_password(text, f.start, value),
        // A catch-all for a prefix that also starts CSS classes.
        "sk_prefixed_key" => mixed(value) && shannon_entropy(value) >= 3.5,
        // `ghp_aaaaaaaaaaaa`: made up for a test or a manual.
        _ => shannon_entropy(value) >= 3.0,
    }
}

/// Source code names a type or a path where a setting has its value:
/// `key: X509KeyFlags = 4`, `AuthPlugin::Sha256Password`. `None` when `f` is
/// not one; otherwise the quoted value that follows, if that is a secret.
fn value_of_typed(text: &str, f: &Finding) -> Option<Option<(usize, usize)>> {
    let before = text[..f.start].trim_end();
    // The second colon can be counted as the start of the value.
    let joined = text[..f.start].ends_with(':') && text[f.start..].starts_with(':');
    let path = joined || before.ends_with("::");
    let Some(rest) = text[f.end..].trim_start().strip_prefix('=') else {
        return path.then_some(None);
    };
    if rest.starts_with(['=', '>']) || !(path || before.ends_with(':')) {
        return path.then_some(None);
    }
    let rest = rest.trim_start();
    let start = text.len() - rest.len() + 1;
    let real = rest
        .chars()
        .next()
        .filter(|q| matches!(q, '"' | '\'' | '`'))
        .and_then(|q| rest[1..].find(q))
        .map(|len| (start, start + len))
        .filter(|(a, b)| looks_like_a_value(&text[*a..*b]));
    Some(real)
}

fn mixed(v: &str) -> bool {
    v.bytes().any(|b| b.is_ascii_digit()) && v.bytes().any(|b| b.is_ascii_alphabetic())
}

/// Documentation placeholders and values filled in elsewhere.
fn is_placeholder(value: &str) -> bool {
    let v = value.to_ascii_lowercase();
    v.starts_with(['<', '{', '$', '%', '['])
        || [
            "xxxx",
            "****",
            "....",
            "redacted",
            "example",
            "placeholder",
            "changeme",
            "change-me",
            "change_me",
            "your_",
            "your-",
            "dummy",
            "insert",
        ]
        .iter()
        .any(|p| v.contains(p))
}

/// The name in `name = value`, read backwards from the value.
fn name_before(text: &str, value_start: usize) -> &str {
    let before = text[..value_start]
        .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '=' | ':'));
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
        .map_or(0, |(i, c)| i + c.len_utf8());
    &before[start..]
}

/// `next_page_token`, `syncToken`: a place in a list, not a credential. A
/// plain `signature` proves something and opens nothing.
fn is_harmless_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "signature"
        || [
            "page", "next", "cursor", "continu", "sync", "csrf", "cancel",
        ]
        .iter()
        .any(|w| n.contains(w))
}

/// `"tokenUsage.ts": "b98df27f…"`: a file in a manifest and its checksum.
fn is_file_checksum(name: &str, value: &str) -> bool {
    let of_file = name.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && (1..=5).contains(&extension.len())
            && sensitivity_of_name(extension) == Sensitivity::None
    });
    of_file
        && matches!(value.len(), 32 | 40 | 64 | 96 | 128)
        && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether a value with a sensitive name is itself like a credential, and
/// not a variable, a call, a path, a sentence or a word.
fn looks_like_a_value(v: &str) -> bool {
    if !(12..=4096).contains(&v.len()) || !v.is_ascii() || is_placeholder(v) {
        return false;
    }
    if v.contains("::") || v.contains("->") || v.contains("://") {
        return false;
    }
    if v.bytes()
        .any(|b| b.is_ascii_whitespace() || b"(){}[]<>;,\"'`\\".contains(&b))
    {
        return false;
    }
    // `auth.session.user1`, `sha256-of-the-file`, `/etc/keys/v2`: words.
    let wordy = v
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .all(is_word);
    !wordy && !is_uuid(v) && mixed(v) && shannon_entropy(v) >= 3.3
}

/// Letters, then at most four digits: `token`, `sha256`, `V2`, `2026`.
fn is_word(s: &str) -> bool {
    let digits = s.bytes().rev().take_while(u8::is_ascii_digit).count();
    let head = &s[..s.len() - digits];
    digits <= 4 && head.bytes().all(|b| b.is_ascii_alphabetic()) && !case_noise(head)
}

/// More changes of case than a name in camel case has.
fn case_noise(s: &str) -> bool {
    let flips = s
        .as_bytes()
        .windows(2)
        .filter(|w| w[0].is_ascii_uppercase() != w[1].is_ascii_uppercase())
        .count();
    s.len() >= 12 && flips * 5 >= s.len() * 2
}

fn is_uuid(v: &str) -> bool {
    v.len() == 36
        && v.split('-').map(str::len).eq([8, 4, 4, 4, 12])
        && v.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit())
}

/// `postgres://postgres:postgres@localhost` is in every manual.
fn is_real_url_password(text: &str, start: usize, value: &str) -> bool {
    const COMMON: &[&str] = &[
        "password",
        "passwd",
        "pass",
        "postgres",
        "mysql",
        "mariadb",
        "root",
        "admin",
        "secret",
        "test",
        "testing",
        "user",
        "guest",
        "redis",
        "mongo",
        "hunter2",
        "pwd",
        "token",
        "pw",
        "p4ss",
        "pass123",
        "password123",
        "secret123",
    ];
    let user = text[..start.saturating_sub(1)]
        .rsplit("//")
        .next()
        .unwrap_or_default();
    let host = text[start + value.len()..].trim_start_matches('@');
    let local = [
        "localhost",
        "127.",
        "0.0.0.0",
        "[::1]",
        "host",
        "db",
        "example",
    ]
    .iter()
    .any(|h| host.starts_with(h))
        || host
            .split(['/', ':', '"', '\'', '`', ' ', '\n'])
            .next()
            .is_none_or(|h| !h.contains('.') || h.contains("example") || h.ends_with(".test"));
    value.len() >= 6
        && !local
        && value != user
        && !COMMON.contains(&value.to_ascii_lowercase().as_str())
        && !value.contains(['{', '}', '$', '<', '>', '*', '(', ')', '|', '[', '\\'])
}

/// Secrets of a known format that were cut into pieces.
fn joined(text: &str, out: &mut Vec<Finding>) {
    let Some(t) = transform::without_glue(text) else {
        return;
    };
    let shortened = without_bare_pem_headers(&t.text);
    for f in find_secrets(&shortened) {
        // Only formats with a prefix nobody writes by accident.
        let specific = PATTERNS.iter().any(|p| p.kind == f.kind)
            && !matches!(
                f.kind,
                "sk_prefixed_key" | "authorization_value" | "url_password" | "private_key_pem"
            );
        if specific && counts(&f, &shortened) {
            let (start, end) = t.original(f.start, f.end);
            out.push(finding(f.kind, start, end));
        }
    }
}

/// Secrets inside base64, hex or percent-encoding. The whole encoded run is
/// the finding: part of it would still give the secret away.
fn encoded(text: &str, known: &KnownSecrets, layers: usize, out: &mut Vec<Finding>) {
    if layers == 0 {
        return;
    }
    for d in transform::decoded_runs(text) {
        let mut inner = known.find(&d.text);
        direct(&d.text, &mut inner);
        encoded(&d.text, known, layers - 1, &mut inner);
        if let Some(f) = merge(inner).first() {
            out.push(finding(f.kind, d.start, d.end));
        }
    }
}

#[cfg(test)]
mod tests;
