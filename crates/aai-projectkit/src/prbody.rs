//! Pull-request bodies with an honest "How I tested" section, filled from the
//! checks a run actually recorded (never from what the model says it ran).

use crate::source::clip;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Passed,
    Failed,
    Skipped,
}

impl CheckStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "passed" => Some(Self::Passed),
            "failed" => Some(Self::Failed),
            "skipped" => Some(Self::Skipped),
            _ => None,
        }
    }
}

/// One check a run executed through the approved command path, as recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedCheck {
    pub step_id: String,
    pub command: String,
    pub status: CheckStatus,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
    /// Why it was skipped, or a one-line failure summary.
    pub detail: Option<String>,
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Markdown lines for the "How I tested" section.
pub fn how_i_tested(checks: &[RecordedCheck]) -> String {
    if checks.is_empty() {
        return "No checks were recorded for this change.".to_string();
    }
    let mut out = String::new();
    for c in checks {
        let mark = match c.status {
            CheckStatus::Passed => "passed",
            CheckStatus::Failed => "FAILED",
            CheckStatus::Skipped => "skipped",
        };
        let mut line = format!(
            "- `{}`: {mark}",
            clip(&norm(&c.command), 300).replace('`', "'")
        );
        if let Some(code) = c.exit_code.filter(|_| c.status == CheckStatus::Failed) {
            line.push_str(&format!(" (exit code {code})"));
        }
        if let Some(ms) = c.duration_ms {
            line.push_str(&format!(", {:.0} s", ms as f64 / 1000.0));
        }
        if let Some(d) = &c.detail {
            line.push_str(&format!(" - {}", clip(d, 200)));
        }
        out.push_str(&line);
        out.push('\n');
    }
    out.trim_end().to_string()
}

fn is_test_heading(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with('#') && {
        let l = t.to_ascii_lowercase();
        l.contains("test") || l.contains("verif")
    }
}

/// Strip `<!-- ... -->` comments.
fn strip_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("<!--") {
        out.push_str(&rest[..i]);
        match rest[i..].find("-->") {
            Some(j) => rest = &rest[i + j + 3..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Tick a checklist item when every backticked command in it passed.
fn tick(line: &str, passed: &[String]) -> String {
    let Some(rest) = line.trim_start().strip_prefix("- [ ]") else {
        return line.to_string();
    };
    let cmds: Vec<String> = rest
        .split('`')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, s)| norm(s))
        .filter(|s| s.contains(' '))
        .collect();
    let all_passed = !cmds.is_empty()
        && cmds
            .iter()
            .all(|c| passed.iter().any(|p| p.starts_with(c.as_str())));
    if all_passed {
        line.replacen("- [ ]", "- [x]", 1)
    } else {
        line.to_string()
    }
}

/// A pull-request body: the repository's template (if any) with the summary
/// placed in its first section and its testing section filled from
/// `checks`; without a template, a summary and a "How I tested" section.
pub fn pr_body(template: Option<&str>, summary: &str, checks: &[RecordedCheck]) -> String {
    let tested = how_i_tested(checks);
    let passed: Vec<String> = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Passed)
        .map(|c| norm(&c.command))
        .collect();
    let Some(template) = template.filter(|t| !t.trim().is_empty()) else {
        return format!("{}\n\n## How I tested\n\n{tested}\n", summary.trim());
    };
    let template = strip_comments(template);
    let mut out = String::new();
    let mut filled_test = false;
    let mut placed_summary = false;
    let mut skipping = false;
    for line in template.lines() {
        let heading = line.trim_start().starts_with('#');
        if heading {
            // A new section: the template's own testing text (replaced) ends here.
            skipping = false;
        }
        if skipping {
            continue;
        }
        out.push_str(&tick(line, &passed));
        out.push('\n');
        if heading && is_test_heading(line) && !filled_test {
            out.push('\n');
            out.push_str(&tested);
            out.push('\n');
            filled_test = true;
            skipping = true;
        } else if heading && !placed_summary {
            out.push('\n');
            out.push_str(summary.trim());
            out.push('\n');
            placed_summary = true;
        }
    }
    if !placed_summary {
        out = format!("{}\n\n{out}", summary.trim());
    }
    if !filled_test {
        out.push_str(&format!("\n## How I tested\n\n{tested}\n"));
    }
    // Collapse the blank runs left by removed comments.
    let mut clean = String::new();
    let mut blanks = 0;
    for l in out.lines() {
        blanks = if l.trim().is_empty() { blanks + 1 } else { 0 };
        if blanks <= 1 {
            clean.push_str(l.trim_end());
            clean.push('\n');
        }
    }
    clean.trim().to_string() + "\n"
}
