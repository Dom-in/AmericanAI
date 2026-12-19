//! The Markdown export: numbered citations, sources list, escaping.

use aai_researchkit::export::{export, md_inline};
use aai_researchkit::model::*;
use chrono::{TimeZone, Utc};

fn source(seq: i64, title: &str, t: SourceType) -> Source {
    Source {
        seq,
        url: format!("https://example.com/{seq}?utm_source=x"),
        normalized_url: format!("https://example.com/{seq}"),
        title: title.into(),
        publisher: Some(format!("Publisher {seq}")),
        source_type: t,
        reliability_note: None,
        published_at: None,
        accessed_at: Utc.with_ymd_and_hms(2026, 12, 1, 9, 30, 0).unwrap(),
        content_hash: None,
        status: SourceStatus::Ok,
        duplicate_of: None,
    }
}

fn nb() -> Notebook {
    let mut s2 = source(2, "Second", SourceType::Secondary);
    s2.published_at = Some("2025-03".into());
    let mut s3 = source(3, "Copy of first", SourceType::Primary);
    s3.duplicate_of = Some(1);
    let mut s4 = source(4, "Gone", SourceType::OfficialDocs);
    s4.status = SourceStatus::Dead;
    let q = |seq, source_seq| Quote {
        seq,
        source_seq,
        excerpt: "x".into(),
        location: None,
    };
    let c = |seq, kind, quotes: &[i64]| Claim {
        seq,
        text: "c".into(),
        kind,
        question_seq: None,
        quote_seqs: quotes.to_vec(),
    };
    Notebook {
        questions: vec![
            Question {
                seq: 1,
                text: "Answered one".into(),
                status: QuestionStatus::Answered,
                resolution: None,
            },
            Question {
                seq: 2,
                text: "Still open".into(),
                status: QuestionStatus::Open,
                resolution: None,
            },
            Question {
                seq: 3,
                text: "Pricing".into(),
                status: QuestionStatus::Unresolvable,
                resolution: Some("not published".into()),
            },
        ],
        sources: vec![source(1, "First", SourceType::Primary), s2, s3, s4],
        quotes: vec![q(1, 1), q(2, 2), q(3, 3), q(4, 4)],
        claims: vec![
            c(1, ClaimKind::Fact, &[1]),
            c(2, ClaimKind::Fact, &[2]),
            c(3, ClaimKind::Fact, &[3]),
            c(4, ClaimKind::Inference, &[]),
            c(5, ClaimKind::Fact, &[4]),
        ],
    }
}

#[test]
fn markers_become_numbers_in_order_of_first_citation() {
    let draft = "Second thing first [C2]. Then the first one [C1].\n\nBoth together [C1, C2].";
    let out = export(&nb(), draft, Some("Findings")).unwrap();
    let expected = "# Findings\n\n\
        Second thing first [1]. Then the first one [2].\n\n\
        Both together [1, 2].\n\n\
        ## Sources\n\n\
        1. Second. Publisher 2. <https://example.com/2>. Secondary source; published 2025-03; accessed 2026-12-01.\n\
        2. First. Publisher 1. <https://example.com/1>. Primary source; accessed 2026-12-01.\n\n\
        ## Open questions\n\n\
        - Still open (open)\n\
        - Pricing (unresolvable): not published\n";
    assert_eq!(out.markdown, expected);
    assert_eq!(out.cited, vec![2, 1]);
}

#[test]
fn duplicates_share_a_number_and_dead_links_are_labelled() {
    let out = export(&nb(), "A [C1]. B [C3]. C [C5].", None).unwrap();
    assert!(
        out.markdown.starts_with("A [1]. B [1]. C [2]."),
        "{}",
        out.markdown
    );
    assert_eq!(out.cited, vec![1, 4]);
    assert!(out.markdown.contains("2. Gone. Publisher 4. <https://example.com/4>. Official documentation; accessed 2026-12-01; link reported dead."));
    assert!(!out.markdown.contains("Copy of first"));
}

#[test]
fn unsourced_and_unknown_claims() {
    let out = export(&nb(), "Reasoned point [C4].", None).unwrap();
    assert!(out.markdown.starts_with("Reasoned point [unsourced]."));
    assert_eq!(out.unsourced_claims, vec![4]);
    assert!(out.markdown.contains("No sources cited."));

    let err = export(&nb(), "Bad [C9] and [C1, C10].", None).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("C9") && msg.contains("C10"), "{msg}");
}

#[test]
fn existing_sources_section_is_replaced_and_title_kept() {
    let draft = "# My report\n\nPoint [C1].\n\n## References\n\n- old list [C2]\n\n## Appendix\n\nMore [C1].\n";
    let out = export(&nb(), draft, Some("Ignored title")).unwrap();
    assert!(
        out.markdown.starts_with("# My report\n"),
        "{}",
        out.markdown
    );
    assert!(!out.markdown.contains("Ignored title"));
    assert!(!out.markdown.contains("old list"));
    assert!(out.markdown.contains("## Appendix\n\nMore [1]."));
    assert_eq!(out.markdown.matches("## Sources").count(), 1);
    assert_eq!(out.cited, vec![1]);
}

#[test]
fn code_blocks_are_left_alone() {
    let out = export(&nb(), "```\nlet x = v[C1];\n```\nText [C1].", None).unwrap();
    assert!(out.markdown.contains("let x = v[C1];"));
    assert!(out.markdown.contains("Text [1]."));
}

#[test]
fn hostile_titles_cannot_inject_markdown() {
    let mut nb = nb();
    nb.sources[0].title = "Click [here](javascript:alert(1)) <script>\n# Heading".into();
    let out = export(&nb, "A [C1].", None).unwrap();
    let line = out.markdown.lines().find(|l| l.starts_with("1. ")).unwrap();
    assert!(
        line.contains(r"Click \[here\]\(javascript:alert\(1\)\) \<script\> \# Heading"),
        "{line}"
    );
    assert!(!out.markdown.contains("\n# Heading"));
    assert_eq!(md_inline("a_b*c`d|e"), r"a\_b\*c\`d\|e");
}
