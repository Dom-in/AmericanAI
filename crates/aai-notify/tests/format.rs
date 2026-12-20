//! Sanitisation, toast wording, the sink and preference persistence.

use aai_notify::*;

#[test]
fn control_bidi_and_zero_width_characters_are_removed() {
    let raw = "Fix\u{202E}gnp.exe\u{200B} the\n\tbuild\u{0007} \u{FEFF}now\u{E0041}";
    assert_eq!(sanitize_title(raw), "Fixgnp.exe the build now");
}

#[test]
fn markup_and_links_are_neutralised() {
    assert_eq!(
        sanitize_title("<b>Click</b> https://evil.example/login or www.x.io `rm -rf`"),
        "bClick/b [link] or [link] rm -rf"
    );
    assert_eq!(sanitize_title("mail mailto:a@b.c"), "mail [link]");
}

#[test]
fn secrets_are_redacted() {
    let cases = [
        (
            "key sk-ant-api03-abcdefghijklmnop leaked",
            "key [redacted] leaked",
        ),
        ("token ghp_0123456789abcdefABCDEF0123", "token [redacted]"),
        ("AWS AKIAIOSFODNN7EXAMPLE", "AWS [redacted]"),
        ("password=hunter2 in log", "password=[redacted] in log"),
        ("api_key: abc123", "api_key: [redacted]"),
        (
            "Authorization: Bearer abc.def.ghi",
            "Authorization: [redacted] [redacted]",
        ),
        ("Bearer xyz", "Bearer [redacted]"),
        (
            "digest 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08 ok",
            "digest [redacted] ok",
        ),
        ("jwt eyJhbGciOiJIUzI1NiJ9.payload", "jwt [redacted]"),
    ];
    for (raw, want) in cases {
        assert_eq!(sanitize_title(raw), want, "input: {raw}");
    }
}

#[test]
fn ordinary_words_survive() {
    let s = "Refresh token expired for Ada's deploy-2026 task (step 3/5)";
    assert_eq!(sanitize_title(s), s);
    assert_eq!(
        sanitize_title("Install Rust: rustup not found"),
        "Install Rust: rustup not found"
    );
}

#[test]
fn titles_are_truncated_on_character_boundaries() {
    let long = "ü".repeat(500);
    let out = sanitize_title(&long);
    assert_eq!(out.chars().count(), MAX_TITLE_CHARS);
    assert!(out.ends_with('…'));
    assert_eq!(truncate("short", 10), "short");
    assert_eq!(truncate("abcdef", 4), "abc…");
}

#[test]
fn empty_or_hostile_titles_fall_back_to_fixed_text() {
    let mut p = NotifyPolicy::new(NotifyPrefs {
        focus: FocusMode::Off,
        ..NotifyPrefs::default()
    })
    .unwrap();
    let now = Moment::now();
    let d = p.offer(
        Candidate::new(NotifyKind::RunFailed, "../../x", "\u{200B}\u{202E}\n"),
        now,
        &FocusState::background(),
    );
    let Decision::Show(t) = d else {
        panic!("expected a toast, got {d:?}")
    };
    assert_eq!(t.title, "Run failed");
    assert_eq!(t.body, "Open AmericanAI to see what went wrong.");
    // The hostile id never reaches the route.
    assert_eq!(t.link.id, None);
    assert_eq!(t.link.route().as_deref(), Some("/agents"));
}

#[test]
fn missing_tool_links_to_settings_with_the_tool() {
    let t = format::single(&Candidate::new(
        NotifyKind::MissingTool,
        "rust",
        "Rust is not installed",
    ));
    assert_eq!(t.title, "Missing tool");
    assert_eq!(t.body, "Rust is not installed");
    assert_eq!(t.link, DeepLink::new(Screen::Settings, Some("rust")));
}

#[test]
fn memory_sink_records_and_reports_failures() {
    let sink = MemorySink::new();
    let toasts = vec![format::single(&Candidate::new(
        NotifyKind::Review,
        "t1",
        "Docs",
    ))];
    assert!(deliver_all(&sink, &toasts).is_empty());
    sink.set_badge(&badge_suggestion(3, false, false)).unwrap();
    let s = sink.snapshot().unwrap();
    assert_eq!(s.toasts, toasts);
    assert_eq!(s.badges[0].overlay.as_deref(), Some("3"));

    let broken = MemorySink::failing("toast service unavailable");
    let errors = deliver_all(&broken, &toasts);
    assert_eq!(errors.len(), 1);
    assert!(matches!(&errors[0].1, NotifyError::Sink(m) if m.contains("unavailable")));
    assert!(
        broken
            .set_badge(&badge_suggestion(0, false, false))
            .is_err()
    );
}

#[tokio::test]
async fn prefs_persist_in_settings() {
    let db = aai_storage::Db::open_in_memory().await.unwrap();
    assert_eq!(load_prefs(&db).await.unwrap(), NotifyPrefs::default());

    let mut prefs = NotifyPrefs {
        critical_bypasses_quiet_hours: true,
        ..Default::default()
    };
    prefs.kinds.insert(
        NotifyKind::RunFailed,
        KindPrefs {
            toast: false,
            max_per_hour: 3,
            coalesce_secs: 60,
        },
    );
    save_prefs(&db, &prefs).await.unwrap();
    assert_eq!(load_prefs(&db).await.unwrap(), prefs);

    // Invalid values are refused on save...
    let mut bad = prefs.clone();
    bad.kinds
        .get_mut(&NotifyKind::RunFailed)
        .unwrap()
        .max_per_hour = 0;
    assert!(matches!(
        save_prefs(&db, &bad).await,
        Err(NotifyError::InvalidPrefs(_))
    ));
    // ...and reported, not replaced by defaults, if they are found stored.
    db.settings().set(PREFS_KEY, &bad).await.unwrap();
    assert!(matches!(
        load_prefs(&db).await,
        Err(NotifyError::InvalidPrefs(_))
    ));
    db.settings().set(PREFS_KEY, &"not prefs").await.unwrap();
    assert!(matches!(
        load_prefs(&db).await,
        Err(NotifyError::Storage(_))
    ));
}
