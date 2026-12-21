//! The automatic event recorder and the emergency stop.

use super::*;

#[tokio::test]
async fn security_relevant_events_are_recorded_automatically() {
    let e = env().await;
    let recorder = e.svc.spawn_event_recorder();
    let company = CompanyId::new();
    let leaked = format!("sk-proj-{}", "Ab3De6Gh9Jk2".repeat(5));

    e.bus.publish(Event::new(
        EventKind::TaskCreated,
        "task created",
        json!({ "task_id": TaskId::new() }),
    ));
    e.bus.publish(Event::new(
        EventKind::ModelRequestCompleted,
        "model call",
        json!({}),
    ));
    e.bus.publish(Event::new(
        EventKind::AccountConnected,
        format!("Connected account with key {leaked}"),
        json!({ "api_key": leaked, "provider": "openai" }),
    ));
    e.bus.publish(Event::new(
        EventKind::EmployeeHired,
        "hired Ada",
        json!({ "company_id": company, "employee_id": EmployeeId::new() }),
    ));
    e.bus.publish(Event::new(
        EventKind::AgentStarted,
        "agent started",
        json!({}),
    ));
    e.bus.publish(Event::new(
        EventKind::EmergencyStop,
        "Emergency stop engaged",
        json!({}),
    ));
    // Events this crate publishes itself are not recorded a second time.
    e.bus.publish(Event::new(
        EventKind::SettingsChanged,
        "policy",
        json!({ "source": "aai-security" }),
    ));
    e.bus.publish(Event::new(
        EventKind::SettingsChanged,
        "theme changed",
        json!({ "setting": "ui.theme" }),
    ));

    let mut waited = 0;
    while e.svc.audit().len().await.unwrap() < 4 {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        waited += 1;
        assert!(waited < 500, "the recorder did not record the events");
    }
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let page = e.svc.audit().query(&AuditQuery::default()).await.unwrap();
    let actions: Vec<&str> = page
        .entries
        .iter()
        .rev()
        .map(|r| r.action.as_str())
        .collect();
    assert_eq!(
        actions,
        [
            "event.account_connected",
            "event.employee_hired",
            "event.emergency_stop",
            "event.settings_changed"
        ]
    );
    let hired = &page.entries[2];
    assert_eq!(
        hired.company_id.as_deref(),
        Some(company.to_string().as_str())
    );
    assert_eq!(hired.actor.kind(), ActorKind::System);
    assert!(
        !dump_audit(&e).await.contains(&leaked),
        "event payloads and summaries are redacted too"
    );
    recorder.abort();

    // The classification, kind by kind.
    for kind in [
        EventKind::EmergencyStop,
        EventKind::EmergencyResume,
        EventKind::AccountConnected,
        EventKind::AccountUpdated,
        EventKind::AccountRemoved,
        EventKind::SettingsChanged,
        EventKind::CompanyCreated,
        EventKind::CompanyUpdated,
        EventKind::CompanyDeleted,
        EventKind::EmployeeHired,
        EventKind::EmployeeUpdated,
        EventKind::EmployeeRetired,
        EventKind::ManagerReassigned,
        EventKind::OrdersInContent,
        EventKind::AgentLoopDetected,
        EventKind::TaskDelegationCapped,
    ] {
        assert!(recorded_risk(kind).is_some(), "{kind:?}");
    }
    for kind in [
        EventKind::TaskCreated,
        EventKind::TaskStatusChanged,
        EventKind::ModelRequestCompleted,
        EventKind::AgentStarted,
        EventKind::WorkflowTriggered,
    ] {
        assert!(recorded_risk(kind).is_none(), "{kind:?}");
        assert!(entry_for(&Event::new(kind, "x", json!({}))).is_none());
    }
    assert_eq!(
        recorded_risk(EventKind::AccountRemoved),
        Some(RiskLevel::Critical)
    );
}

