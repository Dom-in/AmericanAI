//! Secret hygiene: find secret-looking values and remove them.
//!
//! Three detectors, applied in this order:
//!
//! 1. **Known formats** ([`PATTERNS`]): provider key prefixes, JWTs, PEM
//!    private keys, `Authorization` values, passwords inside URLs.
//! 2. **Named values**: `password=...`, `"api_key": "..."` and JSON fields
//!    whose *name* says the value is sensitive ([`is_sensitive_name`]).
//! 3. **Entropy**: long tokens that look random ([`looks_random`]). This is a
//!    heuristic with measured error rates; see `tests::redact` and the README.
//!
//! [`redact`] and [`redact_json`] replace every finding with `[redacted]`.
//! They are deliberately eager: in an audit log a lost identifier is cheaper
//! than a stored credential.
//!
//! The regex engine is linear-time (`regex` crate), so hostile input cannot
//! cause catastrophic backtracking.

use crate::secret::REDACTED;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::sync::LazyLock;

mod names;
mod patterns;

pub use names::{Sensitivity, is_sensitive_name, sensitivity_of_name};
use patterns::COMPILED;
pub use patterns::{PATTERNS, Pattern};

/// How sure the scanner is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// Looks random; may be an identifier or encoded data.
    Low,
    /// The surrounding name says it is a secret.
    Medium,
    /// Matches a known credential format.
    High,
}

/// One secret-looking span in a text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// Detector name, e.g. `github_token`, `named_value`, `high_entropy`.
    pub kind: &'static str,
    pub confidence: Confidence,
    /// Byte range of the secret itself within the scanned text.
    pub start: usize,
    pub end: usize,
}

/// `name = value`, `name: value`, `"name": "value"`, `?name=value`.
/// The name with its separator and the value are matched apart, so a harmless
/// name never swallows a sensitive one: `error: password=abc`.
static ASSIGNMENT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"(?P<n>[A-Za-z_][A-Za-z0-9_.-]{0,63})["']?\s*[:=]\s*"#).ok());

/// The value that follows directly after an [`ASSIGNMENT`].
static VALUE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r#"^(?:"(?P<dq>[^"\r\n]*)"|'(?P<sq>[^'\r\n]*)'|(?P<bare>[^\s,;&"'<>\[\]{}()]+))"#)
        .ok()
});

/// Candidates for the entropy check.
static TOKEN: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"[A-Za-z0-9+/_=-]{24,}").ok());

/// Words that mark a name as sensitive whatever the value is.
const STRONG_WORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "passcode",
    "pwd",
    "secret",
    "credential",
    "credentials",
    "pin",
];

/// Shannon entropy of the byte distribution, in bits per character.
pub fn shannon_entropy(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let mut counts = [0usize; 256];
    for b in s.bytes() {
        counts[b as usize] += 1;
    }
    let n = s.len() as f64;
    counts
        .iter()
        .filter(|c| **c > 0)
        .map(|c| {
            let p = *c as f64 / n;
            -p * p.log2()
        })
        .sum()
}

/// The entropy heuristic: does this token look like random key material?
///
/// A token qualifies when all of these hold:
/// * at least 24 characters of `[A-Za-z0-9+/_=-]`;
/// * it contains lower case, upper case and a digit;
/// * its Shannon entropy reaches `min(0.85 * log2(len), 4.2)` bits per
///   character (so every length is judged against what it could reach);
/// * its character class (lower / upper / digit / symbol) changes at 40% or
///   more of the positions. Random text changes class about 62% of the time;
///   identifiers such as `HttpRequestHandlerFactoryV2` change at word
///   boundaries only, about 30%. This is what tells keys from long names.
///
/// Known blind spots, by design: single-case material such as lower-case hex
/// (indistinguishable from hashes and commit ids) and UUIDs, and anything
/// shorter than 24 characters. Those are caught only by format or by name.
///
/// Measured in `tests::redact::entropy_heuristic_error_rates_are_as_documented`
/// on deterministic corpora (2,000 benign log-like strings, 2,000 random
/// secrets): the rates are printed by that test and quoted in the README.
/// Base64-encoded ordinary text is flagged almost always; that is the price.
pub fn looks_random(token: &str) -> bool {
    let len = token.len();
    if len < 24 || !token.is_ascii() {
        return false;
    }
    let class = |b: u8| match b {
        b'a'..=b'z' => 0u8,
        b'A'..=b'Z' => 1,
        b'0'..=b'9' => 2,
        _ => 3,
    };
    let bytes = token.as_bytes();
    let has = |c: u8| bytes.iter().any(|b| class(*b) == c);
    if !(has(0) && has(1) && has(2)) {
        return false;
    }
    let changes = bytes
        .windows(2)
        .filter(|w| class(w[0]) != class(w[1]))
        .count();
    if (changes as f64) < 0.40 * (len - 1) as f64 {
        return false;
    }
    let threshold = (0.85 * (len as f64).log2()).min(4.2);
    shannon_entropy(token) >= threshold
}

