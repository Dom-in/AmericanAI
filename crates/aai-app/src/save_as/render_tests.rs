use super::*;
use crate::save_as::{Cost, Entry, SaveFormat, SaveLabels, Transcript, TranscriptKind};
use aai_core::id::CompanyId;
use chrono::TimeZone;

pub(crate) fn labels() -> SaveLabels {
    SaveLabels {
        language: "en".into(),
        conversation: "Conversation".into(),
        task: "Task".into(),
        saved: "Saved".into(),
        company: "Company".into(),
        participants: "Who took part".into(),
        messages: "Messages".into(),
        steps: "Steps".into(),
        result: "Result".into(),
        no_result: "No result recorded.".into(),
        files: "Files changed".into(),
        no_files: "None recorded.".into(),
        files_incomplete: "Answers from agent apps keep no list of files.".into(),
        cost: "Cost".into(),
        unknown: "unknown".into(),
        at_least: "at least".into(),
        owner: "Owner".into(),
        system: "AmericanAI".into(),
        older_left_out: "Older messages are not included.".into(),
        redacted_note: "Secret-looking values were replaced with [redacted].".into(),
    }
}

fn at(h: u32, m: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 21, h, m, 0).unwrap()
}

fn transcript() -> Transcript {
    Transcript {
        kind: TranscriptKind::Task,
        title: "Fix the <login> page".into(),
        company_id: CompanyId::new(),
        company: "Bank & Co".into(),
        participants: vec!["Mia (Developer)".into()],
        entries: vec![
            Entry {
                at: at(9, 5),
                who: Some("Mia (Developer)".into()),
                text: "Started.\n<script>alert(1)</script>".into(),
            },
            Entry {
                at: at(9, 30),
                who: None,
                text: "Used key sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA to call"
                    .into(),
            },
        ],
        older_left_out: false,
        result: Some("Done: \"quotes\" & 'apostrophes'".into()),
        files: vec!["src/login.rs".into(), "web/<x>.html".into()],
        files_known: true,
        cost: Cost::Known { usd: 0.0042 },
    }
}

fn md(t: &Transcript) -> String {
    render(t, &labels(), SaveFormat::Markdown, at(12, 0), 60)
        .unwrap()
        .contents
}

fn html(t: &Transcript) -> String {
    render(t, &labels(), SaveFormat::Html, at(12, 0), 60)
        .unwrap()
        .contents
}

#[test]
fn markdown_has_every_part_with_local_times() {
    let s = md(&transcript());
    assert!(s.starts_with("# Task: Fix the &lt;login\\> page\n"), "{s}");
    assert!(
        s.contains("- **Saved:** 2026-12-21 13:00 (UTC+01:00)"),
        "{s}"
    );
    assert!(s.contains("- **Company:** Bank & Co"), "{s}");
    assert!(s.contains("## Who took part\n\n- Mia (Developer)"), "{s}");
    assert!(s.contains("## Steps"), "{s}");
    assert!(
        s.contains("### Mia (Developer) · 2026-12-21 10:05 (UTC+01:00)"),
        "{s}"
    );
    assert!(s.contains("### 2026-12-21 10:30 (UTC+01:00)"), "{s}");
    assert!(s.contains("## Result\n\nDone:"), "{s}");
    assert!(
        s.contains("## Files changed\n\n- src/login.rs\n- web/&lt;x\\>.html"),
        "{s}"
    );
    assert!(s.contains("## Cost\n\n$0.0042"), "{s}");
}

#[test]
fn markdown_renders_no_html_from_messages() {
    let s = md(&transcript());
    assert!(!s.contains("<script"), "{s}");
    assert!(s.contains("&lt;script>alert(1)&lt;/script>"), "{s}");
}

#[test]
fn markdown_makes_no_live_link_or_image_from_messages() {
    let mut t = transcript();
    t.entries[0].text = "See ![x](http://evil/x.png) and [a](javascript:alert(1)), [r][1] <http://evil/>\n\n[1]: http://evil/r".into();
    let s = md(&t);
    assert!(
        s.contains("See !\\[x\\](http://evil/x.png) and \\[a\\](javascript:alert(1))"),
        "{s}"
    );
    assert!(s.contains("\\[r\\]\\[1\\] &lt;http://evil/>"), "{s}");
    assert!(s.contains("\\[1\\]: http://evil/r"), "{s}");
    assert!(!s.contains("<http"), "{s}");
    // A backslash in the text cannot undo the escaping.
    t.entries[0].text = "\\[b\\](javascript:alert(2))".into();
    assert!(
        md(&t).contains("\\\\\\[b\\\\\\](javascript:alert(2))"),
        "{}",
        md(&t)
    );
    // No bracket anywhere in the file is left unescaped.
    let b = s.as_bytes();
    for (i, c) in b.iter().enumerate() {
        if *c == b'[' || *c == b']' {
            assert!(
                i > 0 && b[i - 1] == b'\\',
                "unescaped bracket at {i} in {s}"
            );
        }
    }
}

