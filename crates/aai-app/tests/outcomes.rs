//! "Own this result" in the real work loop: creating starts nothing, the
//! spending limit refuses the model call itself, "ask me first" holds calls
//! the company's policy would let run, a paused job cannot be worked on, and
//! check-ins report what the evidence shows without calling a model.

use aai_app::AppCore;
use aai_app::outcomes::{
    CheckInKind, CriterionState, NewOutcome, OutcomeLimits, OutcomeStatus, OutcomeView,
};
use aai_comms::NotificationFilter;
use aai_core::id::{AccountId, CompanyId, EmployeeId, TaskId};
use aai_core::{ApprovalPolicy, CoreError};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, AuditQuery, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret,
    SessionAuthority,
};
use aai_tasks::{
    Evidence, EvidenceKind, NewTask, TaskResult, TaskStatus, Transition, TransitionOutcome,
};
use aai_tools::GrantAction;
use chrono::{Duration as Span, Utc};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);
const DOLLAR: i64 = 1_000_000;

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    account: AccountId,
    mock: MockProvider,
    company: CompanyId,
    ada: EmployeeId,
    dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

/// A company whose policy lets ordinary file writes run without asking, and
/// one employee who may write files.
async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mut new = NewCompany::named("Studio");
    new.policy.approval_policy = ApprovalPolicy::AskForHighRisk;
    let company = core.org.create_company(new).await.unwrap().id;
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Olga", Some(NewCredential::password(password("Olga"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Olga")))
        .await
        .unwrap()
        .0
        .actor();
    let mock = MockProvider::new(&["m"]);
    let account = core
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
        .unwrap()
        .id;
    core.gateway
        .install_provider(account, Arc::new(mock.clone()));
    core.gateway.discover_models(account).await.unwrap();
    let mut e = NewEmployee::new(company, "Ada", "Developer", RoleKind::Specialist);
    e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
    let ada = core.org.hire_employee(e).await.unwrap().id;
    World {
        core,
        authority,
        owner,
        account,
        mock,
        company,
        ada,
        dir,
    }
}

fn limits(cap_micros: i64) -> OutcomeLimits {
    OutcomeLimits {
        deadline: Utc::now() + Span::days(7),
        cap_micros,
        must_ask: vec![],
        check_in_hours: Some(24),
    }
}

impl World {
    fn job(&self, limits: OutcomeLimits) -> NewOutcome {
        NewOutcome {
            company_id: self.company,
            employee_id: self.ada,
            result: "Publish the guide".into(),
            details: "Keep it short.".into(),
            criteria: vec![
                "The guide is written".into(),
                " ".into(),
                "Links work".into(),
            ],
            plan_first: false,
            limits,
        }
    }

    async fn create(&self, limits: OutcomeLimits) -> OutcomeView {
        self.core
            .outcome_job_create(&self.owner, self.job(limits))
            .await
            .unwrap()
    }

    /// Create, start and let the work settle.
    async fn running(&self, limits: OutcomeLimits) -> (String, TaskId) {
        let id = self.create(limits).await.job.id;
        let started = self.core.outcome_job_start(&self.owner, &id).await.unwrap();
        assert_eq!(started.not_started, None);
        self.idle().await;
        (id, started.job.job.task_id.unwrap())
    }

