//! Token saving: when the review runs, what a repair attempt re-sends, the
//! context budget and the output caps. Plans validate exactly as before;
//! these tests are about what is sent.

use crate::common::*;
use aai_gateway::types::{ChatRequest, ContentPart, Role};
use aai_planner::context::{PlanContext, plan_context, plan_repair_context};
use aai_planner::prompts::{CRITIQUE_CHECKLIST, REPAIR_CONTEXT_NOTE};
use aai_planner::{
    Answer, ContextDocument, CritiqueOutcome, DEFAULT_CONTEXT_BUDGET_TOKENS, OutputCaps,
    PlannerConfig, RevisionInput, SessionStatus,
};
use serde_json::json;
use std::collections::BTreeMap;

/// What a request costs in characters: the system prompt plus every message
/// as it would be serialised. Tool schemas are the same either way and left out.
fn request_chars(r: &ChatRequest) -> usize {
    r.system.as_ref().map_or(0, String::len) + serde_json::to_string(&r.messages).unwrap().len()
}

fn feedback(text: &str) -> RevisionInput {
    RevisionInput {
        by: owner(),
        feedback: Some(text.into()),
        answers: vec![],
        address_critique: false,
    }
}

fn changed_plan(team: &Team) -> serde_json::Value {
    let mut plan = plan_json(team);
    let mut package = task_json("package", "Package the Windows installer", "sync", &["e2e"]);
    package["kind"] = json!("release");
    plan["tasks"].as_array_mut().unwrap().push(package);
    plan
}

/// Bulky reference material: what a real repository brief looks like.
fn big_documents() -> Vec<ContextDocument> {
    (1..=6)
        .map(|i| ContextDocument {
            title: format!("design note {i}"),
            text: format!("REFDOC-{i} ")
                + &"The sync layer stores notes as CRDT documents. ".repeat(200),
        })
        .collect()
}

#[tokio::test]
async fn the_review_is_skipped_when_the_plan_is_unchanged_and_runs_when_it_changed() {
    let h = harness().await;
    h.model.push_call("submit_plan", plan_json(&h.team));
    h.model.push_call("submit_critique", critique_json());
    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(h.model.calls(), 2, "the first final draft is reviewed");

    // Feedback the model answers with the same plan: no second review.
    h.model.push_call("submit_plan", plan_json(&h.team));
    let session = h
        .service
        .revise(session.id, feedback("Looks fine, keep it."))
        .await
        .unwrap();
    assert_eq!(
        h.model.calls(),
        3,
        "an unchanged plan is not reviewed again"
    );
    assert_eq!(session.revisions.len(), 2);
    assert_eq!(
        session.revisions[1].critique, session.revisions[0].critique,
        "the unchanged plan keeps its review"
    );
    assert!(session.revisions[1].critique.critique().is_some());

    // A material change (a new task) is reviewed.
    h.model.push_call("submit_plan", changed_plan(&h.team));
    h.model.push_call(
        "submit_critique",
        json!({"findings": [], "verdict": "accept"}),
    );
    let session = h
        .service
        .revise(session.id, feedback("Add a packaging task."))
        .await
        .unwrap();
    assert_eq!(h.model.calls(), 5);
    assert_eq!(h.model.request(4).tools[0].name, "submit_critique");
    match &session.revisions[2].critique {
        CritiqueOutcome::Completed { critique, .. } => assert!(critique.findings.is_empty()),
        other => panic!("expected a fresh review, got {other:?}"),
    }
    assert_eq!(h.model.remaining(), 0);
}

