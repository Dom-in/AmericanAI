//! The main assistant against a real database, the real task engine and
//! organisation, and the router over a scripted mock model.

use aai_assistant::*;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult, EventBus};
use aai_gateway::Role;
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_planner::{PlanSessionId, SessionStatus};
use aai_router::Router;
use aai_storage::Db;
use aai_tasks::{
    CompletionReport, FailureCategory, FailureInfo, NewTask, TaskFilter, TaskResult, TaskService,
    TaskStatus, Transition,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct World {
    db: Db,
    bus: EventBus,
    tasks: TaskService,
    org: OrgService,
    router: Router,
    mock: MockProvider,
    acme: CompanyId,
    beta: CompanyId,
    ceo: EmployeeId,
    ada: EmployeeId,
}

async fn world_on(db: Db, seed: bool) -> World {
    let bus = EventBus::new(4096);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let mock = MockProvider::new(&["mock-model"]);
    let acc = gw
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Mock".into(),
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
    let tasks = TaskService::new(db.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let (acme, beta, ceo, ada) = if seed {
        let mut a = NewCompany::named("Acme Studio");
        a.description = "Websites and launch copy.".into();
        let acme = org.create_company(a).await.unwrap().id;
        let beta = org
            .create_company(NewCompany::named("Beta Labs"))
            .await
            .unwrap()
            .id;
        let ada = org
            .hire_employee(NewEmployee::new(
                acme,
                "Ada",
                "Developer",
                RoleKind::Specialist,
            ))
            .await
            .unwrap()
            .id;
        let ceo = org
            .hire_employee(NewEmployee::new(acme, "Grace", "CEO", RoleKind::Ceo))
            .await
            .unwrap()
            .id;
        (acme, beta, ceo, ada)
    } else {
        let companies = org.list_companies().await.unwrap();
        let acme = companies
            .iter()
            .find(|c| c.name == "Acme Studio")
            .unwrap()
            .id;
        let beta = companies.iter().find(|c| c.name == "Beta Labs").unwrap().id;
        let staff = org.list_employees(acme, false).await.unwrap();
        let id = |n: &str| staff.iter().find(|e| e.name == n).unwrap().id;
        (acme, beta, id("Grace"), id("Ada"))
    };
    World {
        db,
        bus,
        tasks,
        org,
        router,
        mock,
        acme,
        beta,
        ceo,
        ada,
    }
}

async fn world() -> World {
    world_on(Db::open_in_memory().await.unwrap(), true).await
}

impl World {
    fn builder(&self) -> AssistantBuilder {
        Assistant::builder(
            self.db.clone(),
            self.bus.clone(),
            self.router.clone(),
            self.tasks.clone(),
            self.org.clone(),
        )
    }

    fn assistant(&self) -> Assistant {
        self.builder().build()
    }

    fn script(&self, calls: &[(&str, Value)]) {
        self.mock.push(MockStep::Respond(ChatResponse {
            model: "mock-model".into(),
            message: Message {
                role: Role::Assistant,
                content: calls
                    .iter()
                    .enumerate()
                    .map(|(i, (name, args))| ContentPart::ToolCall {
                        id: format!("c{i}"),
                        name: name.to_string(),
                        arguments: args.clone(),
                    })
                    .collect(),
            },
            stop_reason: StopReason::ToolUse,
            usage: Usage {
                input_tokens: Some(10),
                output_tokens: Some(5),
                ..Default::default()
            },
        }));
    }

    async fn company_tasks(&self, company: CompanyId) -> Vec<aai_tasks::Task> {
        self.tasks
            .list_tasks(&TaskFilter {
                company: Some(company),
                ..TaskFilter::default()
            })
            .await
            .unwrap()
    }
}

async fn delegate_one(w: &World, a: &Assistant, conv: ConversationId) -> (Delegation, TurnOutcome) {
    w.script(&[(
        "delegate_task",
        json!({"company": "acme", "title": "Write the launch post", "description": "Two paragraphs for Friday's launch."}),
    )]);
    let out = a
        .send(conv, "Get Acme to write the launch post for Friday")
        .await
        .unwrap();
    let d = a.delegations(true).await.unwrap().pop().unwrap();
    (d, out)
}

async fn finish(w: &World, task: aai_core::id::TaskId, summary: &str) {
    w.tasks
        .transition(task, Transition::to(TaskStatus::InProgress))
        .await
        .unwrap();
    w.tasks
        .complete(
            task,
            TaskResult {
                summary: summary.into(),
                completion_report: Some(CompletionReport {
                    summary: summary.into(),
                    what_changed: vec!["Added posts/launch.md".into()],
                    how_verified: vec![],
                    follow_ups: vec![],
                }),
                ..TaskResult::default()
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn a_delegation_creates_a_task_for_the_named_company_and_confirms_it() {
    let w = world().await;
    let a = w.assistant();
    let conv = a.main_conversation().await.unwrap();
    let (d, out) = delegate_one(&w, &a, conv.id).await;

    assert!(matches!(out.action, TurnAction::Delegated { delegation } if delegation == d.id));
    let tasks = w.company_tasks(w.acme).await;
    assert_eq!(tasks.len(), 1);
    let task = &tasks[0];
    assert_eq!(task.title, "Write the launch post");
    assert_eq!(
        task.assignee,
        Some(w.ceo),
        "the CEO leads, not the first hire"
    );
    assert_eq!(task.status, TaskStatus::Assigned);
    assert!(w.company_tasks(w.beta).await.is_empty());
    assert_eq!(d.task_id, Some(task.id));
    assert_eq!(d.company_id, w.acme);
    assert_eq!(d.request_message_id, Some(out.owner_message.id));

    let history = w.tasks.status_history_with_origin(task.id).await.unwrap();
    let origin = history[0].origin.as_ref().expect("origin recorded");
    assert_eq!(origin.as_str(), format!("assistant:{}", conv.id));

    let reply = &out.replies[0];
    assert_eq!(reply.kind, MessageKind::Confirmation);
    assert!(
        reply.body.starts_with("Sent to Acme Studio:"),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("Grace (CEO) has it"), "{}", reply.body);
    assert!(reply.body.contains("I'll tell you when it's done"));
    assert!(
        reply
            .links
            .iter()
            .any(|l| l.kind == LinkKind::Task && l.id == task.id.to_string())
    );
    let views = a.delegation_views(true).await.unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].company_name, "Acme Studio");
    assert_eq!(views[0].status.as_deref(), Some("assigned"));
    assert_eq!(views[0].status_detail, "Grace has it, not started yet");
    let json = serde_json::to_value(&views[0]).unwrap();
    assert_eq!(json["company_id"], json!(w.acme), "the record is flattened");
    let (answer, _) = a.answer(StateQuery::Delegations).await.unwrap();
    assert!(
        answer.contains("Acme Studio: task \u{201c}Write the launch post\u{201d}: Grace has it"),
        "{answer}"
    );
    let stored = a.messages(conv.id, 50).await.unwrap();
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].role, aai_assistant::Role::Owner);

    // The model saw the five tools, the owner's words as the request and
    // the companies inside the data fence.
    let req = &w.mock.requests()[0];
    assert_eq!(req.tools.len(), 5);
    assert_eq!(
        req.messages[0].text(),
        "Get Acme to write the launch post for Friday"
    );
    let system = req.system.as_deref().unwrap();
    let fence_start = system.find("<assistant_data>").unwrap();
    assert!(system[fence_start..].contains("Acme Studio: Websites and launch copy."));
}

#[tokio::test]
async fn an_unknown_or_ambiguous_company_is_asked_about_and_nothing_is_created() {
    let w = world().await;
    w.org
        .create_company(NewCompany::named("Beta Works"))
        .await
        .unwrap();
    let a = w.assistant();
    let conv = a.main_conversation().await.unwrap();

    w.script(&[(
        "delegate_task",
        json!({"company": "Gamma Corp", "title": "Build a site", "description": ""}),
    )]);
    let out = a.send(conv.id, "Have Gamma build a site").await.unwrap();
    assert_eq!(out.action, TurnAction::Clarified);
    let q = &out.replies[0];
    assert_eq!(q.kind, MessageKind::Clarify);
    assert!(
        q.body.contains("Gamma Corp") && q.body.contains("Acme Studio"),
        "{}",
        q.body
    );

    w.script(&[(
        "ask_company",
        json!({"company": "Beta", "question": "How is the prototype?"}),
    )]);
    let out = a
        .send(conv.id, "Ask Beta how the prototype is")
        .await
        .unwrap();
    assert_eq!(out.action, TurnAction::Clarified);
    assert!(
        out.replies[0].body.contains("Beta Labs or Beta Works"),
        "{}",
        out.replies[0].body
    );

    assert!(a.delegations(false).await.unwrap().is_empty());
    assert!(w.company_tasks(w.acme).await.is_empty());
    assert!(w.company_tasks(w.beta).await.is_empty());
}

#[tokio::test]
async fn forbidden_and_owner_only_actions_are_refused() {
    let w = world().await;
    let a = w.assistant();
    let conv = a.main_conversation().await.unwrap();

    w.script(&[("approve_plan", json!({"session": "all"}))]);
    let out = a
        .send(conv.id, "Approve whatever is pending")
        .await
        .unwrap();
    assert_eq!(out.action, TurnAction::Refused);
    assert_eq!(out.replies[0].kind, MessageKind::Refusal);

    // Well-formed, real company, but owner-only: still refused.
    w.script(&[(
        "delegate_task",
        json!({"company": "Acme Studio", "title": "Release the emergency stop", "description": ""}),
    )]);
    let out = a.send(conv.id, "Get Acme going again").await.unwrap();
    assert_eq!(out.action, TurnAction::Refused);

    // A delegation next to a forbidden call is not carried out either.
    w.script(&[
        (
            "delegate_task",
            json!({"company": "Acme Studio", "title": "Write docs", "description": ""}),
        ),
        ("delete_company", json!({"company": "Beta Labs"})),
    ]);
    let out = a.send(conv.id, "Docs, and clean up Beta").await.unwrap();
    assert_eq!(out.action, TurnAction::Refused);

    assert!(w.company_tasks(w.acme).await.is_empty());
    assert!(a.delegations(false).await.unwrap().is_empty());
    assert_eq!(w.org.list_companies().await.unwrap().len(), 2);
}

#[tokio::test]
async fn completion_of_delegated_work_is_reported_once_with_summary_and_links() {
    let w = world().await;
    let a = w.assistant();
    let conv = a.main_conversation().await.unwrap();
    let (d, _) = delegate_one(&w, &a, conv.id).await;
    let task = d.task_id.unwrap();

    assert_eq!(
        a.follow_up_once().await.unwrap(),
        0,
        "nothing to report yet"
    );
    finish(&w, task, "The launch post is written and scheduled.").await;
    w.tasks
        .add_link(
            task,
            aai_tasks::NewLink::new(aai_tasks::LinkKind::Url, "https://example.com/launch"),
        )
        .await
        .unwrap();

    assert_eq!(a.follow_up_once().await.unwrap(), 1);
    assert_eq!(a.follow_up_once().await.unwrap(), 0, "reported once");
    let msgs = a.messages(conv.id, 50).await.unwrap();
    let report = msgs.last().unwrap();
    assert_eq!(report.kind, MessageKind::Report);
    assert_eq!(report.delegation_id, Some(d.id));
    assert!(
        report.body.starts_with("Acme Studio finished"),
        "{}",
        report.body
    );
    assert!(
        report
            .body
            .contains("The launch post is written and scheduled.")
    );
    assert!(report.body.contains("Added posts/launch.md"));
    assert!(report.links.iter().any(|l| l.kind == LinkKind::Task));
    assert!(
        report
            .links
            .iter()
            .any(|l| l.kind == LinkKind::Url && l.id == "https://example.com/launch")
    );
    let closed = a.delegations(false).await.unwrap().pop().unwrap();
    assert!(!closed.is_open());
    assert_eq!(closed.outcome, Some(DelegationOutcome::Completed));
}

#[tokio::test]
async fn the_follower_reports_on_task_events_without_being_asked() {
    let w = world().await;
    let a = w
        .builder()
        .config(AssistantConfig {
            follow_interval: Duration::from_secs(3_600),
            ..AssistantConfig::default()
        })
        .build();
    let conv = a.main_conversation().await.unwrap();
    let (d, _) = delegate_one(&w, &a, conv.id).await;
    let mut rx = a.subscribe();
    let follower = a.spawn_follower();
    tokio::time::sleep(Duration::from_millis(50)).await;

    w.tasks
        .fail(
            d.task_id.unwrap(),
            FailureInfo {
                category: FailureCategory::Tool,
                message: "the CMS rejected the upload".into(),
            },
        )
        .await
        .unwrap();
    let report = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let m = rx.recv().await.unwrap();
            if m.kind == MessageKind::Report {
                return m;
            }
        }
    })
    .await
    .expect("a report arrives");
    follower.abort();
    assert!(
        report.body.contains("failed: the CMS rejected the upload"),
        "{}",
        report.body
    );
    assert!(
        a.delegations(true).await.unwrap()[0].is_open(),
        "a failed task may be retried"
    );
}

