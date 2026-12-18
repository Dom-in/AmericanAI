//! The privacy rules of the presence builder.

use aai_presence::{
    BUTTON_LABEL, BUTTON_URL, DetailLevel, Focus, LARGE_IMAGE_KEY, MAX_TEXT_CHARS,
    PresenceSettings, PresenceState, build_activity, sanitize_company_name,
    sanitize_repository_name,
};
use serde_json::Value;
use std::collections::BTreeSet;

fn settings(detail: DetailLevel, time: bool, button: bool) -> PresenceSettings {
    PresenceSettings {
        enabled: true,
        detail,
        show_elapsed_time: time,
        show_button: button,
    }
}

fn all_settings() -> Vec<PresenceSettings> {
    let mut out = Vec::new();
    for detail in [DetailLevel::Basic, DetailLevel::Detailed] {
        for time in [false, true] {
            for button in [false, true] {
                out.push(settings(detail, time, button));
            }
        }
    }
    out
}

fn all_states(company: Option<&str>, repo: Option<&str>) -> Vec<PresenceState> {
    let mut out = Vec::new();
    for locked in [false, true] {
        for stopped in [false, true] {
            for working in [0, 1, 7] {
                for focus in std::iter::once(None).chain(Focus::ALL.map(Some)) {
                    out.push(PresenceState {
                        locked,
                        stopped,
                        company: company.map(str::to_owned),
                        working_employees: working,
                        focus,
                        repository: repo.map(str::to_owned),
                        session_started: Some(1_766_000_000),
                    });
                }
            }
        }
    }
    out
}

/// Every string anywhere in the JSON.
fn strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

/// Every key anywhere in the JSON.
fn keys(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Array(a) => a.iter().for_each(|x| keys(x, out)),
        Value::Object(o) => o.iter().for_each(|(k, x)| {
            out.insert(k.clone());
            keys(x, out);
        }),
        _ => {}
    }
}

/// The only strings the builder may emit, apart from the sanitised names.
fn fixed_phrase(s: &str) -> bool {
    let fixed = [
        "Using AmericanAI",
        "Running an AI company",
        "Work paused",
        "Paused",
        "Idle",
        "AmericanAI",
        LARGE_IMAGE_KEY,
        "working",
        "idle",
        BUTTON_LABEL,
        BUTTON_URL,
        "1 employee working",
        "7 employees working",
    ];
    fixed.contains(&s) || Focus::ALL.iter().any(|f| s == f.phrase())
}

