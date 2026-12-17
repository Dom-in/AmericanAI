//! Context fitting: make a conversation fit a smaller context window without
//! losing what matters.
//!
//! When the router falls back to a model with a smaller window than the one
//! the conversation grew up in, something has to give. The rules, in order of
//! importance:
//!
//! 1. The system prompt and the first user message (the instructions) are
//!    always kept. If they do not fit, fitting fails loudly instead of
//!    silently truncating them.
//! 2. The most recent turns are kept; the oldest *middle* turns go first.
//! 3. A tool call is never separated from its tool result: they are dropped
//!    (or kept) together, otherwise providers reject the conversation.
//! 4. One explicit marker message records how many messages were omitted, so
//!    the model knows its view is partial.
//!
//! Everything here is pure: the original request is never mutated.

use aai_gateway::{ChatRequest, ContentPart, Message};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Tunables for [`fit_request`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FitOptions {
    /// How many of the latest messages are never dropped. A tool call/result
    /// pair that straddles this boundary is kept whole.
    pub keep_recent_messages: usize,
}

impl Default for FitOptions {
    fn default() -> Self {
        Self {
            keep_recent_messages: 2,
        }
    }
}

/// Result of fitting. `request` is a new value; the input is untouched.
#[derive(Debug, Clone, PartialEq)]
pub struct FittedRequest {
    pub request: ChatRequest,
    /// Messages removed from the conversation (0 when it already fitted).
    pub omitted_messages: usize,
    /// `ChatRequest::estimate_tokens` of the fitted request.
    pub estimated_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FitError {
    /// Even after dropping every droppable message the request is too large.
    /// The instructions and latest turns are never cut to make it fit.
    #[error(
        "the conversation cannot fit in {budget_tokens} tokens: the system prompt, instructions and latest turns alone need about {minimum_tokens}"
    )]
    CannotFit {
        budget_tokens: u32,
        minimum_tokens: u32,
    },
}

/// The text of the marker message inserted where messages were removed.
pub fn omission_marker(omitted: usize) -> String {
    let noun = if omitted == 1 {
        "message was"
    } else {
        "messages were"
    };
    format!(
        "[Context note: {omitted} earlier {noun} omitted here to fit this model's context window.]"
    )
}

/// Whether `message` is an omission marker produced by this module.
pub fn is_omission_marker(message: &Message) -> bool {
    let text = message.text();
    text.starts_with("[Context note: ") && text.contains("omitted here to fit")
}

/// Produce a copy of `request` whose estimated size is at most
/// `max_input_tokens`, following the module rules. Returns the request
/// unchanged (cloned) when it already fits.
pub fn fit_request(
    request: &ChatRequest,
    max_input_tokens: u32,
    options: FitOptions,
) -> Result<FittedRequest, FitError> {
    let current = request.estimate_tokens();
    if current <= max_input_tokens {
        return Ok(FittedRequest {
            request: request.clone(),
            omitted_messages: 0,
            estimated_tokens: current,
        });
    }

    let droppable = droppable_groups(&request.messages, options);

    // Dropping more groups never makes the request meaningfully larger, so the
    // smallest sufficient number of dropped groups can be found by bisection.
    let build = |groups: usize| build_without(request, &droppable[..groups]);
    let (most_trimmed, most_omitted) = build(droppable.len());
    let minimum_tokens = most_trimmed.estimate_tokens();
    if droppable.is_empty() || minimum_tokens > max_input_tokens {
        return Err(FitError::CannotFit {
            budget_tokens: max_input_tokens,
            minimum_tokens,
        });
    }

    let (mut low, mut high) = (1usize, droppable.len());
    let mut best = (most_trimmed, most_omitted, minimum_tokens);
    while low < high {
        let mid = low + (high - low) / 2;
        let (candidate, omitted) = build(mid);
        let tokens = candidate.estimate_tokens();
        if tokens <= max_input_tokens {
            best = (candidate, omitted, tokens);
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    // `low` may have converged on a count that was never built as `mid`.
    let (candidate, omitted) = build(low);
    let tokens = candidate.estimate_tokens();
    if tokens <= max_input_tokens {
        best = (candidate, omitted, tokens);
    }
    Ok(FittedRequest {
        request: best.0,
        omitted_messages: best.1,
        estimated_tokens: best.2,
    })
}

/// Groups of message indices that may be dropped, oldest first. Each group is
/// either a single message or a tool call together with all of its results.
fn droppable_groups(messages: &[Message], options: FitOptions) -> Vec<Vec<usize>> {
    let n = messages.len();
    let first_user = messages
        .iter()
        .position(|m| m.role == aai_gateway::Role::User);
    let recent_from = n.saturating_sub(options.keep_recent_messages.max(1));

    // Union messages that share a tool-call id.
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for (i, m) in messages.iter().enumerate() {
        for part in &m.content {
            let id = match part {
                ContentPart::ToolCall { id, .. } => id.as_str(),
                ContentPart::ToolResult { call_id, .. } => call_id.as_str(),
                _ => continue,
            };
            match seen.get(id) {
                Some(&other) => {
                    let (a, b) = (find(&mut parent, other), find(&mut parent, i));
                    // Keep the oldest index as the root so groups sort by age.
                    parent[a.max(b)] = a.min(b);
                }
                None => {
                    seen.insert(id, i);
                }
            }
        }
    }

    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut slot_of_root: HashMap<usize, usize> = HashMap::new();
    for i in 0..n {
        let root = find(&mut parent, i);
        let slot = *slot_of_root.entry(root).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[slot].push(i);
    }
    // A group is protected as a whole if any member is protected.
    groups.retain(|g| g.iter().all(|&i| Some(i) != first_user && i < recent_from));
    groups
}

/// Clone `request` without the messages in `dropped`, inserting one marker
/// where the first removed message used to be. Returns the request and the
/// number of messages omitted.
fn build_without(request: &ChatRequest, dropped: &[Vec<usize>]) -> (ChatRequest, usize) {
    let mut remove = vec![false; request.messages.len()];
    let mut omitted = 0usize;
    for &i in dropped.iter().flatten() {
        if !remove[i] {
            remove[i] = true;
            omitted += 1;
        }
    }
    let mut messages = Vec::with_capacity(request.messages.len() - omitted + 1);
    let mut marker_placed = false;
    for (i, m) in request.messages.iter().enumerate() {
        if remove[i] {
            if !marker_placed {
                messages.push(Message::user(omission_marker(omitted)));
                marker_placed = true;
            }
        } else {
            messages.push(m.clone());
        }
    }
    (
        ChatRequest {
            messages,
            ..request.clone()
        },
        omitted,
    )
}

#[cfg(test)]
mod tests {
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
}
