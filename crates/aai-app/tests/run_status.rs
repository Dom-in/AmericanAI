//! The line under a run: every way work ends is told from recorded state,
//! and "Keep going" continues only through the usual checks.

use aai_app::AppCore;
use aai_app::run_status::{KeepGoing, KeepGoingBlock, RunPhase, RunReason, RunStatusLine};
use aai_budget::{Limit, Period, Scope};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, PauseScope, RoleKind};
use aai_runtime::AgentStatus;
use aai_security::{
    Actor, AuditQuery, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret,
    SessionAuthority,
};
use aai_tasks::{NewTask, TaskStatus};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    authority: SessionAuthority,
    mock: MockProvider,
    company: CompanyId,
    other: CompanyId,
    owner: Actor,
    ada: EmployeeId,
    dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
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
    let mut ids = Vec::new();
    for name in ["Studio", "Elsewhere"] {
        let c = core.org.create_company(NewCompany::named(name)).await;
        ids.push(c.unwrap().id);
    }
    let (company, other) = (ids[0], ids[1]);
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password("Owner"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Owner")))
        .await
        .unwrap()
        .0
        .actor();
    let mut e = NewEmployee::new(company, "Ada", "Developer", RoleKind::Specialist);
    e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
    let ada = core.org.hire_employee(e).await.unwrap().id;
    World {
        core,
        authority,
        mock,
        company,
        other,
        owner,
        ada,
        dir,
    }
}

impl World {
    async fn task(&self, criteria: &[&str]) -> TaskId {
        let mut new = NewTask::new(self.company, "Write the notes");
        new.status = Some(TaskStatus::Ready);
        new.spec.acceptance_criteria = criteria.iter().map(|c| c.to_string()).collect();
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core
            .owner_tasks()
            .assign(t.id, self.ada)
            .await
            .unwrap();
        t.id
    }

    async fn idle(&self) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }

    /// Start a task, let it settle, and read its line.
    async fn work(&self, steps: Vec<MockStep>) -> RunStatusLine {
        for s in steps {
            self.mock.push(s);
        }
        let task = self.task(&[]).await;
        self.core.start_task_work(task).await.unwrap();
        self.idle().await;
        self.line().await
    }

    async fn line(&self) -> RunStatusLine {
        self.core
            .employee_run_status(&self.owner, self.ada)
            .await
            .unwrap()
            .expect("a run")
    }

    async fn keep_going(&self, line: &RunStatusLine) {
        self.core
            .keep_going(&self.owner, line.run_id)
            .await
            .unwrap();
        self.idle().await;
    }

    /// Continuing is refused, and no model was asked.
    async fn refused(&self, line: &RunStatusLine) {
        let asked = self.mock.requests().len();
        let r = self.core.keep_going(&self.owner, line.run_id).await;
        assert!(matches!(&r, Err(e) if e.code() == "conflict"), "{r:?}");
        self.idle().await;
        assert_eq!(self.mock.requests().len(), asked);
    }

    async fn user(&self, name: &str, role: UserRole, scope: CompanyScope) -> Actor {
        let credential = NewCredential::password(password(name));
        let new = NewUser {
            display_name: name.into(),
            role,
            scope,
            credential,
        };
        let user = self
            .core
            .security
            .create_user(&self.owner, new)
            .await
            .unwrap();
        self.authority
            .login(user.id, &Secret::new(password(name)))
            .await
            .unwrap()
            .0
            .actor()
    }
}

fn call(id: &str, name: &str, args: Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: id.into(),
                name: name.into(),
                arguments: args,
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

fn text(s: &str) -> MockStep {
    MockStep::Text(s.into())
}

fn told(l: &RunStatusLine) -> (RunPhase, RunReason) {
    (l.phase, l.reason)
}

fn next(l: &RunStatusLine) -> (Option<KeepGoing>, Option<KeepGoingBlock>) {
    (l.keep_going, l.blocked_by)
}

const CONTINUE: (Option<KeepGoing>, Option<KeepGoingBlock>) = (Some(KeepGoing::Continue), None);

#[tokio::test]
async fn finished_work_says_done_whatever_the_employee_promises() {
    let w = world().await;
    let none = w.core.employee_run_status(&w.owner, w.ada).await.unwrap();
    assert_eq!(none, None, "no work yet, so nothing to say");

    let line = w
        .work(vec![text("I am still working and will carry on tonight.")])
        .await;
    assert_eq!(told(&line), (RunPhase::Done, RunReason::Finished));
    assert_eq!(next(&line), (None, None));
    w.refused(&line).await;

    let task = w.task(&["Two notes"]).await;
    w.mock.push(text("Done."));
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    assert_eq!(told(&w.line().await), (RunPhase::Done, RunReason::InReview));
}

#[tokio::test]
async fn a_held_action_waits_for_a_decision_and_cannot_be_skipped() {
    let w = world().await;
    let root = w.dir.path().join(w.company.to_string());
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("old.txt"), "stale").unwrap();
    let line = w
        .work(vec![call("c1", "fs_delete", json!({"path": "old.txt"}))])
        .await;
    assert_eq!(told(&line), (RunPhase::Waiting, RunReason::Approval));
    assert_eq!(next(&line), (None, Some(KeepGoingBlock::Approval)));
    assert!(line.approval_id.is_some());
    w.refused(&line).await;
    assert!(root.join("old.txt").exists());
}

