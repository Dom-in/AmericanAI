//! Grants made from the Reviews card in the real work loop: "Allow for this
//! run" lets the same run repeat the exact call without asking and ends with
//! the run; "Always allow" makes a scoped, expiring grant, only for a person;
//! deletions are never offered; automation work is unattended.

use aai_app::AppCore;
use aai_core::ApprovalPolicy;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_tasks::{NewTask, TaskStatus};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    mock: MockProvider,
    company: CompanyId,
    owner: aai_security::Actor,
    dir: tempfile::TempDir,
}

async fn world(policy: ApprovalPolicy) -> World {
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
    let mut new = NewCompany::named("Studio");
    new.policy.approval_policy = policy;
    let company = core.org.create_company(new).await.unwrap().id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    World {
        owner: session.actor(),
        core,
        mock,
        company,
        dir,
    }
}

impl World {
    async fn employee(&self, name: &str) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, name, "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn task(&self, title: &str, who: EmployeeId) -> TaskId {
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        t.id
    }

    async fn status(&self, task: TaskId) -> TaskStatus {
        self.core.tasks.get_task(task).await.unwrap().status
    }

    async fn idle(&self) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }
}

fn call(id: &str, name: &str, args: serde_json::Value) -> MockStep {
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

#[tokio::test]
async fn allow_for_this_run_lets_the_run_repeat_the_call_and_ends_with_the_run() {
    let w = world(ApprovalPolicy::AlwaysAsk).await;
    let ada = w.employee("Ada").await;
    let args = json!({"path": "notes.txt", "content": "hello"});
    w.mock
        .push(call("c1", "fs_write", args.clone()))
        .push(call("c2", "fs_write", args.clone()))
        .push(MockStep::Text("Finished.".into()));
    let task = w.task("Write the notes", ada).await;
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    assert_eq!(w.status(task).await, TaskStatus::Waiting);
    let pending = w.core.approvals_pending(Some(w.company)).await.unwrap();
    assert_eq!(pending.len(), 1);
    let id = pending[0].request.id;

    let options = w.core.grant_options(id).await.unwrap();
    assert!(options.can_allow_for_run && options.can_always_allow);
    assert!(
        options.grant_note.is_some(),
        "the card says why no grant covered it"
    );

    // Only a person can create a grant.
    let system = w
        .core
        .grant_allow_for_run(&aai_security::Actor::System, id, None)
        .await;
    assert!(system.is_err());

    let decision = w
        .core
        .grant_allow_for_run(&w.owner, id, Some("fine for this task".into()))
        .await
        .unwrap();
    assert!(decision.grant_error.is_none(), "{:?}", decision.grant_error);
    let grant = decision.grant.expect("a run grant");
    assert!(
        decision.outcome.resumed,
        "{:?}",
        decision.outcome.not_resumed_reason
    );
    w.idle().await;

    // The repeat ran under the grant: no second approval was asked for.
    assert_eq!(w.status(task).await, TaskStatus::Completed);
    assert!(w.core.approvals_pending(None).await.unwrap().is_empty());
    let ws = w.dir.path().join(w.company.to_string());
    assert_eq!(
        std::fs::read_to_string(ws.join("notes.txt")).unwrap(),
        "hello"
    );
    let after = w.core.grants.get(grant.id).await.unwrap();
    assert_eq!(after.use_count, 1, "the grant covered the repeat");
    assert!(
        after.revoked_at.is_some(),
        "the run grant ended with the run"
    );
}

#[tokio::test]
async fn deletions_are_never_offered_as_grants() {
    let w = world(ApprovalPolicy::AskForHighRisk).await;
    let ada = w.employee("Ada").await;
    let ws = w.dir.path().join(w.company.to_string());
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("old.txt"), "stale").unwrap();
    w.mock
        .push(call("c1", "fs_delete", json!({"path": "old.txt"})))
        .push(MockStep::Text("Finished.".into()));
    let task = w.task("Remove the stale file", ada).await;
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    let pending = w.core.approvals_pending(Some(w.company)).await.unwrap();
    let id = pending[0].request.id;
    let options = w.core.grant_options(id).await.unwrap();
    assert!(!options.can_allow_for_run && !options.can_always_allow);
    assert!(options.not_offered.is_some());
    assert!(ws.join("old.txt").exists());
}

