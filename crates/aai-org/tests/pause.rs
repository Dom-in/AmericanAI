//! Scoped pause: employee, department (recursive) and company.

mod common;

use aai_core::EventKind;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_org::{CompanyPolicy, OrgError, PauseScope, RoleKind};
use aai_security::Actor;
use common::{Harness, human_owner};

struct Firm {
    company: CompanyId,
    eng: DepartmentId,
    backend: DepartmentId,
    db_team: DepartmentId,
    sales: DepartmentId,
    ceo: EmployeeId,
    db_dev: EmployeeId,
    backend_dev: EmployeeId,
    seller: EmployeeId,
}

/// Engineering > Backend > Databases, plus Sales; a CEO without department.
async fn firm(h: &Harness) -> Firm {
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let eng = h.department(c.id, "Engineering").await;
    let backend = h.sub_department(c.id, eng.id, "Backend").await;
    let db_team = h.sub_department(c.id, backend.id, "Databases").await;
    let sales = h.department(c.id, "Sales").await;
    let ceo = h.hire(c.id, "Ada", RoleKind::Ceo, None, None).await;
    let db_dev = h
        .hire(
            c.id,
            "Bo",
            RoleKind::Specialist,
            Some(db_team.id),
            Some(ceo.id),
        )
        .await;
    let backend_dev = h
        .hire(
            c.id,
            "Cy",
            RoleKind::Specialist,
            Some(backend.id),
            Some(ceo.id),
        )
        .await;
    let seller = h
        .hire(
            c.id,
            "Di",
            RoleKind::Specialist,
            Some(sales.id),
            Some(ceo.id),
        )
        .await;
    Firm {
        company: c.id,
        eng: eng.id,
        backend: backend.id,
        db_team: db_team.id,
        sales: sales.id,
        ceo: ceo.id,
        db_dev: db_dev.id,
        backend_dev: backend_dev.id,
        seller: seller.id,
    }
}

async fn paused_scope(h: &Harness, e: EmployeeId) -> Option<PauseScope> {
    h.org
        .is_paused(e)
        .await
        .expect("is_paused")
        .map(|r| r.scope)
}

#[tokio::test]
async fn employee_pause_holds_only_that_employee_and_resume_closes_the_record() {
    let mut h = Harness::new().await;
    let f = firm(&h).await;
    let owner = human_owner().await;
    let before = h.org.get_employee(f.db_dev).await.unwrap();
    h.drain_events();

    let p = h
        .org
        .pause(
            PauseScope::Employee(f.db_dev),
            "  looping on a test  ",
            &owner,
        )
        .await
        .unwrap();
    assert!(p.is_active());
    assert_eq!(p.reason, "looping on a test");
    assert_eq!(p.company_id, f.company);
    let human = owner.human().unwrap();
    assert_eq!(p.paused_by.user_id, human.user_id().to_string());
    assert_eq!(p.paused_by.session_id, human.session_id().to_string());

    let why = h.org.is_paused(f.db_dev).await.unwrap().expect("paused");
    assert_eq!(why.pause_id, p.id);
    assert_eq!(why.scope, PauseScope::Employee(f.db_dev));
    assert_eq!(why.since, p.paused_at);
    assert_eq!(why.by, p.paused_by);
    for other in [f.ceo, f.backend_dev, f.seller] {
        assert_eq!(paused_scope(&h, other).await, None);
    }
    // Pausing records state only: the employee itself is untouched.
    assert_eq!(h.org.get_employee(f.db_dev).await.unwrap(), before);
    assert_eq!(h.drain_kinds(), vec![EventKind::EmployeeUpdated]);

    let r = h
        .org
        .resume(PauseScope::Employee(f.db_dev), "fixed", &owner)
        .await
        .unwrap();
    assert_eq!(r.id, p.id);
    assert!(!r.is_active());
    assert_eq!(r.resumed_by.as_ref(), Some(&p.paused_by));
    assert!(r.resumed_at.unwrap() >= p.paused_at);
    assert_eq!(r.resume_note, "fixed");
    assert_eq!(paused_scope(&h, f.db_dev).await, None);
    assert_eq!(h.org.get_employee(f.db_dev).await.unwrap(), before);

    // Audit-ready: the record serialises with who / what / why / when.
    let v = serde_json::to_value(&r).unwrap();
    for key in [
        "scope",
        "reason",
        "paused_by",
        "paused_at",
        "resumed_by",
        "resumed_at",
    ] {
        assert!(!v[key].is_null(), "{key} missing in {v}");
    }

    // History keeps both the pause and its resume; a new pause is allowed.
    h.org
        .pause(PauseScope::Employee(f.db_dev), "again", &owner)
        .await
        .unwrap();
    let history = h.org.pause_history(f.company, 10).await.unwrap();
    assert_eq!(history.len(), 2);
    assert!(history[0].is_active() && !history[1].is_active());
    assert_eq!(h.org.active_pauses(f.company).await.unwrap().len(), 1);
}

