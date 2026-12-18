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

/// A known credential format.
pub struct Pattern {
    pub kind: &'static str,
    /// Regular expression. When it has a capture group named `s`, only that
    /// group is the secret; otherwise the whole match is.
    pub regex: &'static str,
    /// Where the format comes from. "official" means the vendor documents at
    /// least the prefix; "observed" means it is a convention taken from
    /// secret scanners (gitleaks / trufflehog) because the vendor publishes
    /// no format.
    pub source: &'static str,
}

/// Known formats. Lengths are lower bounds on purpose: vendors document
/// prefixes but change lengths, and a pattern that is too exact silently
/// stops matching. Sources were checked in December 2026.
pub const PATTERNS: &[Pattern] = &[
    Pattern {
        kind: "private_key_pem",
        regex: r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|\z)",
        source: "RFC 7468 textual encoding",
    },
    Pattern {
        kind: "anthropic_api_key",
        regex: r"\bsk-ant-[a-z]{2,8}[0-9]{2}-[A-Za-z0-9_-]{20,}",
        source: "prefix official (platform.claude.com/docs: api keys, admin api keys: sk-ant-api03-, sk-ant-admin01-, sk-ant-api01-); length observed",
    },
    Pattern {
        kind: "openrouter_api_key",
        regex: r"\bsk-or-v1-[0-9a-f]{64}\b",
        source: "observed (trufflehog openrouter detector)",
    },
    Pattern {
        kind: "openai_api_key",
        regex: r"\bsk-(?:proj|svcacct|admin|None)-[A-Za-z0-9_-]{20,}",
        source: "observed (gitleaks; OpenAI publishes no format)",
    },
    Pattern {
        kind: "openai_api_key_legacy",
        regex: r"\bsk-[A-Za-z0-9]{20}T3BlbkFJ[A-Za-z0-9]{20}\b",
        source: "observed (gitleaks; the T3BlbkFJ infix is not documented by OpenAI)",
    },
    Pattern {
        kind: "sk_prefixed_key",
        regex: r"\bsk-(?:[A-Za-z0-9_-]{32,}|[A-Za-z0-9]{20,})",
        source: "convention shared by several AI providers (generic catch-all; 20+ when unbroken by - or _)",
    },
    Pattern {
        kind: "github_token",
        regex: r"\bgh[pour]_[A-Za-z0-9]{36,255}\b",
        source: "official prefixes (docs.github.com: about authentication to GitHub; github.blog 2021-03-31 token formats); length observed",
    },
    Pattern {
        kind: "github_app_installation_token",
        regex: r"\bghs_[A-Za-z0-9._-]{36,}",
        source: "official (github.blog changelog 2026-04-24 / 2026-10-02: stateless ghs_<appid>_<JWT>, variable length); covers the legacy 36-char form too",
    },
    Pattern {
        kind: "github_fine_grained_pat",
        regex: r"\bgithub_pat_[A-Za-z0-9_]{36,255}\b",
        source: "official prefix (docs.github.com); length observed",
    },
    Pattern {
        kind: "gitlab_token",
        regex: r"\bgl(?:pat|oas|dt|rtr?|cbt|ptt|ft|imt|agent|wt|soat|ffct)-[A-Za-z0-9_.-]{20,}",
        source: "official prefixes (docs.gitlab.com/security/tokens); length observed, routable tokens are longer",
    },
    Pattern {
        kind: "aws_access_key_id",
        regex: r"\b(?:AKIA|ASIA|ABIA|ACCA)[A-Z2-7]{16}\b",
        source: "official prefixes (docs.aws.amazon.com IAM reference_identifiers); 20-character length observed",
    },
    Pattern {
        kind: "stripe_key",
        regex: r"\b(?:sk|rk)_(?:org_)?(?:live|test)_[A-Za-z0-9]{10,}\b",
        source: "official prefixes (docs.stripe.com/keys); length not published",
    },
    Pattern {
        kind: "stripe_webhook_secret",
        regex: r"\bwhsec_[A-Za-z0-9+/=]{16,}",
        source: "official prefix (docs.stripe.com/webhooks); length not published",
    },
    Pattern {
        kind: "slack_token",
        regex: r"\b(?:xoxe\.)?xox[abeoprs]-[A-Za-z0-9-]{10,}",
        source: "official prefixes xoxb-/xoxp-/xoxe- (docs.slack.dev/authentication/tokens); xoxa-/xoxr-/xoxs-/xoxo- observed legacy",
    },
    Pattern {
        kind: "slack_app_token",
        regex: r"\b(?:xoxe\.)?(?:xapp|xwfp)-[A-Za-z0-9-]{10,}",
        source: "official prefixes (docs.slack.dev/authentication/tokens)",
    },
    Pattern {
        kind: "google_api_key",
        regex: r"\bAIza[0-9A-Za-z_-]{35}",
        source: "observed (Google shows a 39-character example only; regex from gitleaks). Also used for Gemini API keys",
    },
    Pattern {
        kind: "google_oauth_secret",
        regex: r"\b(?:GOCSPX-[A-Za-z0-9_-]{20,}|ya29\.[A-Za-z0-9_-]{20,})",
        source: "observed convention, not confirmed against Google documentation",
    },
    Pattern {
        kind: "huggingface_token",
        regex: r"\b(?:hf|api_org)_[A-Za-z0-9]{30,}\b",
        source: "official prefix hf_ (huggingface.co/docs/hub/security-tokens); length observed",
    },
    Pattern {
        kind: "groq_api_key",
        regex: r"\bgsk_[A-Za-z0-9]{40,}\b",
        source: "observed (trufflehog groq detector)",
    },
    Pattern {
        kind: "xai_api_key",
        regex: r"\bxai-[A-Za-z0-9_]{40,}",
        source: "observed (trufflehog xai detector)",
    },
    Pattern {
        kind: "perplexity_api_key",
        regex: r"\bpplx-[A-Za-z0-9]{32,}\b",
        source: "observed (gitleaks)",
    },
    Pattern {
        kind: "replicate_api_token",
        regex: r"\br8_[A-Za-z0-9_-]{30,}",
        source: "observed (trufflehog replicate detector)",
    },
    Pattern {
        kind: "npm_token",
        regex: r"\bnpm_[A-Za-z0-9]{36}\b",
        source: "official prefix (github.blog changelog 2021-09-23); length observed",
    },
    Pattern {
        kind: "pypi_token",
        regex: r"\bpypi-[A-Za-z0-9_-]{85,}",
        source: "official (docs.pypi.org/api/secrets)",
    },
    Pattern {
        kind: "sendgrid_api_key",
        regex: r"\bSG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}",
        source: "prefix and 69-character length in Twilio SendGrid docs; segment split observed",
    },
    Pattern {
        kind: "digitalocean_token",
        regex: r"\bdo[opr]_v1_[a-f0-9]{64}\b",
        source: "official prefixes (docs.digitalocean.com 2022 api-token-format); length observed",
    },
    Pattern {
        kind: "twilio_api_key_sid",
        regex: r"\bSK[0-9a-fA-F]{32}\b",
        source: "official (twilio.com/docs/glossary/what-is-a-sid)",
    },
    Pattern {
        kind: "telegram_bot_token",
        regex: r"\b[0-9]{5,16}:A[A-Za-z0-9_-]{34}",
        source: "observed (core.telegram.org shows an example only; regex from gitleaks)",
    },
    Pattern {
        kind: "jwt",
        regex: r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
        source: "RFC 7519 compact serialisation (base64url of a JSON header starts with eyJ)",
    },
    Pattern {
        kind: "authorization_value",
        regex: r"(?i)\b(?:bearer|basic|token)\s+(?P<s>[A-Za-z0-9._~+/=-]{12,})",
        source: "RFC 6750 / RFC 7617 Authorization header values",
    },
    Pattern {
        kind: "url_password",
        regex: r"\b[a-zA-Z][a-zA-Z0-9+.-]*://[^\s/:@]*:(?P<s>[^\s/@]+)@",
        source: "RFC 3986 userinfo",
    },
];

