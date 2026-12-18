//! Which field and variable names mark their value as sensitive.

use super::*;

/// Words that mark a name as sensitive when the value is text (numbers under
/// these names are counts and limits: `max_tokens`, `key_count`).
///
/// `key` on its own is deliberately NOT here: `"key": "task_id"`, sort keys,
/// cache keys, map keys and hotkeys are everywhere in ordinary documents.
/// A name is credential-shaped through `key` only together with one of
/// [`KEY_QUALIFIERS`] (`api_key`, `private_key`, `license_key`, ...). Values
/// under a bare `key` are still checked by format and entropy.
const SOFT_WORDS: &[&str] = &[
    "token",
    "apikey",
    "authorization",
    "auth",
    "cookie",
    "bearer",
    "signature",
    "session",
    "privatekey",
];
/// Words that make `key` / `keys` in the same name credential-shaped.
const KEY_QUALIFIERS: &[&str] = &[
    "api",
    "private",
    "secret",
    "access",
    "auth",
    "client",
    "signing",
    "sign",
    "encryption",
    "decryption",
    "crypto",
    "master",
    "root",
    "ssh",
    "gpg",
    "pgp",
    "rsa",
    "aes",
    "hmac",
    "license",
    "licence",
    "account",
    "service",
    "app",
    "admin",
    "consumer",
    "subscription",
    "storage",
    "shared",
    "deploy",
    "session",
    "webhook",
];

/// A last word that turns the name into a reference, not a secret:
/// `secret_ref`, `key_id`, `token_count`, `password_changed_at`.
const SAFE_SUFFIXES: &[&str] = &[
    "id",
    "ids",
    "ref",
    "reference",
    "name",
    "names",
    "kind",
    "type",
    "count",
    "len",
    "length",
    "size",
    "limit",
    "at",
    "hash",
    "digest",
    "fingerprint",
    "hint",
    "policy",
    "mode",
    "status",
    "set",
    "present",
    "required",
    "enabled",
    "path",
    "file",
    "version",
    "expiry",
    "expires",
    "ttl",
    "secs",
    "ms",
    "prefix",
    "url",
    "uri",
    "field",
    "fields",
    "usage",
    "used",
    "total",
];
/// A first word that makes a key public: `public_key`.
const SAFE_PREFIXES: &[&str] = &[
    "public",
    "pub",
    "has",
    "is",
    "no",
    "max",
    "min",
    "num",
    "idempotency",
    "sort",
    "primary",
    "foreign",
    "partition",
    "cache",
];

/// How a name classifies its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sensitivity {
    /// Not a sensitive name.
    None,
    /// Sensitive when the value is text.
    Text,
    /// Sensitive whatever the value.
    Always,
}

/// Split `apiKey`, `api_key`, `API-KEY`, `x.api.key` into lower-case words.
fn words(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        cur.push(c.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Classify a field or variable name.
pub fn sensitivity_of_name(name: &str) -> Sensitivity {
    let w = words(name);
    let Some(last) = w.last() else {
        return Sensitivity::None;
    };
    let singular = |s: &str| s.strip_suffix('s').unwrap_or(s).to_string();
    let strong = w.iter().any(|x| {
        STRONG_WORDS.contains(&x.as_str()) || STRONG_WORDS.contains(&singular(x).as_str())
    });
    let has_key = w.iter().any(|x| x == "key" || x == "keys");
    let soft = w
        .iter()
        .any(|x| SOFT_WORDS.contains(&x.as_str()) || SOFT_WORDS.contains(&singular(x).as_str()))
        || (has_key && w.iter().any(|x| KEY_QUALIFIERS.contains(&x.as_str())));
    if !strong && !soft {
        return Sensitivity::None;
    }
    if w.len() > 1
        && (SAFE_SUFFIXES.contains(&last.as_str()) || SAFE_PREFIXES.contains(&w[0].as_str()))
    {
        return Sensitivity::None;
    }
    if strong {
        Sensitivity::Always
    } else {
        Sensitivity::Text
    }
}

/// True when a name says its (text) value is a secret.
pub fn is_sensitive_name(name: &str) -> bool {
    sensitivity_of_name(name) != Sensitivity::None
}
