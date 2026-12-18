//! Context-window checks and context fitting.

use super::*;

fn long_request() -> RoutingRequest {
    let mut messages = vec![Message::user("instructions")];
    for i in 0..40 {
        messages.push(Message::assistant(format!("{i} {}", "x".repeat(400))));
    }
    messages.push(Message::user("latest question"));
    RoutingRequest::new(
        ChatRequest {
            messages,
            max_tokens: Some(100),
            ..Default::default()
        },
        "research",
    )
}

#[test]
fn a_known_window_must_hold_the_request_or_a_trimmed_version_of_it() {
    let a = account(ProviderKind::Custom, "A");
    let req = long_request();
    let needed = req.requirements(false).min_context_tokens;
    assert!(needed > 4_000);
    let snap = snapshot(
        vec![a.clone()],
        vec![
            with_window(model(&a, "big"), needed),
            with_window(model(&a, "medium"), needed / 2),
            with_window(model(&a, "tiny"), 110),
            model(&a, "unknown-window"),
        ],
    );

    let sel = select(&req, &snap);
    // "medium" can serve a trimmed conversation, so it stays - but last.
    assert_eq!(ids(&sel).last(), Some(&"medium"));
    let medium = sel.candidates.last().unwrap();
    assert!(medium.needs_context_fitting);
    assert!(medium.reasons.iter().any(|r| r.contains("trimmed")));
    assert!(
        sel.candidates
            .iter()
            .filter(|c| c.model_id != "medium")
            .all(|c| !c.needs_context_fitting)
    );
    assert_eq!(sel.candidates.len(), 3, "an unknown window is allowed");
    // "tiny" cannot even hold the instructions plus the latest turn.
    assert_eq!(
        reason_of(&sel, "tiny"),
        &ExclusionReason::ContextTooSmall {
            window: 110,
            needed
        }
    );

    // With fitting disallowed the medium model is excluded as well.
    let mut strict = req.clone();
    strict.allow_context_fitting = false;
    let sel = select(&strict, &snap);
    assert_eq!(sel.candidates.len(), 2);
    assert!(matches!(
        reason_of(&sel, "medium"),
        ExclusionReason::ContextTooSmall { .. }
    ));

    // An explicit minimum window cannot be satisfied by trimming.
    let mut explicit = req.clone();
    explicit.min_context_tokens = Some(needed);
    let sel = select(&explicit, &snap);
    assert!(matches!(
        reason_of(&sel, "medium"),
        ExclusionReason::ContextTooSmall { .. }
    ));
}
