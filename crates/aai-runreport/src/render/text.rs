//! Text helpers for the Markdown rendering: escaping, fences and labels.

use crate::model::{CheckKind, ClaimKind, CommandOutcome, FileChangeKind, ModelLabel};

/// Text on one line with Markdown punctuation escaped.
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' | '\r' | '\t' => out.push(' '),
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '~' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

pub fn longest_run(s: &str, ch: char) -> usize {
    let (mut best, mut cur) = (0, 0);
    for c in s.chars() {
        cur = if c == ch { cur + 1 } else { 0 };
        best = best.max(cur);
    }
    best
}

/// Inline code that no backtick in `s` can close.
pub fn code(s: &str) -> String {
    let one_line: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let ticks = "`".repeat(longest_run(&one_line, '`') + 1);
    let pad = if one_line.starts_with('`') || one_line.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{ticks}{pad}{one_line}{pad}{ticks}")
}

/// A fenced block that the content cannot close.
pub fn fenced(s: &str) -> String {
    let fence = "~".repeat(longest_run(s, '~').max(2) + 1);
    format!("{fence}text\n{}\n{fence}\n", s.trim_end())
}

pub fn model(m: &ModelLabel) -> String {
    let provider = m.provider.as_deref().unwrap_or("unknown provider");
    format!(
        "{} / {} (account {})",
        plain(provider),
        plain(&m.model_id),
        code(&m.account_id)
    )
}

pub fn duration(secs: i64) -> String {
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    match (h, m) {
        (0, 0) => format!("{s}s"),
        (0, _) => format!("{m}m {s}s"),
        _ => format!("{h}h {m}m {s}s"),
    }
}

pub fn snake<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(|s| s.replace('_', " ")))
        .unwrap_or_else(|| "unknown".into())
}

pub fn change(k: FileChangeKind) -> &'static str {
    match k {
        FileChangeKind::Created => "created",
        FileChangeKind::Changed => "changed",
        FileChangeKind::Written => "written (created or replaced; not recorded which)",
        FileChangeKind::Deleted => "deleted",
        FileChangeKind::MovedAway => "moved away",
        FileChangeKind::MovedHere => "moved here",
        FileChangeKind::Modified => "modified (how not recorded)",
    }
}

pub fn outcome(o: &CommandOutcome) -> String {
    match o {
        CommandOutcome::Exited { code } => format!("exit code {code}"),
        CommandOutcome::Killed => "killed (no exit code)".into(),
        CommandOutcome::Errored { code: c } => format!("did not finish: {}", code(c)),
        CommandOutcome::Refused { code: c } => format!("refused before running: {}", code(c)),
        CommandOutcome::NotRun => "not run (held or rejected)".into(),
        CommandOutcome::Unknown => "outcome not recorded".into(),
    }
}

pub fn check_kind(k: CheckKind) -> &'static str {
    match k {
        CheckKind::Test => "Tests",
        CheckKind::Lint => "Lint",
        CheckKind::Build => "Build",
        CheckKind::FormatCheck => "Format check",
    }
}

pub fn claim_kind(k: ClaimKind) -> &'static str {
    match k {
        ClaimKind::TestsPass => "tests pass",
        ClaimKind::BuildPasses => "build passes",
        ClaimKind::LintClean => "lint is clean",
        ClaimKind::Done => "the work is done",
        ClaimKind::FileModified => "file was modified",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_code_and_fences_cannot_be_closed_by_content() {
        assert_eq!(code("a`b"), "``a`b``");
        assert_eq!(code("`x`"), "`` `x` ``");
        let f = fenced("~~~\nhi");
        assert!(f.starts_with("~~~~text\n"));
        assert!(f.ends_with("\n~~~~\n"));
    }

    #[test]
    fn plain_text_escapes_markdown_and_newlines() {
        assert_eq!(plain("# a\n*b*"), "\\# a \\*b\\*");
    }

    #[test]
    fn durations_are_readable() {
        assert_eq!(duration(5), "5s");
        assert_eq!(duration(65), "1m 5s");
        assert_eq!(duration(3725), "1h 2m 5s");
    }
}
