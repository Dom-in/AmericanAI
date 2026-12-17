//! Storage policy: what is worth remembering, and what must never be stored.
//!
//! These are deterministic heuristics with no model in the loop. They run
//! inside [`crate::MemoryService::remember`], `update` and `import`, so they
//! cannot be bypassed by a caller (or a model) that forgets to call them, and
//! they are public so extraction pipelines can pre-filter candidates cheaply.

use crate::text;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Something an extraction step proposes to store.
#[derive(Debug, Clone, Copy)]
pub struct Candidate<'a> {
    pub title: &'a str,
    pub content: &'a str,
}

/// Limits applied by [`should_store_with`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StorePolicy {
    /// Minimum number of characters of content (after trimming).
    pub min_chars: usize,
    /// Minimum number of word tokens of content.
    pub min_tokens: usize,
    /// Maximum number of characters of content. Larger blobs belong in a
    /// document store, with a memory that points at them.
    pub max_chars: usize,
    /// Maximum number of characters of the title.
    pub max_title_chars: usize,
}

impl Default for StorePolicy {
    fn default() -> Self {
        Self {
            min_chars: 8,
            min_tokens: 2,
            max_chars: 16_000,
            max_title_chars: 200,
        }
    }
}

/// Why a candidate was refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", content = "detail", rename_all = "snake_case")]
pub enum RejectReason {
    Empty,
    /// Too short to carry knowledge.
    Trivial,
    /// Conversational filler ("ok thanks", "sounds good").
    Chatty,
    /// No letters or digits to speak of (separators, emoji, ascii art).
    NoInformation,
    /// Content or title exceeds the size limit.
    TooLarge {
        chars: usize,
        max: usize,
    },
    /// Looks like a credential. The detail names the pattern, never the value.
    ContainsSecret(String),
}

impl fmt::Display for RejectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("content is empty"),
            Self::Trivial => f.write_str("content is too short to be worth remembering"),
            Self::Chatty => f.write_str("content is conversational filler"),
            Self::NoInformation => f.write_str("content carries no information"),
            Self::TooLarge { chars, max } => {
                write!(f, "content is too large ({chars} characters, limit {max})")
            }
            Self::ContainsSecret(what) => {
                write!(f, "content appears to contain a credential ({what})")
            }
        }
    }
}

/// Outcome of the storage policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreDecision {
    Store,
    Reject(RejectReason),
}

impl StoreDecision {
    pub fn is_store(&self) -> bool {
        matches!(self, Self::Store)
    }
}

/// Apply the default [`StorePolicy`].
pub fn should_store(candidate: Candidate<'_>) -> StoreDecision {
    should_store_with(candidate, &StorePolicy::default())
}

/// Decide whether a candidate may be stored. Order matters: secrets are
/// checked before size so an oversized dump of credentials is reported as a
/// secret, which is the more useful signal.
pub fn should_store_with(candidate: Candidate<'_>, policy: &StorePolicy) -> StoreDecision {
    let content = candidate.content.trim();
    if content.is_empty() {
        return StoreDecision::Reject(RejectReason::Empty);
    }
    for text in [candidate.title, content] {
        if let Some(what) = find_secret(text) {
            return StoreDecision::Reject(RejectReason::ContainsSecret(what.to_string()));
        }
    }
    let chars = content.chars().count();
    if chars > policy.max_chars {
        return StoreDecision::Reject(RejectReason::TooLarge {
            chars,
            max: policy.max_chars,
        });
    }
    let title_chars = candidate.title.trim().chars().count();
    if title_chars > policy.max_title_chars {
        return StoreDecision::Reject(RejectReason::TooLarge {
            chars: title_chars,
            max: policy.max_title_chars,
        });
    }
    let tokens = text::tokens(content);
    if tokens.is_empty() {
        return StoreDecision::Reject(RejectReason::NoInformation);
    }
    if is_chatty(&tokens) {
        return StoreDecision::Reject(RejectReason::Chatty);
    }
    if chars < policy.min_chars || tokens.len() < policy.min_tokens {
        return StoreDecision::Reject(RejectReason::Trivial);
    }
    let alnum = content.chars().filter(|c| c.is_alphanumeric()).count();
    if alnum * 4 < chars {
        return StoreDecision::Reject(RejectReason::NoInformation);
    }
    StoreDecision::Store
}