#[tokio::test]
async fn a_used_up_spending_limit_must_be_raised_first() {
    let w = world().await;
    w.work(vec![call("c0", "record_progress", json!({})), text("One.")])
        .await;
    let cap = |tokens| {
        w.core.budget.set_cap(
            Scope::company(w.company),
            Period::Monthly,
            Limit::Tokens { tokens },
            &w.owner,
        )
    };
    cap(1_000_000).await.unwrap();
    let used = w.core.budget.status(w.company, None).await.unwrap()[0].used();
    assert!(used > 0, "the first task's tokens count");
    cap(used as u64).await.unwrap();

    let asked = w.mock.requests().len();
    let line = w.work(vec![text("Two.")]).await;
    assert_eq!(told(&line), (RunPhase::Stopped, RunReason::BudgetCap));
    assert_eq!(next(&line), (None, Some(KeepGoingBlock::Budget)));
    assert!(line.retry_at.is_some(), "the period's end is known");
    w.refused(&line).await;
    assert_eq!(w.mock.requests().len(), asked, "no model was called");

    cap(1_000_000).await.unwrap();
    let line = w.line().await;
    assert_eq!(next(&line), CONTINUE);
    w.keep_going(&line).await;
    let after = w.line().await;
    assert_eq!(told(&after), (RunPhase::Done, RunReason::Finished));
    assert_eq!(after.run_id, line.run_id, "the same run went on");
}

#[tokio::test]
async fn pauses_and_the_emergency_stop_are_named_and_hold_until_lifted() {
    let w = world().await;
    let line = w
        .work(vec![MockStep::Fail(ProviderError::Auth("bad key".into()))])
        .await;
    assert_eq!(told(&line), (RunPhase::Stopped, RunReason::ModelSignIn));
    assert_eq!(next(&line), CONTINUE);

    w.core.set_emergency_stop(true).await.unwrap();
    let held = w.line().await;
    assert_eq!(next(&held), (None, Some(KeepGoingBlock::EmergencyStop)));
    w.refused(&held).await;
    w.core.set_emergency_stop(false).await.unwrap();

    let scope = PauseScope::Employee(w.ada);
    w.core.pause_work(scope, "lunch", &w.owner).await.unwrap();
    let held = w.line().await;
    assert_eq!(next(&held), (None, Some(KeepGoingBlock::OwnerPause)));
    w.refused(&held).await;

    // What a run records when it is stopped in the middle of a step.
    let store = w.core.engine.store();
    for (reason, want) in [
        ("emergency stop is engaged", RunReason::EmergencyStop),
        ("stopped by the owner", RunReason::StoppedByOwner),
        (
            "Held by an owner pause: employee paused by the owner: lunch",
            RunReason::OwnerPause,
        ),
    ] {
        let mut run = store.get(line.run_id).await.unwrap();
        run.status = AgentStatus::Paused;
        run.state.stop_cause = None;
        run.state.status_reason = Some(reason.into());
        store.save(&mut run).await.unwrap();
        assert_eq!(told(&w.line().await), (RunPhase::Stopped, want));
    }
    let detail = w.line().await.detail;
    assert_eq!(
        detail.as_deref(),
        Some("employee paused by the owner: lunch")
    );
}

#[tokio::test]
async fn model_limits_and_errors_are_told_apart() {
    for (error, want) in [
        (
            ProviderError::QuotaExhausted("no credit".into()),
            (RunPhase::Waiting, RunReason::ModelLimit),
        ),
        (
            ProviderError::ModelNotFound("m".into()),
            (RunPhase::Stopped, RunReason::ModelError),
        ),
    ] {
        let w = world().await;
        let line = w.work(vec![MockStep::Fail(error)]).await;
        assert_eq!(told(&line), want, "{line:?}");
        assert_eq!(next(&line), CONTINUE);
        assert!(line.detail.is_some(), "the recorded error is shown");
    }
    // Refused outright: the run is over, so the task would start again.
    let w = world().await;
    let error = ProviderError::InvalidRequest("bad schema".into());
    let line = w.work(vec![MockStep::Fail(error)]).await;
    assert_eq!(told(&line), (RunPhase::Stopped, RunReason::ModelError));
    assert_eq!(next(&line), (Some(KeepGoing::StartAgain), None));
}

