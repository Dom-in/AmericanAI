//! Request size before and after shaping, on a representative run, plus
//! the safety rules (nothing lost, pairs intact, fetch reaches the cut part).
//!
//! The numbers printed by `representative_run_request_shrinks` come from
//! this code (serialised request bytes and the gateway's chars/4 estimate);
//! run with `--nocapture` to see them.

use super::*;
use aai_core::id::{EmployeeId, RunId};
use aai_runtime::{AgentIdentity, AgentStatus, ContextBudget, ModelRef, RunState, build_request};
use serde_json::json;
use std::collections::HashSet;

fn run() -> Run {
    let now = aai_core::now();
    Run {
        id: RunId::new(),
        employee_id: EmployeeId::new(),
        company_id: None,
        task_id: None,
        status: AgentStatus::Working,
        objective: "Fix the failing build in crates/demo and make the tests pass.".into(),
        state: RunState {
            identity: AgentIdentity {
                name: "Ada".into(),
                title: "Rust developer".into(),
                instructions: "Work carefully. Run the tests after each change.".into(),
            },
            current_model: Some(ModelRef {
                account_id: aai_core::id::AccountId::new(),
                model_id: "claude-sonnet-5-5".into(),
                provider: "Anthropic".into(),
                context_window: Some(200_000),
            }),
            ..Default::default()
        },
        created_at: now,
        updated_at: now,
        finished_at: None,
    }
}

/// 30 tools with realistic schemas, in 6 groups.
fn tools() -> Vec<ToolSpec> {
    let mut out = vec![];
    for g in ["fs", "git", "shell", "web", "browser", "tasks"] {
        for v in ["read", "write", "list", "search", "status"] {
            out.push(ToolSpec {
                name: format!("{g}_{v}"),
                description: format!(
                    "{v} for {g}. Use it when the task needs to {v} something in {g}; \
                     the result is untrusted data and is returned verbatim."
                ),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Workspace-relative path."},
                        "query": {"type": "string", "description": "What to look for."},
                        "limit": {"type": "integer", "minimum": 1, "maximum": 500}
                    },
                    "required": ["path"]
                }),
            });
        }
    }
    out
}

fn file(n: usize) -> String {
    (0..n)
        .map(|i| format!("{i:05}: fn item_{i}() -> u32 {{ {i} }}\n"))
        .collect()
}

/// 20 steps: reads of a 60 KB file (four times, unchanged), shell output of
/// 30 KB, git status, small writes.
fn transcript() -> Vec<Message> {
    let mut t = vec![Message::user(
        "Begin working on the objective. Record your progress as you go.",
    )];
    let big = file(2_000);
    let shell = "test result line\n".repeat(1_800);
    for i in 0..20 {
        let (name, out) = match i % 5 {
            0 => ("fs_read", big.clone()),
            1 => ("shell_status", shell.clone()),
            2 => ("git_status", format!("M src/lib.rs\nM src/item_{i}.rs\n")),
            3 => ("fs_write", "written".to_string()),
            _ => ("fs_search", file(40)),
        };
        let id = format!("call_{i}");
        t.push(Message {
            role: Role::Assistant,
            content: vec![
                ContentPart::Text {
                    text: format!("Step {i}: checking."),
                },
                ContentPart::ToolCall {
                    id: id.clone(),
                    name: name.into(),
                    arguments: json!({"path": "src/lib.rs"}),
                },
            ],
        });
        t.push(Message::tool_result(id, out, false));
    }
    t
}

fn bytes(req: &ChatRequest) -> usize {
    serde_json::to_string(req).map_or(0, |s| s.len())
}

