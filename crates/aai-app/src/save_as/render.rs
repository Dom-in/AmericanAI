//! A [`Transcript`] as Markdown or as one self-contained HTML page.
//!
//! Every text is redacted first ([`aai_security::redact`]). In Markdown,
//! message text stays Markdown, but `<` is written as `&lt;` and `[` `]`
//! are escaped, so a viewer renders no HTML, link or image from it; names and titles are escaped. In HTML all
//! content is escaped, a Content-Security-Policy allows nothing but the
//! page's own inline style, and there is no script or remote resource.

use super::{Cost, Entry, SaveFormat, SaveLabels, Transcript, TranscriptKind};
use aai_core::{CoreError, CoreResult};
use aai_security::redact;
use chrono::{DateTime, FixedOffset, Utc};
use serde::Serialize;
use std::fmt::Write as _;

/// A rendered file and the name the save dialog suggests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveFile {
    pub suggested_name: String,
    pub contents: String,
}

/// Longest suggested file name, before the extension.
const MAX_NAME: usize = 60;

/// `transcript` as a file in `format`, headed in the labels' language.
/// `offset_minutes` is the person's distance from UTC, for the times shown.
pub fn render(
    transcript: &Transcript,
    labels: &SaveLabels,
    format: SaveFormat,
    saved_at: DateTime<Utc>,
    offset_minutes: i32,
) -> CoreResult<SaveFile> {
    labels.check()?;
    let zone = (offset_minutes.abs() <= 14 * 60)
        .then(|| FixedOffset::east_opt(offset_minutes * 60))
        .flatten()
        .ok_or_else(|| CoreError::Invalid("not a time zone offset".into()))?;
    let t = redacted(transcript);
    let doc = Doc {
        t: &t,
        l: labels,
        zone,
        saved_at,
    };
    let contents = match format {
        SaveFormat::Markdown => doc.markdown(),
        SaveFormat::Html => doc.html(),
    };
    Ok(SaveFile {
        suggested_name: format!("{}.{}", file_stem(&t.title, t.kind), format.extension()),
        contents,
    })
}

/// Every text with its secret-looking values replaced.
fn redacted(t: &Transcript) -> Transcript {
    Transcript {
        title: redact(&t.title),
        company: redact(&t.company),
        participants: t.participants.iter().map(|p| redact(p)).collect(),
        entries: t
            .entries
            .iter()
            .map(|e| Entry {
                at: e.at,
                who: e.who.as_deref().map(redact),
                text: redact(&e.text),
            })
            .collect(),
        result: t.result.as_deref().map(redact),
        files: t.files.iter().map(|f| redact(f)).collect(),
        ..t.clone()
    }
}

/// A file name from the title: letters, digits, spaces, `-` and `_` only.
fn file_stem(title: &str, kind: TranscriptKind) -> String {
    let mut out = String::new();
    for c in title.chars() {
        let c = if c.is_alphanumeric() || c == '-' || c == '_' {
            c
        } else {
            ' '
        };
        if c == ' ' && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        if out.chars().count() == MAX_NAME {
            break;
        }
        out.push(c);
    }
    let out = out.trim_end().to_string();
    if out.is_empty() {
        match kind {
            TranscriptKind::Conversation => "conversation".into(),
            TranscriptKind::Task => "task".into(),
        }
    } else {
        out
    }
}

struct Doc<'a> {
    t: &'a Transcript,
    l: &'a SaveLabels,
    zone: FixedOffset,
    saved_at: DateTime<Utc>,
}