#[test]
fn secrets_are_redacted_in_both_formats() {
    let t = transcript();
    // Markdown escapes the brackets of message text.
    for (s, mark) in [
        (md(&t), "Used key \\[redacted\\]"),
        (html(&t), "Used key [redacted]"),
    ] {
        assert!(!s.contains("sk-ant-api03"), "{s}");
        assert!(s.contains(mark), "{s}");
    }
}

#[test]
fn html_escapes_everything_and_loads_nothing() {
    let s = html(&transcript());
    assert!(s.starts_with("<!DOCTYPE html>"));
    assert!(s.contains("<html lang=\"en\">"));
    assert!(s.contains("content=\"default-src 'none'; style-src 'unsafe-inline'\""));
    assert!(
        s.contains("<title>Task: Fix the &lt;login&gt; page</title>"),
        "{s}"
    );
    assert!(s.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{s}");
    assert!(s.contains("Bank &amp; Co"), "{s}");
    assert!(
        s.contains("&quot;quotes&quot; &amp; &#39;apostrophes&#39;"),
        "{s}"
    );
    assert!(s.contains("<code>web/&lt;x&gt;.html</code>"), "{s}");
    let lower = s.to_lowercase();
    for banned in [
        "<script", "<link", "<img", "<iframe", "src=", "href=", "http://", "https://", "url(",
    ] {
        assert!(!lower.contains(banned), "{banned} in {s}");
    }
}

#[test]
fn cost_is_shown_only_as_far_as_known() {
    let mut t = transcript();
    t.cost = Cost::Unknown;
    assert!(md(&t).contains("## Cost\n\nunknown"));
    assert!(html(&t).contains("<h2>Cost</h2>\n<p>unknown</p>"));
    t.cost = Cost::AtLeast { usd: 1.5 };
    assert!(md(&t).contains("## Cost\n\nat least $1.50"));
    t.cost = Cost::Known { usd: 0.0 };
    assert!(md(&t).contains("## Cost\n\n$0.00"));
}

#[test]
fn a_conversation_has_messages_and_no_result_section() {
    let mut t = transcript();
    t.kind = TranscriptKind::Conversation;
    t.title = "Mia".into();
    t.result = None;
    t.files = vec![];
    t.files_known = false;
    t.older_left_out = true;
    let s = md(&t);
    assert!(s.starts_with("# Conversation: Mia"), "{s}");
    assert!(
        s.contains("## Messages\n\n_Older messages are not included._"),
        "{s}"
    );
    assert!(!s.contains("## Result"), "{s}");
    assert!(s.contains("## Files changed\n\nunknown"), "{s}");
}

#[test]
fn a_task_without_result_says_so() {
    let mut t = transcript();
    t.result = None;
    t.files = vec![];
    assert!(md(&t).contains("## Result\n\nNo result recorded."));
    assert!(md(&t).contains("## Files changed\n\nNone recorded."));
}

#[test]
fn headings_follow_the_labels_language() {
    let mut l = labels();
    l.language = "pl".into();
    l.task = "Zadanie".into();
    l.steps = "Kroki".into();
    let f = render(&transcript(), &l, SaveFormat::Html, at(12, 0), 0).unwrap();
    assert!(f.contents.contains("<html lang=\"pl\">"));
    assert!(f.contents.contains("<h1>Zadanie: Fix"));
    assert!(f.contents.contains("<h2>Kroki</h2>"));
}

#[test]
fn bad_labels_and_offsets_are_refused() {
    let t = transcript();
    let mut l = labels();
    l.language = "en\"><script>".into();
    assert!(render(&t, &l, SaveFormat::Html, at(12, 0), 0).is_err());
    let mut l = labels();
    l.cost = "a\nb".into();
    assert!(render(&t, &l, SaveFormat::Markdown, at(12, 0), 0).is_err());
    assert!(render(&t, &labels(), SaveFormat::Markdown, at(12, 0), 15 * 60).is_err());
}

#[test]
fn suggested_names_are_plain() {
    let t = transcript();
    let name = |title: &str, format| {
        let mut t = t.clone();
        t.title = title.into();
        render(&t, &labels(), format, at(12, 0), 0)
            .unwrap()
            .suggested_name
    };
    assert_eq!(
        name("Fix the <login> page", SaveFormat::Markdown),
        "Fix the login page.md"
    );
    assert_eq!(
        name("../../etc/passwd", SaveFormat::Html),
        "etc passwd.html"
    );
    assert_eq!(name("???", SaveFormat::Html), "task.html");
    assert_eq!(name(&"a".repeat(200), SaveFormat::Markdown).len(), 63);
}
