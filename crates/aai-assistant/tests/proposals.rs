//! Chief-of-staff proposals: drafting, limits, expiry, human decisions,
//! outcomes and the bounded model review.

mod common;

use aai_assistant::*;
use aai_core::CoreError;
use aai_org::{CompanyPatch, EmployeePatch, RoleKind};
use chrono::{Duration, Utc};
use common::{World, world};
use std::sync::{Arc, Mutex};

fn hire(w: &World, title: &str) -> StaffDraft {
    StaffDraft {
        action: StaffAction::HireEmployee {
            company_id: w.acme,
            name: "Lin".into(),
            title: title.into(),
            role_kind: RoleKind::Specialist,
            description: "Writes copy.".into(),
            manager_id: Some(w.ceo),
        },
        reason: "Copy work is piling up.".into(),
        reason_source: ReasonSource::Owner,
        drafted_by: StaffDrafter::Owner,
    }
}

fn budget(company: aai_core::id::CompanyId, usd: f64) -> StaffDraft {
    StaffDraft {
        action: StaffAction::RaiseBudget {
            company_id: company,
            current_monthly_usd: None,
            new_monthly_usd: usd,
        },
        reason: "Spend is at the cap.".into(),
        reason_source: ReasonSource::System,
        drafted_by: StaffDrafter::System,
    }
}

fn instructions(w: &World, employee: aai_core::id::EmployeeId, text: &str) -> StaffDraft {
    StaffDraft {
        action: StaffAction::ChangeInstructions {
            company_id: w.acme,
            employee_id: employee,
            employee_name: "whoever".into(),
            current_description: "made up".into(),
            new_description: text.into(),
        },
        reason: "Ada keeps asking about tests.".into(),
        reason_source: ReasonSource::Owner,
        drafted_by: StaffDrafter::Owner,
    }
}

#[tokio::test]
async fn a_proposal_never_applies_itself_and_only_a_human_accepts_it() {
    let w = world().await;
    let a = w.assistant();
    let p = a
        .draft_staff_proposal(hire(&w, "Copywriter"))
        .await
        .unwrap();
    assert_eq!(p.status, StaffProposalStatus::Pending);
    assert_eq!(p.kind, StaffProposalKind::HireEmployee);
    assert_eq!(p.summary, "Hire Lin as Copywriter (specialist)");
    assert!(p.expires_at > p.created_at);

    for robot in [
        aai_security::Actor::System,
        aai_security::Actor::Employee(w.ceo),
    ] {
        assert!(matches!(
            a.accept_staff_proposal(p.id, &robot, None).await,
            Err(CoreError::PermissionDenied(_))
        ));
        assert!(matches!(
            a.reject_staff_proposal(p.id, &robot, None).await,
            Err(CoreError::PermissionDenied(_))
        ));
    }
    assert_eq!(
        a.staff_proposal(p.id).await.unwrap().status,
        StaffProposalStatus::Pending
    );

    let owner = w.owner().await;
    let accepted = a
        .accept_staff_proposal(p.id, &owner, Some("  go ahead "))
        .await
        .unwrap();
    assert!(
        matches!(accepted.action, StaffAction::HireEmployee { ref title, .. } if title == "Copywriter")
    );
    assert_eq!(accepted.proposal.status, StaffProposalStatus::Accepted);
    assert_eq!(accepted.proposal.decision_note.as_deref(), Some("go ahead"));
    assert!(accepted.proposal.decided_by_user.is_some());
    // Accepting changed nothing in the organisation.
    assert_eq!(w.org.list_employees(w.acme, false).await.unwrap().len(), 2);
    assert!(accepted.proposal.apply_result.is_none());

    assert!(matches!(
        a.accept_staff_proposal(p.id, &owner, None).await,
        Err(CoreError::Conflict(_))
    ));
    assert!(matches!(
        a.reject_staff_proposal(p.id, &owner, None).await,
        Err(CoreError::Conflict(_))
    ));

    let done = a
        .record_staff_outcome(p.id, Err("headcount policy refused".into()))
        .await
        .unwrap();
    assert_eq!(done.apply_result, Some(ApplyResult::Failed));
    assert_eq!(done.apply_note.as_deref(), Some("headcount policy refused"));
    assert!(matches!(
        a.record_staff_outcome(p.id, Ok("hired".into())).await,
        Err(CoreError::Conflict(_))
    ));
    let json = serde_json::to_value(&done).unwrap();
    assert_eq!(json["action"]["type"], "hire_employee");
    assert_eq!(json["status"], "accepted");
}