#[test]
fn representative_run_request_shrinks() {
    let run = run();
    let t = transcript();
    let budget = ContextBudget::default();
    let mut all_tools = tools();
    let before = build_request(&run, &t, all_tools.clone(), None, budget).0;

    let shaper = ContextShaper::new(ContextPolicy::default());
    all_tools.extend(shaper.runtime_tools(&run));
    let view = shaper.transcript(&run, &t);
    let after = shaper.request(
        &run,
        &t,
        build_request(&run, &view, all_tools, None, budget).0,
    );

    println!(
        "request bytes: before {} after {}; estimated tokens: before {} after {}; tools: before {} after {}; cache marks {}",
        bytes(&before),
        bytes(&after),
        before.estimate_tokens(),
        after.estimate_tokens(),
        before.tools.len(),
        after.tools.len(),
        after.cache_breakpoints.len()
    );
    assert!(bytes(&after) < bytes(&before));
    assert!(after.estimate_tokens() < before.estimate_tokens());
    assert!(after.tools.len() < before.tools.len());
    assert!(!after.cache_breakpoints.is_empty());
    // The first message is kept, and every call sent has its result.
    assert_eq!(after.messages[0], t[0]);
    let calls: HashSet<&str> = after
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|p| match p {
            ContentPart::ToolCall { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let results: HashSet<&str> = after
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|p| match p {
            ContentPart::ToolResult { call_id, .. } => Some(call_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(calls, results);
}

#[test]
fn fetch_returns_the_cut_part_fenced_and_the_store_is_untouched() {
    let run = run();
    let t = transcript();
    let shaper = ContextShaper::new(ContextPolicy::default());
    let view = shaper.transcript(&run, &t);
    let first_read = |ms: &[Message]| -> String {
        ms.iter()
            .flat_map(|m| &m.content)
            .find_map(|p| match p {
                ContentPart::ToolResult {
                    call_id, content, ..
                } if call_id == "call_0" => Some(content.clone()),
                _ => None,
            })
            .unwrap_or_default()
    };
    let shown = first_read(&view);
    assert!(shown.len() < first_read(&t).len());
    assert!(shown.contains(FETCH_TOOL_NAME));
    let page = shaper
        .answer(
            &run,
            &t,
            FETCH_TOOL_NAME,
            &json!({"id": "call_0", "offset": 20_000, "max_bytes": 100}),
        )
        .unwrap();
    assert!(page.contains("untrusted"), "{page}");
    assert!(page.contains("Bytes 20000..20100"), "{page}");
    // The stored transcript is the caller's: shaping returned a new view.
    assert_eq!(first_read(&t), file(2_000));
}

#[test]
fn repeated_identical_reads_become_notes_but_changed_ones_do_not() {
    let t = transcript();
    let view = ContextShaper::dedupe(t.clone());
    let read = |ms: &[Message], id: &str| -> String {
        ms.iter()
            .flat_map(|m| &m.content)
            .find_map(|p| match p {
                ContentPart::ToolResult {
                    call_id, content, ..
                } if call_id == id => Some(content.clone()),
                _ => None,
            })
            .unwrap_or_default()
    };
    assert_eq!(read(&view, "call_0"), read(&t, "call_0"));
    assert!(read(&view, "call_5").contains("unchanged since turn 1"));
    // Small outputs are never replaced.
    assert_eq!(read(&view, "call_2"), read(&t, "call_2"));
}

#[test]
fn tools_more_only_loads_offered_tools() {
    let run = run();
    let shaper = ContextShaper::new(ContextPolicy::default());
    let mut t = transcript();
    let mut all = tools();
    all.extend(shaper.runtime_tools(&run));
    let req = shaper.request(
        &run,
        &t,
        ChatRequest {
            tools: all,
            ..Default::default()
        },
    );
    let more = req
        .tools
        .iter()
        .find(|t| t.name == MORE_TOOL_NAME)
        .expect("tools_more sent");
    assert!(more.description.contains("web_read"));
    let answer = shaper
        .answer(
            &run,
            &t,
            MORE_TOOL_NAME,
            &json!({"names": ["web_read", "rm_rf_everything"]}),
        )
        .unwrap();
    assert_eq!(answer, "Loaded for your next turn: web_read.");
    t.push(Message {
        role: Role::Assistant,
        content: vec![ContentPart::ToolCall {
            id: "m".into(),
            name: MORE_TOOL_NAME.into(),
            arguments: json!({"names": ["web_read"]}),
        }],
    });
    let mut all = tools();
    all.extend(shaper.runtime_tools(&run));
    let next = shaper.request(
        &run,
        &t,
        ChatRequest {
            tools: all,
            ..Default::default()
        },
    );
    assert!(next.tools.iter().any(|t| t.name == "web_read"));
    assert!(!next.tools.iter().any(|t| t.name == "rm_rf_everything"));
}

#[test]
fn compact_now_condenses_up_to_the_offered_point_and_stays_there() {
    // Automatic compaction off: what is condensed is what the owner asked.
    let shaper = ContextShaper::new(ContextPolicy {
        compact_history: false,
        ..Default::default()
    });
    let mut run = run();
    let mut t = transcript();
    let before = shaper.transcript(&run, &t);
    let offer = shaper.compaction_offer(&run, &t).expect("a long history");
    assert_eq!(
        shaper.transcript(&run, &t),
        before,
        "an offer changes nothing"
    );

    run.state.compaction = Some(aai_runtime::CompactionMark {
        messages: offer.messages,
        at: aai_core::now(),
    });
    let after = shaper.transcript(&run, &t);
    let size = |ms: &[Message]| HeuristicCounter.count_messages(ms).tokens;
    assert_eq!(size(&before) - size(&after), offer.frees_tokens);
    assert_eq!(after[0], t[0], "the run's instruction is kept");
    assert!(after[1].text().contains("The full record is kept"));
    assert_eq!(
        shaper.compaction_offer(&run, &t),
        None,
        "nothing more to free"
    );

    // The next step adds to the end: the condensed part does not change.
    t.push(Message::assistant("Next."));
    let next = shaper.transcript(&run, &t);
    assert_eq!(next[..after.len()], after[..]);
}

#[test]
fn compact_now_is_not_offered_for_a_short_conversation() {
    let shaper = ContextShaper::new(ContextPolicy::default());
    assert_eq!(shaper.compaction_offer(&run(), &transcript()[..9]), None);
    let chat: Vec<Message> = (0..20).map(|_| Message::user("ok")).collect();
    assert_eq!(shaper.compaction_offer(&run(), &chat), None);
}
