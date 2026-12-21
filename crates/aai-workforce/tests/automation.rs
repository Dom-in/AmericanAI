//! Automations doing real work: the engine from `aai-automation` driving the
//! workforce executor against a real database, task engine, organisation and
//! notification service.

use aai_automation::{
    ActionCall, ActionExecutor, ActionOutcome, AutomationService, EngineConfig, ManualClock,
    RunContext, RunFilter, RunStatus, Schedule, ScheduleSpec, Step, Trigger, TriggerInfo,
    TriggerKind, TriggerOutcome, Workflow, WorkflowId, WorkflowRunId, WorkflowSpec,
};
use aai_comms::{CommsResult, CommsService, Directory, NotificationFilter, NotificationService};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_core::{ApprovalPolicy, EventBus, EventKind};
use aai_gateway::*;
use aai_org::{CompanyPolicy, NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_runtime::{Engine, EngineConfig as RuntimeConfig, NoTools, Run};
use aai_storage::Db;
use aai_tasks::{
    Actor, NewTask, Origin, TaskFilter, TaskResult, TaskService, TaskStatus, Transition,
};
use aai_workforce::*;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

struct World {
    db: Db,
    bus: EventBus,
    tasks: TaskService,
    org: OrgService,
    notifications: NotificationService,
    stop: Arc<AtomicBool>,
    company: CompanyId,
    employee: EmployeeId,
    worker: Worker,
    mock: MockProvider,
}

async fn world() -> World {
    world_with(CompanyPolicy::default()).await
}

async fn world_with(policy: CompanyPolicy) -> World {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let tasks = TaskService::new(db.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let notifications = NotificationService::new(db.clone(), bus.clone());
    let stop = Arc::new(AtomicBool::new(false));

    // A real worker over a mock model provider.
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let models = RoutedModels::new(&db, router).with_retry(RetryConfig {
        max_retries: 0,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
        max_retry_after: Duration::ZERO,
    });
    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(models),
        Arc::new(NoTools),
        Arc::new(|_: &Run| None::<String>),
        RuntimeConfig::default(),
    );
    let dispatcher = Dispatcher::new(tasks.clone(), engine, Arc::new(OrgStaff::new(org.clone())));
    let worker = Worker::new(
        dispatcher,
        tasks.clone(),
        stop.clone(),
        WorkerConfig {
            max_concurrent: 2,
            interval: Duration::from_millis(10),
            retry_initial: Duration::from_secs(30),
            retry_max: Duration::from_secs(600),
        },
    );
    let mock = MockProvider::new(&["m"]);
    let acc = gw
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
    gw.install_provider(acc.id, Arc::new(mock.clone()));
    gw.discover_models(acc.id).await.unwrap();

    let company = org
        .create_company(NewCompany {
            policy,
            ..NewCompany::named("Studio")
        })
        .await
        .unwrap()
        .id;
    let employee = org
        .hire_employee(NewEmployee::new(
            company,
            "Ada",
            "Development Manager",
            RoleKind::Manager,
        ))
        .await
        .unwrap()
        .id;
    World {
        db,
        bus,
        tasks,
        org,
        notifications,
        stop,
        company,
        employee,
        worker,
        mock,
    }
}

impl World {
    fn actions(&self) -> WorkforceActions {
        WorkforceActions::new(
            self.tasks.clone(),
            self.org.clone(),
            self.notifications.clone(),
            self.stop.clone(),
        )
    }

    fn config() -> EngineConfig {
        EngineConfig {
            max_idle: Duration::from_millis(20),
            ..EngineConfig::default()
        }
    }

    /// An engine without the background loop, driven by `tick`.
    fn service(&self, actions: WorkforceActions) -> AutomationService {
        automation_service(self.db.clone(), self.bus.clone(), actions, Self::config()).build()
    }

    async fn all_tasks(&self) -> Vec<aai_tasks::Task> {
        self.tasks.list_tasks(&TaskFilter::default()).await.unwrap()
    }

    fn spec(&self, name: &str, trigger: Trigger, steps: Vec<Step>) -> WorkflowSpec {
        let mut spec = WorkflowSpec::new(name, trigger, steps);
        spec.company = Some(self.company);
        spec
    }
}

async fn runs_of(service: &AutomationService, wf: WorkflowId) -> Vec<aai_automation::WorkflowRun> {
    service
        .list_runs(&RunFilter {
            workflow: Some(wf),
            ..RunFilter::default()
        })
        .await
        .unwrap()
        .items
}

/// Poll until `check` holds (the background loop works on its own schedule).
async fn eventually<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    for _ in 0..500 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}

