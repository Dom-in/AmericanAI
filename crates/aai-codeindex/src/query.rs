//! Queries over an index: symbol search and a bounded regex grep.

use crate::gitignore::glob_match;
use crate::index::CodeIndex;
use crate::symbols::{Symbol, SymbolKind};
use regex::Regex;
use std::path::Path;

/// Longest line shown by grep and outlines.
pub const MAX_LINE_CHARS: usize = 300;

/// A symbol search. Every set field must match.
#[derive(Debug, Clone, Default)]
pub struct SymbolQuery {
    /// Name text, case-insensitive. Matches the whole name, its last
    /// segment (`deposit` finds `Bank.deposit`), a prefix or a substring;
    /// better matches sort first.
    pub name: Option<String>,
    pub kind: Option<SymbolKind>,
    /// Only files under this root-relative directory or equal to this file.
    pub path_prefix: Option<String>,
    /// Only exact (case-insensitive) name or last-segment matches.
    pub exact: bool,
}

/// One search hit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolHit<'a> {
    pub path: &'a str,
    pub symbol: &'a Symbol,
    /// 0 is best.
    pub rank: u8,
}

fn last_segment(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

fn rank(name: &str, wanted: &str, exact_only: bool) -> Option<u8> {
    if name == wanted {
        return Some(0);
    }
    let lower = name.to_lowercase();
    let last = last_segment(&lower);
    if lower == wanted.to_lowercase() || last == wanted.to_lowercase() {
        return Some(1);
    }
    if exact_only {
        return None;
    }
    let w = wanted.to_lowercase();
    if lower.starts_with(&w) || last.starts_with(&w) {
        Some(2)
    } else if lower.contains(&w) {
        Some(3)
    } else {
        None
    }
}

/// Whether `rel` is `prefix` itself or lies under it.
pub fn under(rel: &str, prefix: &str) -> bool {
    let prefix = prefix.trim_matches('/');
    prefix.is_empty()
        || prefix == "."
        || rel == prefix
        || rel.strip_prefix(prefix).is_some_and(|r| r.starts_with('/'))
}

/// All matching symbols, best first, then by path and line.
pub fn search_symbols<'a>(index: &'a CodeIndex, q: &SymbolQuery) -> Vec<SymbolHit<'a>> {
    let mut hits: Vec<SymbolHit<'a>> = index
        .symbols()
        .filter(|(path, _)| q.path_prefix.as_deref().is_none_or(|p| under(path, p)))
        .filter(|(_, s)| q.kind.is_none_or(|k| s.kind.matches_query(k)))
        .filter_map(|(path, symbol)| {
            let rank = match q.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                Some(wanted) => rank(&symbol.name, wanted, q.exact)?,
                None => 0,
            };
            Some(SymbolHit { path, symbol, rank })
        })
        .collect();
    hits.sort_by(|a, b| (a.rank, a.path, a.symbol.line).cmp(&(b.rank, b.path, b.symbol.line)));
    hits
}

/// One symbol as a single output line.
pub fn format_hit(path: &str, s: &Symbol) -> String {
    let container = s
        .container
        .as_deref()
        .map(|c| format!(" (in {c})"))
        .unwrap_or_default();
    format!(
        "{path}:{} {} {}{container} | {}",
        s.line,
        s.kind.as_str(),
        s.name,
        s.signature
    )
}

/// A bounded grep.
#[derive(Debug, Clone)]
pub struct GrepQuery {
    pub regex: Regex,
    pub path_prefix: Option<String>,
    /// Glob on the root-relative path or the file name (`*.lua`, `src/**/*.rs`).
    pub glob: Option<String>,
    /// Lines of context before and after each match.
    pub context: usize,
    /// Matching lines to skip (paging).
    pub offset: usize,
    pub max_matches: usize,
    pub max_bytes: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrepResult {
    pub text: String,
    /// Matches shown.
    pub shown: usize,
    /// Matches seen so far (including skipped ones).
    pub seen: usize,
    pub files_searched: usize,
    /// Files listed in the index but unreadable now (changed under us).
    pub unreadable: Vec<String>,
    /// Stopped by `max_matches` or `max_bytes`: more may exist.
    pub truncated: bool,
}

fn cut_line(line: &str) -> String {
    let t = line.trim_end();
    if t.chars().count() <= MAX_LINE_CHARS {
        t.to_string()
    } else {
        let mut s: String = t.chars().take(MAX_LINE_CHARS - 1).collect();
        s.push('\u{2026}');
        s
    }
}

/// Search the indexed files under `root` line by line.
pub fn grep(root: &Path, index: &CodeIndex, q: &GrepQuery) -> GrepResult {
    let mut out = GrepResult::default();
    for rel in index.files().keys() {
        if q.path_prefix.as_deref().is_some_and(|p| !under(rel, p)) {
            continue;
        }
        if let Some(g) = &q.glob {
            let base = rel.rsplit('/').next().unwrap_or(rel);
            if !glob_match(g, rel) && !glob_match(g, base) {
                continue;
            }
        }
        let bytes = match std::fs::read(root.join(rel)) {
            Ok(b) => b,
            Err(e) => {
                out.unreadable.push(format!("{rel}: {e}"));
                continue;
            }
        };
        out.files_searched += 1;
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        // Last line already printed for this file, to merge overlapping context.
        let mut printed_until: Option<usize> = None;
        for (i, line) in lines.iter().enumerate() {
            if !q.regex.is_match(line) {
                continue;
            }
            out.seen += 1;
            if out.seen <= q.offset {
                continue;
            }
            if out.shown >= q.max_matches || out.text.len() >= q.max_bytes {
                out.truncated = true;
                return out;
            }
            out.shown += 1;
            let from = i.saturating_sub(q.context);
            let to = (i + q.context).min(lines.len().saturating_sub(1));
            let start = match printed_until {
                Some(p) if p + 1 >= from => p + 1,
                Some(_) => {
                    out.text.push_str("--\n");
                    from
                }
                None => {
                    if !out.text.is_empty() {
                        out.text.push_str("--\n");
                    }
                    from
                }
            };
            for (n, l) in lines.iter().enumerate().take(to + 1).skip(start) {
                let sep = if n == i || q.regex.is_match(l) {
                    ':'
                } else {
                    '-'
                };
                out.text
                    .push_str(&format!("{rel}{sep}{}{sep} {}\n", n + 1, cut_line(l)));
            }
            printed_until = Some(printed_until.map_or(to, |p| p.max(to)));
        }
    }
    out
}
