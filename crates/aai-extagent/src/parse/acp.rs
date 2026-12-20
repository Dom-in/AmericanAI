//! The messages of an Agent Client Protocol run (see [`crate::acp`]) into
//! events. The conversation itself is driven elsewhere; this only reads what
//! the agent said.

use super::{AgentEvent, LimitNotice, Usage, brief, cut, str_field};
use crate::acp::{ERR_AUTH_REQUIRED, ID_PROMPT, Incoming, RpcError, parse_line};
use serde_json::Value;

pub(super) fn parse(stdout: &str) -> Vec<AgentEvent> {
    let mut r = Reader::default();
    for line in stdout.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match parse_line(line) {
            Some(Incoming::Notification { method, params }) if method == "session/update" => {
                if let Some(u) = params.get("update") {
                    r.update(u);
                }
            }
            Some(Incoming::Response { id, result }) => r.response(&id, result),
            Some(_) => {}
            None => r.push(AgentEvent::Unparsed { line: cut(line) }),
        }
    }
    r.finish()
}

#[derive(Default)]
struct Reader {
    events: Vec<AgentEvent>,
    /// The message being streamed, and its id if the agent gives one.
    message: Option<(Option<String>, String)>,
    /// Cumulative cost of the session as last reported.
    cost_usd: Option<f64>,
    end: Option<AgentEvent>,
}

impl Reader {
    fn push(&mut self, e: AgentEvent) {
        self.flush();
        self.events.push(e);
    }

    fn flush(&mut self) {
        if let Some((_, text)) = self.message.take()
            && !text.trim().is_empty()
        {
            self.events
                .push(AgentEvent::AssistantText { text: cut(&text) });
        }
    }

    fn update(&mut self, u: &Value) {
        match str_field(u, "sessionUpdate") {
            Some("agent_message_chunk") => {
                let Some(text) = u.get("content").and_then(|c| str_field(c, "text")) else {
                    return;
                };
                let id = str_field(u, "messageId").map(str::to_string);
                match &mut self.message {
                    Some((open, so_far)) if *open == id => so_far.push_str(text),
                    _ => {
                        self.flush();
                        self.message = Some((id, text.to_string()));
                    }
                }
            }
            Some("tool_call") => {
                let name = str_field(u, "name")
                    .or_else(|| str_field(u, "kind"))
                    .unwrap_or("other");
                let detail = match u.get("rawInput").filter(|v| !v.is_null()) {
                    Some(input) => brief(Some(input)),
                    None => cut(str_field(u, "title").unwrap_or_default()),
                };
                self.push(AgentEvent::ToolCall {
                    name: cut(name),
                    detail,
                });
                self.diffs(u);
            }
            Some("tool_call_update") => self.diffs(u),
            Some("usage_update") => {
                if let Some(cost) = u.get("cost")
                    && str_field(cost, "currency") == Some("USD")
                    && let Some(amount) = cost.get("amount").and_then(Value::as_f64)
                {
                    self.cost_usd = Some(amount);
                }
            }
            _ => {}
        }
    }