#[tokio::test]
async fn emergency_stop_is_never_blocked() {
    // Normal case: recorded with the human who pressed it.
    let e = env().await;
    let (owner, session, token) = e.locked_owner().await;
    let receipt = e
        .svc
        .record_emergency_stop(Some(&session), "runaway agent")
        .await;
    assert_eq!(receipt.decision, Decision::Allow);
    let rec = receipt.recorded.unwrap();
    assert_eq!(
        (rec.action.as_str(), rec.actor.id()),
        ("emergency.stop", Some(owner.id.to_string().as_str()))
    );

    // From the lock screen, with no session at all.
    let receipt = e
        .svc
        .record_emergency_stop(None, "stop from lock screen")
        .await;
    assert_eq!(receipt.decision, Decision::Allow);
    assert_eq!(receipt.recorded.unwrap().actor.kind(), ActorKind::System);

    // A viewer limited to no company, hours after signing in, session revoked: still allowed.
    let viewer = e
        .add_user(
            &session.actor(),
            "Vic",
            Role::Viewer,
            CompanyScope::only([]),
        )
        .await;
    let (vs, _) = e.login(&viewer).await;
    e.svc
        .revoke_user_sessions(&session.actor(), viewer.id)
        .await
        .unwrap();
    assert_eq!(
        e.svc
            .authorize(&vs.actor(), Action::EmergencyStop, &Resource::App)
            .await
            .unwrap(),
        Decision::Allow
    );
    e.svc
        .require(&vs.actor(), Action::EmergencyStop, &Resource::App)
        .await
        .unwrap();
    assert_eq!(
        e.svc
            .record_emergency_stop(Some(&vs), "viewer stop")
            .await
            .decision,
        Decision::Allow
    );
    // The same viewer cannot resume, and neither can an AI employee.
    assert!(
        e.svc
            .require(&vs.actor(), Action::EmergencyResume, &Resource::App)
            .await
            .is_err()
    );
    assert!(matches!(
        e.svc
            .require(
                &Actor::Employee(EmployeeId::new()),
                Action::EmergencyResume,
                &Resource::App
            )
            .await,
        Err(SecurityError::Denied(_))
    ));
    // The owner can, inside the re-authentication window.
    e.svc
        .require(&session.actor(), Action::EmergencyResume, &Resource::App)
        .await
        .unwrap();
    e.clock.advance_secs(400);
    let later = e.authority.authenticate(&token).await.unwrap();
    assert!(matches!(
        e.svc
            .require(&later.actor(), Action::EmergencyResume, &Resource::App)
            .await,
        Err(SecurityError::RequiresReauth)
    ));
    assert_eq!(
        e.svc
            .authorize(&later.actor(), Action::EmergencyStop, &Resource::App)
            .await
            .unwrap(),
        Decision::Allow
    );

    // The database is gone: the decision is still Allow, the missing audit entry is reported.
    e.db.close().await;
    assert_eq!(
        e.svc
            .authorize(&later.actor(), Action::EmergencyStop, &Resource::App)
            .await
            .unwrap(),
        Decision::Allow
    );
    assert_eq!(
        e.svc
            .authorize(&Actor::System, Action::EmergencyStop, &Resource::App)
            .await
            .unwrap(),
        Decision::Allow
    );
    let receipt = e.svc.record_emergency_stop(Some(&later), "db down").await;
    assert_eq!(receipt.decision, Decision::Allow);
    assert!(receipt.recorded.is_none());
    assert!(receipt.audit_error.is_some());
    // Everything else fails closed without the database.
    assert!(
        e.svc
            .authorize(&later.actor(), Action::TaskView, &Resource::App)
            .await
            .is_err()
    );

    // The key store is down: same story.
    let db = aai_storage::Db::open_in_memory().await.unwrap();
    let svc = SecurityService::for_tests(
        db,
        e.bus.clone(),
        Arc::new(BrokenKeys),
        Arc::new(e.clock.clone()),
    );
    let receipt = svc.record_emergency_stop(None, "keys down").await;
    assert_eq!(receipt.decision, Decision::Allow);
    assert!(
        receipt
            .audit_error
            .unwrap()
            .contains("credential manager unavailable")
    );
    // While an ordinary sensitive action is refused when it cannot be audited.
    let authority = svc.take_session_authority().unwrap();
    assert!(matches!(
        authority.bootstrap_owner("Olivia", None).await,
        Err(SecurityError::KeyStore(_))
    ));
}

#[test]
fn runaway_protection_events_land_in_the_trail_with_their_run_and_task() {
    let run = aai_core::id::RunId::new();
    let task = aai_core::id::TaskId::new();
    let entry = entry_for(&Event::new(
        EventKind::AgentLoopDetected,
        "Ada repeated the same call and was parked",
        json!({"stage": "parked", "run_id": run.to_string(), "task_id": task.to_string()}),
    ))
    .expect("a parked run is audited");
    assert_eq!(entry.action, "event.agent_loop_detected");
    assert_eq!(entry.risk, Some(RiskLevel::Medium));
    assert_eq!(entry.run_id, Some(run));
    assert_eq!(entry.task_id, Some(task));

    let capped = entry_for(&Event::new(
        EventKind::TaskDelegationCapped,
        "handed to the owner",
        json!({"task_id": task.to_string()}),
    ))
    .expect("a capped delegation is audited");
    assert_eq!(capped.action, "event.task_delegation_capped");
    assert_eq!(capped.task_id, Some(task));
}