#[tokio::test]
async fn the_review_waits_for_the_final_draft_unless_every_draft_is_asked_for() {
    let with_question = |team: &Team| {
        let mut p = plan_json(team);
        p["open_questions"] = json!([{"key": "backend", "question": "Own server or third party?", "blocks": ["sync"]}]);
        p
    };

    // Default: a draft with blocking questions is not final, so no review yet.
    let h = harness().await;
    h.model.push_call("submit_plan", with_question(&h.team));
    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::NeedsAnswers);
    assert_eq!(h.model.calls(), 1);
    assert!(matches!(
        session.revisions[0].critique,
        CritiqueOutcome::Skipped { .. }
    ));

    // Answering makes it final: now it is reviewed.
    h.model.push_call("submit_plan", with_question(&h.team));
    h.model.push_call("submit_critique", critique_json());
    let session = h
        .service
        .revise(
            session.id,
            RevisionInput {
                by: owner(),
                feedback: None,
                answers: vec![Answer {
                    question: "backend".into(),
                    answer: "Own server".into(),
                }],
                address_critique: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
    assert_eq!(h.model.calls(), 3);
    assert!(session.revisions[1].critique.critique().is_some());

    // The owner setting reviews every draft.
    let h = harness_with(PlannerConfig {
        review_every_draft: true,
        ..PlannerConfig::default()
    })
    .await;
    h.model.push_call("submit_plan", with_question(&h.team));
    h.model.push_call("submit_critique", critique_json());
    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(h.model.calls(), 2);
    assert!(session.revisions[0].critique.critique().is_some());
    h.model.push_call("submit_plan", with_question(&h.team));
    h.model.push_call("submit_critique", critique_json());
    h.service
        .revise(session.id, feedback("Same again."))
        .await
        .unwrap();
    assert_eq!(h.model.calls(), 4, "reviewed even though nothing changed");
}

#[tokio::test]
async fn a_repair_sends_the_pinned_context_the_errors_and_the_last_draft_only() {
    let h = quiet_harness().await;
    let mut first = plan_json(&h.team);
    first["tasks"][1]["acceptance_criteria"] = json!(["Works correctly"]);
    let mut second = plan_json(&h.team);
    second["tasks"][2]["depends_on"] = json!(["sync", "ghost"]);
    h.model.push_call("submit_plan", first);
    h.model.push_call("submit_plan", second.clone());
    h.model.push_call("submit_plan", plan_json(&h.team));

    let mut new = h.new_session(OBJECTIVE);
    new.context = big_documents();
    let session = h.service.start_session(new).await.unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
    assert_eq!(session.revisions[0].attempts, 3);

    let full = user_text(&h.model.request(0));
    assert!(full.contains("REFDOC-1"));
    assert!(full.contains("Company website"));

    let third = h.model.request(2);
    assert_eq!(
        third.messages.len(),
        3,
        "pinned context, last draft, errors: no older turns"
    );
    assert_eq!(
        third.system,
        h.model.request(0).system,
        "same system prompt"
    );
    // Turn 1: the pinned context, without the reference material.
    let pinned = third.messages[0].text();
    assert!(pinned.starts_with(REPAIR_CONTEXT_NOTE));
    assert!(pinned.contains(OBJECTIVE));
    assert!(pinned.contains(&h.team.bob.to_string()), "the roster stays");
    assert!(pinned.contains("Size limits:"));
    assert!(
        !pinned.contains("REFDOC-"),
        "reference documents are left out"
    );
    assert!(
        !pinned.contains("Company website"),
        "existing projects are left out"
    );
    // Turn 2: the last draft only.
    assert_eq!(third.messages[1].role, Role::Assistant);
    let ContentPart::ToolCall { arguments, .. } = &third.messages[1].content[0] else {
        panic!("expected the last draft as a tool call");
    };
    assert_eq!(arguments, &second);
    // Turn 3: the errors of the last draft, not of the earlier one.
    let ContentPart::ToolResult { content, .. } = &third.messages[2].content[0] else {
        panic!("expected a tool result");
    };
    assert!(content.contains("depends on 'ghost'"), "{content}");
    assert!(!content.contains("Works correctly"), "{content}");
    let everything = serde_json::to_string(&third.messages).unwrap();
    assert!(
        !everything.contains("Works correctly"),
        "the first draft is not replayed"
    );

    // Every attempt is capped for a plan-sized output.
    for i in 0..3 {
        assert_eq!(
            h.model.request(i).max_tokens,
            Some(OutputCaps::default().plan)
        );
    }
}

#[tokio::test]
async fn the_pinned_context_is_never_dropped() {
    let h = harness_with(PlannerConfig {
        critique: false,
        context_budget_tokens: 300,
        ..PlannerConfig::default()
    })
    .await;
    h.model.push_call("submit_plan", plan_json(&h.team));
    let mut new = h.new_session(OBJECTIVE);
    new.context = big_documents();
    let session = h.service.start_session(new).await.unwrap();

    // A revision with long owner feedback and a broken first attempt, so a
    // repair is sent too.
    let long_feedback = format!("OWNER-FEEDBACK {}", "Keep the editor simple. ".repeat(150));
    let mut broken = plan_json(&h.team);
    broken["tasks"][2]["depends_on"] = json!(["ghost"]);
    h.model.push_call("submit_plan", broken);
    h.model.push_call("submit_plan", plan_json(&h.team));
    let session = h
        .service
        .revise(session.id, feedback(&long_feedback))
        .await
        .unwrap();
    assert_eq!(session.revisions.len(), 2);
    assert!(
        session.revisions[1]
            .notes
            .iter()
            .all(|n| !n.starts_with("owner_feedback")),
        "the feedback was not cut: {:?}",
        session.revisions[1].notes
    );

    for i in [1, 2] {
        let text = user_text(&h.model.request(i));
        assert!(text.contains(OBJECTIVE), "request {i}");
        assert!(
            // The service trims feedback, and this one ends in a space.
            text.contains(long_feedback.trim()),
            "request {i} lost the feedback"
        );
        assert!(text.contains("Size limits:"), "request {i}");
        assert!(text.contains("Revise the previous plan"), "request {i}");
    }
}

#[tokio::test]
async fn the_review_rules_come_first_in_the_system_prompt() {
    let h = harness().await;
    h.model.push_call("submit_plan", plan_json(&h.team));
    h.model.push_call("submit_critique", critique_json());
    h.service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    let review = h.model.request(1);
    let system = review.system.unwrap();
    let user = user_text(&h.model.request(1));
    for (id, _) in CRITIQUE_CHECKLIST {
        assert!(system.contains(&format!("- {id}: ")), "{id}");
        assert!(!user.contains(&format!("- {id}: ")), "{id} is not repeated");
    }
    assert_eq!(review.max_tokens, Some(OutputCaps::default().critique));
}

/// Measures the saving in characters on a realistic session: reference
/// documents, two failed attempts, then an unchanged revision. Run with
/// `--nocapture` to see the numbers.
#[tokio::test]
async fn the_request_size_goes_down() {
    let h = harness().await;
    let snapshot = h.snapshot();
    let docs = big_documents();
    let answers = BTreeMap::new();
    let limits = PlannerConfig::default().limits;
    let (company, documents, answered, limits) = (&snapshot, &docs, &answers, &limits);
    let input = move |budget: u32| PlanContext {
        objective: OBJECTIVE,
        company,
        extra_documents: documents,
        previous: None,
        feedback: None,
        answers: answered,
        critique: None,
        limits,
        budget_tokens: budget,
    };

    // 1. The first user message: old budget 24k against the new default.
    let old_first = plan_context(&input(24_000)).unwrap().text.len();
    let new_first = plan_context(&input(DEFAULT_CONTEXT_BUDGET_TOKENS))
        .unwrap()
        .text
        .len();
    // 2. The repair user message.
    let repair_user = plan_repair_context(&input(DEFAULT_CONTEXT_BUDGET_TOKENS))
        .unwrap()
        .text
        .len();
    assert!(new_first < old_first, "{new_first} < {old_first}");
    assert!(repair_user < new_first / 2, "{repair_user} vs {new_first}");

    // 3. The real loop: two rejected drafts, an accepted one, a review, then
    //    an unchanged revision.
    let mut a = plan_json(&h.team);
    a["tasks"][1]["acceptance_criteria"] = json!(["Works correctly"]);
    let mut b = plan_json(&h.team);
    b["tasks"][2]["depends_on"] = json!(["sync", "ghost"]);
    h.model.push_call("submit_plan", a);
    h.model.push_call("submit_plan", b);
    h.model.push_call("submit_plan", plan_json(&h.team));
    h.model.push_call("submit_critique", critique_json());
    let mut new = h.new_session(OBJECTIVE);
    new.context = docs.clone();
    let session = h.service.start_session(new).await.unwrap();
    h.model.push_call("submit_plan", plan_json(&h.team));
    h.service
        .revise(session.id, feedback("Keep it."))
        .await
        .unwrap();
    assert_eq!(h.model.calls(), 5, "3 plan attempts, 1 review, 1 revision");

    let sizes: Vec<usize> = (0..h.model.calls())
        .map(|i| request_chars(&h.model.request(i)))
        .collect();
    let new_total: usize = sizes.iter().sum();

    // What the old loop sent for the same session: every repair replayed the
    // whole conversation after the 24k-budget first message, and the
    // unchanged revision was reviewed again.
    let first = h.model.request(0);
    let system = first.system.as_ref().map_or(0, String::len);
    let turn = |req: usize, idx: usize| {
        serde_json::to_string(&h.model.request(req).messages[idx])
            .unwrap()
            .len()
    };
    let old_user0 = old_first + (turn(0, 0) - user_text(&first).len());
    let draft_a = turn(1, 1);
    let errors_a = turn(1, 2);
    let draft_b = turn(2, 1);
    let errors_b = turn(2, 2);
    let old_attempt = |extra: usize| system + 2 + old_user0 + extra;
    let old_plan_calls = old_attempt(0)
        + old_attempt(draft_a + errors_a + 1)
        + old_attempt(draft_a + errors_a + draft_b + errors_b + 2);
    // Moving the checklist into the system prompt does not change the
    // review's size, only its cacheability.
    let old_review = sizes[3];
    // The old revision used the 24k context too; approximate it by the new
    // revision request plus the first message's budget difference.
    let old_revision = sizes[4] + (old_first - new_first);
    let old_total = old_plan_calls + old_review + old_revision + old_review;

    let new_plan_calls = sizes[0] + sizes[1] + sizes[2];
    eprintln!(
        "first user message: {old_first} -> {new_first} chars; repair user message: {repair_user} chars"
    );
    eprintln!(
        "plan calls with 2 repairs: {old_plan_calls} -> {new_plan_calls} chars; third attempt alone: {} -> {} chars",
        old_attempt(draft_a + errors_a + draft_b + errors_b + 2),
        sizes[2]
    );
    eprintln!(
        "session total: {old_total} -> {new_total} chars ({:.0}% less)",
        100.0 * (1.0 - new_total as f64 / old_total as f64)
    );
    assert!(
        sizes[2] < sizes[0],
        "a repair is smaller than the first attempt"
    );
    assert!(new_plan_calls < old_plan_calls);
    assert!(new_total < old_total);
}
