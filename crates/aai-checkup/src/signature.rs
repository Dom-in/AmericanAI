//! Grouping failures that are "the same problem": a normalised signature
//! of a failure message with ids, numbers, quoted values and paths replaced,
//! so `request abc123 timed out after 30s` and `request def456 timed out
//! after 31s` fall into one group. Only the signature is shown, cut short;
//! no raw output is kept.

/// Longest signature shown, in characters.
pub const MAX_SIGNATURE_CHARS: usize = 120;

/// The normalised form of a failure message.
pub fn failure_signature(message: &str) -> String {
    let mut out = String::with_capacity(message.len().min(256));
    for word in message.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&normalise_word(word));
        if out.chars().count() > MAX_SIGNATURE_CHARS * 2 {
            break;
        }
    }
    let cut: String = out.chars().take(MAX_SIGNATURE_CHARS).collect();
    if cut.len() < out.len() {
        format!("{}…", cut.trim_end())
    } else {
        cut
    }
}

fn normalise_word(word: &str) -> String {
    let core = word.trim_matches(|c: char| matches!(c, ',' | ';' | ':' | '.' | '(' | ')'));
    let lead = &word[..word.find(core).unwrap_or(0)];
    let tail = &word[lead.len() + core.len()..];
    let replaced = if core.is_empty() {
        String::new()
    } else if is_quoted(core) {
        "\"…\"".to_string()
    } else if core.contains('/') || core.contains('\\') {
        "<path>".to_string()
    } else if looks_like_id(core) {
        "<id>".to_string()
    } else {
        collapse_digits(&core.to_lowercase())
    };
    format!("{lead}{replaced}{tail}")
}

fn is_quoted(s: &str) -> bool {
    s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"'))
            || (s.starts_with('\'') && s.ends_with('\''))
            || (s.starts_with('`') && s.ends_with('`')))
}

/// UUIDs, long hex strings and tokens mixing letters and many digits.
fn looks_like_id(s: &str) -> bool {
    let hexish = s.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    let digits = s.chars().filter(|c| c.is_ascii_digit()).count();
    let letters = s.chars().filter(|c| c.is_ascii_alphabetic()).count();
    (hexish && s.len() >= 8 && digits > 0) || (digits >= 3 && letters >= 3 && s.len() >= 10)
}

/// Every run of digits becomes `#`.
fn collapse_digits(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_digits = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                out.push('#');
            }
            in_digits = true;
        } else {
            out.push(c);
            in_digits = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_ids_and_paths_do_not_split_groups() {
        let a =
            failure_signature("Request 0193a2b4-7c1d-7e2f timed out after 30s on C:\\work\\a.rs");
        let b =
            failure_signature("request 0193ffff-0000-7aaa timed out after 31s on C:\\work\\b.rs");
        assert_eq!(a, b);
        assert_eq!(a, "request <id> timed out after #s on <path>");
    }

    #[test]
    fn quoted_values_are_hidden() {
        assert_eq!(
            failure_signature("tool 'fs.write' refused: \"secret.txt\" outside workspace"),
            "tool \"…\" refused: \"…\" outside workspace"
        );
    }

    #[test]
    fn different_problems_stay_different() {
        assert_ne!(
            failure_signature("rate limited by provider"),
            failure_signature("authentication failed")
        );
    }

    #[test]
    fn long_messages_are_cut() {
        let long = "word ".repeat(200);
        let sig = failure_signature(&long);
        assert!(sig.chars().count() <= MAX_SIGNATURE_CHARS + 1);
        assert!(sig.ends_with('…'));
    }

    #[test]
    fn empty_message_has_empty_signature() {
        assert_eq!(failure_signature("   "), "");
    }
}