#[tokio::test]
async fn always_allow_makes_a_scoped_expiring_grant_for_a_person_only() {
    let w = world(ApprovalPolicy::AlwaysAsk).await;
    let ada = w.employee("Ada").await;
    let args = json!({"path": "log.txt", "content": "one"});
    w.mock
        .push(call("c1", "fs_write", args.clone()))
        .push(MockStep::Text("Finished.".into()));
    let task = w.task("Write the log", ada).await;
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    let id = w.core.approvals_pending(None).await.unwrap()[0].request.id;

    let system = w
        .core
        .grant_create_standing(&aai_security::Actor::System, id, Some(7), None)
        .await;
    assert!(system.is_err(), "only a person can always allow");
    assert_eq!(
        w.core.approvals_pending(None).await.unwrap().len(),
        1,
        "a refused grant request decides nothing"
    );

    let decision = w
        .core
        .grant_create_standing(&w.owner, id, Some(7), Some("routine log".into()))
        .await
        .unwrap();
    assert!(decision.grant_error.is_none(), "{:?}", decision.grant_error);
    let g = decision.grant.expect("a standing grant");
    assert_eq!(
        (g.tool.as_str(), g.employee, g.run),
        ("fs.write", ada, None)
    );
    assert!(
        g.arg_fingerprint.is_some(),
        "scoped to these exact arguments"
    );
    assert!(g.working_folder.contains(&w.company.to_string()));
    assert!(g.created_by.starts_with("user:"), "{}", g.created_by);
    let days = (g.expires_at - g.created_at).num_days();
    assert_eq!(days, 7, "expires when asked");
    assert!(g.create_audit_seq > 0, "the grant is in the audit trail");
    w.idle().await;
    assert_eq!(w.status(task).await, TaskStatus::Completed);
}

/// Through the app only: "Allow for 24 hours" on the card covers the same
/// call in later work, shows its end, and ends there, also after a restart.
#[tokio::test]
async fn allow_for_24_hours_covers_later_work_and_ends() {
    let w = world(ApprovalPolicy::AlwaysAsk).await;
    let ada = w.employee("Ada").await;
    let args = json!({"path": "log.txt", "content": "one"});
    w.mock
        .push(call("c1", "fs_write", args.clone()))
        .push(MockStep::Text("Finished.".into()));
    let task = w.task("Write the log", ada).await;
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    let id = w.core.approvals_pending(None).await.unwrap()[0].request.id;
    assert!(w.core.grant_options(id).await.unwrap().can_allow_for_day);
    for nobody in [
        aai_security::Actor::System,
        aai_security::Actor::Employee(ada),
    ] {
        assert!(w.core.grant_allow_for_day(&nobody, id, None).await.is_err());
    }
    assert_eq!(w.core.approvals_pending(None).await.unwrap().len(), 1);

    let made = w
        .core
        .grant_allow_for_day(&w.owner, id, None)
        .await
        .unwrap();
    assert!(made.grant_error.is_none(), "{:?}", made.grant_error);
    let g = made.grant.expect("a permission");
    assert_eq!(g.kind, aai_security::grants::GrantKind::Day);
    assert_eq!((g.expires_at - g.created_at).num_minutes(), 24 * 60);
    w.idle().await;

    // The same action in later work: nobody is asked.
    w.mock
        .push(call("c2", "fs_write", args.clone()))
        .push(MockStep::Text("Finished.".into()));
    let again = w.task("Write it again", ada).await;
    w.core.start_task_work(again).await.unwrap();
    w.idle().await;
    assert_eq!(w.status(again).await, TaskStatus::Completed);

    // Its end has passed: the third time asks.
    aai_storage::sqlx::query("UPDATE security_grants SET expires_at = ? WHERE id = ?")
        .bind((aai_core::now() - chrono::Duration::seconds(1)).to_rfc3339())
        .bind(g.id.to_string())
        .execute(w.core.db.pool())
        .await
        .unwrap();
    w.mock
        .push(call("c3", "fs_write", args))
        .push(MockStep::Text("Finished.".into()));
    let third = w.task("And once more", ada).await;
    w.core.start_task_work(third).await.unwrap();
    w.idle().await;
    assert_eq!(w.status(third).await, TaskStatus::Waiting);
}