#[test]
fn only_known_fields_and_fixed_phrases_are_ever_emitted() {
    let allowed_keys: BTreeSet<String> = [
        "type",
        "details",
        "state",
        "timestamps",
        "start",
        "assets",
        "large_image",
        "large_text",
        "small_image",
        "small_text",
        "buttons",
        "label",
        "url",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let company = "Acme Robotics";
    let repo = "AmericasM";
    for s in all_settings() {
        for state in all_states(Some(company), Some(&format!("Vonsek/{repo}"))) {
            let activity = build_activity(&state, &s).expect("enabled");
            let json = serde_json::to_value(&activity).unwrap();
            let mut found = BTreeSet::new();
            keys(&json, &mut found);
            assert!(found.is_subset(&allowed_keys), "{found:?}");

            let mut texts = Vec::new();
            strings(&json, &mut texts);
            for t in texts {
                let named = s.detail == DetailLevel::Detailed && !state.locked;
                let ok = fixed_phrase(&t)
                    || (named
                        && (t == format!("Running {company}")
                            || Focus::ALL
                                .iter()
                                .any(|f| t == format!("{} on {repo}", f.phrase()))));
                assert!(ok, "unexpected text {t:?} for {state:?} {s:?}");
            }
        }
    }
}

#[test]
fn basic_never_names_the_company_or_repository() {
    for s in all_settings()
        .into_iter()
        .filter(|s| s.detail == DetailLevel::Basic)
    {
        for state in all_states(Some("Acme Robotics"), Some("Vonsek/AmericasM")) {
            let json = serde_json::to_string(&build_activity(&state, &s)).unwrap();
            assert!(!json.contains("Acme"), "{json}");
            assert!(!json.contains("AmericasM"), "{json}");
            assert!(!json.contains("Vonsek"), "{json}");
        }
    }
}

#[test]
fn locked_says_nothing_about_the_work_at_any_level() {
    for s in all_settings() {
        for state in all_states(Some("Acme Robotics"), Some("AmericasM"))
            .into_iter()
            .filter(|st| st.locked)
        {
            let a = build_activity(&state, &s).unwrap();
            assert_eq!(a.details.as_deref(), Some("Using AmericanAI"));
            assert_eq!(a.state, None);
            assert_eq!(a.assets.small_image, None);
            let json = serde_json::to_string(&a).unwrap();
            assert!(!json.contains("Acme") && !json.contains("AmericasM"));
            assert!(!json.contains("employee"));
        }
    }
}

#[test]
fn paths_urls_and_secrets_in_names_never_reach_discord() {
    let bad_companies = [
        r"C:\Users\owner\secret-project",
        "/home/owner/secret",
        "https://example.com/token?key=sk-live-123",
        "owner@example.com",
    ];
    let bad_repos = [
        r"C:\Users\owner\Desktop\secret-repo",
        "C:/Users/owner/secret-repo",
        "/home/owner/secret-repo",
        "~/code/secret-repo",
        "./secret-repo",
        "repo with spaces",
        "name?token=abc",
        "",
    ];
    for company in bad_companies {
        for repo in bad_repos {
            for state in all_states(Some(company), Some(repo)) {
                let s = settings(DetailLevel::Detailed, true, true);
                let json = serde_json::to_string(&build_activity(&state, &s)).unwrap();
                for needle in [
                    "secret", "Users", "home", "token", "sk-live", "example", "spaces",
                ] {
                    assert!(!json.contains(needle), "{needle} leaked: {json}");
                }
            }
        }
    }
}

#[test]
fn repository_names_are_reduced_to_the_plain_name() {
    assert_eq!(
        sanitize_repository_name("AmericasM").as_deref(),
        Some("AmericasM")
    );
    assert_eq!(
        sanitize_repository_name("Vonsek/AmericasM").as_deref(),
        Some("AmericasM")
    );
    assert_eq!(
        sanitize_repository_name("https://github.com/Vonsek/AmericasM.git").as_deref(),
        Some("AmericasM")
    );
    assert_eq!(
        sanitize_repository_name("git@github.com:Vonsek/AmericasM.git").as_deref(),
        Some("AmericasM")
    );
    assert_eq!(sanitize_repository_name(r"C:\src\AmericasM"), None);
    assert_eq!(sanitize_repository_name(".."), None);
    assert_eq!(
        sanitize_company_name("  Acme \n Robotics ").as_deref(),
        Some("Acme Robotics")
    );
    assert_eq!(sanitize_company_name("   "), None);
}

#[test]
fn detailed_shows_the_company_and_focus() {
    let state = PresenceState {
        company: Some("Acme Robotics".into()),
        working_employees: 3,
        focus: Some(Focus::FixingCi),
        repository: Some("Vonsek/AmericasM".into()),
        session_started: Some(1_766_000_000),
        ..PresenceState::default()
    };
    let a = build_activity(&state, &settings(DetailLevel::Detailed, true, true)).unwrap();
    assert_eq!(a.details.as_deref(), Some("Running Acme Robotics"));
    assert_eq!(a.state.as_deref(), Some("Fixing CI on AmericasM"));
    assert_eq!(a.assets.small_image.as_deref(), Some("working"));
    assert_eq!(a.assets.small_text.as_deref(), Some("3 employees working"));
    assert_eq!(a.timestamps.map(|t| t.start), Some(1_766_000_000));

    let b = build_activity(&state, &settings(DetailLevel::Basic, false, false)).unwrap();
    assert_eq!(b.details.as_deref(), Some("Running an AI company"));
    assert_eq!(b.state.as_deref(), Some("3 employees working"));
    assert!(b.timestamps.is_none());
    assert!(b.buttons.is_empty());
}

#[test]
fn idle_paused_and_no_company() {
    let s = PresenceSettings::default();
    let idle = PresenceState {
        company: Some("Acme".into()),
        ..PresenceState::default()
    };
    let a = build_activity(&idle, &s).unwrap();
    assert_eq!(a.state.as_deref(), Some("Idle"));
    assert_eq!(a.assets.small_image.as_deref(), Some("idle"));

    let paused = PresenceState {
        stopped: true,
        working_employees: 4,
        ..idle.clone()
    };
    let a = build_activity(&paused, &s).unwrap();
    assert_eq!(a.state.as_deref(), Some("Work paused"));

    let a = build_activity(&PresenceState::default(), &s).unwrap();
    assert_eq!(a.details.as_deref(), Some("Using AmericanAI"));
    assert_eq!(a.state, None);
}

#[test]
fn disabled_builds_nothing() {
    let s = PresenceSettings {
        enabled: false,
        ..PresenceSettings::default()
    };
    assert!(build_activity(&PresenceState::default(), &s).is_none());
}

#[test]
fn long_names_are_cut_to_discords_limits() {
    let state = PresenceState {
        company: Some("Ü".repeat(500)),
        working_employees: 1,
        focus: Some(Focus::Feature),
        repository: Some("r".repeat(300)),
        ..PresenceState::default()
    };
    let a = build_activity(&state, &settings(DetailLevel::Detailed, true, true)).unwrap();
    for t in [a.details.unwrap(), a.state.unwrap()] {
        assert!(t.encode_utf16().count() <= MAX_TEXT_CHARS, "{t}");
        assert!(t.chars().count() >= 2);
    }
    assert!(BUTTON_LABEL.chars().count() <= 32);
}
