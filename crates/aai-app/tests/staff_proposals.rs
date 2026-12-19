//! Accepting a chief-of-staff proposal through the application: only a
//! signed-in person, carried out through the same authorised calls as the
//! owner's own screens, and what happened is recorded on the proposal,
//! failures included.

use aai_app::AppCore;
use aai_app::assistant::AcceptChoices;
use aai_assistant::{
    ApplyResult, ReasonSource, StaffAction, StaffDraft, StaffDrafter, StaffProposalStatus,
};
use aai_core::CoreError;
use aai_core::id::CompanyId;
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_security::{Actor, AuditQuery};

async fn world() -> (AppCore, Actor, CompanyId, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    core.org
        .hire_employee(NewEmployee::new(company, "Grace", "CEO", RoleKind::Ceo))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    (core, session.actor(), company, dir)
}

fn draft(action: StaffAction) -> StaffDraft {
    StaffDraft {
        action,
        reason: "From the records".into(),
        reason_source: ReasonSource::Owner,
        drafted_by: StaffDrafter::Owner,
    }
}

async fn audited(core: &AppCore, owner: &Actor, action: &str) -> usize {
    core.security
        .query_audit(
            owner,
            &AuditQuery {
                action: Some(action.into()),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .entries
        .len()
}

#[tokio::test]
async fn an_accepted_hire_goes_through_the_recruiter_and_is_recorded() {
    let (core, owner, company, _dir) = world().await;
    let p = core
        .assistant
        .draft_staff_proposal(draft(StaffAction::HireEmployee {
            company_id: company,
            name: "Rhea".into(),
            title: "Researcher".into(),
            role_kind: RoleKind::Specialist,
            description: "Finds sources and summarises them.".into(),
            manager_id: None,
        }))
        .await
        .unwrap();

    // Not a person: refused, and the proposal stays pending.
    let r = core
        .assistant_accept_staff_proposal(&Actor::System, p.id, AcceptChoices::default())
        .await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");

    let done = core
        .assistant_accept_staff_proposal(&owner, p.id, AcceptChoices::default())
        .await
        .unwrap();
    assert_eq!(done.status, StaffProposalStatus::Accepted);
    assert_eq!(done.apply_result, Some(ApplyResult::Applied), "{done:?}");
    let staff = core.org.list_employees(company, false).await.unwrap();
    assert!(
        staff
            .iter()
            .any(|e| e.name == "Rhea" && e.title == "Researcher")
    );
    assert_eq!(audited(&core, &owner, "employee.hire").await, 1);
}

#[tokio::test]
async fn a_budget_that_changed_meanwhile_is_recorded_as_failed_not_applied() {
    let (core, owner, company, _dir) = world().await;
    let set = |usd: f64| CompanyPatch {
        monthly_budget_usd: Some(Some(usd)),
        ..Default::default()
    };
    core.org.update_company(company, set(30.0)).await.unwrap();
    let p = core
        .assistant
        .draft_staff_proposal(draft(StaffAction::RaiseBudget {
            company_id: company,
            current_monthly_usd: Some(30.0),
            new_monthly_usd: 40.0,
        }))
        .await
        .unwrap();
    // The owner sets a budget on the company screen after the draft.
    core.org.update_company(company, set(25.0)).await.unwrap();
    let r = core
        .assistant_accept_staff_proposal(&owner, p.id, AcceptChoices::default())
        .await;
    match r {
        // The assistant noticed the change itself: still pending.
        Err(CoreError::Conflict(_)) => {
            let still = core.assistant.staff_proposal(p.id).await.unwrap();
            assert_eq!(still.status, StaffProposalStatus::Pending);
        }
        // Or the app did: recorded as a failure.
        Ok(done) => assert_eq!(done.apply_result, Some(ApplyResult::Failed)),
        Err(e) => panic!("{e:?}"),
    }
    let c = core.org.get_company(company).await.unwrap();
    assert_eq!(c.monthly_budget_usd, Some(25.0));
}

#[tokio::test]
async fn an_automation_with_a_schedule_that_does_not_parse_is_recorded_as_failed() {
    let (core, owner, company, _dir) = world().await;
    let p = core
        .assistant
        .draft_staff_proposal(draft(StaffAction::AddAutomation {
            company_id: company,
            employee_id: None,
            name: "Weekly summary".into(),
            schedule: "whenever it seems right".into(),
            task_title: "Summarise the week".into(),
            task_description: String::new(),
        }))
        .await;
    let Ok(p) = p else {
        // The assistant may refuse such a schedule when drafting; then
        // there is nothing to accept.
        return;
    };
    let done = core
        .assistant_accept_staff_proposal(&owner, p.id, AcceptChoices::default())
        .await
        .unwrap();
    assert_eq!(done.apply_result, Some(ApplyResult::Failed));
    assert!(
        done.apply_note
            .unwrap_or_default()
            .contains("not understood")
    );
}

#[tokio::test]
async fn an_accepted_automation_is_created_switched_off_unless_chosen() {
    let (core, owner, company, _dir) = world().await;
    let p = core
        .assistant
        .draft_staff_proposal(draft(StaffAction::AddAutomation {
            company_id: company,
            employee_id: None,
            name: "Weekly summary".into(),
            schedule: "every monday at 9:00".into(),
            task_title: "Summarise the week".into(),
            task_description: "What finished, what is blocked.".into(),
        }))
        .await
        .unwrap();
    let done = core
        .assistant_accept_staff_proposal(&owner, p.id, AcceptChoices::default())
        .await
        .unwrap();
    assert_eq!(done.apply_result, Some(ApplyResult::Applied), "{done:?}");
    let list = core.automation.list(&Default::default()).await.unwrap();
    let wf = list
        .iter()
        .find(|w| w.spec.name == "Weekly summary")
        .expect("the automation was created");
    assert!(!wf.spec.enabled);
    assert_eq!(wf.spec.company, Some(company));
}