    async fn idle(&self) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }

    async fn view(&self, id: &str) -> OutcomeView {
        self.core
            .outcome_jobs(self.company)
            .await
            .unwrap()
            .into_iter()
            .find(|j| j.job.id == id)
            .unwrap()
    }

    /// One dollar per million tokens in, two out.
    async fn price(&self) {
        self.core
            .gateway
            .set_model_overrides(
                self.account,
                "m",
                &ModelOverrides {
                    pricing: Some(Pricing {
                        input_per_mtok: 1.0,
                        output_per_mtok: 2.0,
                        source: InfoSource::User,
                    }),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }

    async fn user(&self, name: &str, role: UserRole) -> Actor {
        let user = self
            .core
            .security
            .create_user(
                &self.owner,
                NewUser {
                    display_name: name.into(),
                    role,
                    scope: if role.is_installation_wide() {
                        CompanyScope::All
                    } else {
                        CompanyScope::only([self.company])
                    },
                    credential: NewCredential::password(password(name)),
                },
            )
            .await
            .unwrap();
        self.authority
            .login(user.id, &Secret::new(password(name)))
            .await
            .unwrap()
            .0
            .actor()
    }

    async fn notices(&self) -> Vec<String> {
        self.core
            .notifications
            .list(&NotificationFilter::default())
            .await
            .unwrap()
            .into_iter()
            .map(|n| format!("{} | {}", n.title, n.body))
            .collect()
    }

    async fn complete(&self, task: TaskId, proofs: &[usize]) -> Option<TransitionOutcome> {
        let result = TaskResult {
            summary: "Done".into(),
            evidence: proofs
                .iter()
                .map(|&i| Evidence {
                    criterion_index: Some(i),
                    kind: EvidenceKind::Review,
                    description: "Read it".into(),
                    passed: true,
                    verified_by: None,
                    reference: None,
                })
                .collect(),
            ..Default::default()
        };
        self.core
            .owner_tasks()
            .transition(
                task,
                Transition::to(TaskStatus::Completed).with_result(result),
            )
            .await
            .ok()
    }
}

fn write_call(id: &str) -> MockStep {
    tool_call(
        id,
        "fs_write",
        json!({"path": "guide.md", "content": "hello"}),
    )
}

fn tool_call(id: &str, name: &str, arguments: serde_json::Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: id.into(),
                name: name.into(),
                arguments,
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(1),
            output_tokens: Some(1),
            ..Default::default()
        },
    })
}

