//! Claiming tasks.

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_claims_have_exactly_one_winner() {
    let mut fx = Fx::new().await;
    let t = fx.task("contested").await;
    fx.go(t.id, TaskStatus::Ready).await;
    let mut employees = Vec::new();
    for i in 0..12 {
        employees.push(fx.add_employee(&format!("agent {i}")).await);
    }
    fx.drain();

    let mut handles = Vec::new();
    for e in &employees {
        let svc = fx.svc.clone();
        let (task, employee) = (t.id, *e);
        handles.push(tokio::spawn(async move {
            (employee, svc.claim(task, employee).await)
        }));
    }
    let mut winners = Vec::new();
    let mut losers = 0;
    for h in handles {
        match h.await.unwrap() {
            (e, Ok(claim)) => {
                assert_eq!(claim.from, TaskStatus::Ready);
                assert_eq!(claim.task.status, TaskStatus::InProgress);
                winners.push(e);
            }
            (
                e,
                Err(TaskError::ClaimRejected {
                    employee,
                    holder,
                    status,
                    ..
                }),
            ) => {
                assert_eq!(employee, e);
                assert!(holder.is_some());
                assert_eq!(status, TaskStatus::InProgress);
                losers += 1;
            }
            (_, Err(other)) => panic!("unexpected error: {other}"),
        }
    }
    assert_eq!(winners.len(), 1, "exactly one agent may start the task");
    assert_eq!(losers, employees.len() - 1);
    let stored = fx.svc.get_task(t.id).await.unwrap();
    assert_eq!(stored.assignee, Some(winners[0]));
    assert_eq!(stored.status, TaskStatus::InProgress);
    assert!(stored.started_at.is_some());

    // One claim in the history, attributed to the winner; one pair of events.
    let history = fx.svc.status_history(t.id).await.unwrap();
    let claims: Vec<_> = history.iter().filter(|h| h.cause == "claimed").collect();
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].actor, Actor::Employee(winners[0]));
    assert_eq!(
        (claims[0].from, claims[0].to),
        (Some(TaskStatus::Ready), TaskStatus::InProgress)
    );
    let events = fx.drain();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].kind, EventKind::TaskAssigned);
    assert_eq!(events[1].kind, EventKind::TaskStatusChanged);
    assert_eq!(events[1].payload["cause"], "claimed");

    // The winner cannot start it a second time either.
    assert!(matches!(
        fx.svc.claim(t.id, winners[0]).await.unwrap_err(),
        TaskError::ClaimRejected { .. }
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_claim_is_atomic_in_the_database_itself() {
    // A file database with a real pool, and the compare-and-set issued
    // directly, without the service's in-process lock in the way.
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("claims.db")).await.unwrap();
    let svc = TaskService::new(db.clone(), EventBus::new(64));
    let company = aai_core::id::CompanyId::new();
    sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Acme', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
        .bind(company.to_string())
        .execute(db.pool())
        .await
        .unwrap();
    let mut employees = Vec::new();
    for i in 0..8 {
        let id = EmployeeId::new();
        sqlx::query(
            "INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at)
             VALUES (?, ?, ?, 'Engineer', 'specialist', 'active', '2026-01-01T00:00:00Z')",
        )
        .bind(id.to_string())
        .bind(company.to_string())
        .bind(format!("agent {i}"))
        .execute(db.pool())
        .await
        .unwrap();
        employees.push(id);
    }
    for round in 0..5 {
        let t = svc
            .create_task(NewTask {
                status: Some(TaskStatus::Ready),
                ..NewTask::new(company, format!("round {round}"))
            })
            .await
            .unwrap();
        let mut handles = Vec::new();
        for e in &employees {
            let repo = TaskRepo::new(db.pool().clone());
            let (task, employee) = (t.id, *e);
            handles.push(tokio::spawn(async move {
                repo.try_claim(
                    task,
                    company,
                    employee,
                    aai_core::now(),
                    Actor::Employee(employee),
                )
                .await
                .unwrap()
            }));
        }
        let mut won = 0;
        for h in handles {
            if h.await.unwrap().is_some() {
                won += 1;
            }
        }
        assert_eq!(won, 1, "round {round}");
        let history = svc.status_history(t.id).await.unwrap();
        assert_eq!(history.iter().filter(|h| h.cause == "claimed").count(), 1);
    }
    db.close().await;
}

#[tokio::test]
async fn claims_respect_ownership_and_dependencies() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let bob = fx.add_employee("Bob").await;

    // Assigned to Ada: Bob cannot take it, Ada can start it.
    let t = fx.task("t").await;
    fx.go(t.id, TaskStatus::Ready).await;
    fx.svc.assign(t.id, ada).await.unwrap();
    let err = fx.svc.claim(t.id, bob).await.unwrap_err();
    let TaskError::ClaimRejected { holder, reason, .. } = &err else {
        panic!("{err}");
    };
    assert_eq!(*holder, Some(ada));
    assert!(reason.contains("assigned to employee"), "{reason}");
    assert_eq!(CoreError::from(err).code(), "conflict");
    let claim = fx.svc.claim(t.id, ada).await.unwrap();
    assert_eq!(
        (claim.from, claim.task.status),
        (TaskStatus::Assigned, TaskStatus::InProgress)
    );
    assert_eq!(claim.task.started_at, Some(claim.claimed_at));

    // Not startable: backlog, or Ready by stale state with an open dependency.
    let backlog = fx.task("backlog").await;
    assert!(matches!(
        fx.svc.claim(backlog.id, bob).await.unwrap_err(),
        TaskError::ClaimRejected { .. }
    ));
    let dep = fx.task("dep").await;
    let gated = fx.task_depending_on("gated", &[dep.id]).await;
    fx.force_status(gated.id, TaskStatus::Ready).await;
    let err = fx.svc.claim(gated.id, bob).await.unwrap_err();
    assert!(
        matches!(&err, TaskError::ClaimRejected { reason, .. } if reason.contains("incomplete dependencies")),
        "{err}"
    );
    assert_eq!(fx.svc.get_task(gated.id).await.unwrap().assignee, None);

    // Unknown or foreign employees are rejected before anything is tried.
    assert!(matches!(
        fx.svc
            .claim(backlog.id, EmployeeId::new())
            .await
            .unwrap_err(),
        TaskError::NotFound { .. }
    ));
    let other = fx.add_company("Other").await;
    let outsider = fx.add_employee_in(other, "Eve").await;
    assert!(matches!(
        fx.svc.claim(backlog.id, outsider).await.unwrap_err(),
        TaskError::CrossCompany(_)
    ));
}
