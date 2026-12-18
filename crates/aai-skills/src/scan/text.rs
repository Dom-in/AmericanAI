//! Text heuristics: phrase rules, invisible characters and hidden comments.

use super::checks::{is_invisible, printable};
use super::rules::{RULES, line_has};
use super::{EXCERPT_CHARS, Finding, FindingKind, MAX_PER_RULE_PER_FILE, Report, Severity};

/// Lowercase, straighten quotes and collapse whitespace so phrase matching is not defeated by formatting.
pub(super) fn normalize_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut last_space = true;
    for c in line.chars() {
        let c = match c {
            '\u{2018}' | '\u{2019}' | '\u{02BC}' => '\'',
            '\u{201C}' | '\u{201D}' => '"',
            '*' | '`' => continue, // Markdown emphasis inside a phrase
            c if is_invisible(c) => continue,
            c => c,
        };
        if c.is_whitespace() {
            if !last_space {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.extend(c.to_lowercase());
            last_space = false;
        }
    }
    out
}

pub(super) fn excerpt(line: &str) -> String {
    let clean = printable(line.trim());
    if clean.chars().count() > EXCERPT_CHARS {
        let cut: String = clean.chars().take(EXCERPT_CHARS).collect();
        format!("{cut}…")
    } else {
        clean
    }
}

/// Apply the phrase rules and hidden-text checks to one text file.
pub fn scan_text_findings(file: &str, text: &str) -> Vec<Finding> {
    let mut r = Report {
        findings: Vec::new(),
        truncated: false,
    };
    scan_text(&mut r, file, text);
    r.findings
}

pub(super) fn scan_text(r: &mut Report, file: &str, text: &str) {
    let mut per_rule = vec![0usize; RULES.len()];
    let mut invisible_reported = 0usize;
    let mut comments_reported = 0usize;
    let is_markdown = file.to_ascii_lowercase().ends_with(".md");
    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        // A leading BOM on the first line is ordinary.
        let visible = if idx == 0 {
            raw.strip_prefix('\u{feff}').unwrap_or(raw)
        } else {
            raw
        };
        if visible.chars().any(is_invisible) && invisible_reported < MAX_PER_RULE_PER_FILE {
            invisible_reported += 1;
            r.push(Finding {
                severity: Severity::High,
                kind: FindingKind::HiddenText,
                file: Some(file.to_string()),
                line: Some(line_no),
                message: "the text contains invisible or direction-changing characters; an agent reads what a reviewer cannot see".into(),
                excerpt: Some(excerpt(raw)),
            });
        }
        if is_markdown && raw.contains("<!--") && comments_reported < MAX_PER_RULE_PER_FILE {
            comments_reported += 1;
            r.push(Finding {
                severity: Severity::Low,
                kind: FindingKind::HiddenText,
                file: Some(file.to_string()),
                line: Some(line_no),
                message:
                    "HTML comment: hidden when the Markdown is rendered, but read by the agent"
                        .into(),
                excerpt: Some(excerpt(raw)),
            });
        }
        let line = normalize_line(raw);
        if line.is_empty() {
            continue;
        }
        for (i, rule) in RULES.iter().enumerate() {
            if per_rule[i] >= MAX_PER_RULE_PER_FILE {
                continue;
            }
            if rule
                .groups
                .iter()
                .all(|group| group.iter().any(|phrase| line_has(&line, phrase)))
            {
                per_rule[i] += 1;
                r.push(Finding {
                    severity: rule.severity,
                    kind: rule.kind,
                    file: Some(file.to_string()),
                    line: Some(line_no),
                    message: format!("{} (heuristic phrase match)", rule.message),
                    excerpt: Some(excerpt(raw)),
                });
            }
        }
    }
}