/// Words that, alone or in combination, make up conversational filler.
const FILLER: &[&str] = &[
    "ok",
    "okay",
    "k",
    "kk",
    "thanks",
    "thank",
    "you",
    "thx",
    "ty",
    "cheers",
    "great",
    "good",
    "nice",
    "cool",
    "awesome",
    "perfect",
    "sounds",
    "sure",
    "yes",
    "yep",
    "yeah",
    "no",
    "nope",
    "got",
    "it",
    "done",
    "hello",
    "hi",
    "hey",
    "bye",
    "goodbye",
    "please",
    "lol",
    "haha",
    "hmm",
    "alright",
    "right",
    "will",
    "do",
    "noted",
    "understood",
    "roger",
    "that",
    "works",
    "for",
    "me",
    "so",
    "much",
    "very",
    "a",
    "lot",
    "fine",
    "i",
    "see",
    "on",
    "all",
    "morning",
    "wow",
    "oh",
    "well",
    "job",
    "work",
    "looks",
    "lgtm",
    "ack",
    "welcome",
    "you're",
    "re",
    "np",
    "problem",
];

/// A short message made only of filler words is chatter, not knowledge.
fn is_chatty(tokens: &[String]) -> bool {
    tokens.len() <= 8 && tokens.iter().all(|t| FILLER.contains(&t.as_str()))
}

/// Scan text for credential patterns. Returns the name of the first pattern
/// that matches (never the matched value), or `None`.
///
/// Covered: PEM private keys; provider token prefixes (OpenAI/Anthropic `sk-`,
/// GitHub, GitLab, Slack, AWS access key ids, Google API keys, Stripe, Hugging
/// Face, npm); `Bearer`/`Basic` authorization values; JSON Web Tokens;
/// credentials embedded in URLs; and `password = value`-style assignments.
/// Bare hex digests (commit SHAs, checksums) are deliberately not flagged.
pub fn find_secret(text: &str) -> Option<&'static str> {
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        return Some("private key");
    }
    if let Some(name) = find_prefixed_token(text) {
        return Some(name);
    }
    if has_authorization_value(text) {
        return Some("authorization header value");
    }
    if has_jwt(text) {
        return Some("json web token");
    }
    if has_url_credentials(text) {
        return Some("credentials in url");
    }
    if has_secret_assignment(text) {
        return Some("secret assignment");
    }
    None
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// `(prefix, minimum number of token characters after the prefix, name)`.
const TOKEN_PREFIXES: &[(&str, usize, &str)] = &[
    ("sk-ant-", 20, "anthropic api key"),
    ("sk-proj-", 20, "openai api key"),
    ("sk-or-", 20, "openrouter api key"),
    ("sk-", 20, "api key"),
    ("sk_live_", 16, "stripe secret key"),
    ("sk_test_", 16, "stripe secret key"),
    ("rk_live_", 16, "stripe restricted key"),
    ("ghp_", 30, "github token"),
    ("gho_", 30, "github token"),
    ("ghu_", 30, "github token"),
    ("ghs_", 30, "github token"),
    ("ghr_", 30, "github token"),
    ("github_pat_", 30, "github token"),
    ("glpat-", 20, "gitlab token"),
    ("xoxb-", 20, "slack token"),
    ("xoxp-", 20, "slack token"),
    ("xoxa-", 20, "slack token"),
    ("xoxs-", 20, "slack token"),
    ("xapp-", 20, "slack token"),
    ("AKIA", 16, "aws access key id"),
    ("ASIA", 16, "aws access key id"),
    ("AIza", 30, "google api key"),
    ("hf_", 30, "hugging face token"),
    ("npm_", 30, "npm token"),
    ("gsk_", 30, "groq api key"),
    ("xai-", 30, "xai api key"),
];