#[tokio::test]
async fn work_on_an_automation_task_is_unattended_and_delegation_is_followed() {
    use aai_runtime::{AgentIdentity, ModelNeeds, StartRun};
    use aai_workforce::RunContextSource;
    let w = world(ApprovalPolicy::AskForHighRisk).await;
    let lead = w.employee("Lead").await;
    let ada = w.employee("Ada").await;
    let parent = w.task("Plan the release", lead).await;
    let mut new = NewTask::new(w.company, "Write the notes");
    new.parent = Some(parent);
    new.description = format!(
        "Created by automation \"Nightly\" ({}{}?run=r&depth=1).",
        aai_workforce::AUTOMATION_ORIGIN_PREFIX,
        uuid::Uuid::now_v7()
    );
    let child = w.core.owner_tasks().create_task(new).await.unwrap();
    let run = w
        .core
        .engine
        .start(StartRun {
            employee_id: ada,
            company_id: Some(w.company),
            task_id: Some(child.id),
            objective: "x".into(),
            identity: AgentIdentity {
                name: "Ada".into(),
                title: "Developer".into(),
                instructions: String::new(),
            },
            needs: ModelNeeds::default(),
        })
        .await
        .unwrap();
    let ctx = aai_app::grant_choices::TaskRunContext::new(w.core.tasks.clone())
        .context(&run)
        .await
        .unwrap();
    assert_eq!(
        ctx.attendance,
        aai_tools::Attendance::Unattended {
            approver_reachable: false
        }
    );
    assert_eq!(ctx.delegated_by, vec![lead]);
}

/// The hire dialog promises "Always ask" for some jobs, even in a company that
/// asks only before high-risk actions. The promise has to reach the tool gate.
#[tokio::test]
async fn an_employee_hired_for_a_job_that_always_asks_asks_before_a_small_change() {
    let w = world(ApprovalPolicy::AskForHighRisk).await;
    let key = aai_staffing::ModelKey::new("mock", "m");
    w.core
        .staffing
        .set_tier(&w.owner, &key, aai_staffing::Tier::Frontier, "test")
        .await
        .unwrap();
    let job = "builtin:devops_engineer";
    let profile = w.core.jobs.get(job).await.unwrap();
    assert_eq!(profile.spec.approval_policy, ApprovalPolicy::AlwaysAsk);
    let models = w.core.job_hire_models(job, w.company).await.unwrap();
    let hire = aai_app::jobs::ProfileHire {
        profile_id: job.into(),
        profile_version: profile.version,
        company_id: w.company,
        department_id: None,
        manager_id: None,
        name: Some("Iris".into()),
        model: aai_app::jobs::HireModelRef {
            provider: "mock".into(),
            model_id: "m".into(),
            account_id: models[0].account_id,
        },
        stated_purpose: None,
        accept_unrated: false,
        accept_warnings: false,
    };
    let outcome = w.core.job_hire_confirm(&w.owner, &hire).await.unwrap();
    let aai_app::jobs::HireOutcome::Hired { employee_id, .. } = outcome else {
        panic!("not hired: {outcome:?}");
    };
    let view = w.core.employee_profile(employee_id).await.unwrap();
    assert_eq!(view.approval_policy, ApprovalPolicy::AlwaysAsk);

    let args = json!({"path": "notes.txt", "content": "hello"});
    w.mock.push(call("c1", "fs_write", args.clone()));
    let task = w.task("Write the notes", employee_id).await;
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    assert_eq!(w.status(task).await, TaskStatus::Waiting);
    let pending = w.core.approvals_pending(Some(w.company)).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].policy, Some(ApprovalPolicy::AlwaysAsk));
    let file = w.dir.path().join(w.company.to_string()).join("notes.txt");
    assert!(!file.exists(), "nothing is written before the owner agrees");

    // A colleague without such a job still follows the company's own policy.
    let ada = w.employee("Ada").await;
    w.mock
        .push(call("c2", "fs_write", args))
        .push(MockStep::Text("Finished.".into()));
    let other = w.task("Write other notes", ada).await;
    w.core.start_task_work(other).await.unwrap();
    w.idle().await;
    assert_eq!(w.status(other).await, TaskStatus::Completed);
}