fn overlaps(findings: &[Finding], start: usize, end: usize) -> bool {
    findings.iter().any(|f| start < f.end && f.start < end)
}

/// The parts of `start..end` that no finding covers yet, without surrounding
/// white space.
fn uncovered(text: &str, findings: &[Finding], start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut covered: Vec<(usize, usize)> = findings
        .iter()
        .filter(|f| start < f.end && f.start < end)
        .map(|f| (f.start, f.end))
        .collect();
    covered.sort_unstable();
    covered.push((end, end));
    let mut gaps = Vec::new();
    let mut pos = start;
    for (from, to) in covered {
        if pos < from {
            let gap = &text[pos..from];
            let lead = gap.len() - gap.trim_start().len();
            let len = gap.trim().len();
            if len > 0 {
                gaps.push((pos + lead, pos + lead + len));
            }
        }
        pos = pos.max(to);
    }
    gaps
}

/// Where the plain name in front of a value begins, if `part` ends in one:
/// the `api_key=` of `<something>/api_key=`. Otherwise the end of `part`.
fn name_start(part: &str) -> usize {
    let Some(before) = part.strip_suffix('=') else {
        return part.len();
    };
    let start = before
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .map_or(0, |i| i + 1);
    if start == before.len() || looks_random(&before[start..]) {
        part.len()
    } else {
        start
    }
}

/// Scan a text for secret-looking values. Findings do not overlap and are
/// sorted by position. The text of a finding is never copied into it.
pub fn find_secrets(text: &str) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    for c in COMPILED.iter() {
        for caps in c.regex.captures_iter(text) {
            let m = caps.name("s").or_else(|| caps.get(0));
            if let Some(m) = m
                && !m.is_empty()
                && !overlaps(&out, m.start(), m.end())
            {
                out.push(Finding {
                    kind: c.kind,
                    confidence: Confidence::High,
                    start: m.start(),
                    end: m.end(),
                });
            }
        }
    }
    if let (Some(re), Some(value_re)) = (ASSIGNMENT.as_ref(), VALUE.as_ref()) {
        let mut value_end = 0;
        for caps in re.captures_iter(text) {
            let (Some(whole), Some(name)) = (caps.get(0), caps.name("n")) else {
                continue;
            };
            // Inside a value that was already hidden because of its own name.
            // One that reaches past it still counts: in `token:\n password: x`
            // the empty token takes `password:` as its value.
            if whole.end() < value_end {
                continue;
            }
            let sensitivity = sensitivity_of_name(name.as_str());
            if sensitivity == Sensitivity::None {
                continue;
            }
            let Some(value) = value_re.captures(&text[whole.end()..]).and_then(|v| {
                v.name("dq")
                    .or_else(|| v.name("sq"))
                    .or_else(|| v.name("bare"))
                    .map(|m| whole.end() + m.start()..whole.end() + m.end())
            }) else {
                continue;
            };
            let v = &text[value.clone()];
            // `max_tokens: 4096`, `token: true`, `key: null` are not secrets.
            // Nor is the scheme word of `Authorization: Bearer <token>`;
            // the token after it is caught by `authorization_value`.
            let sensitive = sensitivity == Sensitivity::Always
                || (v.parse::<f64>().is_err()
                    && ![
                        "true", "false", "null", "none", "bearer", "basic", "token", "digest",
                    ]
                    .contains(&v.to_ascii_lowercase().as_str()));
            if !sensitive || v.is_empty() || v == REDACTED {
                continue;
            }
            value_end = value.end;
            for (start, end) in uncovered(text, &out, value.start, value.end) {
                out.push(Finding {
                    kind: "named_value",
                    confidence: Confidence::Medium,
                    start,
                    end,
                });
            }
        }
    }
    if let Some(re) = TOKEN.as_ref() {
        for m in re.find_iter(text) {
            if !looks_random(m.as_str()) {
                continue;
            }
            for (start, mut end) in uncovered(text, &out, m.start(), m.end()) {
                // Keep the name of a value that is hidden: `api_key=[redacted]`.
                if end < m.end() {
                    end = start + name_start(&text[start..end]);
                }
                if start < end {
                    out.push(Finding {
                        kind: "high_entropy",
                        confidence: Confidence::Low,
                        start,
                        end,
                    });
                }
            }
        }
    }
    out.sort_by_key(|f| f.start);
    out
}