impl Doc<'_> {
    fn when(&self, at: DateTime<Utc>) -> String {
        at.with_timezone(&self.zone)
            .format("%Y-%m-%d %H:%M (UTC%:z)")
            .to_string()
    }

    fn heading(&self) -> String {
        let kind = match self.t.kind {
            TranscriptKind::Conversation => &self.l.conversation,
            TranscriptKind::Task => &self.l.task,
        };
        format!("{kind}: {}", self.t.title)
    }

    fn entries_label(&self) -> &str {
        match self.t.kind {
            TranscriptKind::Conversation => &self.l.messages,
            TranscriptKind::Task => &self.l.steps,
        }
    }

    fn cost(&self) -> String {
        match self.t.cost {
            Cost::Unknown => self.l.unknown.clone(),
            Cost::Known { usd } => usd_text(usd),
            Cost::AtLeast { usd } => format!("{} {}", self.l.at_least, usd_text(usd)),
        }
    }

    /// The result, or `None` when the file has no result section.
    fn result(&self) -> Option<&str> {
        match (self.t.kind, &self.t.result) {
            (_, Some(r)) => Some(r),
            (TranscriptKind::Task, None) => Some(&self.l.no_result),
            (TranscriptKind::Conversation, None) => None,
        }
    }

    fn markdown(&self) -> String {
        let (t, l) = (self.t, self.l);
        let mut s = String::new();
        let _ = writeln!(s, "# {}\n", md_inline(&self.heading()));
        let _ = writeln!(
            s,
            "- **{}:** {}",
            md_inline(&l.saved),
            self.when(self.saved_at)
        );
        let _ = writeln!(
            s,
            "- **{}:** {}",
            md_inline(&l.company),
            md_inline(&t.company)
        );
        let _ = writeln!(s, "\n## {}\n", md_inline(&l.participants));
        for p in &t.participants {
            let _ = writeln!(s, "- {}", md_inline(p));
        }
        let _ = writeln!(s, "\n## {}\n", md_inline(self.entries_label()));
        if t.older_left_out {
            let _ = writeln!(s, "_{}_\n", md_inline(&l.older_left_out));
        }
        for e in &t.entries {
            let who = e.who.as_deref().map(md_inline).unwrap_or_default();
            let sep = if who.is_empty() { "" } else { " · " };
            let _ = writeln!(s, "### {who}{sep}{}\n", self.when(e.at));
            let _ = writeln!(s, "{}\n", md_body(&e.text));
        }
        if let Some(r) = self.result() {
            let _ = writeln!(s, "## {}\n\n{}\n", md_inline(&l.result), md_body(r));
        }
        let _ = writeln!(s, "## {}\n", md_inline(&l.files));
        if t.files.is_empty() {
            let none = if t.files_known {
                &l.no_files
            } else {
                &l.unknown
            };
            let _ = writeln!(s, "{}", md_inline(none));
        } else {
            for f in &t.files {
                let _ = writeln!(s, "- {}", md_inline(f));
            }
            if !t.files_known {
                let _ = writeln!(s, "\n_{}_", md_inline(&l.files_incomplete));
            }
        }
        let _ = writeln!(
            s,
            "\n## {}\n\n{}\n",
            md_inline(&l.cost),
            md_inline(&self.cost())
        );
        let _ = writeln!(s, "---\n\n_{}_", md_inline(&l.redacted_note));
        s
    }

    fn html(&self) -> String {
        let (t, l) = (self.t, self.l);
        let mut s = String::new();
        let _ = write!(
            s,
            "<!DOCTYPE html>\n<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n\
             <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\n\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
             <title>{}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n<main>\n",
            esc(&l.language),
            esc(&self.heading())
        );
        let _ = writeln!(s, "<h1>{}</h1>", esc(&self.heading()));
        let _ = writeln!(
            s,
            "<dl><dt>{}</dt><dd>{}</dd><dt>{}</dt><dd>{}</dd></dl>",
            esc(&l.saved),
            esc(&self.when(self.saved_at)),
            esc(&l.company),
            esc(&t.company)
        );
        let _ = writeln!(s, "<h2>{}</h2>\n<ul>", esc(&l.participants));
        for p in &t.participants {
            let _ = writeln!(s, "<li>{}</li>", esc(p));
        }
        let _ = writeln!(s, "</ul>\n<h2>{}</h2>", esc(self.entries_label()));
        if t.older_left_out {
            let _ = writeln!(s, "<p class=\"note\">{}</p>", esc(&l.older_left_out));
        }
        for e in &t.entries {
            let who = e.who.as_deref().map(esc).unwrap_or_default();
            let _ = writeln!(
                s,
                "<article><h3>{who} <time>{}</time></h3><div class=\"text\">{}</div></article>",
                esc(&self.when(e.at)),
                esc(&e.text)
            );
        }
        if let Some(r) = self.result() {
            let _ = writeln!(
                s,
                "<h2>{}</h2>\n<div class=\"text\">{}</div>",
                esc(&l.result),
                esc(r)
            );
        }
        let _ = writeln!(s, "<h2>{}</h2>", esc(&l.files));
        if t.files.is_empty() {
            let none = if t.files_known {
                &l.no_files
            } else {
                &l.unknown
            };
            let _ = writeln!(s, "<p>{}</p>", esc(none));
        } else {
            let _ = writeln!(s, "<ul class=\"files\">");
            for f in &t.files {
                let _ = writeln!(s, "<li><code>{}</code></li>", esc(f));
            }
            let _ = writeln!(s, "</ul>");
            if !t.files_known {
                let _ = writeln!(s, "<p class=\"note\">{}</p>", esc(&l.files_incomplete));
            }
        }
        let _ = writeln!(
            s,
            "<h2>{}</h2>\n<p>{}</p>\n<footer class=\"note\">{}</footer>\n</main>\n</body>\n</html>",
            esc(&l.cost),
            esc(&self.cost()),
            esc(&l.redacted_note)
        );
        s
    }
}

/// Plain, readable, and the same in light and dark viewers.
const STYLE: &str = "body{font:15px/1.5 system-ui,sans-serif;margin:0;color:#1f2328;background:#fff}\
main{max-width:46rem;margin:0 auto;padding:2rem 1.25rem}\
h1{font-size:1.5rem}h2{font-size:1.15rem;margin-top:2rem}h3{font-size:.95rem;margin:0 0 .25rem}\
time{font-weight:400;color:#59636e}dl{display:grid;grid-template-columns:auto 1fr;gap:.25rem 1rem}\
dt{color:#59636e}dd{margin:0}article{border-top:1px solid #d1d9e0;padding:.75rem 0}\
.text{white-space:pre-wrap;overflow-wrap:anywhere}.note{color:#59636e;font-style:italic}\
code{font:13px ui-monospace,monospace}\
@media (prefers-color-scheme:dark){body{color:#e6edf3;background:#0d1117}time,dt,.note{color:#9198a1}article{border-color:#3d444d}}";

/// US dollars: cents, or four places below one cent.
fn usd_text(usd: f64) -> String {
    if usd > 0.0 && usd < 0.01 {
        format!("${usd:.4}")
    } else {
        format!("${usd:.2}")
    }
}

/// Text for HTML content and attribute values.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// One line of plain text inside Markdown: on one line, with Markdown and
/// HTML characters escaped.
pub(crate) fn md_inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' | '\r' => out.push(' '),
            '<' => out.push_str("&lt;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '#' | '|' | '>' | '!' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Message text, which is Markdown already: kept, except that nothing in it
/// can become live in a viewer. `<` is written as `&lt;` (no HTML, no
/// `<url>` autolink) and `[` `]` `\\` are escaped, so no link or image, inline or
/// by reference, is formed: `![x](http://...)` loads nothing and
/// `[a](javascript:...)` is plain text.
fn md_body(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.trim_end().chars() {
        match c {
            '<' => out.push_str("&lt;"),
            // A backslash too, or `\[` in the text would unescape ours.
            '[' | ']' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
