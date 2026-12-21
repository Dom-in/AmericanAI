//! Bringing retired employees back.

use super::*;
use crate::common::human_owner;
use aai_org::{Comeback, ComebackObstacle, Employee, EmployeeProfile, PauseScope, WakeRules};

fn how(manager: Option<EmployeeId>, department: Option<DepartmentId>) -> Comeback {
    Comeback {
        manager_id: manager,
        department_id: department,
        restore_rights: None,
        pause_reason: "Just back".into(),
    }
}

async fn unchanged(h: &Harness, before: &Employee) {
    assert_eq!(&h.org.get_employee(before.id).await.unwrap(), before);
}

#[tokio::test]
async fn a_retired_employee_comes_back_paused_and_in_the_chart() {
    let mut h = Harness::new().await;
    let owner = human_owner().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let dev = h.department(c.id, "Dev").await;
    let ceo = h.hire(c.id, "Ceo", RoleKind::Ceo, None, None).await;
    let lead = h
        .hire(c.id, "Lead", RoleKind::Manager, Some(dev.id), Some(ceo.id))
        .await;
    let junior = h
        .hire(
            c.id,
            "Junior",
            RoleKind::Specialist,
            Some(dev.id),
            Some(lead.id),
        )
        .await;
    h.org
        .set_department_head(dev.id, Some(lead.id))
        .await
        .unwrap();
    let timer = WakeRules {
        timer_enabled: true,
        timer_interval_minutes: 15,
        ..WakeRules::default()
    };
    h.org.set_wake_rules(lead.id, timer, &owner).await.unwrap();
    let place = how(Some(ceo.id), Some(dev.id));

    // Only for someone who left.
    assert!(matches!(
        h.org.bring_back_employee(lead.id, &place, &owner).await,
        Err(OrgError::InvalidTransition { .. })
    ));
    h.org.retire_employee(lead.id).await.unwrap();
    let preview = h.org.comeback_preview(lead.id).await.unwrap();
    assert_eq!(preview.obstacle, None);
    assert_eq!(preview.manager_id, Some(ceo.id));
    assert_eq!(preview.department_id, Some(dev.id));
    assert!(preview.timer_on && !preview.manager_gone && preview.tools.is_empty());
    h.drain_events();

    // Only a person may do it.
    assert!(matches!(
        h.org
            .bring_back_employee(lead.id, &place, &aai_security::Actor::System)
            .await,
        Err(OrgError::PermissionDenied(_))
    ));
    let back = h
        .org
        .bring_back_employee(lead.id, &place, &owner)
        .await
        .unwrap();
    assert_eq!(back.status, EmploymentStatus::Available);
    assert_eq!(back.created_at, lead.created_at, "the same record");
    assert_eq!(h.org.org_chart(c.id).await.unwrap().headcount, 3);

    let held = h.org.is_paused(lead.id).await.unwrap().expect("paused");
    assert_eq!(held.scope, PauseScope::Employee(lead.id));
    assert_eq!(held.reason, "Just back");
    let rules = h.org.wake_rules(lead.id).await.unwrap();
    assert_eq!(
        rules,
        WakeRules {
            timer_enabled: false,
            ..timer
        }
    );

    // What retiring changed for others stays changed.
    assert_eq!(
        h.org.get_employee(junior.id).await.unwrap().manager_id,
        Some(ceo.id)
    );
    assert_eq!(h.org.get_department(dev.id).await.unwrap().head_id, None);

    let events = h.drain_events();
    assert_eq!(events[0].kind, EventKind::EmployeeStatusChanged);
    assert_eq!(events[0].payload["reinstated"], true);
    assert_eq!(events[0].payload["from"], "retired");
    assert_eq!(events.len(), 2, "and that they are paused");

    h.org
        .resume(PauseScope::Employee(lead.id), "", &owner)
        .await
        .unwrap();
    assert_eq!(h.org.is_paused(lead.id).await.unwrap(), None);
}

#[tokio::test]
async fn an_older_pause_of_theirs_stays_as_it_was() {
    let h = Harness::new().await;
    let owner = human_owner().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let e = h.hire(c.id, "Ada", RoleKind::Specialist, None, None).await;
    h.org
        .pause(PauseScope::Employee(e.id), "Costs too much", &owner)
        .await
        .unwrap();
    h.org.retire_employee(e.id).await.unwrap();
    h.org
        .bring_back_employee(e.id, &how(None, None), &owner)
        .await
        .unwrap();
    let held = h.org.is_paused(e.id).await.unwrap().unwrap();
    assert_eq!(held.reason, "Costs too much");
}