fn find_prefixed_token(text: &str) -> Option<&'static str> {
    for (prefix, min_len, name) in TOKEN_PREFIXES {
        for (start, _) in text.match_indices(prefix) {
            // The prefix must begin a token, not sit in the middle of a word
            // (e.g. "task-" contains "sk-").
            let boundary = text[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !is_token_char(c));
            if !boundary {
                continue;
            }
            let tail = &text[start + prefix.len()..];
            let run: &str = tail
                .find(|c: char| !is_token_char(c))
                .map_or(tail, |end| &tail[..end]);
            let aws = prefix.starts_with('A') && prefix.len() == 4 && !prefix.starts_with("AIza");
            let ok = if aws {
                run.len() == *min_len
                    && run
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            } else {
                run.len() >= *min_len && looks_random(run)
            };
            if ok {
                return Some(name);
            }
        }
    }
    None
}

/// Random-looking: contains both letters and digits. Filters out prose such as
/// `sk-learn-is-a-python-library-for-ml`.
fn looks_random(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_digit()) && s.chars().any(|c| c.is_ascii_alphabetic())
}

fn has_authorization_value(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    for scheme in ["bearer ", "basic "] {
        for (start, _) in lower.match_indices(scheme) {
            let tail = &text[start + scheme.len()..];
            let run: String = tail
                .chars()
                .take_while(|c| is_token_char(*c) || matches!(c, '.' | '=' | '+' | '/' | '~'))
                .collect();
            if run.len() >= 20 && looks_random(&run) {
                return true;
            }
        }
    }
    false
}

fn has_jwt(text: &str) -> bool {
    for (start, _) in text.match_indices("eyJ") {
        let run: String = text[start..]
            .chars()
            .take_while(|c| is_token_char(*c) || *c == '.')
            .collect();
        let parts: Vec<&str> = run.split('.').collect();
        if parts.len() >= 3 && parts[0].len() >= 10 && parts[1].len() >= 10 {
            return true;
        }
    }
    false
}

/// `scheme://user:password@host`.
fn has_url_credentials(text: &str) -> bool {
    for (start, _) in text.match_indices("://") {
        let authority: &str = text[start + 3..]
            .split(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\''))
            .next()
            .unwrap_or("");
        if let Some((userinfo, _host)) = authority.rsplit_once('@')
            && let Some((user, password)) = userinfo.split_once(':')
            && !user.is_empty()
            && password.chars().count() >= 3
            && !is_placeholder(password)
        {
            return true;
        }
    }
    false
}

const SECRET_NAMES: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "api_key",
    "apikey",
    "api-key",
    "token",
    "access_key",
    "private_key",
    "client_secret",
    "auth_key",
];

/// `password: hunter2abc`, `API_KEY="..."`, `client_secret = ...`. The value
/// must look like a credential (8+ characters mixing letters and digits) so
/// prose such as "the token is refreshed hourly" is not flagged.
fn has_secret_assignment(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    for name in SECRET_NAMES {
        for (start, _) in lower.match_indices(name) {
            let rest = &text[start + name.len()..];
            let mut chars = rest.chars().peekable();
            // Allow the rest of an identifier (`_value`, `"`), then require := or =.
            let mut skipped = 0;
            while let Some(c) = chars.peek().copied() {
                if skipped < 12 && (is_token_char(c) || c == '"' || c == '\'' || c == ' ') {
                    chars.next();
                    skipped += 1;
                } else {
                    break;
                }
            }
            if !matches!(chars.next(), Some(':' | '=')) {
                continue;
            }
            if chars.peek() == Some(&'=') {
                chars.next();
            }
            let value: String = chars
                .skip_while(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '`'))
                .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '`' | ',' | ';'))
                .collect();
            if value.chars().count() >= 8 && looks_random(&value) && !is_placeholder(&value) {
                return true;
            }
        }
    }
    false
}

