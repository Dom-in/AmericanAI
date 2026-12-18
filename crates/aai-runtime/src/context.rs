//! Context reconstruction.
//!
//! The request sent to a model is rebuilt from persisted state on every step.
//! The system prompt carries what must never be lost (identity, objective,
//! structured progress notes, the latest handover report). The transcript is
//! then fitted into whatever room the current model has, oldest turns first.

use crate::handover::HandoverReport;
use crate::state::Run;
use aai_gateway::{ChatRequest, ContentPart, Message, Role, ToolSpec};

#[derive(Debug, Clone, Copy)]
pub struct ContextBudget {
    /// Tokens kept free for the model's reply.
    pub reserve_output: u32,
    /// Used when the model's context window is unknown.
    pub default_window: u32,
}

impl Default for ContextBudget {
    fn default() -> Self {
        Self {
            reserve_output: 4_096,
            default_window: 32_000,
        }
    }
}

pub(crate) const PROGRESS_TOOL: &str = "record_progress";
pub(crate) const BLOCKER_TOOL: &str = "report_blocker";

/// Tools the runtime itself provides to every tool-capable run.
pub(crate) fn builtin_tools() -> Vec<ToolSpec> {
    let strings = serde_json::json!({"type": "array", "items": {"type": "string"}});
    vec![
        ToolSpec {
            name: PROGRESS_TOOL.into(),
            description: "Save your working notes to persistent state. Call this after each meaningful step. \
                          These notes survive interruptions and model changes; anything not recorded may be lost."
                .into(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "activity": {"type": "string", "enum": ["planning", "researching", "working", "coding", "testing", "reviewing"]},
                    "completed": strings, "decisions": strings, "findings": strings,
                    "pending": {"type": "array", "items": {"type": "string"}, "description": "Replaces the list of remaining operations."},
                    "next_action": {"type": "string"}
                }
            }),
        },
        ToolSpec {
            name: BLOCKER_TOOL.into(),
            description: "Report that you cannot continue without help or a decision. Stops the run and notifies your manager.".into(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {"reason": {"type": "string"}, "needs": {"type": "string", "description": "What would unblock you."}},
                "required": ["reason"]
            }),
        },
    ]
}

fn system_prompt(run: &Run, handover: Option<&HandoverReport>) -> String {
    let id = &run.state.identity;
    let mut s = format!("You are {}, {}.\n", id.name, id.title);
    if !id.instructions.trim().is_empty() {
        s.push_str(id.instructions.trim());
        s.push('\n');
    }
    s.push_str(&format!("\n## Objective\n{}\n", run.objective));
    let n = &run.state.notes;
    if !n.is_empty() {
        s.push_str("\n## Your recorded progress (persistent state)\n");
        for (title, items) in [
            ("Completed", &n.completed),
            ("Decisions", &n.decisions),
            ("Findings", &n.findings),
            ("Files modified", &n.files_modified),
            ("Blockers", &n.blockers),
            ("Pending", &n.pending),
        ] {
            if !items.is_empty() {
                s.push_str(&format!("{title}:\n"));
                for i in items {
                    s.push_str(&format!("- {i}\n"));
                }
            }
        }
        if let Some(a) = &n.next_action {
            s.push_str(&format!("Next action: {a}\n"));
        }
    }
    if let Some(h) = handover {
        s.push('\n');
        s.push_str(&h.to_prompt());
    }
    s
}

fn tokens(m: &Message) -> u32 {
    let chars: usize = m
        .content
        .iter()
        .map(|p| match p {
            ContentPart::Text { text } => text.len(),
            ContentPart::Image { .. } => 4000,
            ContentPart::ToolCall {
                name, arguments, ..
            } => name.len() + arguments.to_string().len(),
            ContentPart::ToolResult { content, .. } => content.len(),
        })
        .sum();
    (chars / 4) as u32 + 4
}

/// Split the transcript into units that must be kept or dropped together:
/// an assistant message with tool calls stays with the tool results after it.
fn units(messages: &[Message]) -> Vec<Vec<Message>> {
    let mut out: Vec<Vec<Message>> = Vec::new();
    for m in messages {
        let attach =
            m.role == Role::Tool && out.last().is_some_and(|u| u[0].role == Role::Assistant);
        if attach {
            if let Some(u) = out.last_mut() {
                u.push(m.clone());
            }
        } else {
            out.push(vec![m.clone()]);
        }
    }
    out
}

