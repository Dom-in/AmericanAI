//! The citation lint over hand-built notebooks.

use aai_researchkit::lint::{LintOptions, check, dates_in, has_current_wording, is_factual};
use aai_researchkit::model::*;
use chrono::{DateTime, NaiveDate, TimeZone, Utc};

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap()
}

fn source(seq: i64, t: SourceType, published: Option<&str>) -> Source {
    Source {
        seq,
        url: format!("https://example.com/{seq}"),
        normalized_url: format!("https://example.com/{seq}"),
        title: format!("Source {seq}"),
        publisher: Some("Example".into()),
        source_type: t,
        reliability_note: None,
        published_at: published.map(str::to_string),
        accessed_at: now(),
        content_hash: None,
        status: SourceStatus::Ok,
        duplicate_of: None,
    }
}

fn quote(seq: i64, source_seq: i64) -> Quote {
    Quote {
        seq,
        source_seq,
        excerpt: format!("excerpt {seq}"),
        location: None,
    }
}

fn claim(seq: i64, kind: ClaimKind, quotes: &[i64]) -> Claim {
    Claim {
        seq,
        text: format!("claim {seq}"),
        kind,
        question_seq: None,
        quote_seqs: quotes.to_vec(),
    }
}

/// S1 primary (2026-06), S2 secondary, S3 forum, S4 primary dead, S5 duplicate of S1,
/// S6 official docs published 2023.
fn notebook() -> Notebook {
    let mut dead = source(4, SourceType::Primary, None);
    dead.status = SourceStatus::Dead;
    let mut dup = source(5, SourceType::Primary, None);
    dup.duplicate_of = Some(1);
    Notebook {
        questions: vec![
            Question {
                seq: 1,
                text: "What shipped?".into(),
                status: QuestionStatus::Answered,
                resolution: None,
            },
            Question {
                seq: 2,
                text: "Who uses it?".into(),
                status: QuestionStatus::Open,
                resolution: None,
            },
        ],
        sources: vec![
            source(1, SourceType::Primary, Some("2026-06")),
            source(2, SourceType::Secondary, None),
            source(3, SourceType::Forum, None),
            dead,
            dup,
            source(6, SourceType::OfficialDocs, Some("2023")),
        ],
        quotes: vec![
            quote(1, 1),
            quote(2, 2),
            quote(3, 3),
            quote(4, 4),
            quote(5, 5),
            quote(6, 6),
        ],
        claims: vec![
            claim(1, ClaimKind::Fact, &[1]),
            claim(2, ClaimKind::Fact, &[2, 3]),
            claim(3, ClaimKind::Inference, &[]),
            claim(4, ClaimKind::Fact, &[4]),
            claim(5, ClaimKind::Fact, &[1, 5]),
            claim(6, ClaimKind::Fact, &[6]),
            claim(7, ClaimKind::Inference, &[1]),
            claim(8, ClaimKind::Fact, &[1, 4]),
        ],
    }
}

fn lint(draft: &str) -> aai_researchkit::LintReport {
    check(&notebook(), draft, &LintOptions::new(now()))
}

fn codes(r: &aai_researchkit::LintReport) -> Vec<&'static str> {
    r.findings
        .iter()
        .filter(|f| f.line.is_some())
        .map(|f| f.code)
        .collect()
}

#[test]
fn a_fully_cited_draft_passes() {
    let r = lint("# Report\n\nThe release added a new scheduler for tasks [C1].\n\nIs it fast?\n");
    assert!(r.passed(), "{r:?}");
    assert_eq!(codes(&r), Vec::<&str>::new());
    assert_eq!(r.sentences_checked, 2);
    // The open question is reported once, against the notebook.
    assert!(
        r.findings
            .iter()
            .any(|f| f.code == "open_question" && f.line.is_none())
    );
}

#[test]
fn every_factual_sentence_needs_a_marker() {
    let r = lint("The release added a new scheduler [C1]. It also removed the old API entirely.\n");
    assert_eq!(r.errors(), 1);
    let f = &r.findings[0];
    assert_eq!((f.code, f.line), ("missing_citation", Some(1)));
    assert!(f.message.contains("removed the old API"), "{}", f.message);
}