/// Replace every secret-looking value in `text` with `[redacted]`.
pub fn redact(text: &str) -> String {
    redact_findings(text, &find_secrets(text))
}

/// Replace the given findings of `text` (from [`find_secrets`], possibly
/// filtered by the caller) with `[redacted]`.
pub fn redact_findings(text: &str, findings: &[Finding]) -> String {
    if findings.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    for f in findings {
        if f.start < pos {
            continue;
        }
        out.push_str(&text[pos..f.start]);
        // Findings that touch are one hidden stretch.
        if f.start > pos || pos == 0 {
            out.push_str(REDACTED);
        }
        pos = f.end;
    }
    out.push_str(&text[pos..]);
    out
}

/// Redact a JSON document.
///
/// * A field whose name is credential-shaped (`api_key`, `password`,
///   `client_secret`, `token`, `authorization`, `cookie`, `private_key`, ...;
///   see [`sensitivity_of_name`]) has its whole value replaced (objects
///   and arrays included), except numbers, booleans and null under "soft"
///   names such as `max_tokens`. A bare `key` is not credential-shaped.
/// * The `value` of a name/value pair whose name is credential-shaped
///   (`{"name": "Authorization", "value": ...}`) is replaced the same way.
/// * Every other string is passed through [`redact`], which finds
///   credential-shaped values (`sk-...`, bearer tokens, PEM blocks, ...).
/// * Field names are kept: they are needed to read the log, and a name is not
///   a secret.
pub fn redact_json(value: &Value) -> Value {
    redact_json_at(value, 0)
}

/// Nesting deeper than this is replaced wholesale, so a hostile document
/// cannot exhaust the stack.
const MAX_DEPTH: usize = 64;

fn redact_json_at(value: &Value, depth: usize) -> Value {
    if depth > MAX_DEPTH {
        return Value::String(REDACTED.to_string());
    }
    match value {
        Value::String(s) => Value::String(redact(s)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|v| redact_json_at(v, depth + 1)).collect())
        }
        Value::Object(map) => {
            let pair = named_pair_sensitivity(map);
            Value::Object(
                map.iter()
                    .map(|(k, v)| {
                        let by_name = sensitivity_of_name(k);
                        let by_pair = if PAIR_VALUE_FIELDS.contains(&k.as_str()) {
                            pair
                        } else {
                            Sensitivity::None
                        };
                        let hidden = match (by_name.max(by_pair), v) {
                            (Sensitivity::None, _) | (_, Value::Null) => false,
                            (Sensitivity::Always, _) => true,
                            (Sensitivity::Text, Value::Number(_) | Value::Bool(_)) => false,
                            (Sensitivity::Text, _) => true,
                        };
                        let v = if hidden {
                            Value::String(REDACTED.to_string())
                        } else {
                            redact_json_at(v, depth + 1)
                        };
                        (k.clone(), v)
                    })
                    .collect(),
            )
        }
        other => other.clone(),
    }
}

/// Fields that name the entry of a name/value pair list, as in HTTP header
/// lists (`{"name": "Authorization", "value": "..."}`) or environment lists
/// (`{"key": "OPENAI_API_KEY", "value": "..."}`).
const PAIR_NAME_FIELDS: &[&str] = &["name", "key", "header", "variable", "var", "env"];
/// The value fields of such a pair.
const PAIR_VALUE_FIELDS: &[&str] = &["value", "val"];

/// How sensitive the `value` of a name/value pair object is, judged by the
/// name it carries.
fn named_pair_sensitivity(map: &serde_json::Map<String, Value>) -> Sensitivity {
    PAIR_NAME_FIELDS
        .iter()
        .filter_map(|f| map.get(*f).and_then(Value::as_str))
        .map(sensitivity_of_name)
        .max()
        .unwrap_or(Sensitivity::None)
}

/// Number of patterns that compiled; equals `PATTERNS.len()` in a correct build.
pub fn compiled_pattern_count() -> usize {
    COMPILED.len()
        + usize::from(ASSIGNMENT.is_some() && VALUE.is_some())
        + usize::from(TOKEN.is_some())
}
