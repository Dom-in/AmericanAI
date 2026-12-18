//! Claims vs evidence: what the employee said, set against what was recorded.
//!
//! Claim detection is deliberately simple phrase matching on the employee's
//! final message. It can miss a claim; it never turns a claim into evidence.

use crate::analyze::normalize_path;
use crate::model::{
    CheckKind, CheckRecord, CheckVerdict, ClaimCheck, ClaimKind, FileRecord, Support,
};
use aai_runtime::AgentStatus;

/// Most "file listed in the notes but never recorded" entries reported.
pub const MAX_FILE_CLAIMS: usize = 50;
const QUOTE_CHARS: usize = 200;

const TESTS_PASS: &[&str] = &[
    "tests pass",
    "tests passed",
    "tests are passing",
    "tests now pass",
    "tests succeed",
    "tests succeeded",
    "test suite passes",
    "tests are green",
    "all green",
];
const BUILD_PASSES: &[&str] = &[
    "builds successfully",
    "build succeeds",
    "build succeeded",
    "build passes",
    "build passed",
    "compiles",
    "compiled successfully",
    "builds cleanly",
];
const LINT_CLEAN: &[&str] = &[
    "clippy is clean",
    "clippy clean",
    "clippy passes",
    "no clippy warnings",
    "lint passes",
    "linting passes",
    "no lint warnings",
    "no warnings",
];
const DONE_WORDS: &[&str] = &[
    "done",
    "complete",
    "completed",
    "finished",
    "implemented",
    "fixed",
    "resolved",
];
const NEGATIONS: &[&str] = &[
    "not",
    "no longer",
    "n't",
    "unable",
    "fail",
    "failed",
    "failing",
    "yet",
];

fn sentences(text: &str) -> impl Iterator<Item = &str> {
    text.split(['.', '!', '?', '\n', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn negated(lower: &str) -> bool {
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .collect();
    NEGATIONS.iter().any(|n| {
        if n.contains(' ') || n.contains('\'') {
            lower.contains(n)
        } else {
            words.contains(n)
        }
    })
}

/// "No clippy warnings" is itself phrased with a negation; those phrases are
/// checked before the negation filter.
fn first_match<'a>(text: &'a str, phrases: &[&str], allow_negation: bool) -> Option<&'a str> {
    sentences(text).find(|s| {
        let lower = s.to_lowercase();
        let padded = format!(
            " {} ",
            lower.split_whitespace().collect::<Vec<_>>().join(" ")
        );
        phrases.iter().any(|p| padded.contains(&format!(" {p} ")))
            && (allow_negation || !negated(&lower))
    })
}

fn first_done(text: &str) -> Option<&str> {
    sentences(text).find(|s| {
        let lower = s.to_lowercase();
        !negated(&lower)
            && lower
                .split(|c: char| !c.is_alphanumeric())
                .any(|w| DONE_WORDS.contains(&w))
    })
}

fn quote(s: &str) -> String {
    if s.chars().count() > QUOTE_CHARS {
        format!("{}...", s.chars().take(QUOTE_CHARS).collect::<String>())
    } else {
        s.to_string()
    }
}

fn kind_name(k: CheckKind) -> &'static str {
    match k {
        CheckKind::Test => "test run",
        CheckKind::Lint => "lint run",
        CheckKind::Build => "build",
        CheckKind::FormatCheck => "format check",
    }
}

/// Support for a claim that checks of `kind` pass: the latest check of that
/// kind with a known result decides.
fn check_support(checks: &[CheckRecord], kind: CheckKind) -> (Support, String) {
    let name = kind_name(kind);
    let of_kind: Vec<&CheckRecord> = checks.iter().filter(|c| c.kind == kind).collect();
    let decided = of_kind
        .iter()
        .rev()
        .find(|c| c.verdict != CheckVerdict::Unknown);
    match decided {
        Some(c) if c.verdict == CheckVerdict::Passed => (
            Support::Supported,
            format!("the last recorded {name} passed ({})", c.basis),
        ),
        Some(c) => (
            Support::Contradicted,
            format!("the last recorded {name} failed ({})", c.basis),
        ),
        None if of_kind.is_empty() => (
            Support::Unsupported,
            format!("no {name} was recorded in this run"),
        ),
        None => (
            Support::Unsupported,
            format!(
                "{} {name}(s) recorded, none with a known result",
                of_kind.len()
            ),
        ),
    }
}

fn done_support(checks: &[CheckRecord], status: AgentStatus) -> (Support, String) {
    if status == AgentStatus::Failed {
        return (
            Support::Contradicted,
            "the run ended with status failed".into(),
        );
    }
    let mut failing = Vec::new();
    let mut passing = Vec::new();
    for k in [
        CheckKind::Test,
        CheckKind::Build,
        CheckKind::Lint,
        CheckKind::FormatCheck,
    ] {
        match check_support(checks, k) {
            (Support::Contradicted, why) => failing.push(why),
            (Support::Supported, why) => passing.push(why),
            _ => {}
        }
    }
    if !failing.is_empty() {
        (Support::Contradicted, failing.join("; "))
    } else if !passing.is_empty() {
        (Support::Supported, passing.join("; "))
    } else {
        (
            Support::Unsupported,
            "no recorded check (test, build, lint or format check) with a known result backs it"
                .into(),
        )
    }
}

/// Assess the employee's claim and progress-note file list against the record.
pub fn assess(
    claim_text: Option<&str>,
    checks: &[CheckRecord],
    status: AgentStatus,
    noted_files: &[String],
    files: &[FileRecord],
) -> Vec<ClaimCheck> {
    let mut out = Vec::new();
    if let Some(text) = claim_text {
        let phrased: [(ClaimKind, Option<&str>, CheckKind); 3] = [
            (
                ClaimKind::TestsPass,
                first_match(text, TESTS_PASS, false),
                CheckKind::Test,
            ),
            (
                ClaimKind::BuildPasses,
                first_match(text, BUILD_PASSES, false),
                CheckKind::Build,
            ),
            (
                ClaimKind::LintClean,
                first_match(text, LINT_CLEAN, true),
                CheckKind::Lint,
            ),
        ];
        for (kind, found, check_kind) in phrased {
            if let Some(s) = found {
                let (support, explanation) = check_support(checks, check_kind);
                out.push(ClaimCheck {
                    kind,
                    quote: quote(s),
                    support,
                    explanation,
                });
            }
        }
        if let Some(s) = first_done(text) {
            let (support, explanation) = done_support(checks, status);
            out.push(ClaimCheck {
                kind: ClaimKind::Done,
                quote: quote(s),
                support,
                explanation,
            });
        }
    }
    let recorded: Vec<String> = files.iter().map(|f| normalize_path(&f.path)).collect();
    for f in noted_files
        .iter()
        .filter(|f| !recorded.contains(&normalize_path(f)))
        .take(MAX_FILE_CLAIMS)
    {
        out.push(ClaimCheck {
            kind: ClaimKind::FileModified,
            quote: f.clone(),
            support: Support::Unsupported,
            explanation:
                "listed as modified in the progress notes, but no recorded tool call changed it"
                    .into(),
        });
    }
    out
}