#[tokio::test]
async fn work_cut_off_by_a_closed_app_goes_on_from_where_it_was() {
    let w = world().await;
    let error = ProviderError::QuotaExhausted("no credit".into());
    let line = w.work(vec![MockStep::Fail(error)]).await;
    let store = w.core.engine.store();
    let mut run = store.get(line.run_id).await.unwrap();
    run.status = AgentStatus::Working;
    store.save(&mut run).await.unwrap();
    let line = w.line().await;
    assert_eq!(told(&line), (RunPhase::Stopped, RunReason::Interrupted));
    assert_eq!(next(&line), CONTINUE);
}

#[tokio::test]
async fn the_step_limit_starts_the_task_again_with_a_new_run() {
    let w = world().await;
    let steps = (0..60)
        .map(|i| call(&format!("c{i}"), "record_progress", json!({})))
        .collect();
    let line = w.work(steps).await;
    assert_eq!(told(&line), (RunPhase::Stopped, RunReason::StepLimit));
    assert_eq!(line.steps, 60);
    assert_eq!(next(&line), (Some(KeepGoing::StartAgain), None));

    w.mock.push(text("Done."));
    w.keep_going(&line).await;
    let after = w.line().await;
    assert_ne!(after.run_id, line.run_id);
    assert_eq!(told(&after), (RunPhase::Done, RunReason::Finished));
    // The old run still says why it stopped, and points at the newer one.
    let old = w.core.run_status(&w.owner, line.run_id).await.unwrap();
    assert_eq!(told(&old), (RunPhase::Stopped, RunReason::StepLimit));
    assert_eq!(next(&old), (None, Some(KeepGoingBlock::NewerRun)));
    w.refused(&old).await;
}

#[tokio::test]
async fn the_loop_breaker_and_an_employees_own_blocker_are_not_confused() {
    let w = world().await;
    let steps = (0..5)
        .map(|i| call(&format!("c{i}"), "fs_list", json!({"path": "."})))
        .collect();
    let line = w.work(steps).await;
    assert_eq!(told(&line), (RunPhase::Stopped, RunReason::LoopBreaker));
    assert_eq!(next(&line), CONTINUE);
    w.mock.push(text("Done."));
    w.keep_going(&line).await;
    assert_eq!(w.line().await.phase, RunPhase::Done);

    let w = world().await;
    let claim = "stopped by the loop breaker: emergency stop is engaged";
    let line = w
        .work(vec![call("b", "report_blocker", json!({"reason": claim}))])
        .await;
    assert_eq!(told(&line), (RunPhase::Stopped, RunReason::Blocker));
    assert_eq!(
        line.detail, None,
        "an employee's words are not shown as fact"
    );
}

#[tokio::test]
async fn only_people_of_the_company_may_read_or_continue() {
    let w = world().await;
    let error = ProviderError::QuotaExhausted("no credit".into());
    let line = w.work(vec![MockStep::Fail(error)]).await;
    let only = |c| CompanyScope::Only([c].into());
    let stranger = w.user("Eve", UserRole::Manager, only(w.other)).await;
    let viewer = w.user("Vic", UserRole::Viewer, only(w.company)).await;
    let denied = |e: &CoreError| matches!(e, CoreError::PermissionDenied(_));

    let core = &w.core;
    let e = core.run_status(&stranger, line.run_id).await.unwrap_err();
    assert!(denied(&e), "{e:?}");
    let e = core.employee_run_status(&stranger, w.ada).await;
    assert!(e.as_ref().is_err_and(denied), "{e:?}");
    assert!(core.run_status(&viewer, line.run_id).await.is_ok());
    for actor in [&stranger, &viewer, &Actor::Employee(w.ada), &Actor::System] {
        let e = core.keep_going(actor, line.run_id).await.unwrap_err();
        assert!(denied(&e), "{e:?}");
    }
    assert!(core.work_running().is_empty());

    w.mock.push(text("Done."));
    w.keep_going(&line).await;
    let audit = core
        .security
        .audit()
        .query(&AuditQuery::default())
        .await
        .unwrap();
    assert!(
        audit
            .entries
            .iter()
            .any(|r| r.details["change"] == "keep_going"),
        "continuing is on record"
    );
}
