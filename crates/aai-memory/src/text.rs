//! Text utilities shared by dedupe, ranking, consolidation and the FTS layer.
//! Everything here is deterministic and model-free.

use std::collections::BTreeSet;

/// Words too common to say anything about what a text is about. Ignored when
/// comparing texts for similarity so that boilerplate does not make unrelated
/// memories look alike.
const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "been", "but", "by", "can", "do", "does", "for",
    "from", "had", "has", "have", "if", "in", "into", "is", "it", "its", "of", "on", "or", "our",
    "so", "than", "that", "the", "their", "then", "there", "these", "this", "to", "was", "we",
    "were", "which", "will", "with", "would",
];

/// Lowercased alphanumeric tokens in order of appearance.
pub fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The set of meaningful tokens of a text (stopwords removed). Falls back to
/// all tokens when the text consists only of stopwords.
pub fn token_set(text: &str) -> BTreeSet<String> {
    let all = tokens(text);
    let meaningful: BTreeSet<String> = all
        .iter()
        .filter(|t| !STOPWORDS.contains(&t.as_str()))
        .cloned()
        .collect();
    if meaningful.is_empty() {
        all.into_iter().collect()
    } else {
        meaningful
    }
}

/// Jaccard similarity |A ∩ B| / |A ∪ B|. Two empty sets are not similar.
pub fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count();
    let union = a.len() + b.len() - inter;
    inter as f32 / union as f32
}

/// Fraction of `part`'s tokens that also occur in `whole` (1.0 = fully contained).
pub fn containment(part: &BTreeSet<String>, whole: &BTreeSet<String>) -> f32 {
    if part.is_empty() {
        return 0.0;
    }
    part.intersection(whole).count() as f32 / part.len() as f32
}

/// Canonical form used for exact-duplicate detection: tokens joined by single
/// spaces, so case, punctuation and whitespace differences do not matter.
pub fn normalise(text: &str) -> String {
    tokens(text).join(" ")
}

/// 64-bit FNV-1a. Used (never `std`'s `DefaultHasher`, whose output may change
/// between Rust releases) because hashes are persisted.
pub fn fnv1a64(bytes: &[u8], seed: u64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ seed;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Stable 128-bit hex digest of the normalised text. This is a dedupe key, not
/// a cryptographic commitment.
pub fn content_hash(text: &str) -> String {
    let n = normalise(text);
    let a = fnv1a64(n.as_bytes(), 0);
    let b = fnv1a64(n.as_bytes(), 0x9e37_79b9_7f4a_7c15);
    format!("{a:016x}{b:016x}")
}

/// Token estimate used for context budgeting: one token per four characters,
/// rounded up. Deliberately provider-independent and conservative for English.
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

/// Build an FTS5 MATCH expression from arbitrary user text.
///
/// The text is reduced to plain alphanumeric tokens, each emitted as a quoted
/// string and joined with `OR`. No FTS5 syntax from the input survives: quotes,
/// `*`, `-`, `:`, parentheses, `AND`/`OR`/`NOT`/`NEAR` all become ordinary
/// (quoted) words or disappear. Returns `None` when no searchable token remains.
pub fn fts_match_expression(text: &str) -> Option<String> {
    let terms: Vec<String> = search_terms(text)
        .iter()
        .map(|t| format!("\"{t}\""))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

/// Like [`fts_match_expression`], for an index without a stemmer: each word
/// also matches words that begin like it, so an ending does not hide a match
/// in any language ("urlopy" finds "urlopu"). Exact words count twice.
pub fn fts_prefix_expression(text: &str) -> Option<String> {
    let mut terms = Vec::new();
    for t in search_terms(text) {
        let stem = word_stem(&t);
        if stem.chars().count() >= 4 {
            terms.push(format!("\"{stem}\"*"));
        }
        terms.push(format!("\"{t}\""));
    }
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

/// The beginning of a word that its other forms are likely to share.
pub fn word_stem(word: &str) -> &str {
    let chars = word.chars().count();
    let keep = match chars {
        0..=4 => chars,
        5..=6 => chars - 1,
        _ => chars - 2,
    };
    word.char_indices()
        .nth(keep)
        .map_or(word, |(at, _)| &word[..at])
}

/// The distinct words of a search, without the ones too common to help
/// unless there are no others.
pub fn search_terms(text: &str) -> Vec<String> {
    const MAX_TERMS: usize = 32;
    let all = tokens(text);
    let distinct = |skip_common: bool| {
        let mut seen = BTreeSet::new();
        all.iter()
            .filter(|t| !(skip_common && STOPWORDS.contains(&t.as_str())))
            .filter(|t| seen.insert(t.as_str()))
            .take(MAX_TERMS)
            .cloned()
            .collect::<Vec<_>>()
    };
    let terms = distinct(true);
    if terms.is_empty() {
        distinct(false)
    } else {
        terms
    }
}

/// Split into sentence-like units on `.`, `!`, `?` and line breaks. A period
/// only ends a sentence when followed by whitespace, so `v1.2` and `lib.rs`
/// stay intact.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' {
            push_sentence(&mut out, &mut cur);
            continue;
        }
        cur.push(c);
        if matches!(c, '.' | '!' | '?') && chars.peek().is_none_or(|n| n.is_whitespace()) {
            push_sentence(&mut out, &mut cur);
        }
    }
    push_sentence(&mut out, &mut cur);
    out
}

