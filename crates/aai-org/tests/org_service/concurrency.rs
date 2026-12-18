//! Concurrent hires against the headcount limit.

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_hires_never_exceed_the_limit() {
    // A file-backed database has a real multi-connection pool, unlike the in-memory one.
    let dir = tempfile::tempdir().unwrap();
    let db = aai_storage::Db::open(&dir.path().join("org.db"))
        .await
        .unwrap();
    let org = OrgService::new(db.clone(), aai_core::EventBus::new(64));
    let c = org
        .create_company(NewCompany {
            policy: CompanyPolicy {
                max_employees: 5,
                ..Default::default()
            },
            ..NewCompany::named("Acme")
        })
        .await
        .unwrap();

    let mut tasks = Vec::new();
    for i in 0..16 {
        let org = org.clone();
        let role = if i % 2 == 0 {
            RoleKind::Ceo
        } else {
            RoleKind::Specialist
        };
        tasks.push(tokio::spawn(async move {
            org.hire_employee(new_employee(c.id, &format!("E{i}"), role, None, None))
                .await
        }));
    }
    let mut hired = 0;
    for t in tasks {
        match t.await.unwrap() {
            Ok(_) => hired += 1,
            Err(OrgError::PolicyLimit(_) | OrgError::Conflict(_)) => {}
            Err(other) => panic!("unexpected error under contention: {other}"),
        }
    }
    assert_eq!(hired, 5);
    let staff = org.list_employees(c.id, true).await.unwrap();
    assert_eq!(staff.len(), 5);
    assert!(
        staff
            .iter()
            .filter(|e| e.role_kind == RoleKind::Ceo)
            .count()
            <= 1
    );
    db.close().await;
}