fn on_event(kinds: Vec<EventKind>, filter: &str) -> Trigger {
    Trigger::Event {
        kinds,
        topics: vec![],
        filter: filter.into(),
    }
}

async fn run_now(service: &AutomationService, wf: &Workflow) -> WorkflowRunId {
    match service
        .trigger_manually(wf.id, Value::Null, Some("owner".into()))
        .await
        .unwrap()
    {
        TriggerOutcome::Started(run) => run.id,
        other => panic!("not started: {other:?}"),
    }
}

#[tokio::test]
async fn a_schedule_creates_a_task_that_the_worker_then_picks_up() {
    let w = world().await;
    let clock = ManualClock::new(chrono::Utc::now());
    let service = automation_service(w.db.clone(), w.bus.clone(), w.actions(), World::config())
        .clock(Arc::new(clock.clone()))
        .build();
    let wf = service
        .create(w.spec(
            "Morning chores",
            Trigger::Schedule {
                schedule: Schedule::new(ScheduleSpec::EveryMinutes { minutes: 1 }),
            },
            vec![Step::action(
                "create",
                "task.create",
                json!({"title": "Water the plants", "assignee_id": w.employee.to_string(), "priority": "high"}),
            )],
        ))
        .await
        .unwrap();
    let handle = start_automation(service.clone()).await.unwrap();
    assert!(w.all_tasks().await.is_empty(), "nothing is due yet");

    clock.advance(chrono::Duration::seconds(61));
    eventually("the schedule to create the task", || async {
        !w.all_tasks().await.is_empty()
    })
    .await;
    let created = w.all_tasks().await;
    assert_eq!(created.len(), 1);
    let task = &created[0];
    assert_eq!(task.title, "Water the plants");
    assert_eq!(task.assignee, Some(w.employee));
    assert_eq!(task.status, TaskStatus::Assigned);
    assert!(
        task.description
            .contains(&format!("{AUTOMATION_ORIGIN_PREFIX}{}", wf.id)),
        "the origin is in the description: {}",
        task.description
    );

    // Recorded as the system, with the automation as origin.
    let history = w.tasks.status_history_with_origin(task.id).await.unwrap();
    assert!(!history.is_empty());
    assert!(history.iter().all(|h| h.entry.actor == Actor::System));
    assert!(
        history
            .iter()
            .all(|h| h.origin == Some(Origin::automation(wf.id))),
        "{history:#?}"
    );
    let links = w.tasks.list_links(task.id).await.unwrap();
    assert!(
        links.iter().any(|l| l
            .reference
            .starts_with(&format!("{AUTOMATION_ORIGIN_PREFIX}{}", wf.id))),
        "{links:?}"
    );
    eventually("the run to be recorded as succeeded", || async {
        runs_of(&service, wf.id)
            .await
            .iter()
            .any(|r| r.status == RunStatus::Succeeded)
    })
    .await;

    // The background worker picks the task up like any other assigned work.
    w.mock.push(MockStep::Text("Plants watered.".into()));
    let pass = w.worker.pass().await.unwrap();
    assert_eq!(pass.started, vec![task.id]);
    eventually("the worker to finish", || async {
        w.worker.running().is_empty()
    })
    .await;
    assert_eq!(
        w.tasks.get_task(task.id).await.unwrap().status,
        TaskStatus::Completed
    );
    // The work loop's own changes carry its origin, not the automation's.
    let history = w.tasks.status_history_with_origin(task.id).await.unwrap();
    let completed = history
        .iter()
        .find(|h| h.entry.to == TaskStatus::Completed)
        .unwrap();
    assert_eq!(completed.origin, Some(Origin::worker()), "{history:#?}");
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_completed_task_triggers_a_notification_to_the_owner() {
    let w = world().await;
    let service = w.service(w.actions());
    let wf = service
        .create(w.spec(
            "Tell me when work is done",
            on_event(vec![EventKind::TaskStatusChanged], r#"payload.to == "completed""#),
            vec![Step::action(
                "tell",
                "notify.owner",
                json!({"title": "Finished: {{ payload.task_id }}", "task_id": "{{ payload.task_id }}", "severity": "success"}),
            )],
        ))
        .await
        .unwrap();
    let handle = start_automation(service.clone()).await.unwrap();

    let owner = w.tasks.acting_as(Actor::Owner);
    let mut new = NewTask::new(w.company, "Ship it");
    new.status = Some(TaskStatus::Ready);
    new.assignee = Some(w.employee);
    let task = owner.create_task(new).await.unwrap();
    owner
        .transition(task.id, Transition::to(TaskStatus::InProgress))
        .await
        .unwrap();
    owner
        .complete(task.id, TaskResult::default())
        .await
        .unwrap();

    eventually("the owner to be notified", || async {
        !w.notifications
            .list(&NotificationFilter {
                task: Some(task.id),
                ..NotificationFilter::default()
            })
            .await
            .unwrap()
            .is_empty()
    })
    .await;
    let notes = w
        .notifications
        .list(&NotificationFilter {
            task: Some(task.id),
            ..NotificationFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(notes.len(), 1, "only the completion notifies");
    assert_eq!(notes[0].title, format!("Finished: {}", task.id));
    assert!(notes[0].body.contains("Sent by automation"));
    assert!(notes[0].body.contains("not in reply to anything you asked"));
    assert_eq!(notes[0].entities.company, Some(w.company));
    eventually("the run to succeed", || async {
        runs_of(&service, wf.id)
            .await
            .iter()
            .any(|r| r.status == RunStatus::Succeeded)
    })
    .await;
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_emergency_stop_prevents_execution() {
    let w = world().await;
    let service = w.service(w.actions());
    let wf = service
        .create(w.spec(
            "Make work",
            Trigger::Manual,
            vec![Step::action(
                "create",
                "task.create",
                json!({"title": "Busywork"}),
            )],
        ))
        .await
        .unwrap();

    // A run queued before the stop is held, not executed.
    let run = run_now(&service, &wf).await;
    w.stop.store(true, Ordering::SeqCst);
    service.tick(chrono::Utc::now()).await.unwrap();
    assert!(w.all_tasks().await.is_empty());
    assert_eq!(
        service.get_run(run).await.unwrap().run.status,
        RunStatus::Queued
    );
    // Nothing new starts while it is engaged.
    assert!(matches!(
        service
            .trigger_manually(wf.id, Value::Null, None)
            .await
            .unwrap(),
        TriggerOutcome::Skipped(aai_automation::SkipReason::EmergencyStop)
    ));
    // The executor checks the stop itself too, before every action.
    let direct = w
        .actions()
        .execute(
            &ActionCall {
                kind: "task.create".into(),
                params: json!({"title": "Sneaky"}),
            },
            &context(wf.id, Some(w.company), TriggerKind::Manual, Value::Null),
        )
        .await;
    assert!(
        matches!(&direct, ActionOutcome::Failed { message, .. } if message.contains("emergency stop")),
        "{direct:?}"
    );
    assert!(w.all_tasks().await.is_empty());

    // Released: the held run continues.
    w.stop.store(false, Ordering::SeqCst);
    service.tick(chrono::Utc::now()).await.unwrap();
    assert_eq!(
        service.get_run(run).await.unwrap().run.status,
        RunStatus::Succeeded
    );
    assert_eq!(w.all_tasks().await.len(), 1);
}

#[tokio::test]
async fn a_self_triggering_automation_is_stopped_by_the_loop_guard() {
    let w = world().await;
    let service = w.service(w.actions());
    let wf = service
        .create(w.spec(
            "Follow up every new task",
            on_event(vec![EventKind::TaskCreated], ""),
            vec![Step::action(
                "follow",
                "task.create",
                json!({"title": "Follow up on {{ payload.task_id }}"}),
            )],
        ))
        .await
        .unwrap();
    let handle = start_automation(service.clone()).await.unwrap();

    w.tasks
        .acting_as(Actor::Owner)
        .create_task(NewTask::new(w.company, "Seed"))
        .await
        .unwrap();

    eventually("the second run to be refused", || async {
        runs_of(&service, wf.id)
            .await
            .iter()
            .any(|r| r.status == RunStatus::Failed)
    })
    .await;
    // Give a runaway loop the chance to show itself.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let runs = runs_of(&service, wf.id).await;
    assert_eq!(runs.len(), 2, "{runs:#?}");
    let failed = runs.iter().find(|r| r.status == RunStatus::Failed).unwrap();
    assert!(
        failed
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("loop guard"),
        "{failed:?}"
    );
    assert!(runs.iter().any(|r| r.status == RunStatus::Succeeded));
    assert_eq!(w.all_tasks().await.len(), 2, "the seed and one follow-up");
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_loop_guard_trusts_recorded_origins_not_editable_text() {
    let w = world().await;
    let wf = WorkflowId::new();
    let other = WorkflowId::new();
    let create = ActionCall {
        kind: "task.create".into(),
        params: json!({"title": "Follow up"}),
    };
    let owner = w.tasks.acting_as(Actor::Owner);
    // The owner's task merely mentions this automation's marker in its text.
    let mut new = NewTask::new(w.company, "Mentions a marker");
    new.description = format!("see {AUTOMATION_ORIGIN_PREFIX}{wf}?depth=1");
    let owners = owner.create_task(new).await.unwrap();

    // An event about it, caused by the owner: not a loop.
    let by_owner = context(
        wf,
        Some(w.company),
        TriggerKind::Event,
        json!({"task_id": owners.id, "actor": "owner"}),
    );
    let out = w.actions().execute(&create, &by_owner).await;
    assert!(matches!(out, ActionOutcome::Success { .. }), "{out:?}");

    // The same task, but the event was caused by this automation itself
    // (say it assigned the task): refused.
    let by_self = context(
        wf,
        Some(w.company),
        TriggerKind::Event,
        json!({"task_id": owners.id, "origin": format!("automation:{wf}")}),
    );
    let out = w.actions().execute(&create, &by_self).await;
    assert!(
        matches!(&out, ActionOutcome::Failed { message, .. } if message.contains("loop guard")),
        "{out:?}"
    );

    // Caused by another automation: allowed.
    let by_other = context(
        wf,
        Some(w.company),
        TriggerKind::Event,
        json!({"task_id": owners.id, "origin": format!("automation:{other}")}),
    );
    let out = w.actions().execute(&create, &by_other).await;
    assert!(matches!(out, ActionOutcome::Success { .. }), "{out:?}");

    // A task this automation created is recognised from its history, even
    // when the event names no origin.
    let made = w
        .all_tasks()
        .await
        .into_iter()
        .find(|t| t.id != owners.id)
        .unwrap();
    let about_own = context(
        wf,
        Some(w.company),
        TriggerKind::Event,
        json!({"task_id": made.id}),
    );
    let out = w.actions().execute(&create, &about_own).await;
    assert!(
        matches!(&out, ActionOutcome::Failed { message, .. } if message.contains("created itself")),
        "{out:?}"
    );
}

#[tokio::test]
async fn automations_feeding_each_other_stop_at_the_chain_limit() {
    let w = world().await;
    let service = w.service(w.actions());
    for name in ["A", "B"] {
        service
            .create(w.spec(
                name,
                on_event(vec![EventKind::TaskCreated], ""),
                vec![Step::action(
                    "follow",
                    "task.create",
                    json!({"title": format!("{name} follows up {{{{ payload.task_id }}}}")}),
                )],
            ))
            .await
            .unwrap();
    }
    let handle = start_automation(service.clone()).await.unwrap();
    w.tasks
        .acting_as(Actor::Owner)
        .create_task(NewTask::new(w.company, "Seed"))
        .await
        .unwrap();

    // Seed -> a1, b1 (depth 1) -> b2, a2 (depth 2) -> a3, b3 (depth 3) -> refused.
    eventually("the chain to end", || async {
        w.all_tasks().await.len() >= 7
    })
    .await;
    // The last runs may still be finishing, and how long that takes depends on the PC.
    eventually("every run to finish", || async {
        let runs = service
            .list_runs(&RunFilter::default())
            .await
            .unwrap()
            .items;
        // Each of the 7 tasks starts one run per automation: 14 in all. Waiting
        // for the count too stops a run queued by the last task from landing
        // after this check.
        runs.len() == 14
            && runs.iter().all(|r| r.status.is_terminal())
            && runs
                .iter()
                .filter_map(|r| r.error.as_deref())
                .any(|e| e.contains("chain"))
    })
    .await;
    assert_eq!(w.all_tasks().await.len(), 7);
    let runs = service
        .list_runs(&RunFilter::default())
        .await
        .unwrap()
        .items;
    assert!(runs.iter().all(|r| r.status.is_terminal()), "{runs:#?}");
    assert!(
        runs.iter()
            .filter_map(|r| r.error.as_deref())
            .any(|e| e.contains("chain")),
        "the depth limit was what stopped it"
    );
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unsupported_action_fails_clearly_and_is_recorded_in_run_history() {
    let w = world().await;
    let service = w.service(w.actions());
    let wf = service
        .create(w.spec(
            "Weekly report",
            Trigger::Manual,
            vec![
                Step::action("report", "report.generate", json!({"kind": "weekly"})).then("tell"),
                Step::action("tell", "notify.owner", json!({"title": "Report ready"})),
            ],
        ))
        .await
        .unwrap();
    let run = run_now(&service, &wf).await;
    service.tick(chrono::Utc::now()).await.unwrap();

    let detail = service.get_run(run).await.unwrap();
    assert_eq!(detail.run.status, RunStatus::Failed);
    let error = detail.run.error.clone().unwrap_or_default();
    assert!(error.contains("not available in this version"), "{error}");
    assert_eq!(detail.run.failed_step.as_deref(), Some("report"));
    assert_eq!(detail.steps.len(), 1, "nothing after the failing step ran");
    assert!(
        detail.steps[0]
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("not available in this version")
    );
    assert!(
        w.notifications
            .list(&NotificationFilter::default())
            .await
            .unwrap()
            .is_empty(),
        "no success was pretended"
    );
}

#[tokio::test]
async fn forbidden_and_unknown_actions_are_refused() {
    let w = world().await;
    let actions = w.actions();
    let ctx = context(
        WorkflowId::new(),
        Some(w.company),
        TriggerKind::Manual,
        Value::Null,
    );
    for kind in [
        "task.delete",
        "permissions.grant",
        "approval.approve",
        "emergency.release",
    ] {
        let out = actions
            .execute(
                &ActionCall {
                    kind: kind.into(),
                    params: json!({}),
                },
                &ctx,
            )
            .await;
        assert!(
            matches!(&out, ActionOutcome::Failed { message, retryable: false } if message.contains("refused")),
            "{kind}: {out:?}"
        );
    }
    let out = actions
        .execute(
            &ActionCall {
                kind: "email.send".into(),
                params: json!({}),
            },
            &ctx,
        )
        .await;
    assert!(
        matches!(&out, ActionOutcome::Failed { message, retryable: false } if message.contains("not available in this version")),
        "{out:?}"
    );
}

#[tokio::test]
async fn risky_actions_wait_for_the_company_approval_policy() {
    let w = world_with(CompanyPolicy {
        approval_policy: ApprovalPolicy::AlwaysAsk,
        ..CompanyPolicy::default()
    })
    .await;
    let service = w.service(w.actions());
    let wf = service
        .create(w.spec(
            "Make work",
            Trigger::Manual,
            vec![Step::action(
                "create",
                "task.create",
                json!({"title": "Needs a yes"}),
            )],
        ))
        .await
        .unwrap();
    let run = run_now(&service, &wf).await;
    service.tick(chrono::Utc::now()).await.unwrap();
    assert_eq!(
        service.get_run(run).await.unwrap().run.status,
        RunStatus::WaitingApproval
    );
    assert!(w.all_tasks().await.is_empty());

    service.approve(run, "owner", None).await.unwrap();
    service.tick(chrono::Utc::now()).await.unwrap();
    assert_eq!(
        service.get_run(run).await.unwrap().run.status,
        RunStatus::Succeeded
    );
    assert_eq!(w.all_tasks().await.len(), 1);
}

#[tokio::test]
async fn an_automation_cannot_act_in_another_company() {
    let w = world().await;
    let other = w
        .org
        .create_company(NewCompany::named("Elsewhere"))
        .await
        .unwrap()
        .id;
    let out = w
        .actions()
        .execute(
            &ActionCall {
                kind: "task.create".into(),
                params: json!({"title": "Intrude", "company_id": other.to_string()}),
            },
            &context(
                WorkflowId::new(),
                Some(w.company),
                TriggerKind::Manual,
                Value::Null,
            ),
        )
        .await;
    assert!(
        matches!(&out, ActionOutcome::Failed { message, .. } if message.contains("cannot act in company")),
        "{out:?}"
    );
    assert!(w.all_tasks().await.is_empty());
}

#[tokio::test]
async fn messages_reach_a_role_and_a_channel_when_comms_is_connected() {
    let w = world().await;
    let comms = CommsService::new(w.db.clone(), w.bus.clone(), Arc::new(Flat));
    let actions = w.actions().with_comms(comms.clone());
    let ctx = context(
        WorkflowId::new(),
        Some(w.company),
        TriggerKind::Manual,
        Value::Null,
    );

    let out = actions
        .execute(
            &ActionCall {
                kind: "notify.role".into(),
                params: json!({"role": "development_manager", "title": "The build failed"}),
            },
            &ctx,
        )
        .await;
    let ActionOutcome::Success { output } = out else {
        panic!("{out:?}")
    };
    assert_eq!(output["notified"], json!([w.employee]));

    let out = actions
        .execute(
            &ActionCall {
                kind: "channel.post".into(),
                params: json!({"channel": "announcements", "body": "Release is out"}),
            },
            &ctx,
        )
        .await;
    assert!(matches!(out, ActionOutcome::Success { .. }), "{out:?}");

    // Without messaging connected the same actions say so instead of pretending.
    let out = w
        .actions()
        .execute(
            &ActionCall {
                kind: "channel.post".into(),
                params: json!({"channel": "announcements", "body": "x"}),
            },
            &ctx,
        )
        .await;
    assert!(
        matches!(&out, ActionOutcome::Failed { message, .. } if message.contains("not connected")),
        "{out:?}"
    );
}

fn context(
    workflow: WorkflowId,
    company: Option<CompanyId>,
    kind: TriggerKind,
    payload: Value,
) -> RunContext {
    let run_id = WorkflowRunId::new();
    RunContext {
        run_id,
        workflow_id: workflow,
        workflow_version: 1,
        workflow_name: "test".into(),
        company,
        step_id: "s".into(),
        attempt: 1,
        idempotency_key: format!("{run_id}:s:1"),
        resumed_after_interruption: false,
        trigger: TriggerInfo {
            kind,
            payload,
            event: None,
            actor: None,
        },
        unprompted: kind != TriggerKind::Manual,
        approval: None,
        check: None,
    }
}

/// A directory where nobody manages anybody and only the owner announces.
struct Flat;

#[async_trait]
impl Directory for Flat {
    async fn manager_of(&self, _employee: EmployeeId) -> CommsResult<Option<EmployeeId>> {
        Ok(None)
    }
    async fn can_announce(&self, _e: EmployeeId, _c: CompanyId) -> CommsResult<bool> {
        Ok(false)
    }
    async fn department_members(&self, _d: DepartmentId) -> CommsResult<Vec<EmployeeId>> {
        Ok(vec![])
    }
    async fn display_name(&self, _e: EmployeeId) -> CommsResult<Option<String>> {
        Ok(None)
    }
}
