//! `research.check`: the citation lint for a report draft.
//!
//! Rules, each with a stable code:
//!
//! | code | severity | when |
//! |---|---|---|
//! | `missing_citation` | error | a factual sentence has no `[Cn]` marker |
//! | `unknown_claim` | error | a marker names a claim that is not in the notebook |
//! | `dead_source` | error / warning | every source of a cited claim is dead (error), or one is (warning) |
//! | `misplaced_marker` | warning | `[S2]` or `[4]` instead of a claim marker |
//! | `unsupported_claim` | warning | a cited claim links no quotes |
//! | `secondary_only` | warning | a cited claim rests only on secondary or forum sources |
//! | `duplicate_source` | warning | a cited claim rests on a source whose content duplicates another |
//! | `kind_mismatch` | warning | a sentence labelled `Fact:` cites no fact claim |
//! | `stale_current` | warning | "current"/"latest"/"now" wording with a date older than N months |
//! | `open_question` | warning | a notebook question is still open |
//!
//! A sentence is *factual* unless it is a question, a lead-in ending in `:`,
//! shorter than four words, or starts with one of [`EXEMPT_LABELS`].

use crate::draft::{Marker, Sentence, markers, sentences};
use crate::model::{ClaimKind, Kind, Notebook, QuestionStatus, SourceStatus, partial_date_end};
use chrono::{DateTime, Months, NaiveDate, Utc};
use serde::Serialize;
use std::collections::HashSet;

/// Sentence openings that mark opinion, advice or structure rather than fact.
pub const EXEMPT_LABELS: &[&str] = &[
    "opinion:",
    "recommendation:",
    "we recommend",
    "note:",
    "open question:",
    "scope:",
    "question:",
    "out of scope:",
];

/// Default for "older than N months".
pub const DEFAULT_MAX_AGE_MONTHS: u32 = 12;

#[derive(Debug, Clone, Copy)]
pub struct LintOptions {
    pub now: DateTime<Utc>,
    /// Dates older than this many months are stale next to "current" wording.
    pub max_age_months: u32,
}