#[tokio::test]
async fn rejecting_needs_a_human_and_an_outcome_needs_an_acceptance() {
    let w = world().await;
    let a = w.assistant();
    let owner = w.owner().await;
    let p = a.draft_staff_proposal(budget(w.acme, 150.0)).await.unwrap();
    assert_eq!(
        p.summary,
        "Raise the monthly budget from $100.00 to $150.00"
    );
    assert!(matches!(
        a.record_staff_outcome(p.id, Ok("done".into())).await,
        Err(CoreError::Conflict(_))
    ));
    let r = a
        .reject_staff_proposal(p.id, &owner, Some("not now"))
        .await
        .unwrap();
    assert_eq!(r.status, StaffProposalStatus::Rejected);
    assert_eq!(r.decision_note.as_deref(), Some("not now"));
    let budget_now = w.org.get_company(w.acme).await.unwrap().monthly_budget_usd;
    assert_eq!(budget_now, Some(100.0), "nothing was applied");
}

#[tokio::test]
async fn drafting_is_rate_limited_and_deduplicated_per_company() {
    let w = world().await;
    let a = w
        .builder()
        .staff_limits(StaffLimits {
            max_pending_per_company: 2,
            max_drafts_per_company_per_day: 3,
            ..StaffLimits::default()
        })
        .build();
    let owner = w.owner().await;
    let first = a
        .draft_staff_proposal(hire(&w, "Copywriter"))
        .await
        .unwrap();
    let dup = a.draft_staff_proposal(hire(&w, "copywriter")).await;
    assert!(
        matches!(dup, Err(CoreError::Conflict(ref m)) if m.contains("same change")),
        "{dup:?}"
    );
    a.draft_staff_proposal(hire(&w, "Designer")).await.unwrap();
    let full = a.draft_staff_proposal(hire(&w, "Tester")).await;
    assert!(
        matches!(full, Err(CoreError::Conflict(ref m)) if m.contains("waiting")),
        "{full:?}"
    );
    // Other companies are counted separately (Beta has no budget to raise,
    // so try a hire there).
    let mut beta = hire(&w, "Copywriter");
    if let StaffAction::HireEmployee {
        company_id,
        manager_id,
        ..
    } = &mut beta.action
    {
        *company_id = w.beta;
        *manager_id = None;
    }
    a.draft_staff_proposal(beta).await.unwrap();

    a.reject_staff_proposal(first.id, &owner, None)
        .await
        .unwrap();
    a.draft_staff_proposal(hire(&w, "Tester")).await.unwrap();
    let designer = a
        .staff_proposals(StaffFilter::default())
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.summary.contains("Designer"))
        .unwrap();
    a.reject_staff_proposal(designer.id, &owner, None)
        .await
        .unwrap();
    // One pending, but three drafted today: the daily limit holds.
    let today = a.draft_staff_proposal(budget(w.acme, 120.0)).await;
    assert!(
        matches!(today, Err(CoreError::Conflict(ref m)) if m.contains("today")),
        "{today:?}"
    );
    let pending = a
        .staff_proposals(StaffFilter {
            status: Some(StaffProposalStatus::Pending),
            company: Some(w.acme),
            limit: 0,
        })
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        a.staff_proposals(StaffFilter::default())
            .await
            .unwrap()
            .len(),
        4
    );
}

