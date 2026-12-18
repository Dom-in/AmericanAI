use super::*;
use aai_gateway::Role;

fn tool_call(id: &str) -> Message {
    Message {
        role: Role::Assistant,
        content: vec![ContentPart::ToolCall {
            id: id.into(),
            name: "read_file".into(),
            arguments: serde_json::json!({"path": "a".repeat(200)}),
        }],
    }
}

/// system + instructions + `turns` alternating filler messages + final question.
fn conversation(turns: usize) -> ChatRequest {
    let mut messages = vec![Message::user(format!("INSTRUCTIONS {}", "i".repeat(400)))];
    for t in 0..turns {
        let body = format!("turn-{t} {}", "x".repeat(400));
        messages.push(if t % 2 == 0 {
            Message::assistant(body)
        } else {
            Message::user(body)
        });
    }
    messages.push(Message::user("FINAL QUESTION"));
    ChatRequest {
        system: Some(format!("SYSTEM {}", "s".repeat(200))),
        messages,
        ..Default::default()
    }
}

fn markers(req: &ChatRequest) -> Vec<&Message> {
    req.messages
        .iter()
        .filter(|m| is_omission_marker(m))
        .collect()
}

#[test]
fn a_request_that_fits_is_returned_unchanged() {
    let req = conversation(4);
    let fitted = fit_request(&req, req.estimate_tokens(), FitOptions::default()).unwrap();
    assert_eq!(fitted.request, req);
    assert_eq!(fitted.omitted_messages, 0);
}

#[test]
fn oldest_middle_turns_are_dropped_first_and_the_ends_survive() {
    let req = conversation(20);
    let original = req.clone();
    let budget = req.estimate_tokens() / 2;
    let fitted = fit_request(&req, budget, FitOptions::default()).unwrap();

    assert_eq!(req, original, "the original request must not be mutated");
    assert!(fitted.estimated_tokens <= budget);
    assert_eq!(fitted.estimated_tokens, fitted.request.estimate_tokens());
    assert_eq!(
        fitted.request.system, req.system,
        "system prompt is kept verbatim"
    );
    assert_eq!(
        fitted.request.messages[0], req.messages[0],
        "instructions are kept verbatim"
    );
    assert_eq!(
        fitted.request.messages.last(),
        req.messages.last(),
        "latest turn is kept"
    );
    assert!(fitted.omitted_messages > 0);

    // Exactly one marker, directly after the instructions, stating the count.
    let m = markers(&fitted.request);
    assert_eq!(m.len(), 1);
    assert!(is_omission_marker(&fitted.request.messages[1]));
    assert!(
        m[0].text()
            .contains(&format!("{} earlier", fitted.omitted_messages))
    );
    assert_eq!(
        fitted.request.messages.len(),
        req.messages.len() - fitted.omitted_messages + 1
    );

    // What survives after the marker is a contiguous suffix: only the oldest went.
    let kept_tail = &fitted.request.messages[2..];
    assert_eq!(
        kept_tail,
        &req.messages[req.messages.len() - kept_tail.len()..]
    );
}

#[test]
fn it_drops_no_more_than_necessary() {
    let req = conversation(20);
    let budget = req.estimate_tokens() - 10; // one filler message is ~100 tokens
    let fitted = fit_request(&req, budget, FitOptions::default()).unwrap();
    assert_eq!(fitted.omitted_messages, 1);
    assert!(
        fitted
            .request
            .messages
            .iter()
            .all(|m| !m.text().starts_with("turn-0 "))
    );
    assert!(
        fitted
            .request
            .messages
            .iter()
            .any(|m| m.text().starts_with("turn-1 "))
    );
}

#[test]
fn tool_calls_and_results_are_dropped_as_a_pair() {
    let mut req = conversation(0);
    let last = req.messages.pop().unwrap();
    for i in 0..6 {
        let id = format!("call-{i}");
        req.messages.push(tool_call(&id));
        req.messages
            .push(Message::tool_result(&id, "r".repeat(300), false));
        req.messages
            .push(Message::assistant(format!("note-{i} {}", "n".repeat(100))));
    }
    req.messages.push(last);

    for divisor in [2u32, 3, 4] {
        let budget = req.estimate_tokens() * (divisor - 1) / divisor;
        let fitted = fit_request(&req, budget, FitOptions::default()).unwrap();
        let mut calls = std::collections::HashSet::new();
        let mut results = std::collections::HashSet::new();
        for part in fitted.request.messages.iter().flat_map(|m| &m.content) {
            match part {
                ContentPart::ToolCall { id, .. } => {
                    calls.insert(id.clone());
                }
                ContentPart::ToolResult { call_id, .. } => {
                    results.insert(call_id.clone());
                }
                _ => {}
            }
        }
        assert_eq!(
            calls, results,
            "every surviving call must keep its result and vice versa"
        );
        assert!(calls.len() < 6, "some pairs must have been dropped");
    }
}

#[test]
fn a_pair_straddling_the_recent_boundary_is_kept_whole() {
    let mut req = conversation(10);
    req.messages.pop();
    req.messages.push(tool_call("late"));
    req.messages
        .push(Message::tool_result("late", "result", false));
    // Only the tool result is inside the protected tail; its call must stay too.
    let fitted = fit_request(
        &req,
        req.estimate_tokens() / 2,
        FitOptions {
            keep_recent_messages: 1,
        },
    )
    .unwrap();
    let n = fitted.request.messages.len();
    assert_eq!(fitted.request.messages[n - 2], tool_call("late"));
    assert_eq!(fitted.request.messages[n - 1].role, Role::Tool);
}

#[test]
fn it_refuses_rather_than_truncating_the_instructions() {
    let mut req = conversation(6);
    req.messages[0] = Message::user(format!("INSTRUCTIONS {}", "i".repeat(40_000)));
    let err = fit_request(&req, 2_000, FitOptions::default()).unwrap_err();
    match err {
        FitError::CannotFit {
            budget_tokens,
            minimum_tokens,
        } => {
            assert_eq!(budget_tokens, 2_000);
            assert!(minimum_tokens > 10_000);
        }
    }
    assert!(err.to_string().contains("cannot fit"));
}

#[test]
fn a_conversation_with_nothing_droppable_cannot_be_fitted() {
    let req = ChatRequest {
        messages: vec![Message::user("x".repeat(4_000))],
        ..Default::default()
    };
    assert!(matches!(
        fit_request(&req, 100, FitOptions::default()),
        Err(FitError::CannotFit { .. })
    ));
}

#[test]
fn keep_recent_messages_is_respected() {
    let req = conversation(20);
    let fitted = fit_request(
        &req,
        600,
        FitOptions {
            keep_recent_messages: 4,
        },
    )
    .unwrap();
    let n = req.messages.len();
    let m = fitted.request.messages.len();
    assert_eq!(&fitted.request.messages[m - 4..], &req.messages[n - 4..]);
}

#[test]
fn marker_grammar() {
    assert!(omission_marker(1).contains("1 earlier message was"));
    assert!(omission_marker(3).contains("3 earlier messages were"));
}