    fn diffs(&mut self, u: &Value) {
        for c in u
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if str_field(c, "type") == Some("diff")
                && let Some(path) = str_field(c, "path")
            {
                let e = AgentEvent::FileChanged { path: cut(path) };
                if !self.events.contains(&e) {
                    self.push(e);
                }
            }
        }
    }

    fn response(&mut self, id: &Value, result: Result<Value, RpcError>) {
        match result {
            Err(e) if e.code == ERR_AUTH_REQUIRED => {
                self.end = Some(AgentEvent::Limit(LimitNotice {
                    category: "authentication_failed".into(),
                    resets_at: None,
                }));
            }
            Err(e) => {
                self.end = Some(AgentEvent::FinalResult {
                    text: cut(&format!("Error {}: {}", e.code, e.message)),
                    is_error: true,
                });
            }
            Ok(r) if id.as_u64() == Some(ID_PROMPT) => self.task_ended(&r),
            Ok(_) => {}
        }
    }

    fn task_ended(&mut self, result: &Value) {
        self.flush();
        let said = self
            .events
            .iter()
            .rev()
            .find_map(|e| match e {
                AgentEvent::AssistantText { text } => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_else(|| "(the agent left no message)".into());
        let why = match str_field(result, "stopReason") {
            Some("end_turn") => None,
            Some("max_tokens") => Some("it reached its token limit".to_string()),
            Some("max_turn_requests") => Some("it reached its limit of model requests".to_string()),
            Some("refusal") => Some("it refused to continue".to_string()),
            Some("cancelled") => Some("it was cancelled".to_string()),
            Some(other) => Some(format!("reason given: {other}")),
            None => Some("it gave no reason".to_string()),
        };
        self.end = Some(AgentEvent::FinalResult {
            is_error: why.is_some(),
            text: match why {
                Some(w) => cut(&format!("The agent stopped before finishing: {w}.\n{said}")),
                None => said,
            },
        });
    }

    fn finish(mut self) -> Vec<AgentEvent> {
        self.flush();
        if let Some(cost) = self.cost_usd {
            self.events.push(AgentEvent::Usage(Usage {
                cost_usd: Some(cost),
                ..Usage::default()
            }));
        }
        self.events.extend(self.end);
        self.events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn update(u: Value) -> String {
        json!({ "jsonrpc": "2.0", "method": "session/update",
                "params": { "sessionId": "s", "update": u } })
        .to_string()
    }

    fn chunk(text: &str) -> String {
        update(json!({ "sessionUpdate": "agent_message_chunk",
                       "content": { "type": "text", "text": text } }))
    }

    fn stop(reason: &str) -> String {
        json!({ "jsonrpc": "2.0", "id": ID_PROMPT, "result": { "stopReason": reason } }).to_string()
    }

    fn text(t: &str) -> AgentEvent {
        AgentEvent::AssistantText { text: t.into() }
    }

    #[test]
    fn chunks_join_tools_split_and_the_last_message_is_the_result() {
        let lines = [
            chunk("Loo"),
            chunk("king"),
            update(
                json!({ "sessionUpdate": "tool_call", "toolCallId": "1", "title": "Edit",
                           "name": "edit", "rawInput": { "p": 1 } }),
            ),
            update(
                json!({ "sessionUpdate": "tool_call_update", "toolCallId": "1",
                           "content": [{ "type": "diff", "path": "a.rs", "newText": "x" }] }),
            ),
            update(
                json!({ "sessionUpdate": "usage_update", "used": 1, "size": 2,
                           "cost": { "amount": 0.5, "currency": "USD" } }),
            ),
            "starting up...".to_string(),
            chunk("All "),
            chunk("done"),
            stop("end_turn"),
        ];
        let want = vec![
            text("Looking"),
            AgentEvent::ToolCall {
                name: "edit".into(),
                detail: r#"{"p":1}"#.into(),
            },
            AgentEvent::FileChanged {
                path: "a.rs".into(),
            },
            AgentEvent::Unparsed {
                line: "starting up...".into(),
            },
            text("All done"),
            AgentEvent::Usage(Usage {
                cost_usd: Some(0.5),
                ..Usage::default()
            }),
            AgentEvent::FinalResult {
                text: "All done".into(),
                is_error: false,
            },
        ];
        assert_eq!(parse(&lines.join("\n")), want);
    }

    #[test]
    fn any_other_end_is_not_a_success() {
        for reason in [
            "max_tokens",
            "max_turn_requests",
            "refusal",
            "cancelled",
            "new_thing",
        ] {
            let events = parse(&stop(reason));
            assert!(
                matches!(
                    events.last(),
                    Some(AgentEvent::FinalResult { is_error: true, .. })
                ),
                "{reason}"
            );
        }
        let events = parse(r#"{"id":1,"error":{"code":-32000,"message":"x"}}"#);
        assert!(
            matches!(events.last(), Some(AgentEvent::Limit(n)) if n.category == "authentication_failed")
        );
        // Output that just stops has no final result.
        assert_eq!(parse(&chunk("half")), vec![text("half")]);
    }
}
