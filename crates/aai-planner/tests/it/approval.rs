//! Who may approve, and that nothing is applied without approval.

use crate::common::*;
use aai_core::CoreError;
use aai_planner::{
    Decision, IssueCode, OwnerApproval, PlannerActor, PlannerError, SessionStatus,
    requires_owner_approval,
};

async fn drafted(h: &Harness) -> aai_planner::PlanningSession {
    h.model.push_call("submit_plan", plan_json(&h.team));
    h.service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap()
}

#[tokio::test]
async fn owner_approval_is_required_by_default() {
    let h = quiet_harness().await;
    let session = drafted(&h).await;
    assert_eq!(OwnerApproval::default(), OwnerApproval::Required);
    assert!(requires_owner_approval(
        &session.revisions[0].plan,
        OwnerApproval::Required
    ));
    assert!(!requires_owner_approval(
        &session.revisions[0].plan,
        OwnerApproval::NotRequired
    ));

    for approver in [
        PlannerActor::Employee { id: h.team.ada },
        PlannerActor::Policy {
            name: "auto".into(),
        },
    ] {
        let err = h
            .service
            .approve(session.id, approver, OwnerApproval::Required)
            .await
            .unwrap_err();
        assert!(matches!(err, PlannerError::ApprovalRequired(_)), "{err}");
        assert_eq!(CoreError::from(err).code(), "approval_required");
    }
    // An anonymous owner is not an identity.
    assert!(matches!(
        h.service
            .approve(
                session.id,
                PlannerActor::owner(" "),
                OwnerApproval::Required
            )
            .await
            .unwrap_err(),
        PlannerError::Invalid(_)
    ));
    assert_eq!(
        h.service.session(session.id).await.unwrap().status,
        SessionStatus::AwaitingApproval
    );

    let session = h
        .service
        .approve(session.id, owner(), OwnerApproval::Required)
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::Approved);
    let approval = session.approval.unwrap();
    assert_eq!(approval.decision, Decision::Approved);
    assert_eq!(approval.by, owner());
    assert!(approval.owner_approval_required);

    // Approving twice is a conflict, not a second approval.
    assert!(matches!(
        h.service
            .approve(session.id, owner(), OwnerApproval::Required)
            .await
            .unwrap_err(),
        PlannerError::InvalidState { .. }
    ));
}

#[tokio::test]
async fn policy_may_waive_the_owner_but_not_the_approval() {
    let h = quiet_harness().await;
    let session = drafted(&h).await;

    // Even when the owner is not required, nothing is applied unapproved.
    let err = h.service.apply(session.id).await.unwrap_err();
    assert!(matches!(err, PlannerError::ApprovalRequired(_)), "{err}");
    assert!(
        err.to_string()
            .contains("nothing is applied before the plan is approved")
    );
    assert_eq!(h.sink.counts(), (0, 0, 0));
    assert!(h.sink.log().is_empty());

    let policy = PlannerActor::Policy {
        name: "auto-approve-internal".into(),
    };
    let session = h
        .service
        .approve(session.id, policy.clone(), OwnerApproval::NotRequired)
        .await
        .unwrap();
    let approval = session.approval.unwrap();
    assert_eq!(approval.by, policy);
    assert!(!approval.owner_approval_required);

    h.service.apply(session.id).await.unwrap();
    assert_eq!(h.sink.counts(), (1, 2, 3));
}

#[tokio::test]
async fn a_rejected_plan_is_never_applied() {
    let h = quiet_harness().await;
    let session = drafted(&h).await;
    let session = h
        .service
        .reject(session.id, owner(), "Not this quarter")
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::Rejected);
    let record = session.approval.unwrap();
    assert_eq!(record.decision, Decision::Rejected);
    assert_eq!(record.reason.as_deref(), Some("Not this quarter"));

    assert!(matches!(
        h.service.apply(session.id).await.unwrap_err(),
        PlannerError::InvalidState { .. }
    ));
    assert!(matches!(
        h.service
            .approve(session.id, owner(), OwnerApproval::Required)
            .await
            .unwrap_err(),
        PlannerError::InvalidState { .. }
    ));
    assert_eq!(h.sink.counts(), (0, 0, 0));
}

#[tokio::test]
async fn an_approved_plan_can_be_rejected_only_before_applying_starts() {
    let h = quiet_harness().await;
    let session = drafted(&h).await;
    h.service
        .approve(session.id, owner(), OwnerApproval::Required)
        .await
        .unwrap();
    h.sink.state.lock().unwrap().fail_task_create = Some(1);
    assert!(h.service.apply(session.id).await.is_err());

    let err = h
        .service
        .reject(session.id, owner(), "Changed my mind")
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("applying has already started"),
        "{err}"
    );
}

#[tokio::test]
async fn a_plan_that_went_stale_is_not_approved() {
    let h = quiet_harness().await;
    let session = drafted(&h).await;
    // Bob leaves between drafting and approval.
    let bob = h.team.bob;
    h.view
        .update(|s| s.roster.iter_mut().find(|m| m.id == bob).unwrap().employed = false);

    let err = h
        .service
        .approve(session.id, owner(), OwnerApproval::Required)
        .await
        .unwrap_err();
    let PlannerError::Validation(issues) = &err else {
        panic!("expected a validation error, got {err}");
    };
    assert!(
        issues
            .iter()
            .any(|i| i.code == IssueCode::OwnerNotEmployed && i.message.contains("Bob"))
    );
    assert_eq!(CoreError::from(err).code(), "invalid");
    assert_eq!(
        h.service.session(session.id).await.unwrap().status,
        SessionStatus::AwaitingApproval
    );
}
