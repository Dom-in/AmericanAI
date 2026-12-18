//! Splitting a Markdown report draft into sentences and reading their
//! citation markers.
//!
//! A citation marker names stored claims: `[C3]`, `[C3, C5]` or `[C3; c5]`.
//! Brackets holding only source labels or numbers (`[S2]`, `[4]`) are
//! recognised as *misplaced* markers so the lint can say what to write instead.
//! Code blocks, headings, table headers, rules and the report's own sources
//! section are not prose and are skipped.

use std::ops::Range;

/// What a bracket group in the text is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Marker {
    /// Claim numbers.
    Claims(Vec<i64>),
    /// Cites sources or plain numbers instead of claims.
    Misplaced(String),
}

/// Bracket groups in `text` that are markers, with their byte ranges.
pub fn markers(text: &str) -> Vec<(Range<usize>, Marker)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(open) = text[from..].find('[').map(|i| i + from) {
        let Some(close) = text[open + 1..].find(']').map(|i| i + open + 1) else {
            break;
        };
        let inner = &text[open + 1..close];
        if inner.contains('[') {
            from = open + 1;
            continue;
        }
        // A Markdown link `[text](url)` is never a marker.
        let is_link = text[close + 1..].starts_with('(');
        if !is_link && let Some(m) = classify(inner) {
            out.push((open..close + 1, m));
        }
        from = close + 1;
    }
    out
}

fn classify(inner: &str) -> Option<Marker> {
    let items: Vec<&str> = inner.split([',', ';']).map(str::trim).collect();
    if items.is_empty() || items.iter().any(|i| i.is_empty()) {
        return None;
    }
    let number = |s: &str, prefix: Option<char>| -> Option<i64> {
        let digits = match prefix {
            Some(p) => s
                .strip_prefix(p)
                .or_else(|| s.strip_prefix(p.to_ascii_lowercase()))?,
            None => s,
        };
        (!digits.is_empty() && digits.len() <= 9 && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse().ok())
            .flatten()
    };
    let claims: Option<Vec<i64>> = items.iter().map(|i| number(i, Some('C'))).collect();
    if let Some(c) = claims {
        return Some(Marker::Claims(c));
    }
    let misplaced = items
        .iter()
        .all(|i| number(i, Some('S')).is_some() || number(i, None).is_some());
    misplaced.then(|| Marker::Misplaced(format!("[{inner}]")))
}

/// One sentence of prose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sentence {
    /// 1-based line the sentence starts on.
    pub line: usize,
    /// The sentence as written, markers included.
    pub text: String,
}

impl Sentence {
    /// Claim numbers cited, in order of appearance, without repeats.
    pub fn claims(&self) -> Vec<i64> {
        let mut out: Vec<i64> = Vec::new();
        for (_, m) in markers(&self.text) {
            if let Marker::Claims(c) = m {
                for n in c {
                    if !out.contains(&n) {
                        out.push(n);
                    }
                }
            }
        }
        out
    }