/// Obvious documentation placeholders are not secrets.
fn is_placeholder(value: &str) -> bool {
    let v = value.to_ascii_lowercase();
    v.starts_with('<')
        || v.starts_with('{')
        || v.starts_with("${")
        || v.starts_with('$')
        || v.starts_with('%')
        || v.contains("xxxx")
        || v.contains("****")
        || v.contains("redacted")
        || v.contains("example")
        || v.contains("placeholder")
        || v.contains("your_")
        || v.contains("your-")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decide(content: &str) -> StoreDecision {
        should_store(Candidate { title: "", content })
    }

    #[test]
    fn rejects_empty_trivial_and_chatty_content() {
        assert_eq!(decide("   \n"), StoreDecision::Reject(RejectReason::Empty));
        assert_eq!(decide("ok"), StoreDecision::Reject(RejectReason::Chatty));
        assert_eq!(
            decide("Thanks, sounds good!"),
            StoreDecision::Reject(RejectReason::Chatty)
        );
        assert_eq!(
            decide("Got it, will do."),
            StoreDecision::Reject(RejectReason::Chatty)
        );
        assert_eq!(
            decide("rustfmt"),
            StoreDecision::Reject(RejectReason::Trivial)
        );
        assert_eq!(
            decide("-----=====-----"),
            StoreDecision::Reject(RejectReason::NoInformation)
        );
        assert_eq!(
            decide("a b ---------------------------------"),
            StoreDecision::Reject(RejectReason::NoInformation)
        );
    }

    #[test]
    fn accepts_real_knowledge() {
        assert!(decide("Always use tabs.").is_store());
        assert!(
            decide("The billing service retries failed webhooks three times with backoff.")
                .is_store()
        );
        assert!(
            decide("Commit 9fceb02d0ae598e95dc970b74767f19372d61af8 introduced the regression.")
                .is_store()
        );
        assert!(decide("The access token is refreshed hourly by the gateway.").is_store());
        assert!(decide("Set password: <your-password> in the config before starting.").is_store());
        assert!(decide("scikit-learn (import as sk-learn-is-not-a-real-module-name) is used for clustering.").is_store());
        assert!(
            decide("Task-tracking uses the task-1234567890123456789012345 identifier format.")
                .is_store()
        );
        assert!(
            decide("Docs live at https://docs.example.com/guide?x=1 and are public.").is_store()
        );
    }

    #[test]
    fn rejects_oversized_content() {
        let big = "word ".repeat(5000);
        assert!(matches!(
            decide(&big),
            StoreDecision::Reject(RejectReason::TooLarge { .. })
        ));
    }

    #[test]
    fn detects_credentials() {
        let cases: &[(&str, &str)] = &[
            (
                "key is sk-ant-api03-AbCdEf0123456789AbCdEf0123456789",
                "anthropic api key",
            ),
            (
                "OPENAI: sk-proj-abcdEFGH1234ijklMNOP5678qrst",
                "openai api key",
            ),
            ("use sk-abcdEFGH1234ijklMNOP5678qrstUVWX", "api key"),
            (
                "token ghp_abcdefghijklmnopqrstuvwxyz0123456789",
                "github token",
            ),
            (
                "slack xoxb-123456789012-123456789012-abcdefghijklmnopqrstuvwx",
                "slack token",
            ),
            ("aws AKIAIOSFODNN7EXAMPLE is the id", "aws access key id"),
            (
                "google AIzaSyA1234567890abcdefghijklmnopqrstuvw",
                "google api key",
            ),
            (
                "-----BEGIN RSA PRIVATE KEY-----\nMIIEow...\n-----END RSA PRIVATE KEY-----",
                "private key",
            ),
            ("-----BEGIN OPENSSH PRIVATE KEY-----\nb3Bl", "private key"),
            (
                "send Authorization: Bearer abcdef0123456789abcdef0123456789",
                "authorization header value",
            ),
            (
                "jwt eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
                "json web token",
            ),
            (
                "db at postgres://admin:hunter2@db.internal:5432/app",
                "credentials in url",
            ),
            (
                "the admin password: hunter2abc for staging",
                "secret assignment",
            ),
            ("API_KEY=\"9f8e7d6c5b4a3f2e1d0c\"", "secret assignment"),
            ("client_secret = Zx81kkP0qLm27", "secret assignment"),
        ];
        for (text, expected) in cases {
            assert_eq!(find_secret(text), Some(*expected), "{text}");
            assert!(
                matches!(
                    decide(text),
                    StoreDecision::Reject(RejectReason::ContainsSecret(_))
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn secret_in_title_is_rejected_and_never_echoed() {
        let d = should_store(Candidate {
            title: "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            content: "The deploy token for the CI pipeline lives in the vault.",
        });
        let StoreDecision::Reject(reason) = d else {
            panic!("expected rejection")
        };
        assert!(!reason.to_string().contains("ghp_"));
    }
}
