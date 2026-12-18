//! Dependency overrides.

use super::*;

/// An org chart in which only the listed employees may override dependencies.
struct Org {
    managers: Vec<EmployeeId>,
    asked: AtomicUsize,
}

#[async_trait::async_trait]
impl AuthorityView for Org {
    async fn may_override_dependencies(
        &self,
        actor: Actor,
        _task: TaskId,
    ) -> Result<bool, CoreError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Ok(actor.employee().is_some_and(|e| self.managers.contains(&e)))
    }
}

#[tokio::test]
async fn overriding_a_dependency_requires_authority_and_is_audited() {
    let mut fx = Fx::new().await;
    let manager = fx.add_employee("Grace").await;
    let worker = fx.add_employee("Ada").await;
    let dep = fx.task("Design schema").await;
    let t = fx
        .svc
        .create_task(NewTask {
            dependencies: vec![dep.id],
            spec: aai_tasks::TaskSpec {
                acceptance_criteria: vec!["api responds".into()],
                ..Default::default()
            },
            ..fx.new_task("Build API")
        })
        .await
        .unwrap();
    let blockers = TaskFilter::company(fx.company).with_blockers(true);
    assert_eq!(fx.svc.list_tasks(&blockers).await.unwrap().len(), 1);

    // Without an authority view, nobody but the owner may.
    for actor in [Actor::Employee(manager), Actor::System] {
        let err = fx
            .svc
            .override_dependency(t.id, dep.id, actor, "we cannot wait")
            .await
            .unwrap_err();
        assert!(matches!(err, TaskError::NotAuthorised(_)), "{err}");
    }
    let org = Arc::new(Org {
        managers: vec![manager],
        asked: AtomicUsize::new(0),
    });
    let svc = fx.svc.with_authority(org.clone());
    // The view decides: an ordinary employee is refused...
    let err = svc
        .override_dependency(t.id, dep.id, Actor::Employee(worker), "I want to start")
        .await
        .unwrap_err();
    assert!(
        matches!(&err, TaskError::NotAuthorised(m) if m.contains("Build API")),
        "{err}"
    );
    assert_eq!(CoreError::from(err).code(), "permission_denied");
    assert_eq!(org.asked.load(Ordering::SeqCst), 1);
    assert_eq!(
        fx.status(t.id).await,
        TaskStatus::Backlog,
        "nothing changed"
    );
    assert!(
        svc.list_dependency_overrides(t.id)
            .await
            .unwrap()
            .is_empty()
    );
    // ...a justification is mandatory...
    let err = svc
        .override_dependency(t.id, dep.id, Actor::Employee(manager), "   ")
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::Invalid(_)));
    fx.drain();

    // ...and the authorised manager's decision is recorded and published.
    let record = svc
        .override_dependency(
            t.id,
            dep.id,
            Actor::Employee(manager),
            "schema is frozen in practice; API work can begin",
        )
        .await
        .unwrap();
    assert_eq!(record.actor, Actor::Employee(manager));
    let events = fx.drain();
    let audit = events
        .iter()
        .find(|e| e.payload["change"] == "dependency_overridden")
        .unwrap();
    assert_eq!(audit.kind, EventKind::TaskUpdated);
    assert_eq!(
        audit.payload["actor"],
        serde_json::json!({"kind": "employee", "id": manager})
    );
    assert_eq!(audit.payload["depends_on_id"], serde_json::json!(dep.id));
    assert_eq!(
        audit.payload["justification"],
        "schema is frozen in practice; API work can begin"
    );
    assert!(audit.summary.contains("overridden by employee"));

    // The task is startable now; the dependency itself is untouched and still listed.
    assert_eq!(fx.status(t.id).await, TaskStatus::Ready);
    assert_eq!(fx.status(dep.id).await, TaskStatus::Backlog);
    let detail = fx.svc.task_detail(t.id).await.unwrap();
    assert_eq!(detail.dependency_overrides, vec![record.clone()]);
    assert_eq!(detail.dependencies.len(), 1);
    assert!(detail.blocking.is_empty());
    assert!(fx.svc.list_tasks(&blockers).await.unwrap().is_empty());
    let promoted = fx.svc.status_history(t.id).await.unwrap().pop().unwrap();
    assert_eq!(
        (promoted.to, promoted.cause.as_str(), promoted.actor),
        (
            TaskStatus::Ready,
            "dependency_change",
            Actor::Employee(manager)
        )
    );
    // A full recomputation does not undo the decision.
    assert!(
        fx.svc
            .refresh_readiness(fx.company)
            .await
            .unwrap()
            .is_empty()
    );
    let claim = fx.svc.claim(t.id, worker).await.unwrap();
    assert_eq!(claim.task.status, TaskStatus::InProgress);

    // Nothing else is weakened: completion still needs its evidence.
    let err = fx
        .svc
        .complete(t.id, TaskResult::default())
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::UnverifiedCriteria { .. }));

    // The owner needs no view, and is never asked about.
    let dep2 = fx.task("dep2").await;
    let t2 = fx.task_depending_on("t2", &[dep2.id]).await;
    let asked = org.asked.load(Ordering::SeqCst);
    fx.svc
        .override_dependency(t2.id, dep2.id, Actor::Owner, "owner's call")
        .await
        .unwrap();
    assert_eq!(org.asked.load(Ordering::SeqCst), asked);
    assert_eq!(fx.status(t2.id).await, TaskStatus::Ready);

    // Revoking restores the rule for work that has not started.
    fx.svc
        .revoke_dependency_override(t2.id, dep2.id, Actor::Owner)
        .await
        .unwrap();
    assert_eq!(fx.status(t2.id).await, TaskStatus::Planned);
    assert!(matches!(
        fx.svc
            .revoke_dependency_override(t2.id, dep2.id, Actor::Owner)
            .await
            .unwrap_err(),
        TaskError::NotFound { .. }
    ));
    // Removing the dependency edge removes its override with it.
    fx.svc
        .override_dependency(t2.id, dep2.id, Actor::Owner, "again")
        .await
        .unwrap();
    fx.svc.remove_dependency(t2.id, dep2.id).await.unwrap();
    fx.svc.add_dependency(t2.id, dep2.id).await.unwrap();
    assert!(
        fx.svc
            .list_dependency_overrides(t2.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(fx.status(t2.id).await, TaskStatus::Planned);

    // Only a real, incomplete dependency can be overridden.
    let unrelated = fx.task("unrelated").await;
    assert!(matches!(
        fx.svc
            .override_dependency(t2.id, unrelated.id, Actor::Owner, "x")
            .await
            .unwrap_err(),
        TaskError::NotFound { .. }
    ));
    fx.finish(dep2.id, worker).await;
    assert!(matches!(
        fx.svc
            .override_dependency(t2.id, dep2.id, Actor::Owner, "x")
            .await
            .unwrap_err(),
        TaskError::Invalid(_)
    ));
}

#[tokio::test]
async fn a_failing_authority_lookup_is_an_error_not_an_approval() {
    struct Broken;
    #[async_trait::async_trait]
    impl AuthorityView for Broken {
        async fn may_override_dependencies(
            &self,
            _actor: Actor,
            _task: TaskId,
        ) -> Result<bool, CoreError> {
            Err(CoreError::Internal("org chart unavailable".into()))
        }
    }
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dep = fx.task("dep").await;
    let t = fx.task_depending_on("t", &[dep.id]).await;
    let err = fx
        .svc
        .with_authority(Arc::new(Broken))
        .override_dependency(t.id, dep.id, Actor::Employee(who), "please")
        .await
        .unwrap_err();
    assert!(
        matches!(&err, TaskError::Authority(m) if m.contains("org chart unavailable")),
        "{err}"
    );
    assert_eq!(fx.status(t.id).await, TaskStatus::Backlog);
}