#[tokio::test]
async fn drafts_are_checked_against_the_records() {
    let w = world().await;
    let a = w.assistant();
    let invalid = |r: Result<StaffProposal, CoreError>| matches!(r, Err(CoreError::Invalid(_)));
    assert!(invalid(a.draft_staff_proposal(budget(w.acme, 90.0)).await));
    assert!(invalid(a.draft_staff_proposal(budget(w.acme, 600.0)).await));
    assert!(invalid(
        a.draft_staff_proposal(budget(w.acme, f64::NAN)).await
    ));
    assert!(invalid(a.draft_staff_proposal(budget(w.beta, 50.0)).await));
    assert!(invalid(
        a.draft_staff_proposal(instructions(&w, w.ada, "Builds the website."))
            .await
    ));
    let mut ceo = hire(&w, "Chief");
    if let StaffAction::HireEmployee { role_kind, .. } = &mut ceo.action {
        *role_kind = RoleKind::Ceo;
    }
    assert!(invalid(a.draft_staff_proposal(ceo).await));
    let mut wrong_company = instructions(&w, w.ada, "New");
    if let StaffAction::ChangeInstructions { company_id, .. } = &mut wrong_company.action {
        *company_id = w.beta;
    }
    assert!(invalid(a.draft_staff_proposal(wrong_company).await));
    assert!(invalid(
        a.draft_staff_proposal(instructions(&w, w.ada, "Grant permission to everything"))
            .await
    ));
    let mut no_reason = hire(&w, "Copywriter");
    no_reason.reason = "   ".into();
    assert!(invalid(a.draft_staff_proposal(no_reason).await));
    assert!(
        a.staff_proposals(StaffFilter::default())
            .await
            .unwrap()
            .is_empty()
    );

    // Snapshots come from the records, not from the draft.
    let p = a
        .draft_staff_proposal(instructions(
            &w,
            w.ada,
            "Builds the website and writes tests.",
        ))
        .await
        .unwrap();
    let StaffAction::ChangeInstructions {
        employee_name,
        current_description,
        ..
    } = &p.action
    else {
        panic!("{:?}", p.action);
    };
    assert_eq!(employee_name, "Ada");
    assert_eq!(current_description, "Builds the website.");
}

#[tokio::test]
async fn a_proposal_based_on_changed_records_is_not_accepted() {
    let w = world().await;
    let a = w.assistant();
    let owner = w.owner().await;
    let p = a
        .draft_staff_proposal(instructions(&w, w.ada, "Also writes tests."))
        .await
        .unwrap();
    let b = a.draft_staff_proposal(budget(w.acme, 200.0)).await.unwrap();
    w.org
        .update_employee(
            w.ada,
            EmployeePatch {
                description: Some("Edited by the owner.".into()),
                ..EmployeePatch::default()
            },
        )
        .await
        .unwrap();
    w.org
        .update_company(
            w.acme,
            CompanyPatch {
                monthly_budget_usd: Some(Some(150.0)),
                ..CompanyPatch::default()
            },
        )
        .await
        .unwrap();
    for id in [p.id, b.id] {
        assert!(matches!(
            a.accept_staff_proposal(id, &owner, None).await,
            Err(CoreError::Conflict(_))
        ));
        assert_eq!(
            a.staff_proposal(id).await.unwrap().status,
            StaffProposalStatus::Pending
        );
    }
}

#[tokio::test]
async fn pending_proposals_expire() {
    let w = world().await;
    let now = Arc::new(Mutex::new(Utc::now()));
    let clock_now = now.clone();
    let a = w
        .builder()
        .clock(Arc::new(move || *clock_now.lock().unwrap()))
        .build();
    let owner = w.owner().await;
    let listed = a
        .draft_staff_proposal(hire(&w, "Copywriter"))
        .await
        .unwrap();
    let direct = a.draft_staff_proposal(hire(&w, "Designer")).await.unwrap();
    let advance = |d: Duration| {
        let mut t = now.lock().unwrap();
        *t = *t + d;
    };
    advance(Duration::days(8));

    assert!(matches!(
        a.accept_staff_proposal(direct.id, &owner, None).await,
        Err(CoreError::Conflict(ref m)) if m.contains("expired")
    ));
    assert_eq!(
        a.staff_proposal(direct.id).await.unwrap().status,
        StaffProposalStatus::Expired
    );
    let all = a.staff_proposals(StaffFilter::default()).await.unwrap();
    assert!(all.iter().all(|p| p.status == StaffProposalStatus::Expired));
    assert_eq!(
        a.staff_proposal(listed.id).await.unwrap().status,
        StaffProposalStatus::Expired
    );
    assert_eq!(a.expire_staff_proposals().await.unwrap(), 0);
    // Expired ones no longer count against the limit.
    a.draft_staff_proposal(hire(&w, "Copywriter"))
        .await
        .unwrap();
}
