//! Making untrusted text (task titles, tool names, anything a model may
//! have written) safe to show in an OS toast.
//!
//! The result is one short line of plain text: no control or invisible
//! characters, no bidirectional overrides, no markup, no links, and nothing
//! that looks like a credential.

/// Longest sanitised title, in characters, including the ellipsis.
pub const MAX_TITLE_CHARS: usize = 80;
/// Input beyond this many characters is not even looked at.
const MAX_INPUT_CHARS: usize = 2000;
const REDACTED: &str = "[redacted]";
const LINK: &str = "[link]";

/// Well-known credential prefixes (OpenAI/Anthropic, Stripe, GitHub,
/// GitLab, Slack, AWS, Google, Hugging Face, JWTs).
const SECRET_PREFIXES: &[&str] = &[
    "sk-",
    "sk_",
    "pk_live_",
    "rk_live_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "xoxs-",
    "akia",
    "asia",
    "aiza",
    "hf_",
    "eyj",
];

/// Key names whose value is redacted in `key=value` / `key: value`.
const SECRET_KEYS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "auth",
    "authorization",
    "bearer",
    "credential",
    "private_key",
];

/// Sanitise and truncate an untrusted title. Returns an empty string when
/// nothing printable is left; callers then use a fixed fallback.
pub fn sanitize_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .take(MAX_INPUT_CHARS)
        .filter_map(|c| {
            if c.is_control() || c.is_whitespace() {
                Some(' ')
            } else if is_invisible(c) || matches!(c, '<' | '>' | '`') {
                None
            } else {
                Some(c)
            }
        })
        .collect();

    let mut out: Vec<String> = Vec::new();
    let mut redact_next = false;
    for word in cleaned.split_whitespace() {
        if redact_next {
            // "Authorization: Bearer <token>": the scheme is followed by the value.
            let scheme = word.eq_ignore_ascii_case("bearer") || word.eq_ignore_ascii_case("basic");
            redact_next = scheme;
            out.push(REDACTED.into());
            continue;
        }
        let lower = word.to_ascii_lowercase();
        let bare = lower.trim_end_matches([':', '=']);
        if (SECRET_KEYS.contains(&bare) && bare.len() < lower.len()) || bare == "bearer" {
            // "password: hunter2", "Bearer abc...": the next word is the value.
            redact_next = true;
            out.push(word.to_string());
            continue;
        }
        out.push(clean_word(word, &lower));
    }
    truncate(&out.join(" "), MAX_TITLE_CHARS)
}

fn clean_word(word: &str, lower: &str) -> String {
    if lower.contains("://") || lower.starts_with("www.") || lower.starts_with("mailto:") {
        return LINK.into();
    }
    if let Some((key, _)) = word.split_once(['=', ':']) {
        let k = key.to_ascii_lowercase();
        if SECRET_KEYS.iter().any(|s| k.ends_with(s)) {
            return format!("{key}={REDACTED}");
        }
    }
    let trimmed = lower.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    if looks_secret(trimmed) {
        return REDACTED.into();
    }
    word.to_string()
}

fn looks_secret(lower: &str) -> bool {
    if lower.len() >= 12 && SECRET_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }
    // Long opaque tokens: hex digests, base64 blobs, random keys.
    let opaque = lower.len() >= 24
        && lower
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/' | '='));
    opaque
        && lower.chars().any(|c| c.is_ascii_digit())
        && lower.chars().any(|c| c.is_ascii_alphabetic())
}

/// Zero-width characters, bidirectional controls and other format
/// characters that can hide or reorder text.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{3164}' | '\u{FEFF}'
        | '\u{FFA0}' | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E007F}')
}

/// Cut to at most `max` characters, ending in an ellipsis when cut.
pub fn truncate(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let kept: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}