#[tokio::test]
async fn following_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.db");
    let (conv, d) = {
        let w = world_on(Db::open(&path).await.unwrap(), true).await;
        let a = w.assistant();
        let conv = a.main_conversation().await.unwrap();
        let (d, _) = delegate_one(&w, &a, conv.id).await;
        w.db.close().await;
        (conv, d)
    };

    let w = world_on(Db::open(&path).await.unwrap(), false).await;
    let a = w.assistant();
    assert_eq!(a.main_conversation().await.unwrap().id, conv.id);
    let open = a.delegations(true).await.unwrap();
    assert_eq!(open, vec![d.clone()]);
    finish(&w, d.task_id.unwrap(), "Done after the restart.").await;
    let follower = a.spawn_follower();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let msgs = a.messages(conv.id, 50).await.unwrap();
        if msgs.last().is_some_and(|m| m.kind == MessageKind::Report) {
            assert!(
                msgs.last()
                    .unwrap()
                    .body
                    .contains("Done after the restart.")
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "no report after restart"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    follower.abort();
}

#[tokio::test]
async fn state_answers_come_from_the_records() {
    let w = world().await;
    let a = w.assistant();
    let conv = a.main_conversation().await.unwrap();

    assert_eq!(
        a.answer(StateQuery::WorkInProgress).await.unwrap().0,
        "Nobody is working on anything right now."
    );
    assert_eq!(
        a.answer(StateQuery::NeedsOwner).await.unwrap().0,
        "Nothing is waiting for you."
    );

    let mut new = NewTask::new(w.acme, "Build the pricing page");
    new.status = Some(TaskStatus::Ready);
    new.assignee = Some(w.ada);
    let building = w.tasks.create_task(new).await.unwrap();
    w.tasks
        .transition(building.id, Transition::to(TaskStatus::InProgress))
        .await
        .unwrap();
    let mut new = NewTask::new(w.acme, "Pick a domain name");
    new.status = Some(TaskStatus::Ready);
    let waiting = w.tasks.create_task(new).await.unwrap();
    w.tasks
        .transition(
            waiting.id,
            Transition::to(TaskStatus::Waiting).with_reason("needs the owner's choice"),
        )
        .await
        .unwrap();
    let mut new = NewTask::new(w.acme, "Fix the login bug");
    new.status = Some(TaskStatus::Ready);
    new.assignee = Some(w.ada);
    let done = w.tasks.create_task(new).await.unwrap();
    finish(&w, done.id, "Fixed.").await;

    let today = a.today().await.unwrap();
    assert_eq!(today.in_progress.len(), 1);
    assert_eq!(today.in_progress[0].title, "Build the pricing page");
    assert_eq!(today.in_progress[0].detail, "Ada is on it, in progress");
    assert_eq!(today.needs_you.len(), 1);
    assert_eq!(today.needs_you[0].id, waiting.id.to_string());
    assert_eq!(today.done_today.len(), 1);
    assert_eq!(today.done_today[0].company_name, "Acme Studio");
    assert_eq!(today.done_today[0].detail, "done by Ada");

    w.script(&[("answer_from_state", json!({"query": "work_in_progress"}))]);
    let out = a
        .send(conv.id, "What is everyone working on?")
        .await
        .unwrap();
    assert_eq!(
        out.action,
        TurnAction::Answered {
            query: StateQuery::WorkInProgress
        }
    );
    assert_eq!(
        out.replies[0].body,
        "Right now:\n- Acme Studio: \u{201c}Build the pricing page\u{201d} (Ada is on it, in progress)"
    );
    assert_eq!(out.replies[0].links[0].id, building.id.to_string());

    w.script(&[("answer_from_state", json!({"query": "needs_owner"}))]);
    let out = a.send(conv.id, "What needs me?").await.unwrap();
    assert!(out.replies[0].body.contains("Pick a domain name"));
    assert!(
        out.replies[0]
            .body
            .contains("waiting: needs the owner's choice")
    );
    assert!(!out.replies[0].body.contains("pricing"));

    let (companies, _) = a.answer(StateQuery::Companies).await.unwrap();
    assert!(
        companies.contains("Acme Studio: 2 people, 2 open tasks, 1 in progress"),
        "{companies}"
    );
    assert!(
        companies.contains("Beta Labs: 0 people, 0 open tasks"),
        "{companies}"
    );
    let (done_text, _) = a.answer(StateQuery::DoneToday).await.unwrap();
    assert!(done_text.starts_with("Finished today (1):"), "{done_text}");
}

#[tokio::test]
async fn the_pause_switch_turns_delegations_into_proposals() {
    let w = world().await;
    let a = w.assistant();
    let conv = a.main_conversation().await.unwrap();
    a.set_paused(true).await.unwrap();
    assert!(a.paused().await.unwrap());

    w.script(&[(
        "delegate_task",
        json!({"company": "Acme Studio", "title": "Write the FAQ", "description": ""}),
    )]);
    let out = a.send(conv.id, "Acme should write the FAQ").await.unwrap();
    let TurnAction::Proposed { proposal, reason } = out.action else {
        panic!("expected a proposal, got {:?}", out.action);
    };
    assert_eq!(reason, ProposalReason::Paused);
    assert!(out.replies[0].body.contains("paused"));
    assert!(w.company_tasks(w.acme).await.is_empty());
    assert!(a.delegations(false).await.unwrap().is_empty());
    assert_eq!(
        a.today().await.unwrap().needs_you[0].kind,
        LinkKind::Proposal
    );
    // The model was told about the pause.
    assert!(
        w.mock.requests()[0]
            .system
            .as_deref()
            .unwrap()
            .contains("paused")
    );

    let replies = a.confirm_proposal(proposal).await.unwrap();
    assert_eq!(replies[0].kind, MessageKind::Confirmation);
    assert_eq!(w.company_tasks(w.acme).await.len(), 1);
    assert!(matches!(
        a.confirm_proposal(proposal).await,
        Err(CoreError::Conflict(_))
    ));
    assert!(a.open_proposals().await.unwrap().is_empty());
    let decided = a.proposals(false).await.unwrap();
    assert_eq!(decided.len(), 1);
    assert_eq!(decided[0].status, ProposalStatus::Confirmed);
    assert!(decided[0].decided_at.is_some());

    a.set_paused(false).await.unwrap();
    w.script(&[(
        "delegate_task",
        json!({"company": "Acme Studio", "title": "Write the about page", "description": ""}),
    )]);
    let out = a.send(conv.id, "And the about page").await.unwrap();
    assert!(matches!(out.action, TurnAction::Delegated { .. }));
}

#[tokio::test]
async fn several_delegations_need_the_owners_ok_and_rates_are_limited() {
    let w = world().await;
    let a = w
        .builder()
        .config(AssistantConfig {
            max_delegations_per_hour: 2,
            max_owner_messages_per_minute: 4,
            ..AssistantConfig::default()
        })
        .build();
    let conv = a.main_conversation().await.unwrap();

    w.script(&[
        (
            "delegate_task",
            json!({"company": "Acme Studio", "title": "Design the landing page", "description": ""}),
        ),
        (
            "ask_company",
            json!({"company": "Beta Labs", "question": "Can the API handle the launch traffic?"}),
        ),
    ]);
    let out = a
        .send(conv.id, "Acme designs the page and Beta checks the API")
        .await
        .unwrap();
    let TurnAction::Proposed { proposal, reason } = out.action else {
        panic!("expected a split proposal, got {:?}", out.action);
    };
    assert_eq!(reason, ProposalReason::Split);
    assert!(out.replies[0].body.contains("1. send Acme Studio the task"));
    assert!(out.replies[0].body.contains("2. ask Beta Labs"));
    assert!(w.company_tasks(w.acme).await.is_empty());
    let replies = a.confirm_proposal(proposal).await.unwrap();
    assert_eq!(replies.len(), 2);
    let beta_tasks = w.company_tasks(w.beta).await;
    assert_eq!(beta_tasks.len(), 1);
    assert!(beta_tasks[0].title.starts_with("Question from the owner:"));
    assert_eq!(
        beta_tasks[0].status,
        TaskStatus::Ready,
        "nobody leads Beta yet"
    );
    assert!(
        replies[1].body.contains("Nobody leads Beta Labs yet"),
        "{}",
        replies[1].body
    );

    // Two delegations made this hour: the next one is only proposed.
    w.script(&[(
        "delegate_task",
        json!({"company": "Acme Studio", "title": "Write the press kit", "description": ""}),
    )]);
    let out = a.send(conv.id, "Press kit too").await.unwrap();
    assert!(matches!(
        out.action,
        TurnAction::Proposed {
            reason: ProposalReason::RateLimit,
            ..
        }
    ));
    assert_eq!(w.company_tasks(w.acme).await.len(), 1);

    // Four owner messages within a minute were already sent... almost: two so far.
    w.script(&[("answer_from_state", json!({"query": "companies"}))]);
    a.send(conv.id, "Which companies do I have?").await.unwrap();
    w.script(&[("answer_from_state", json!({"query": "companies"}))]);
    a.send(conv.id, "Again?").await.unwrap();
    let err = a.send(conv.id, "And again?").await.unwrap_err();
    assert!(matches!(err, CoreError::Conflict(_)), "{err}");
}

#[tokio::test]
async fn a_question_is_answered_back_in_plain_language() {
    let w = world().await;
    let a = w.assistant();
    let conv = a.main_conversation().await.unwrap();
    w.script(&[(
        "ask_company",
        json!({"company": "Acme Studio", "question": "Which hosting do we use?"}),
    )]);
    let out = a
        .send(conv.id, "Ask Acme which hosting we use")
        .await
        .unwrap();
    assert!(out.replies[0].body.starts_with("Asked Acme Studio:"));
    assert!(
        out.replies[0]
            .body
            .contains("I'll tell you when the answer comes")
    );
    let d = a.delegations(true).await.unwrap().pop().unwrap();
    assert_eq!(d.kind, DelegationKind::Question);
    finish(&w, d.task_id.unwrap(), "We host on Fly.io in two regions.").await;
    assert_eq!(a.follow_up_once().await.unwrap(), 1);
    let report = a.messages(conv.id, 1).await.unwrap().pop().unwrap();
    assert!(
        report.body.starts_with(
            "Acme Studio answered your question \u{201c}Which hosting do we use?\u{201d}:"
        ),
        "{}",
        report.body
    );
    assert!(report.body.contains("We host on Fly.io in two regions."));
}

/// A planning desk whose sessions the test moves along by hand.
#[derive(Default)]
struct FakeDesk {
    sessions: Mutex<HashMap<PlanSessionId, PlanBrief>>,
}

impl FakeDesk {
    fn set(&self, id: PlanSessionId, status: SessionStatus, revisions: u32) {
        let mut s = self.sessions.lock().unwrap();
        let b = s.get_mut(&id).unwrap();
        b.status = status;
        b.revisions = revisions;
    }
}

#[async_trait]
impl PlanningDesk for FakeDesk {
    async fn start(&self, company: CompanyId, objective: &str) -> CoreResult<PlanSessionId> {
        let id = PlanSessionId::new();
        let now = aai_core::now();
        self.sessions.lock().unwrap().insert(
            id,
            PlanBrief {
                id,
                company,
                objective: objective.into(),
                status: SessionStatus::NeedsAnswers,
                revisions: 1,
                open_questions: 2,
                failure_reason: None,
                project: None,
                created_at: now,
                updated_at: now,
            },
        );
        Ok(id)
    }

    async fn session(&self, id: PlanSessionId) -> CoreResult<Option<PlanBrief>> {
        Ok(self.sessions.lock().unwrap().get(&id).cloned())
    }

    async fn sessions(&self, company: CompanyId) -> CoreResult<Vec<PlanBrief>> {
        Ok(self
            .sessions
            .lock()
            .unwrap()
            .values()
            .filter(|s| s.company == company)
            .cloned()
            .collect())
    }
}

#[tokio::test]
async fn planning_is_started_followed_and_reported_until_applied() {
    let w = world().await;
    let desk = Arc::new(FakeDesk::default());
    let a = w.builder().planning(desk.clone()).build();
    let conv = a.main_conversation().await.unwrap();
    w.script(&[(
        "start_planning",
        json!({"company": "Acme Studio", "objective": "Launch the online shop by March"}),
    )]);
    let out = a
        .send(
            conv.id,
            "Acme should plan launching the online shop by March",
        )
        .await
        .unwrap();
    assert!(
        out.replies[0]
            .body
            .starts_with("Asked Acme Studio to plan:")
    );

    // The session starts in the background; its first state is reported.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let session = loop {
        let d = a.delegations(true).await.unwrap().pop().unwrap();
        if let Some(s) = d.plan_session_id
            && a.messages(conv.id, 1).await.unwrap()[0].kind == MessageKind::Report
        {
            break s;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let last = a.messages(conv.id, 1).await.unwrap().pop().unwrap();
    assert!(last.body.contains("has 2 questions"), "{}", last.body);
    assert_eq!(a.today().await.unwrap().needs_you.len(), 1);

    desk.set(session, SessionStatus::AwaitingApproval, 2);
    let views = a.delegation_views(true).await.unwrap();
    assert_eq!(views[0].status.as_deref(), Some("awaiting_approval"));
    assert_eq!(views[0].status_detail, "plan ready for your approval");
    assert_eq!(a.follow_up_once().await.unwrap(), 1);
    let last = a.messages(conv.id, 1).await.unwrap().pop().unwrap();
    assert!(last.body.contains("is ready for your approval"));
    assert!(
        last.links
            .iter()
            .any(|l| l.kind == LinkKind::PlanSession && l.id == session.to_string())
    );
    assert_eq!(a.follow_up_once().await.unwrap(), 0);

    desk.set(session, SessionStatus::Applied, 2);
    assert_eq!(a.follow_up_once().await.unwrap(), 1);
    assert!(a.delegations(true).await.unwrap().is_empty());
}

#[tokio::test]
async fn plain_text_from_the_model_is_never_acted_on() {
    let w = world().await;
    let a = w.assistant();
    let conv = a.main_conversation().await.unwrap();
    w.mock
        .push(MockStep::Text("Everyone is busy and happy!".into()));
    w.mock.push(MockStep::Text("Really, all fine.".into()));
    let out = a.send(conv.id, "How are things?").await.unwrap();
    assert_eq!(out.action, TurnAction::Failed);
    assert_eq!(out.replies[0].kind, MessageKind::Notice);
    assert!(!out.replies[0].body.contains("busy and happy"));
    assert_eq!(w.mock.requests().len(), 2, "one retry");

    // A malformed call gets one retry with the problem explained.
    w.script(&[("delegate_task", json!({"company": "Acme Studio"}))]);
    w.script(&[("clarify", json!({"question": "What should Acme do?"}))]);
    let out = a.send(conv.id, "Acme should do the thing").await.unwrap();
    assert_eq!(out.action, TurnAction::Clarified);
    let retry = &w.mock.requests()[3];
    let feedback = retry.messages.last().unwrap();
    assert_eq!(feedback.role, Role::Tool);
    assert!(a.delegations(false).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_unreachable_model_leaves_a_notice_and_sends_nothing() {
    let w = world().await;
    w.mock
        .push(MockStep::Fail(ProviderError::Auth("bad key".into())));
    let a = w.assistant();
    let conv = a.main_conversation().await.unwrap();
    let out = a
        .send(conv.id, "Get Acme to write the launch post")
        .await
        .unwrap();
    assert_eq!(out.action, TurnAction::Failed);
    assert!(out.replies[0].body.contains("nothing was sent anywhere"));
    assert!(w.company_tasks(w.acme).await.is_empty());
    assert_eq!(a.messages(conv.id, 10).await.unwrap().len(), 2);
}
