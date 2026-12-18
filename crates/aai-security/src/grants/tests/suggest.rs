//! Grant suggestions from repeated one-time approvals.

use super::{G, is_needs_human, setup};
use crate::approvals::{ApprovalDecision, ApproverRequirement, HeldAction, Verdict};
use crate::error::SecurityError;
use crate::grants::{ActionKind, ArgScope, CallScope, Outcome};
use aai_core::RiskLevel;
use serde_json::json;

async fn approve(g: &G, call: &CallScope, verdict: Verdict) -> ApprovalDecision {
    let held = HeldAction {
        kind: "tool_call".into(),
        id: uuid::Uuid::now_v7().to_string(),
        company: Some(call.company),
        risk: call.risk,
        requires: ApproverRequirement::ByRisk,
        requested_by: Some(call.employee),
        summary: call.summary.clone(),
    };
    g.e.svc
        .decide_approval(&g.owner, &held, verdict, None)
        .await
        .unwrap()
}

#[tokio::test]
async fn three_identical_approvals_produce_a_proposal_that_is_never_applied_by_itself() {
    let g = setup().await;
    let call = g.call();
    for _ in 0..2 {
        let d = approve(&g, &call, Verdict::Approve).await;
        assert_eq!(g.p.record_one_time_approval(&d, &call).await.unwrap(), None);
    }
    // A different call does not add up with these.
    let mut other = g.call();
    other.arguments = json!({ "command": "cargo build" });
    let d = approve(&g, &other, Verdict::Approve).await;
    assert_eq!(
        g.p.record_one_time_approval(&d, &other).await.unwrap(),
        None
    );

    let d = approve(&g, &call, Verdict::Approve).await;
    let proposal =
        g.p.record_one_time_approval(&d, &call)
            .await
            .unwrap()
            .expect("proposal after the third approval");
    assert_eq!(proposal.approvals_seen, 3);
    assert_eq!(proposal.arg_scope, ArgScope::Exact);
    assert_eq!(proposal.expires_in_days, 30);
    assert!(proposal.explanation.contains("3 times"));

    // Recording the same decision again is refused.
    let err = g.p.record_one_time_approval(&d, &call).await.unwrap_err();
    assert!(matches!(err, SecurityError::Conflict(_)));

    // Not applied: the call still needs a person, and no grant exists.
    assert!(is_needs_human(&g.eval(call.clone()).await));
    assert_eq!(g.grant_rows().await, 0);

    // A person accepts it; then there is nothing left to suggest.
    let grant =
        g.p.create_standing(
            &g.owner,
            &proposal.call,
            proposal.arg_scope.clone(),
            Some(proposal.expires_in_days),
            "accepted suggestion",
        )
        .await
        .unwrap();
    assert_eq!(
        g.eval(call.clone()).await,
        Outcome::Allowed { grant_id: grant.id }
    );
    assert_eq!(g.p.suggestion_for(&call).await.unwrap(), None);
}

#[tokio::test]
async fn no_suggestion_for_one_time_only_calls_denials_or_forbidding_companies() {
    let g = setup().await;
    let mut delete = g.call();
    delete.action = ActionKind::Delete;
    let mut critical = g.call();
    critical.risk = RiskLevel::Critical;
    for call in [delete, critical] {
        for _ in 0..4 {
            let d = approve(&g, &call, Verdict::Approve).await;
            assert_eq!(g.p.record_one_time_approval(&d, &call).await.unwrap(), None);
        }
    }
    let d = approve(&g, &g.call(), Verdict::Deny).await;
    let err =
        g.p.record_one_time_approval(&d, &g.call())
            .await
            .unwrap_err();
    assert!(matches!(err, SecurityError::Invalid(_)));

    g.p.set_forbid_standing(&g.owner, g.company, true, "")
        .await
        .unwrap();
    for _ in 0..4 {
        let d = approve(&g, &g.call(), Verdict::Approve).await;
        assert_eq!(
            g.p.record_one_time_approval(&d, &g.call()).await.unwrap(),
            None
        );
    }
}

#[tokio::test]
async fn approving_a_hard_refused_call_is_refused_and_audited() {
    let g = setup().await;
    let mut call = g.call();
    call.arguments = json!({ "command": "diskpart /s wipe.txt" });
    let d = approve(&g, &call, Verdict::Approve).await;
    let err = g.p.record_one_time_approval(&d, &call).await.unwrap_err();
    assert!(matches!(err, SecurityError::Denied(_)));
    assert_eq!(g.audit_rows("grant.hard_refused").await.len(), 1);
}
