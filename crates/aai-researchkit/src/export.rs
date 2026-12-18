//! `research.export`: the draft rendered as a Markdown report with numbered
//! citations and a sources list.
//!
//! Claim markers become source numbers: `[C3, C5]` turns into `[1, 2]`, where
//! the numbers are the sources behind the claims' quotes, numbered in order
//! of first citation. A source that duplicates an earlier one is cited as
//! that earlier one. The draft's own sources section, if any, is replaced.

use crate::draft::{Marker, heading, is_sources_heading, markers};
use crate::error::ResearchError;
use crate::model::{Kind, Notebook, QuestionStatus, Source, SourceStatus, SourceType};

/// The rendered report.
#[derive(Debug, Clone, PartialEq)]
pub struct Export {
    pub markdown: String,
    /// Source numbers in citation order (`cited[0]` is `[1]`).
    pub cited: Vec<i64>,
    /// Cited claims that rest on no source, rendered as `[unsourced]`.
    pub unsourced_claims: Vec<i64>,
}

/// Text safe to place inline in Markdown: one line, with the characters that
/// start links, emphasis, code, HTML or tables escaped.
pub fn md_inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
    {
        if matches!(
            c,
            '\\' | '[' | ']' | '(' | ')' | '*' | '_' | '`' | '<' | '>' | '|' | '#' | '!'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A URL safe inside `<...>`.
fn autolink(url: &str) -> String {
    let safe = url
        .replace('<', "%3C")
        .replace('>', "%3E")
        .replace(' ', "%20")
        .replace(['\n', '\r', '\t'], "");
    format!("<{safe}>")
}

fn type_label(t: SourceType) -> &'static str {
    match t {
        SourceType::Primary => "Primary source",
        SourceType::OfficialDocs => "Official documentation",
        SourceType::Secondary => "Secondary source",
        SourceType::Forum => "Forum post",
    }
}

/// One numbered sources-list entry.
fn source_line(n: usize, s: &Source) -> String {
    let mut line = format!("{n}. {}", md_inline(&s.title));
    if let Some(p) = &s.publisher {
        line.push_str(&format!(". {}", md_inline(p)));
    }
    line.push_str(&format!(
        ". {}. {}",
        autolink(&s.normalized_url),
        type_label(s.source_type)
    ));
    if let Some(p) = &s.published_at {
        line.push_str(&format!("; published {}", md_inline(p)));
    }
    line.push_str(&format!("; accessed {}", s.accessed_at.format("%Y-%m-%d")));
    if s.status == SourceStatus::Dead {
        line.push_str("; link reported dead");
    }
    line.push('.');
    line
}

/// The draft without its own sources section(s).
fn strip_sources(draft: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut fence = false;
    let mut skip: Option<usize> = None;
    for line in draft.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = !fence;
        }
        if !fence && let Some((level, title)) = heading(t) {
            if skip.is_some_and(|l| level <= l) {
                skip = None;
            }
            if skip.is_none() && is_sources_heading(title) {
                skip = Some(level);
            }
        }
        if skip.is_none() {
            out.push(line);
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out
}

/// Render the report. Fails if a marker names a claim the notebook lacks.
pub fn export(nb: &Notebook, draft: &str, title: Option<&str>) -> Result<Export, ResearchError> {
    let mut cited: Vec<i64> = Vec::new();
    let mut unknown: Vec<i64> = Vec::new();
    let mut unsourced: Vec<i64> = Vec::new();
    let mut body = String::new();
    let lines = strip_sources(draft);
    let has_title = lines
        .iter()
        .find(|l| !l.trim().is_empty())
        .and_then(|l| heading(l.trim()))
        .is_some_and(|(level, _)| level == 1);
    if let (Some(t), false) = (title, has_title) {
        body.push_str(&format!("# {}\n\n", md_inline(t)));
    }
    let mut fence = false;
    for line in lines {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = !fence;
        }
        if fence || t.starts_with("```") || t.starts_with("~~~") {
            body.push_str(line);
            body.push('\n');
            continue;
        }
        // Number in reading order, then replace from the end so earlier
        // ranges stay valid.
        let mut replacements = Vec::new();
        for (range, m) in markers(line) {
            let Marker::Claims(claims) = m else { continue };
            let mut numbers: Vec<usize> = Vec::new();
            let mut any_source = false;
            for c in claims {
                let Some(claim) = nb.claim(c) else {
                    if !unknown.contains(&c) {
                        unknown.push(c);
                    }
                    continue;
                };
                let sources = nb.claim_sources(claim);
                if sources.is_empty() && !unsourced.contains(&c) {
                    unsourced.push(c);
                }
                for s in sources {
                    any_source = true;
                    let seq = nb.canonical(s.seq);
                    let idx = match cited.iter().position(|x| *x == seq) {
                        Some(i) => i,
                        None => {
                            cited.push(seq);
                            cited.len() - 1
                        }
                    };
                    numbers.push(idx + 1);
                }
            }
            numbers.sort_unstable();
            numbers.dedup();
            let text = if any_source {
                let list: Vec<String> = numbers.iter().map(usize::to_string).collect();
                format!("[{}]", list.join(", "))
            } else {
                "[unsourced]".to_string()
            };
            replacements.push((range, text));
        }
        let mut rendered = line.to_string();
        for (range, text) in replacements.into_iter().rev() {
            rendered.replace_range(range, &text);
        }
        body.push_str(&rendered);
        body.push('\n');
    }
    if !unknown.is_empty() {
        let labels: Vec<String> = unknown.iter().map(|c| Kind::Claim.label(*c)).collect();
        return Err(ResearchError::invalid(format!(
            "the draft cites claims that are not in the notebook: {}",
            labels.join(", ")
        )));
    }
    render_tail(nb, &mut body, &cited)?;
    Ok(Export {
        markdown: body,
        cited,
        unsourced_claims: unsourced,
    })
}

fn render_tail(nb: &Notebook, body: &mut String, cited: &[i64]) -> Result<(), ResearchError> {
    body.push_str("\n## Sources\n\n");
    if cited.is_empty() {
        body.push_str("No sources cited.\n");
    }
    for (i, seq) in cited.iter().enumerate() {
        let s = nb
            .source(*seq)
            .ok_or_else(|| ResearchError::not_found("source", Kind::Source.label(*seq)))?;
        body.push_str(&source_line(i + 1, s));
        body.push('\n');
    }
    let unresolved: Vec<_> = nb
        .questions
        .iter()
        .filter(|q| q.status != QuestionStatus::Answered)
        .collect();
    if !unresolved.is_empty() {
        body.push_str("\n## Open questions\n\n");
        for q in unresolved {
            let mut line = format!("- {} ({})", md_inline(&q.text), q.status.as_str());
            if let Some(r) = &q.resolution {
                line.push_str(&format!(": {}", md_inline(r)));
            }
            body.push_str(&line);
            body.push('\n');
        }
    }
    Ok(())
}