#[tokio::test]
async fn creating_starts_nothing_and_only_a_person_in_charge_decides() {
    let w = world().await;
    let manager = w.user("Mia", UserRole::Manager).await;
    let member = w.user("Max", UserRole::Member).await;

    for actor in [Actor::System, Actor::Employee(w.ada), member.clone()] {
        let refused = w
            .core
            .outcome_job_create(&actor, w.job(limits(DOLLAR)))
            .await;
        assert!(
            matches!(refused, Err(CoreError::PermissionDenied(_))),
            "{refused:?}"
        );
    }
    let job = w
        .core
        .outcome_job_create(&manager, w.job(limits(DOLLAR)))
        .await
        .unwrap();
    assert_eq!(job.job.status, OutcomeStatus::Draft);
    assert_eq!(job.job.task_id, None);
    // The empty line of proof is dropped; nothing is proven yet.
    assert_eq!((job.figures.met, job.figures.total), (0, 2));
    assert!(w.mock.requests().is_empty());
    assert!(
        w.core
            .tasks
            .list_tasks(&Default::default())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        w.core.outcome_job_start(&member, &job.job.id).await,
        Err(CoreError::PermissionDenied(_))
    ));

    w.mock.push(MockStep::Text("Finished.".into()));
    let id = job.job.id;
    let started = w.core.outcome_job_start(&manager, &id).await.unwrap();
    w.idle().await;
    let task = w
        .core
        .tasks
        .get_task(started.job.job.task_id.unwrap())
        .await
        .unwrap();
    assert_eq!(task.assignee, Some(w.ada));
    assert_eq!(
        task.spec.acceptance_criteria,
        ["The guide is written", "Links work"]
    );
    assert!(task.deadline.is_some());
    assert!(!w.mock.requests().is_empty());
    assert!(matches!(
        w.core.outcome_job_start(&w.owner, &id).await,
        Err(CoreError::Conflict(_))
    ));

    let audit = w
        .core
        .security
        .audit()
        .query(&AuditQuery {
            action: Some("task.create".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let steps: Vec<_> = audit
        .entries
        .iter()
        .filter_map(|e| e.details["own_result"].as_str())
        .collect();
    assert!(
        steps.contains(&"create") && steps.contains(&"start"),
        "{steps:?}"
    );
}

#[tokio::test]
async fn what_cannot_be_held_to_its_limits_is_refused() {
    let w = world().await;
    let refused = |new: NewOutcome| {
        let core = w.core.clone();
        let owner = w.owner.clone();
        async move { core.outcome_job_create(&owner, new).await.unwrap_err() }
    };
    for cap in [0, -1] {
        let e = refused(w.job(limits(cap))).await;
        assert!(matches!(e, CoreError::Invalid(_)), "{e}");
    }
    let mut past = limits(DOLLAR);
    past.deadline = Utc::now() - Span::hours(1);
    assert!(matches!(refused(w.job(past)).await, CoreError::Invalid(_)));
    let mut no_proof = w.job(limits(DOLLAR));
    no_proof.criteria = vec![" ".into()];
    assert!(matches!(refused(no_proof).await, CoreError::Invalid(_)));
    let mut reading = limits(DOLLAR);
    reading.must_ask = vec![GrantAction::Read];
    assert!(matches!(
        refused(w.job(reading)).await,
        CoreError::Invalid(_)
    ));

    // An employee of another company.
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Elsewhere"))
        .await
        .unwrap()
        .id;
    let eve = NewEmployee::new(other, "Eve", "Developer", RoleKind::Specialist);
    let mut foreign = w.job(limits(DOLLAR));
    foreign.employee_id = w.core.org.hire_employee(eve).await.unwrap().id;
    assert!(matches!(refused(foreign).await, CoreError::NotFound { .. }));

    // An employee working through a vendor's own app, also when that was
    // chosen after the job was written down.
    let draft = w.create(limits(DOLLAR)).await;
    w.core
        .ext_agent_set_staffing(&w.owner, w.ada, Some("claude-code"))
        .await
        .unwrap();
    let needs_model = |e: CoreError| {
        let code = aai_core::RefusalCode::ResultNeedsModel;
        assert!(e.is_refused_for(code), "{e}");
    };
    needs_model(refused(w.job(limits(DOLLAR))).await);
    let started = w.core.outcome_job_start(&w.owner, &draft.job.id).await;
    needs_model(started.map(drop).unwrap_err());
}

#[tokio::test]
async fn the_spending_limit_refuses_the_model_call_and_only_the_owner_raises_it() {
    let w = world().await;
    w.price().await;
    // A tenth of a cent: less than one call could cost.
    let (id, task) = w.running(limits(1_000)).await;
    assert!(w.mock.requests().is_empty(), "no model was called");
    let held = w.view(&id).await;
    assert!(held.job.limit_hit.is_some());
    assert_eq!(held.figures.spent_micros, 0);
    let told = |notices: &[String]| {
        notices
            .iter()
            .filter(|n| n.contains("spending limit"))
            .count()
    };
    assert_eq!(told(&w.notices().await), 1);

    // A subtask is under the same limit.
    let mut sub = NewTask::new(w.company, "Write a chapter");
    sub.parent = Some(task);
    sub.status = Some(TaskStatus::Ready);
    let sub = w.core.owner_tasks().create_task(sub).await.unwrap().id;
    w.core.assign_and_start(sub, w.ada).await.unwrap();
    w.idle().await;
    assert!(w.mock.requests().is_empty());
    assert_eq!(told(&w.notices().await), 1, "told once per set of limits");

    let manager = w.user("Mia", UserRole::Manager).await;
    let mut more = limits(5 * DOLLAR);
    more.deadline = held.job.deadline;
    assert!(matches!(
        w.core.outcome_job_limits(&manager, &id, more.clone()).await,
        Err(CoreError::PermissionDenied(_))
    ));
    w.mock
        .push(MockStep::Text("One.".into()))
        .push(MockStep::Text("Two.".into()));
    let raised = w
        .core
        .outcome_job_limits(&w.owner, &id, more)
        .await
        .unwrap();
    assert_eq!(raised.not_started, None);
    assert_eq!(raised.job.job.limit_hit, None);
    w.idle().await;
    assert!(!w.mock.requests().is_empty(), "work went on by itself");
}

#[tokio::test]
async fn a_model_without_a_price_is_refused_like_under_a_company_budget() {
    let w = world().await;
    let mut m = ModelInfo::basic("m");
    m.context_window = Some(32_000);
    m.pricing = None;
    let unpriced = MockProvider::with_models(vec![m]);
    w.core
        .gateway
        .install_provider(w.account, Arc::new(unpriced.clone()));
    w.core.gateway.discover_models(w.account).await.unwrap();
    let (id, _) = w.running(limits(5 * DOLLAR)).await;
    assert!(unpriced.requests().is_empty());
    assert!(w.view(&id).await.job.limit_hit.unwrap().contains("price"));

    // The owner's own company setting decides, as for budgets.
    w.core
        .budget
        .set_allow_unpriced(w.company, true, &w.owner)
        .await
        .unwrap();
    unpriced.push(MockStep::Text("Finished.".into()));
    w.core.outcome_job_resume(&w.owner, &id).await.unwrap();
    w.idle().await;
    assert_eq!(unpriced.requests().len(), 1);
    assert_eq!(w.view(&id).await.figures.unpriced_requests, 1);
}

#[tokio::test]
async fn ask_me_first_holds_a_call_the_policy_would_let_run() {
    let w = world().await;
    let written = w.dir.path().join(w.company.to_string()).join("guide.md");

    // Without the rule the write runs: the company's policy allows it.
    w.mock
        .push(write_call("c1"))
        .push(MockStep::Text("Finished.".into()));
    let (first, _) = w.running(limits(DOLLAR)).await;
    assert!(written.exists());
    assert_eq!(w.view(&first).await.figures.waiting_approvals, 0);
    w.core.outcome_job_stop(&w.owner, &first).await.unwrap();
    std::fs::remove_file(&written).unwrap();

    let mut ask = limits(DOLLAR);
    ask.must_ask = vec![GrantAction::Write];
    w.mock.push(write_call("c2"));
    let (id, task) = w.running(ask.clone()).await;
    assert!(!written.exists(), "it waits for the owner");
    let held = w.view(&id).await;
    assert_eq!(held.figures.waiting_approvals, 1);
    assert_eq!(held.task_status, Some(TaskStatus::Waiting));
    let pending = w.core.approvals_pending(Some(w.company)).await.unwrap();
    let options = w.core.grant_options(pending[0].request.id).await.unwrap();
    assert!(options.grant_note.unwrap().contains("asked first"));

    // A grant for the run does not get around it: the next one asks again.
    w.mock.push(write_call("c3"));
    w.core
        .grant_allow_for_run(&w.owner, pending[0].request.id, None)
        .await
        .unwrap();
    w.idle().await;
    assert!(written.exists(), "the approved call ran once");
    assert_eq!(w.view(&id).await.figures.waiting_approvals, 1);
    assert_eq!(
        w.core.tasks.get_task(task).await.unwrap().status,
        TaskStatus::Waiting
    );

    // Taking it off the list is the owner's alone.
    let manager = w.user("Mia", UserRole::Manager).await;
    ask.deadline = held.job.deadline;
    ask.must_ask = vec![];
    assert!(matches!(
        w.core.outcome_job_limits(&manager, &id, ask).await,
        Err(CoreError::PermissionDenied(_))
    ));
}

/// Both go online from inside a research session; neither runs here, so the
/// test makes no request.
#[tokio::test]
async fn research_waits_for_the_owner_when_going_online_is_ticked() {
    let w = world().await;
    let mut e = NewEmployee::new(w.company, "Remy", "Researcher", RoleKind::Specialist);
    e.profile.tool_permissions = vec!["web.search".into(), "web.fetch".into()];
    let remy = w.core.org.hire_employee(e).await.unwrap().id;
    for (name, arguments) in [
        ("research_search", json!({"query": "price lists"})),
        ("research_fetch", json!({"url": "https://example.com/"})),
    ] {
        let mut ask = limits(DOLLAR);
        ask.must_ask = vec![GrantAction::Network];
        let mut new = w.job(ask);
        new.employee_id = remy;
        let id = w
            .core
            .outcome_job_create(&w.owner, new)
            .await
            .unwrap()
            .job
            .id;
        w.mock.push(tool_call("r1", name, arguments));
        w.core.outcome_job_start(&w.owner, &id).await.unwrap();
        w.idle().await;
        assert_eq!(w.view(&id).await.figures.waiting_approvals, 1, "{name}");
        let pending = w.core.approvals_pending(Some(w.company)).await.unwrap();
        let options = w.core.grant_options(pending[0].request.id).await.unwrap();
        assert!(
            options.grant_note.unwrap().contains("asked first"),
            "{name}"
        );
        w.core.outcome_job_stop(&w.owner, &id).await.unwrap();
    }
}

#[tokio::test]
async fn a_paused_or_stopped_job_is_not_worked_on() {
    let w = world().await;
    w.mock.push(MockStep::Text("First part.".into()));
    let (id, task) = w.running(limits(DOLLAR)).await;
    let mut sub = NewTask::new(w.company, "Write a chapter");
    sub.parent = Some(task);
    sub.status = Some(TaskStatus::Ready);
    let sub = w.core.owner_tasks().create_task(sub).await.unwrap().id;

    let paused = w.core.outcome_job_pause(&w.owner, &id).await.unwrap();
    assert_eq!(paused.job.status, OutcomeStatus::Paused);
    let calls = w.mock.requests().len();
    let refused = w.core.assign_and_start(sub, w.ada).await;
    assert!(
        matches!(&refused, Err(e) if e.is_refused_for(aai_core::RefusalCode::ResultOnHold)),
        "{refused:?}"
    );
    assert_eq!(w.mock.requests().len(), calls);

    w.mock
        .push(MockStep::Text("Chapter.".into()))
        .push(MockStep::Text("More.".into()));
    let resumed = w.core.outcome_job_resume(&w.owner, &id).await.unwrap();
    assert_eq!(resumed.job.job.status, OutcomeStatus::Active);
    w.idle().await;
    assert!(w.mock.requests().len() > calls);

    let stopped = w.core.outcome_job_stop(&w.owner, &id).await.unwrap();
    assert_eq!(stopped.job.status, OutcomeStatus::Stopped);
    for t in [task, sub] {
        let status = w.core.tasks.get_task(t).await.unwrap().status;
        assert!(status.is_terminal(), "{status}");
    }
    assert!(matches!(
        w.core.outcome_job_resume(&w.owner, &id).await,
        Err(CoreError::Conflict(_))
    ));
}

#[tokio::test]
async fn the_emergency_stop_keeps_a_job_from_starting() {
    let w = world().await;
    let job = w.create(limits(DOLLAR)).await;
    w.core
        .emergency_stop_flag()
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(
        w.core
            .outcome_job_start(&w.owner, &job.job.id)
            .await
            .is_err()
    );
    assert_eq!(w.view(&job.job.id).await.job.status, OutcomeStatus::Draft);
    assert!(w.mock.requests().is_empty());
}

#[tokio::test]
async fn check_ins_report_the_evidence_and_call_no_model() {
    let w = world().await;
    w.mock.push(MockStep::Text("First part.".into()));
    let (id, task) = w.running(limits(DOLLAR)).await;
    let calls = w.mock.requests().len();
    let now = Utc::now();

    assert_eq!(w.core.outcome_pass(now).await.unwrap().check_ins, 0);
    // Three days later, after the app was closed: one check-in, not three.
    let later = now + Span::days(3);
    assert_eq!(w.core.outcome_pass(later).await.unwrap().check_ins, 1);
    assert_eq!(w.core.outcome_pass(later).await.unwrap().check_ins, 0);
    let view = w.view(&id).await;
    assert_eq!(view.check_ins.len(), 1);
    assert_eq!(view.check_ins[0].kind, CheckInKind::Routine);
    assert!(
        w.notices()
            .await
            .iter()
            .any(|n| n.contains("Check-in") && n.contains("0 of 2 proofs met"))
    );

    // The deadline is told once, and the work is not cut off by it.
    let after = now + Span::days(8);
    assert_eq!(w.core.outcome_pass(after).await.unwrap().check_ins, 1);
    assert_eq!(w.core.outcome_pass(after).await.unwrap().check_ins, 0);
    assert_eq!(w.view(&id).await.job.status, OutcomeStatus::Active);

    // One proof of two is not done; both are.
    assert!(w.complete(task, &[0]).await.is_none());
    assert_eq!(w.core.outcome_pass(after).await.unwrap().finished, 0);
    assert!(w.complete(task, &[0, 1]).await.is_some());
    assert_eq!(w.core.outcome_pass(after).await.unwrap().finished, 1);
    assert_eq!(w.core.outcome_pass(after).await.unwrap().finished, 0);
    let done = w.view(&id).await;
    assert_eq!(done.job.status, OutcomeStatus::Done);
    assert_eq!((done.figures.met, done.figures.total), (2, 2));
    assert!(
        done.criteria_state
            .iter()
            .all(|c| c.state == CriterionState::Met && !c.proof.is_empty())
    );
    assert_eq!(done.check_ins[0].kind, CheckInKind::Done);
    assert_eq!(
        w.mock.requests().len(),
        calls,
        "no model call for any of it"
    );
}