#[tokio::test]
async fn company_limits_are_checked_again() {
    let h = Harness::new().await;
    let owner = human_owner().await;
    let c = h
        .company(
            "Acme",
            CompanyPolicy {
                max_employees: 3,
                max_employees_per_department: 1,
                ..Default::default()
            },
        )
        .await;
    let dev = h.department(c.id, "Dev").await;
    let old_ceo = h.hire(c.id, "Old", RoleKind::Ceo, None, None).await;
    let ada = h
        .hire(c.id, "Ada", RoleKind::Specialist, Some(dev.id), None)
        .await;
    h.org.retire_employee(old_ceo.id).await.unwrap();
    let ada = h.org.retire_employee(ada.id).await.unwrap();
    h.hire(c.id, "New", RoleKind::Ceo, None, None).await;
    h.hire(c.id, "Bob", RoleKind::Specialist, Some(dev.id), None)
        .await;

    // One CEO.
    let r = h
        .org
        .bring_back_employee(old_ceo.id, &how(None, None), &owner)
        .await;
    assert!(
        matches!(&r, Err(OrgError::Conflict(m)) if m.contains("New")),
        "{r:?}"
    );
    assert_eq!(
        h.org.comeback_preview(old_ceo.id).await.unwrap().obstacle,
        Some(ComebackObstacle::HasCeo { name: "New".into() })
    );

    // The department has no room, so it is not offered; without it they fit.
    let preview = h.org.comeback_preview(ada.id).await.unwrap();
    assert_eq!(preview.department_id, None);
    assert_eq!(preview.department_full.as_deref(), Some("Dev"));
    let r = h
        .org
        .bring_back_employee(ada.id, &how(None, Some(dev.id)), &owner)
        .await;
    assert!(
        matches!(&r, Err(OrgError::PolicyLimit(m)) if m.contains("Dev")),
        "{r:?}"
    );
    unchanged(&h, &ada).await;

    // The company is full.
    h.hire(c.id, "Cy", RoleKind::Specialist, None, None).await;
    let r = h
        .org
        .bring_back_employee(ada.id, &how(None, None), &owner)
        .await;
    assert!(
        matches!(&r, Err(OrgError::PolicyLimit(m)) if m.contains("maximum of 3")),
        "{r:?}"
    );
    assert_eq!(
        h.org.comeback_preview(ada.id).await.unwrap().obstacle,
        Some(ComebackObstacle::CompanyFull { max: 3 })
    );
    unchanged(&h, &ada).await;
    assert_eq!(h.org.is_paused(ada.id).await.unwrap(), None);
}

#[tokio::test]
async fn a_manager_who_left_is_not_offered_and_is_refused() {
    let h = Harness::new().await;
    let owner = human_owner().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let boss = h.hire(c.id, "Boss", RoleKind::Manager, None, None).await;
    let ada = h
        .hire(c.id, "Ada", RoleKind::Specialist, None, Some(boss.id))
        .await;
    let ada = h.org.retire_employee(ada.id).await.unwrap();
    h.org.retire_employee(boss.id).await.unwrap();
    let preview = h.org.comeback_preview(ada.id).await.unwrap();
    assert!(preview.manager_gone && preview.manager_id.is_none());
    let r = h
        .org
        .bring_back_employee(ada.id, &how(Some(boss.id), None), &owner)
        .await;
    assert!(
        matches!(&r, Err(OrgError::Conflict(m)) if m.contains("retired")),
        "{r:?}"
    );
    unchanged(&h, &ada).await;
    h.org
        .bring_back_employee(ada.id, &how(None, None), &owner)
        .await
        .unwrap();
}

#[tokio::test]
async fn tools_and_authority_come_back_only_when_asked_for() {
    let h = Harness::new().await;
    let owner = human_owner().await;
    let c = h
        .company(
            "Acme",
            CompanyPolicy {
                allowed_tools: vec!["fs.read".into(), "shell".into()],
                ..Default::default()
            },
        )
        .await;
    let mut retired = Vec::new();
    for name in ["Ada", "Bob"] {
        let mut new = new_employee(c.id, name, RoleKind::Specialist, None, None);
        new.profile = EmployeeProfile {
            decision_authority: RiskLevel::High,
            ..profile(&[], &["fs.read", "shell"])
        };
        let e = h.org.hire_employee(new).await.unwrap();
        retired.push(h.org.retire_employee(e.id).await.unwrap());
    }
    // The company stops allowing one of them meanwhile.
    let mut policy = c.policy.clone();
    policy.allowed_tools = vec!["fs.read".into()];
    h.org
        .update_company(
            c.id,
            CompanyPatch {
                policy: Some(policy),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let preview = h.org.comeback_preview(retired[0].id).await.unwrap();
    assert_eq!(preview.tools, vec!["fs.read".to_string()]);
    assert!(preview.extra_authority);
    let r = h
        .org
        .bring_back_employee(retired[0].id, &how(None, None), &owner)
        .await;
    assert!(matches!(&r, Err(OrgError::Invalid(_))), "{r:?}");
    unchanged(&h, &retired[0]).await;

    for (e, restore) in retired.iter().zip([false, true]) {
        let choice = Comeback {
            restore_rights: Some(restore),
            ..how(None, None)
        };
        let back = h
            .org
            .bring_back_employee(e.id, &choice, &owner)
            .await
            .unwrap();
        let (tools, authority) = if restore {
            (vec!["fs.read".to_string()], RiskLevel::High)
        } else {
            (Vec::new(), RiskLevel::Low)
        };
        assert_eq!(back.profile.tool_permissions, tools);
        assert_eq!(back.profile.decision_authority, authority);
        assert_eq!(h.org.effective_tools(e.id).await.unwrap(), tools);
    }
}