impl LintOptions {
    pub fn new(now: DateTime<Utc>) -> Self {
        Self {
            now,
            max_age_months: DEFAULT_MAX_AGE_MONTHS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub severity: Severity,
    pub code: &'static str,
    /// 1-based draft line, for sentence findings.
    pub line: Option<usize>,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LintReport {
    pub findings: Vec<Finding>,
    pub sentences_checked: usize,
    pub claims_cited: usize,
}

impl LintReport {
    pub fn errors(&self) -> usize {
        self.count(Severity::Error)
    }

    pub fn warnings(&self) -> usize {
        self.count(Severity::Warning)
    }

    fn count(&self, s: Severity) -> usize {
        self.findings.iter().filter(|f| f.severity == s).count()
    }

    pub fn passed(&self) -> bool {
        self.errors() == 0
    }

    pub fn has(&self, code: &str) -> bool {
        self.findings.iter().any(|f| f.code == code)
    }
}

/// Whether a sentence states something that needs a source.
pub fn is_factual(plain: &str) -> bool {
    let t = plain.trim().trim_start_matches(['*', '_']).trim();
    let lower = t.to_lowercase();
    !(t.ends_with('?')
        || t.trim_end_matches(['*', '_']).ends_with(':')
        || t.split_whitespace().count() < 4
        || EXEMPT_LABELS.iter().any(|l| lower.starts_with(l)))
}

const CURRENT_WORDS: &[&str] = &[
    "current",
    "currently",
    "latest",
    "now",
    "today",
    "presently",
    "newest",
    "nowadays",
];
const CURRENT_PHRASES: &[&str] = &[
    "at present",
    "most recent",
    "up to date",
    "up-to-date",
    "this year",
    "at the moment",
    "as it stands",
];

/// Whether a sentence claims to describe the present.
pub fn has_current_wording(plain: &str) -> bool {
    let lower = plain.to_lowercase();
    lower
        .split(|c: char| !c.is_alphabetic())
        .any(|w| CURRENT_WORDS.contains(&w))
        || CURRENT_PHRASES.iter().any(|p| lower.contains(p))
}

const MONTHS: &[&str] = &[
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// Dates written in a sentence (`2024`, `2024-05`, `2024-05-06`, `May 2024`),
/// each as the last day it can mean.
pub fn dates_in(plain: &str) -> Vec<NaiveDate> {
    let tokens: Vec<&str> = plain
        .split(|c: char| !(c.is_alphanumeric() || c == '-'))
        .filter(|t| !t.is_empty())
        .collect();
    let mut out = Vec::new();
    let mut skip_next = false;
    for (i, tok) in tokens.iter().enumerate() {
        if std::mem::take(&mut skip_next) {
            continue;
        }
        let lower = tok.to_lowercase();
        if let Some(m) = MONTHS.iter().position(|m| *m == lower)
            && let Some(year) = tokens.get(i + 1).filter(|y| y.len() == 4)
            && let Some(d) = partial_date_end(&format!("{year}-{:02}", m + 1))
        {
            out.push(d);
            skip_next = true;
            continue;
        }
        if (tok.starts_with("19") || tok.starts_with("20"))
            && let Some(d) = partial_date_end(tok)
        {
            out.push(d);
        }
    }
    out
}

struct Ctx<'a> {
    nb: &'a Notebook,
    cutoff: NaiveDate,
    today: NaiveDate,
    reported: HashSet<(&'static str, i64)>,
    report: LintReport,
}

impl Ctx<'_> {
    fn push(
        &mut self,
        severity: Severity,
        code: &'static str,
        line: Option<usize>,
        message: String,
    ) {
        self.report.findings.push(Finding {
            severity,
            code,
            line,
            message,
        });
    }

    /// Push once per (code, record).
    fn once(
        &mut self,
        severity: Severity,
        code: &'static str,
        id: i64,
        line: usize,
        message: String,
    ) {
        if self.reported.insert((code, id)) {
            self.push(severity, code, Some(line), message);
        }
    }

    fn sentence(&mut self, s: &Sentence) {
        let nb = self.nb;
        let plain = s.plain();
        for (_, m) in markers(&s.text) {
            if let Marker::Misplaced(text) = m {
                self.push(
                    Severity::Warning,
                    "misplaced_marker",
                    Some(s.line),
                    format!("{text} is not a claim marker: cite the claim, e.g. [C1]"),
                );
            }
        }
        let cited = s.claims();
        if cited.is_empty() {
            if is_factual(&plain) {
                self.push(
                    Severity::Error,
                    "missing_citation",
                    Some(s.line),
                    format!("no citation for: {}", short(&plain)),
                );
            }
            return;
        }
        self.report.claims_cited += cited.len();
        let mut any_fact = false;
        let mut dates: Vec<NaiveDate> = dates_in(&plain);
        for n in cited {
            let Some(claim) = nb.claim(n) else {
                self.push(
                    Severity::Error,
                    "unknown_claim",
                    Some(s.line),
                    format!("[{}] is not a claim in this notebook", Kind::Claim.label(n)),
                );
                continue;
            };
            any_fact |= claim.kind == ClaimKind::Fact;
            let label = Kind::Claim.label(n);
            let sources = nb.claim_sources(claim);
            if sources.is_empty() {
                self.once(
                    Severity::Warning,
                    "unsupported_claim",
                    n,
                    s.line,
                    format!("{label} ({}) links no quotes", claim.kind.as_str()),
                );
            } else if sources.iter().all(|src| !src.source_type.is_primary()) {
                self.once(
                    Severity::Warning,
                    "secondary_only",
                    n,
                    s.line,
                    format!(
                        "{label} rests only on secondary or forum sources; find a primary source"
                    ),
                );
            }
            let dead = sources
                .iter()
                .filter(|x| x.status == SourceStatus::Dead)
                .count();
            if dead > 0 {
                let all = dead == sources.len();
                self.once(
                    if all {
                        Severity::Error
                    } else {
                        Severity::Warning
                    },
                    "dead_source",
                    n,
                    s.line,
                    format!(
                        "{label}: {dead} of {} sources are marked dead",
                        sources.len()
                    ),
                );
            }
            for src in &sources {
                if let Some(of) = src.duplicate_of {
                    self.once(
                        Severity::Warning,
                        "duplicate_source",
                        src.seq,
                        s.line,
                        format!(
                            "{} has the same content as {}; cite one of them",
                            Kind::Source.label(src.seq),
                            Kind::Source.label(of)
                        ),
                    );
                }
                let date = src
                    .published_at
                    .as_deref()
                    .and_then(partial_date_end)
                    .unwrap_or_else(|| src.accessed_at.date_naive());
                dates.push(date);
            }
        }
        let lower = plain.to_lowercase();
        if lower.starts_with("fact:") && !any_fact {
            self.push(
                Severity::Warning,
                "kind_mismatch",
                Some(s.line),
                "labelled Fact but cites no fact claim; label it Inference or cite a fact".into(),
            );
        }
        if has_current_wording(&plain)
            && let Some(oldest) = dates.into_iter().filter(|d| *d <= self.today).min()
            && oldest < self.cutoff
        {
            self.push(
                Severity::Warning,
                "stale_current",
                Some(s.line),
                format!(
                    "\"current\" wording rests on a date ({oldest}) older than the cut-off ({}); \
                 re-check or say \"as of {oldest}\"",
                    self.cutoff
                ),
            );
        }
    }
}

fn short(s: &str) -> String {
    let mut out: String = s.chars().take(160).collect();
    if s.chars().count() > 160 {
        out.push('…');
    }
    out
}

/// Lint a draft against the notebook.
pub fn check(nb: &Notebook, draft: &str, opts: &LintOptions) -> LintReport {
    let today = opts.now.date_naive();
    let cutoff = today
        .checked_sub_months(Months::new(opts.max_age_months))
        .unwrap_or(NaiveDate::MIN);
    let mut ctx = Ctx {
        nb,
        cutoff,
        today,
        reported: HashSet::new(),
        report: LintReport::default(),
    };
    let all = sentences(draft);
    ctx.report.sentences_checked = all.len();
    for s in &all {
        ctx.sentence(s);
    }
    for q in nb
        .questions
        .iter()
        .filter(|q| q.status == QuestionStatus::Open)
    {
        ctx.push(
            Severity::Warning,
            "open_question",
            None,
            format!(
                "{} is still open: answer it, or mark it unresolvable and say so in the report",
                Kind::Question.label(q.seq)
            ),
        );
    }
    ctx.report
}
