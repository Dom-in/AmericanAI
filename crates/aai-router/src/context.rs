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
#[path = "context_tests.rs"]
mod tests;