#[tokio::test]
async fn department_pause_reaches_every_department_below_it() {
    let h = Harness::new().await;
    let f = firm(&h).await;
    let owner = human_owner().await;
    h.org
        .pause(PauseScope::Department(f.eng), "reorg", &owner)
        .await
        .unwrap();
    let eng = Some(PauseScope::Department(f.eng));
    assert_eq!(paused_scope(&h, f.db_dev).await, eng, "two levels down");
    assert_eq!(paused_scope(&h, f.backend_dev).await, eng, "one level down");
    assert_eq!(paused_scope(&h, f.seller).await, None, "sibling department");
    assert_eq!(paused_scope(&h, f.ceo).await, None, "no department");

    // The tree is read at check time: moving in or out changes the answer.
    h.org
        .move_department(f.seller, Some(f.db_team))
        .await
        .unwrap();
    assert_eq!(paused_scope(&h, f.seller).await, eng);
    h.org
        .move_department(f.db_dev, Some(f.sales))
        .await
        .unwrap();
    assert_eq!(paused_scope(&h, f.db_dev).await, None);

    // A pause lower in the tree does not hold anything above it.
    h.org
        .resume(PauseScope::Department(f.eng), "", &owner)
        .await
        .unwrap();
    h.org
        .pause(PauseScope::Department(f.db_team), "db freeze", &owner)
        .await
        .unwrap();
    assert_eq!(
        paused_scope(&h, f.seller).await,
        Some(PauseScope::Department(f.db_team))
    );
    assert_eq!(paused_scope(&h, f.backend_dev).await, None);
}

#[tokio::test]
async fn company_pause_holds_everyone_and_broadest_scope_is_reported() {
    let h = Harness::new().await;
    let f = firm(&h).await;
    let other = h.company("Other", CompanyPolicy::default()).await;
    let outsider = h.hire(other.id, "Ed", RoleKind::Ceo, None, None).await;
    let owner = human_owner().await;

    h.org
        .pause(PauseScope::Employee(f.db_dev), "one", &owner)
        .await
        .unwrap();
    h.org
        .pause(PauseScope::Department(f.backend), "two", &owner)
        .await
        .unwrap();
    h.org
        .pause(PauseScope::Company(f.company), "everyone", &owner)
        .await
        .unwrap();
    let company = Some(PauseScope::Company(f.company));
    for e in [f.ceo, f.db_dev, f.backend_dev, f.seller] {
        assert_eq!(paused_scope(&h, e).await, company);
    }
    assert_eq!(paused_scope(&h, outsider.id).await, None, "other company");

    // Pauses stack: lifting the company leaves the narrower ones in place.
    h.org
        .resume(PauseScope::Company(f.company), "", &owner)
        .await
        .unwrap();
    let backend = Some(PauseScope::Department(f.backend));
    assert_eq!(paused_scope(&h, f.db_dev).await, backend);
    assert_eq!(paused_scope(&h, f.backend_dev).await, backend);
    assert_eq!(paused_scope(&h, f.ceo).await, None);
    h.org
        .resume(PauseScope::Department(f.backend), "", &owner)
        .await
        .unwrap();
    assert_eq!(
        paused_scope(&h, f.db_dev).await,
        Some(PauseScope::Employee(f.db_dev))
    );
    assert_eq!(paused_scope(&h, f.backend_dev).await, None);
}