#[test]
fn non_factual_sentences_are_exempt() {
    for s in [
        "Does it scale to large teams?",
        "The findings are as follows:",
        "Short line here.",
        "Recommendation: adopt it after the next release cycle.",
        "Opinion: the design is cleaner than the old one.",
        "Note: figures are rounded to the nearest whole number.",
        "**Scope:** only the desktop edition was examined here.",
    ] {
        assert!(!is_factual(s), "{s}");
    }
    assert!(is_factual("The tool supports Windows and Linux."));
}

#[test]
fn unknown_claims_are_errors_and_source_markers_are_misplaced() {
    let r = lint("The scheduler is new [C99].\n\nThe scheduler is new [S1].\n");
    assert_eq!(
        codes(&r),
        vec!["unknown_claim", "misplaced_marker", "missing_citation"]
    );
    assert_eq!(r.findings[0].line, Some(1));
    assert_eq!(r.findings[1].line, Some(3));
}

#[test]
fn secondary_only_and_unsupported_claims_are_flagged_once() {
    let r = lint(
        "Users report big speedups overall [C2]. Many users report it twice [C2]. It probably helps big teams most [C3].",
    );
    assert!(r.passed(), "warnings only: {r:?}");
    assert_eq!(codes(&r), vec!["secondary_only", "unsupported_claim"]);
}

#[test]
fn dead_and_duplicate_sources_are_flagged() {
    let only_dead = lint("The old API was removed in this release [C4].");
    assert!(only_dead.has("dead_source"));
    assert_eq!(only_dead.errors(), 1, "all sources dead is an error");

    let partly_dead = lint("The old API was removed in this release [C8].");
    assert!(partly_dead.has("dead_source"));
    assert!(partly_dead.passed(), "one live source left is a warning");

    let dup = lint("The scheduler was rewritten from scratch [C5].");
    let f = dup
        .findings
        .iter()
        .find(|f| f.code == "duplicate_source")
        .unwrap();
    assert!(
        f.message.contains("S5") && f.message.contains("S1"),
        "{}",
        f.message
    );
}

#[test]
fn fact_label_must_cite_a_fact() {
    let r = lint("Fact: the scheduler is faster than before [C7].");
    assert!(r.has("kind_mismatch"));
    let ok = lint("Fact: the scheduler is faster than before [C1].");
    assert!(!ok.has("kind_mismatch"));
    let inference = lint("Inference: the scheduler is faster than before [C7].");
    assert!(!inference.has("kind_mismatch"));
}

#[test]
fn current_wording_with_old_dates_is_stale() {
    // S6 was published in 2023: too old for "currently" with a 12-month window.
    let r = lint("The library currently supports three platforms [C6].");
    assert!(r.has("stale_current"), "{r:?}");
    // Without "current" wording the same citation is fine.
    assert!(!lint("The library supported three platforms in 2023 [C6].").has("stale_current"));
    // A recent source is fine.
    assert!(!lint("The library currently supports three platforms [C1].").has("stale_current"));
    // A date written in the sentence counts too.
    assert!(lint("As of March 2024 the latest version is 2.1 [C1].").has("stale_current"));
    // A wider window accepts it.
    let mut opts = LintOptions::new(now());
    opts.max_age_months = 48;
    assert!(
        !check(
            &notebook(),
            "The library currently supports three platforms [C6].",
            &opts
        )
        .has("stale_current")
    );
}

#[test]
fn date_and_wording_helpers() {
    let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd).unwrap();
    assert_eq!(
        dates_in("Released in May 2024 and patched 2025-01-15."),
        vec![d(2024, 5, 31), d(2025, 1, 15)]
    );
    assert_eq!(dates_in("Version 1.80 had 3000 users"), vec![]);
    assert!(has_current_wording("It is now the default."));
    assert!(has_current_wording("At present, two vendors remain."));
    assert!(!has_current_wording("It was known to be the default."));
}

#[test]
fn code_blocks_tables_and_sources_sections_are_not_linted() {
    let draft = "Intro sentence with a citation here [C1].\n\n```text\nThis code line is not prose at all.\n```\n\n\
                 | Metric | Value |\n|---|---|\n| Speed up overall | 2x [C1] |\n\n## Sources\n\n1. A source that has no marker.\n";
    let r = lint(draft);
    assert!(r.passed(), "{r:?}");
    assert_eq!(r.sentences_checked, 2);
}