fn push_sentence(out: &mut Vec<String>, cur: &mut String) {
    let s = cur.trim();
    if !s.is_empty() {
        out.push(s.to_string());
    }
    cur.clear();
}

/// Derive a short title from content: its first non-empty line, cut at a word
/// boundary to at most `max_chars` characters.
pub fn derive_title(content: &str, max_chars: usize) -> String {
    let line = content
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    truncate_chars(line, max_chars)
}

/// Cut to at most `max_chars` characters, preferring a word boundary and
/// marking the cut with an ellipsis.
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let cut: String = text.chars().take(keep).collect();
    let trimmed = match cut.rfind(char::is_whitespace) {
        Some(i) if i > keep / 2 => cut[..i].trim_end(),
        _ => cut.as_str(),
    };
    format!("{trimmed}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_ignores_case_punctuation_and_whitespace() {
        assert_eq!(
            content_hash("Use  WAL mode, always!"),
            content_hash("use wal mode always")
        );
        assert_ne!(
            content_hash("use wal mode"),
            content_hash("use rollback mode")
        );
    }

    #[test]
    fn jaccard_and_containment_behave() {
        let a = token_set("the database uses wal journal mode");
        let b = token_set("database uses WAL journal mode");
        assert!((jaccard(&a, &b) - 1.0).abs() < f32::EPSILON);
        let c = token_set("frontend colours are blue");
        assert_eq!(jaccard(&a, &c), 0.0);
        let part = token_set("wal journal");
        assert!((containment(&part, &a) - 1.0).abs() < f32::EPSILON);
        assert_eq!(jaccard(&BTreeSet::new(), &BTreeSet::new()), 0.0);
    }

    #[test]
    fn fts_expression_neutralises_operators() {
        let e = fts_match_expression("\"quoted\" foo* -bar OR baz NEAR(x) col:val").unwrap();
        assert_eq!(
            e,
            "\"quoted\" OR \"foo\" OR \"bar\" OR \"baz\" OR \"near\" OR \"x\" OR \"col\" OR \"val\""
        );
        assert_eq!(fts_match_expression("\"\" * - ()"), None);
        assert_eq!(
            fts_match_expression("the of"),
            Some("\"the\" OR \"of\"".into())
        );
    }

    #[test]
    fn prefix_expression_finds_other_endings_and_no_operators() {
        assert_eq!(
            fts_prefix_expression("Urlopy* vat").as_deref(),
            Some("\"urlop\"* OR \"urlopy\" OR \"vat\"")
        );
        assert_eq!(word_stem("zażółć"), "zażół");
        assert_eq!(fts_prefix_expression("** ()"), None);
    }

    #[test]
    fn token_estimate_rounds_up() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abc"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
    }

    #[test]
    fn sentences_keep_dotted_identifiers() {
        assert_eq!(
            sentences("Edit lib.rs first. Then v1.2 ships!\nDone"),
            vec!["Edit lib.rs first.", "Then v1.2 ships!", "Done"]
        );
    }

    #[test]
    fn titles_are_truncated_on_word_boundaries() {
        assert_eq!(derive_title("\n  Short line\nmore", 80), "Short line");
        let t = derive_title("alpha beta gamma delta epsilon", 16);
        assert!(t.chars().count() <= 16 && t.ends_with('…'), "{t}");
    }
}