    /// The text with markers removed and whitespace tidied.
    pub fn plain(&self) -> String {
        let mut s = self.text.clone();
        for (range, _) in markers(&self.text).into_iter().rev() {
            s.replace_range(range, "");
        }
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// Headings that start the report's own list of sources.
pub fn is_sources_heading(title: &str) -> bool {
    let t = title
        .trim()
        .trim_end_matches(':')
        .trim()
        .to_ascii_lowercase();
    matches!(
        t.as_str(),
        "sources" | "references" | "bibliography" | "works cited" | "citations"
    )
}

/// Heading level and text of a Markdown ATX heading line.
pub fn heading(line: &str) -> Option<(usize, &str)> {
    let t = line.trim_start();
    let level = t.bytes().take_while(|b| *b == b'#').count();
    let rest = &t[level..];
    ((1..=6).contains(&level) && (rest.is_empty() || rest.starts_with(' ')))
        .then(|| (level, rest.trim()))
}

fn is_rule(t: &str) -> bool {
    let c: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    c.len() >= 3
        && (c.chars().all(|x| x == '-')
            || c.chars().all(|x| x == '*')
            || c.chars().all(|x| x == '_'))
}

fn is_table_separator(t: &str) -> bool {
    t.starts_with('|') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

/// Text after a list bullet or number, if the line is a list item.
fn list_item(t: &str) -> Option<&str> {
    for b in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(b) {
            return Some(rest);
        }
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && digits <= 3 {
        let rest = &t[digits..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some(r);
        }
    }
    None
}

/// A run of prose with the line each appended piece started on.
#[derive(Default)]
struct Para {
    text: String,
    starts: Vec<(usize, usize)>,
}

impl Para {
    fn push(&mut self, line: usize, piece: &str) {
        if !self.text.is_empty() {
            self.text.push(' ');
        }
        self.starts.push((self.text.len(), line));
        self.text.push_str(piece.trim());
    }

    fn line_at(&self, offset: usize) -> usize {
        self.starts
            .iter()
            .take_while(|(o, _)| *o <= offset)
            .last()
            .map_or(1, |(_, l)| *l)
    }

    fn flush(&mut self, out: &mut Vec<Sentence>) {
        for range in split_sentences(&self.text) {
            let raw = &self.text[range.clone()];
            let text = raw.trim();
            if !text.is_empty() {
                let lead = raw.len() - raw.trim_start().len();
                out.push(Sentence {
                    line: self.line_at(range.start + lead),
                    text: text.to_string(),
                });
            }
        }
        *self = Para::default();
    }
}

/// Every prose sentence in a Markdown draft.
pub fn sentences(draft: &str) -> Vec<Sentence> {
    let lines: Vec<&str> = draft.lines().collect();
    let mut out = Vec::new();
    let mut para = Para::default();
    let mut fence: Option<&str> = None;
    let mut skip_section: Option<usize> = None;
    for (i, raw) in lines.iter().enumerate() {
        let n = i + 1;
        let t = raw.trim();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            }
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            para.flush(&mut out);
            fence = Some(&t[..3]);
            continue;
        }
        if let Some((level, title)) = heading(t) {
            para.flush(&mut out);
            if skip_section.is_some_and(|l| level <= l) {
                skip_section = None;
            }
            if skip_section.is_none() && is_sources_heading(title) {
                skip_section = Some(level);
            }
            continue;
        }
        if skip_section.is_some() {
            continue;
        }
        if t.is_empty() || is_rule(t) || t.starts_with("<!--") {
            para.flush(&mut out);
            continue;
        }
        if t.starts_with('|') {
            para.flush(&mut out);
            let header = lines
                .get(i + 1)
                .is_some_and(|l| is_table_separator(l.trim()));
            if !header && !is_table_separator(t) {
                let cells: Vec<&str> = t
                    .trim_matches('|')
                    .split('|')
                    .map(str::trim)
                    .filter(|c| !c.is_empty())
                    .collect();
                para.push(n, &cells.join("; "));
                para.flush(&mut out);
            }
            continue;
        }
        let t = t.trim_start_matches('>').trim();
        if let Some(item) = list_item(t) {
            para.flush(&mut out);
            para.push(n, item);
            continue;
        }
        para.push(n, t);
    }
    para.flush(&mut out);
    out
}

/// Words that end in a full stop without ending a sentence.
const ABBREVIATIONS: &[&str] = &[
    "e.g", "i.e", "etc", "vs", "cf", "al", "approx", "no", "fig", "mr", "mrs", "ms", "dr", "prof",
    "inc", "ltd", "co", "corp", "jr", "sr", "st", "u.s", "u.k", "ca", "vol", "pp", "p", "ed",
];

/// Byte ranges of the sentences in one paragraph. A marker group after the
/// full stop (`... in 2024. [C1]`) belongs to the sentence before it.
fn split_sentences(text: &str) -> Vec<Range<usize>> {
    let marks = markers(text);
    let mut out = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if !matches!(c, b'.' | b'!' | b'?') || marks.iter().any(|(r, _)| r.contains(&i)) {
            i += 1;
            continue;
        }
        let mut end = i + 1;
        while end < bytes.len() && matches!(bytes[end], b'"' | b'\'' | b')' | b'*' | b'_') {
            end += 1;
        }
        let at_end = end >= bytes.len();
        if !at_end && !bytes[end].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c == b'.' {
            let word = text[start..i]
                .rsplit(|ch: char| ch.is_whitespace() || ch == '(')
                .next()
                .unwrap_or("");
            let w = word.to_ascii_lowercase();
            if ABBREVIATIONS.contains(&w.as_str())
                || (w.len() == 1 && w.chars().all(char::is_alphabetic))
            {
                i += 1;
                continue;
            }
        }
        // Absorb trailing marker groups.
        let mut stop = end;
        loop {
            let ws = text[stop..].len() - text[stop..].trim_start().len();
            match marks.iter().find(|(r, _)| r.start == stop + ws) {
                Some((r, _)) => stop = r.end,
                None => break,
            }
        }
        let next = text[stop..].trim_start().chars().next();
        if next.is_some_and(char::is_lowercase) {
            i += 1;
            continue;
        }
        out.push(start..stop);
        start = stop;
        i = stop;
    }
    if start < text.len() && !text[start..].trim().is_empty() {
        out.push(start..text.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_are_parsed() {
        let m = markers("A [C1] b [c2; C3] c [S4] d [5] e [see](http://x) f [note] g [C1, x]");
        let kinds: Vec<&Marker> = m.iter().map(|(_, k)| k).collect();
        assert_eq!(
            kinds,
            vec![
                &Marker::Claims(vec![1]),
                &Marker::Claims(vec![2, 3]),
                &Marker::Misplaced("[S4]".into()),
                &Marker::Misplaced("[5]".into()),
            ]
        );
    }

    #[test]
    fn sentences_keep_trailing_markers_and_skip_non_prose() {
        let draft = "# Report\n\nRust 1.80 shipped in July 2024. [C1] It added e.g. LazyCell \
                     [C2].\nWrapped line continues here.\n\n```\ncode. Not prose.\n```\n\n\
                     | Name | Value |\n|---|---|\n| MSRV | 1.80 [C3] |\n\n- Item one [C4].\n\n\
                     ## Sources\n\n1. Some source. More.\n\n## Next\n\nAfter sources.";
        let s = sentences(draft);
        let texts: Vec<&str> = s.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "Rust 1.80 shipped in July 2024. [C1]",
                "It added e.g. LazyCell [C2].",
                "Wrapped line continues here.",
                "MSRV; 1.80 [C3]",
                "Item one [C4].",
                "After sources.",
            ]
        );
        assert_eq!(s[0].line, 3);
        assert_eq!(s[2].line, 4);
        assert_eq!(s[3].line, 12);
        assert_eq!(s[0].claims(), vec![1]);
        assert_eq!(s[1].plain(), "It added e.g. LazyCell .");
    }

    #[test]
    fn decimals_and_initials_do_not_split() {
        let s = sentences("Version 2.5 of J. Smith's tool is out. Next one?");
        assert_eq!(s.len(), 2, "{s:?}");
    }
}