struct Compiled {
    kind: &'static str,
    regex: Regex,
}

/// Compiled once. The patterns are constants of this file; a pattern that does
/// not compile is a programming error caught by `every_pattern_compiles`.
static COMPILED: LazyLock<Vec<Compiled>> = LazyLock::new(|| {
    PATTERNS
        .iter()
        .filter_map(|p| match Regex::new(p.regex) {
            Ok(regex) => Some(Compiled {
                kind: p.kind,
                regex,
            }),
            Err(e) => {
                tracing::error!(kind = p.kind, error = %e, "secret pattern does not compile");
                None
            }
        })
        .collect()
});

/// `name = value`, `name: value`, `"name": "value"`, `?name=value`.
static ASSIGNMENT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r#"(?P<n>[A-Za-z_][A-Za-z0-9_.-]{0,63})["']?\s*[:=]\s*(?:"(?P<dq>[^"\r\n]*)"|'(?P<sq>[^'\r\n]*)'|(?P<bare>[^\s,;&"'<>\[\]{}()]+))"#)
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
    if let Some(re) = ASSIGNMENT.as_ref() {
        for caps in re.captures_iter(text) {
            let (Some(name), Some(value)) = (
                caps.name("n"),
                caps.name("dq")
                    .or_else(|| caps.name("sq"))
                    .or_else(|| caps.name("bare")),
            ) else {
                continue;
            };
            let v = value.as_str();
            let sensitive = match sensitivity_of_name(name.as_str()) {
                Sensitivity::None => false,
                Sensitivity::Always => true,
                // `max_tokens: 4096`, `token: true`, `key: null` are not secrets.
                // Nor is the scheme word of `Authorization: Bearer <token>`;
                // the token after it is caught by `authorization_value`.
                Sensitivity::Text => {
                    v.parse::<f64>().is_err()
                        && ![
                            "true", "false", "null", "none", "bearer", "basic", "token", "digest",
                        ]
                        .contains(&v.to_ascii_lowercase().as_str())
                }
            };
            if sensitive
                && !v.is_empty()
                && v != REDACTED
                && !overlaps(&out, value.start(), value.end())
            {
                out.push(Finding {
                    kind: "named_value",
                    confidence: Confidence::Medium,
                    start: value.start(),
                    end: value.end(),
                });
            }
        }
    }
    if let Some(re) = TOKEN.as_ref() {
        for m in re.find_iter(text) {
            if looks_random(m.as_str()) && !overlaps(&out, m.start(), m.end()) {
                out.push(Finding {
                    kind: "high_entropy",
                    confidence: Confidence::Low,
                    start: m.start(),
                    end: m.end(),
                });
            }
        }
    }
    out.sort_by_key(|f| f.start);
    out
}

/// Replace every secret-looking value in `text` with `[redacted]`.
pub fn redact(text: &str) -> String {
    let findings = find_secrets(text);
    if findings.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    for f in &findings {
        if f.start < pos {
            continue;
        }
        out.push_str(&text[pos..f.start]);
        out.push_str(REDACTED);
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
    COMPILED.len() + usize::from(ASSIGNMENT.is_some()) + usize::from(TOKEN.is_some())
}