#[tokio::test]
async fn paused_employees_agrees_with_is_paused() {
    let h = Harness::new().await;
    let f = firm(&h).await;
    let owner = human_owner().await;
    h.org
        .pause(PauseScope::Department(f.backend), "x", &owner)
        .await
        .unwrap();
    h.org
        .pause(PauseScope::Employee(f.seller), "y", &owner)
        .await
        .unwrap();
    let map = h.org.paused_employees(f.company).await.unwrap();
    assert_eq!(map.len(), 3);
    for e in [f.ceo, f.db_dev, f.backend_dev, f.seller] {
        let single = h.org.is_paused(e).await.unwrap();
        assert_eq!(map.get(&e), single.as_ref(), "{e}");
    }
}

#[tokio::test]
async fn only_a_person_can_pause_or_resume() {
    let mut h = Harness::new().await;
    let f = firm(&h).await;
    let owner = human_owner().await;
    h.drain_events();
    let scope = PauseScope::Employee(f.db_dev);
    for actor in [Actor::Employee(f.ceo), Actor::System] {
        let err = h.org.pause(scope, "self-pause", &actor).await.unwrap_err();
        assert!(matches!(err, OrgError::PermissionDenied(_)), "{err}");
    }
    assert_eq!(paused_scope(&h, f.db_dev).await, None);
    assert!(h.org.pause_history(f.company, 10).await.unwrap().is_empty());
    assert!(h.drain_kinds().is_empty(), "a refused pause emits nothing");

    h.org.pause(scope, "hold", &owner).await.unwrap();
    let err = h
        .org
        .resume(scope, "", &Actor::Employee(f.db_dev))
        .await
        .unwrap_err();
    assert!(matches!(err, OrgError::PermissionDenied(_)), "{err}");
    assert!(paused_scope(&h, f.db_dev).await.is_some());
}

#[tokio::test]
async fn invalid_requests_are_rejected_with_clear_errors() {
    let h = Harness::new().await;
    let f = firm(&h).await;
    let owner = human_owner().await;
    let scope = PauseScope::Department(f.sales);

    let blank = h.org.pause(scope, "   ", &owner).await.unwrap_err();
    assert!(matches!(blank, OrgError::Invalid(_)), "{blank}");
    let long = h
        .org
        .pause(scope, &"x".repeat(501), &owner)
        .await
        .unwrap_err();
    assert!(matches!(long, OrgError::Invalid(_)), "{long}");

    let not_paused = h.org.resume(scope, "", &owner).await.unwrap_err();
    assert!(matches!(not_paused, OrgError::Conflict(_)), "{not_paused}");

    h.org.pause(scope, "hold", &owner).await.unwrap();
    let twice = h.org.pause(scope, "hold", &owner).await.unwrap_err();
    assert!(matches!(twice, OrgError::Conflict(_)), "{twice}");
    assert!(twice.to_string().contains("Sales"), "{twice}");

    let missing = [
        PauseScope::Company(CompanyId::new()),
        PauseScope::Department(DepartmentId::new()),
        PauseScope::Employee(EmployeeId::new()),
    ];
    for s in missing {
        let err = h.org.pause(s, "x", &owner).await.unwrap_err();
        let core: aai_core::CoreError = err.into();
        assert_eq!(core.code(), "not_found", "{s}");
    }
    assert_eq!(h.org.is_paused(EmployeeId::new()).await.unwrap(), None);

    h.org.retire_employee(f.backend_dev).await.unwrap();
    let retired = h
        .org
        .pause(PauseScope::Employee(f.backend_dev), "x", &owner)
        .await
        .unwrap_err();
    assert!(matches!(retired, OrgError::Conflict(_)), "{retired}");
}
