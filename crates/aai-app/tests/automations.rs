//! Automations through the application: created from a starter, switched
//! on, run by hand with the engine running, held for a person's decision,
//! and refused when this version cannot do what they ask.

use aai_app::AppCore;
use aai_automation::{RunStatus, Step, StepKind, Trigger, WorkflowRunId, WorkflowSpec};
use aai_comms::NotificationFilter;
use aai_core::CoreError;
use aai_core::id::CompanyId;
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_tasks::{TaskFilter, TaskStatus};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

struct World {
    core: AppCore,
    mock: MockProvider,
    company: CompanyId,
    owner: aai_security::Actor,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mock = MockProvider::new(&["m"]);
    let acc = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
    core.gateway.discover_models(acc.id).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    World {
        core,
        mock,
        company,
        owner: session.actor(),
        _dir: dir,
    }
}

/// Wait until the run reaches `status` (the engine runs in the background).
async fn wait_for(core: &AppCore, run: WorkflowRunId, status: RunStatus) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let now = core.automation_run(run).await.unwrap().run;
        if now.status == status {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "run stayed {:?} (error: {:?}), expected {status:?}",
            now.status,
            now.error
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_starter_creates_real_work_when_run_and_is_off_until_switched_on() {
    let w = world().await;
    let handle = w.core.start_automation().await.unwrap();

    // Needs a company: it adds a task to one.
    assert!(matches!(
        w.core
            .automation_create(&w.owner, "app-weekly-status-task", None, None)
            .await,
        Err(CoreError::Invalid(_))
    ));
    let wf = w
        .core
        .automation_create(
            &w.owner,
            "app-weekly-status-task",
            Some(w.company),
            Some("Europe/Warsaw"),
        )
        .await
        .unwrap();
    assert!(!wf.spec.enabled, "a new automation starts switched off");

    let list = w.core.automations_list(None).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].company_name.as_deref(), Some("Studio"));
    assert_eq!(list[0].trigger, "Every Monday at 09:00 (Europe/Warsaw)");
    assert!(
        list[0].next_run_at.is_none(),
        "switched off: nothing scheduled"
    );
    assert_eq!(list[0].stats.total, 0);

    let skipped = w.core.automation_run_now(&w.owner, wf.id).await.unwrap();
    assert!(skipped.run.is_none());
    assert!(skipped.skipped.unwrap().contains("switched off"));

    w.core
        .automation_set_enabled(&w.owner, wf.id, true)
        .await
        .unwrap();
    assert!(
        w.core.automations_list(None).await.unwrap()[0]
            .next_run_at
            .is_some()
    );
    let run = w
        .core
        .automation_run_now(&w.owner, wf.id)
        .await
        .unwrap()
        .run
        .unwrap();
    wait_for(&w.core, run.id, RunStatus::Succeeded).await;

    let tasks = w
        .core
        .tasks
        .list_tasks(&TaskFilter::default())
        .await
        .unwrap();
    let made = tasks
        .iter()
        .find(|t| t.title == "Weekly status summary")
        .expect("the automation created the task");
    assert!(made.description.contains("Created by automation"));
    let notes = w
        .core
        .notifications
        .list(&NotificationFilter::default())
        .await
        .unwrap();
    assert!(notes.iter().any(|n| n.title == "Weekly status task added"));
    let runs = w.core.automation_runs(Some(wf.id), 10).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].workflow_name, "Weekly status task");

    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn what_this_version_cannot_do_is_refused_and_only_people_decide() {
    let w = world().await;
    let system = aai_security::Actor::System;

    // A starter whose first step has no service behind it.
    let refused = w
        .core
        .automation_create(&w.owner, "morning-industry-research", None, None)
        .await;
    match refused {
        Err(CoreError::Conflict(m)) => assert!(m.contains("Not available in this version"), "{m}"),
        other => panic!("{other:?}"),
    }
    let research = w
        .core
        .automation_templates()
        .into_iter()
        .find(|t| t.key == "morning-industry-research")
        .unwrap();
    assert!(!research.availability.runnable());

    // Not a person: refused before anything changes.
    assert!(matches!(
        w.core
            .automation_create(&system, "app-weekday-review-reminder", None, None)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(w.core.automations_list(None).await.unwrap().is_empty());

    // A definition made elsewhere with an unavailable step cannot be switched on.
    let mut spec = WorkflowSpec::new(
        "Report",
        Trigger::Manual,
        vec![Step::action(
            "r",
            "report.generate",
            json!({"kind": "release"}),
        )],
    );
    spec.enabled = false;
    let bad = w.core.automation.create(spec).await.unwrap();
    assert!(matches!(
        w.core.automation_set_enabled(&w.owner, bad.id, true).await,
        Err(CoreError::Conflict(_))
    ));
    w.core.automation_delete(&w.owner, bad.id).await.unwrap();
    assert!(w.core.automations_list(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_held_step_waits_for_a_person_and_a_rejection_stops_the_run() {
    let w = world().await;
    let handle = w.core.start_automation().await.unwrap();
    let spec = WorkflowSpec::new(
        "Gated notice",
        Trigger::Manual,
        vec![
            Step::new(
                "gate",
                StepKind::Approval {
                    prompt: "Send the notice?".into(),
                    timeout_secs: None,
                    if_unanswered: Default::default(),
                    on_reject: None,
                },
            )
            .then("notify"),
            Step::action(
                "notify",
                "notify.owner",
                json!({"title": "Gated notice sent"}),
            ),
        ],
    );
    let wf = w.core.automation.create(spec).await.unwrap();

    let first = w
        .core
        .automation_run_now(&w.owner, wf.id)
        .await
        .unwrap()
        .run
        .unwrap();
    wait_for(&w.core, first.id, RunStatus::WaitingApproval).await;
    let pending = w.core.automation_approvals().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].approval.prompt, "Send the notice?");
    let waiting = w
        .core
        .digest
        .needs_attention(
            aai_digest::OWNER,
            aai_core::now(),
            &aai_digest::AttentionOptions::default(),
        )
        .await
        .unwrap();
    let item = waiting
        .iter()
        .find(|i| i.kind == aai_digest::AttentionKind::AutomationApproval)
        .expect("a held automation is listed under needs you");
    assert_eq!(item.detail.as_deref(), Some("Send the notice?"));
    let toast = aai_app::desktop_notify::candidate_from_attention(item).unwrap();
    assert_eq!(toast.kind, aai_notify::NotifyKind::AutomationApproval);

    assert!(matches!(
        w.core
            .automation_decide(&aai_security::Actor::System, first.id, true, None)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    w.core
        .automation_decide(&w.owner, first.id, true, Some("fine".into()))
        .await
        .unwrap();
    wait_for(&w.core, first.id, RunStatus::Succeeded).await;

    let second = w
        .core
        .automation_run_now(&w.owner, wf.id)
        .await
        .unwrap()
        .run
        .unwrap();
    wait_for(&w.core, second.id, RunStatus::WaitingApproval).await;
    w.core
        .automation_decide(&w.owner, second.id, false, None)
        .await
        .unwrap();
    wait_for(&w.core, second.id, RunStatus::Cancelled).await;
    // Deciding again is refused: nothing is waiting.
    assert!(matches!(
        w.core
            .automation_decide(&w.owner, second.id, true, None)
            .await,
        Err(CoreError::Conflict(_))
    ));

    let notes = w
        .core
        .notifications
        .list(&NotificationFilter::default())
        .await
        .unwrap();
    assert_eq!(
        notes
            .iter()
            .filter(|n| n.title == "Gated notice sent")
            .count(),
        1,
        "only the approved run sent it"
    );
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_emergency_stop_holds_a_step_waiting_for_approval() {
    let w = world().await;
    let handle = w.core.start_automation().await.unwrap();
    let spec = WorkflowSpec::new(
        "Gated notice",
        Trigger::Manual,
        vec![
            Step::new(
                "gate",
                StepKind::Approval {
                    prompt: "Send the notice?".into(),
                    timeout_secs: None,
                    if_unanswered: Default::default(),
                    on_reject: None,
                },
            )
            .then("notify"),
            Step::action(
                "notify",
                "notify.owner",
                json!({"title": "Gated notice sent"}),
            ),
        ],
    );
    let wf = w.core.automation.create(spec).await.unwrap();
    let run = w
        .core
        .automation_run_now(&w.owner, wf.id)
        .await
        .unwrap()
        .run
        .unwrap();
    wait_for(&w.core, run.id, RunStatus::WaitingApproval).await;

    w.core.set_emergency_stop(true).await.unwrap();
    let approved = w.core.automation_decide(&w.owner, run.id, true, None).await;
    assert!(
        matches!(&approved, Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)),
        "{approved:?}"
    );
    // Released: still waiting for the owner, nothing was sent.
    w.core.set_emergency_stop(false).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let now = w.core.automation_run(run.id).await.unwrap().run;
    assert_eq!(now.status, RunStatus::WaitingApproval);
    assert_eq!(w.core.automation_approvals().await.unwrap().len(), 1);
    let sent = |notes: &[aai_comms::Notification]| {
        notes
            .iter()
            .filter(|n| n.title == "Gated notice sent")
            .count()
    };
    let notes = w
        .core
        .notifications
        .list(&NotificationFilter::default())
        .await
        .unwrap();
    assert_eq!(
        sent(&notes),
        0,
        "nothing ran on a decision taken under the stop"
    );

    // The owner decides again after the release, and only then it runs.
    w.core
        .automation_decide(&w.owner, run.id, true, None)
        .await
        .unwrap();
    wait_for(&w.core, run.id, RunStatus::Succeeded).await;
    let notes = w
        .core
        .notifications
        .list(&NotificationFilter::default())
        .await
        .unwrap();
    assert_eq!(sent(&notes), 1);
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_automation_starts_work_through_the_work_layer_and_the_stop_holds_it() {
    let w = world().await;
    let handle = w.core.start_automation().await.unwrap();
    let ada = w
        .core
        .org
        .hire_employee(NewEmployee::new(
            w.company,
            "Ada",
            "Developer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    let mut spec = WorkflowSpec::new(
        "Start a task",
        Trigger::Manual,
        vec![
            Step::action(
                "create",
                "task.create",
                json!({"title": "Tidy the docs", "assignee_id": ada.to_string()}),
            )
            .then("start"),
            Step::action(
                "start",
                "task.start",
                json!({"task_id": "{{ steps.create.output.task_id }}"}),
            ),
        ],
    );
    spec.company = Some(w.company);
    let wf = w.core.automation.create(spec).await.unwrap();

    w.mock.push(MockStep::Text("Docs tidied.".into()));
    let run = w
        .core
        .automation_run_now(&w.owner, wf.id)
        .await
        .unwrap()
        .run
        .unwrap();
    wait_for(&w.core, run.id, RunStatus::Succeeded).await;
    assert!(w.core.wait_for_idle(Duration::from_secs(20)).await);
    let task = w
        .core
        .tasks
        .list_tasks(&TaskFilter::default())
        .await
        .unwrap()
        .into_iter()
        .find(|t| t.title == "Tidy the docs")
        .unwrap();
    // No acceptance criteria to check, so the finished work completes the task.
    assert_eq!(
        task.status,
        TaskStatus::Completed,
        "the employee did the work"
    );

    // With the emergency stop engaged nothing starts.
    w.core.set_emergency_stop(true).await.unwrap();
    let stopped = w.core.automation_run_now(&w.owner, wf.id).await.unwrap();
    assert!(stopped.run.is_none());
    assert!(stopped.skipped.unwrap().contains("emergency stop"));
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn run_options_are_the_owners_choice_and_shown_in_the_list() {
    use aai_app::automations::{RunOptions, SourceState};
    use aai_automation::MissedRunPolicy;
    let w = world().await;
    let mut made = Vec::new();
    for _ in 0..2 {
        let wf = w
            .core
            .automation_create(&w.owner, "app-weekday-review-reminder", None, None)
            .await
            .unwrap();
        made.push(
            w.core
                .automation_set_enabled(&w.owner, wf.id, true)
                .await
                .unwrap(),
        );
    }
    let (first, second) = (&made[0], &made[1]);
    let options = RunOptions {
        missed: Some(MissedRunPolicy::Skip),
        retries: 1,
        first_wait_secs: 300,
        run_after: Some(first.id),
    };
    assert!(matches!(
        w.core
            .automation_run_options_set(&aai_security::Actor::System, second.id, &options)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    let saved = w
        .core
        .automation_run_options_set(&w.owner, second.id, &options)
        .await
        .unwrap();
    assert_eq!(saved, options);

    let find = |list: Vec<aai_app::automations::AutomationView>| {
        list.into_iter()
            .find(|a| a.workflow.id == second.id)
            .unwrap()
    };
    let view = find(w.core.automations_list(None).await.unwrap());
    assert_eq!(view.run_options, options);
    assert!(view.next_run_at.is_none(), "its own schedule rests");
    let after = view.run_after.unwrap();
    assert_eq!(after.name.as_deref(), Some("Morning review reminder"));
    assert_eq!(after.state, SourceState::On);
    let now = aai_core::now();
    let calendar = w
        .core
        .schedule_calendar(now, now + chrono::Duration::days(7))
        .await
        .unwrap();
    assert_eq!(calendar.schedules.len(), 1);

    // Deleting the first one never sends the second back to its schedule.
    w.core.automation_delete(&w.owner, first.id).await.unwrap();
    let view = find(w.core.automations_list(None).await.unwrap());
    assert_eq!(view.run_after.unwrap().state, SourceState::Deleted);
    assert!(view.next_run_at.is_none());

    // Other choices can still be saved while the link is broken.
    let kept = RunOptions {
        retries: 0,
        ..options.clone()
    };
    assert_eq!(
        w.core
            .automation_run_options_set(&w.owner, second.id, &kept)
            .await
            .unwrap(),
        kept
    );
}

#[tokio::test]
async fn only_the_owner_puts_a_question_in_front_of_a_step_or_takes_it_away() {
    use aai_app::automations::{AskStep, Unanswered};
    let w = world().await;
    let handle = w.core.start_automation().await.unwrap();
    let notice = Step::action("notify", "notify.owner", json!({"title": "Asked notice"}));
    let wf = w
        .core
        .automation
        .create(WorkflowSpec::new("Notice", Trigger::Manual, vec![notice]))
        .await
        .unwrap();
    let ask = AskStep {
        question: "Send the notice?".into(),
        if_unanswered: Unanswered::Remind { hours: 24 },
    };

    let system = aai_security::Actor::System;
    assert!(matches!(
        w.core
            .automation_ask_set(&system, wf.id, "notify", Some(&ask))
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    let asked = w
        .core
        .automation_ask_set(&w.owner, wf.id, "notify", Some(&ask))
        .await
        .unwrap();
    assert_eq!((asked.version, asked.spec.steps.len()), (2, 2));

    let run = w
        .core
        .automation_run_now(&w.owner, wf.id)
        .await
        .unwrap()
        .run
        .unwrap();
    wait_for(&w.core, run.id, RunStatus::WaitingApproval).await;
    let pending = w.core.automation_approvals().await.unwrap();
    assert_eq!(pending[0].approval.prompt, "Send the notice?");

    // Nobody but the owner loosens it, and the waiting run keeps its question.
    assert!(matches!(
        w.core
            .automation_ask_set(&system, wf.id, "notify", None)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    w.core
        .automation_ask_set(&w.owner, wf.id, "notify", None)
        .await
        .unwrap();
    assert!(matches!(
        w.core
            .automation_ask_set(&w.owner, wf.id, "notify", None)
            .await,
        Err(CoreError::Conflict(_))
    ));
    wait_for(&w.core, run.id, RunStatus::WaitingApproval).await;
    w.core
        .automation_decide(&w.owner, run.id, false, None)
        .await
        .unwrap();
    wait_for(&w.core, run.id, RunStatus::Cancelled).await;
    let sent = w
        .core
        .notifications
        .list(&NotificationFilter::default())
        .await
        .unwrap();
    assert!(!sent.iter().any(|n| n.title == "Asked notice"));

    let next = w
        .core
        .automation_run_now(&w.owner, wf.id)
        .await
        .unwrap()
        .run
        .unwrap();
    wait_for(&w.core, next.id, RunStatus::Succeeded).await;
    handle.shutdown().await.unwrap();
}