/// Rebuild the request for the current model.
///
/// Returns the request and how many transcript messages were left out.
/// The first message (the initial instruction) is always kept.
pub fn build_request(
    run: &Run,
    transcript: &[Message],
    tools: Vec<ToolSpec>,
    handover: Option<&HandoverReport>,
    budget: ContextBudget,
) -> (ChatRequest, usize) {
    let window = run
        .state
        .current_model
        .as_ref()
        .and_then(|m| m.context_window)
        .unwrap_or(budget.default_window);
    let mut req = ChatRequest {
        model: run
            .state
            .current_model
            .as_ref()
            .map(|m| m.model_id.clone())
            .unwrap_or_default(),
        system: Some(system_prompt(run, handover)),
        messages: vec![],
        tools,
        max_tokens: None,
        temperature: None,
        json_schema: None,
    };
    let fixed = req.estimate_tokens() + budget.reserve_output.min(window / 4);
    let room = window.saturating_sub(fixed);

    let units = units(transcript);
    let Some((first, rest)) = units.split_first() else {
        return (req, 0);
    };
    let mut used: u32 = first.iter().map(tokens).sum();
    // Keep the newest units that fit.
    let mut keep_from = rest.len();
    for (i, u) in rest.iter().enumerate().rev() {
        let t: u32 = u.iter().map(tokens).sum();
        if used + t > room {
            break;
        }
        used += t;
        keep_from = i;
    }
    let omitted: usize = rest[..keep_from].iter().map(Vec::len).sum();
    req.messages.extend(first.iter().cloned());
    if omitted > 0 {
        req.messages.push(Message::assistant(format!(
            "[{omitted} earlier messages are not shown to fit this model's context. \
             The recorded progress in the system prompt summarises that work.]"
        )));
    }
    for u in &rest[keep_from..] {
        req.messages.extend(u.iter().cloned());
    }
    (req, omitted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ModelRef;
    use crate::state::{AgentIdentity, RunState};
    use crate::status::AgentStatus;
    use aai_core::id::*;

    fn run(window: Option<u32>) -> Run {
        Run {
            id: RunId::new(),
            employee_id: EmployeeId::new(),
            company_id: None,
            task_id: None,
            status: AgentStatus::Working,
            objective: "Ship the parser".into(),
            state: RunState {
                identity: AgentIdentity {
                    name: "Ada".into(),
                    title: "Rust Developer".into(),
                    instructions: "Write tests first.".into(),
                },
                current_model: Some(ModelRef {
                    account_id: AccountId::new(),
                    model_id: "m".into(),
                    provider: "Mock".into(),
                    context_window: window,
                }),
                ..Default::default()
            },
            created_at: aai_core::now(),
            updated_at: aai_core::now(),
            finished_at: None,
        }
    }

    fn tool_turn(i: usize, size: usize) -> Vec<Message> {
        vec![
            Message {
                role: Role::Assistant,
                content: vec![ContentPart::ToolCall {
                    id: format!("c{i}"),
                    name: "read".into(),
                    arguments: serde_json::json!({"i": i}),
                }],
            },
            Message::tool_result(format!("c{i}"), "x".repeat(size), false),
        ]
    }

    #[test]
    fn everything_fits_in_a_large_window() {
        let r = run(Some(200_000));
        let mut t = vec![Message::user("Begin.")];
        for i in 0..5 {
            t.extend(tool_turn(i, 400));
        }
        let (req, omitted) = build_request(&r, &t, vec![], None, ContextBudget::default());
        assert_eq!(omitted, 0);
        assert_eq!(req.messages, t);
        let sys = req.system.unwrap();
        assert!(
            sys.contains("Ada")
                && sys.contains("Ship the parser")
                && sys.contains("Write tests first.")
        );
    }

    #[test]
    fn small_window_drops_oldest_turns_but_keeps_instruction_and_tool_pairs() {
        let r = run(Some(2_000));
        let mut t = vec![Message::user("Begin.")];
        for i in 0..10 {
            t.extend(tool_turn(i, 1_200)); // ~300 tokens each
        }
        let (req, omitted) = build_request(&r, &t, vec![], None, ContextBudget::default());
        assert!(
            omitted > 0 && omitted % 2 == 0,
            "tool call and result are dropped together"
        );
        assert_eq!(req.messages[0], t[0], "initial instruction is always kept");
        assert!(
            req.messages[1]
                .text()
                .contains("earlier messages are not shown")
        );
        assert_eq!(req.messages.last(), t.last(), "most recent turn is kept");
        // Every tool result still has its call immediately before it.
        for (i, m) in req.messages.iter().enumerate() {
            if m.role == Role::Tool {
                assert!(matches!(
                    req.messages[i - 1].content[0],
                    ContentPart::ToolCall { .. }
                ));
            }
        }
        assert!(req.estimate_tokens() <= 2_000);
    }

    #[test]
    fn notes_and_handover_are_in_the_system_prompt_regardless_of_trimming() {
        let mut r = run(Some(1_200));
        r.state.notes.decisions.push("Use nom for parsing".into());
        r.state.notes.next_action = Some("Write the tokenizer tests".into());
        let h = HandoverReport::build(
            &r,
            crate::HandoverReason::UsageLimit {
                detail: "quota".into(),
            },
            &[],
            40,
        );
        let mut t = vec![Message::user("Begin.")];
        for i in 0..20 {
            t.extend(tool_turn(i, 1_000));
        }
        let (req, omitted) = build_request(&r, &t, vec![], Some(&h), ContextBudget::default());
        assert!(omitted > 30);
        let sys = req.system.unwrap();
        assert!(sys.contains("Use nom for parsing"));
        assert!(sys.contains("Write the tokenizer tests"));
        assert!(sys.contains("Handover report") && sys.contains("usage limit reached"));
    }
}
