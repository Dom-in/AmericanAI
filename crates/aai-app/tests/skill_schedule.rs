//! From a finished run to a scheduled skill: saved, approved by the owner,
//! given to an employee, scheduled (switched off), switched on, and run with
//! the skill really in front of the model.

use aai_app::AppCore;
use aai_app::automations::skill_schedule::SkillScheduleRequest;
use aai_automation::{RunStatus, Schedule, ScheduleSpec};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_skills::{ProposalApproval, SkillProposal};
use aai_tasks::{NewTask, TaskStatus};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    company: CompanyId,
    ada: EmployeeId,
    owner: aai_security::Actor,
    mock: MockProvider,
    _dir: tempfile::TempDir,
}

async fn employee(core: &AppCore, company: CompanyId, name: &str) -> EmployeeId {
    let mut e = NewEmployee::new(company, name, "Writer", RoleKind::Specialist);
    e.profile.tool_permissions = vec!["fs.read".into()];
    core.org.hire_employee(e).await.unwrap().id
}

/// A company whose employee Ada has finished one task with a tool call.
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
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let ada = employee(&core, company, "Ada").await;

    let ws = dir.path().join(company.to_string());
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("notes.txt"), "draft\n").unwrap();
    mock.push(MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: "c-1".into(),
                name: "fs_read".into(),
                arguments: json!({ "path": "notes.txt" }),
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(1),
            output_tokens: Some(1),
            ..Default::default()
        },
    }))
    .push(MockStep::Text("Release notes written.".into()));
    let mut new = NewTask::new(company, "Write the release notes");
    new.status = Some(TaskStatus::Ready);
    let t = core.owner_tasks().create_task(new).await.unwrap();
    core.owner_tasks().assign(t.id, ada).await.unwrap();
    core.start_task_work(t.id).await.unwrap();
    assert!(core.wait_for_idle(WAIT).await, "work did not settle");
    World {
        core,
        company,
        ada,
        owner,
        mock,
        _dir: dir,
    }
}

impl World {
    async fn saved(&self) -> SkillProposal {
        let task = self.core.tasks.list_tasks(&Default::default()).await;
        let task = task.unwrap().into_iter().next().unwrap().id;
        let run = self.core.task_view(task).await.unwrap().runs[0].id;
        self.core
            .skill_save_run(&self.owner, run, "Release notes")
            .await
            .unwrap()
            .proposal
    }

    async fn approve(&self, p: &SkillProposal) -> SkillProposal {
        self.core
            .skills
            .approve_skill_proposal(
                &self.owner,
                &p.id,
                ProposalApproval {
                    revision: p.revision,
                    acknowledge_findings: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .proposal
    }

    async fn give(&self, p: &SkillProposal, to: EmployeeId) {
        let tool = format!("skill.{}/{}", p.package_id.as_ref().unwrap(), p.skill_name);
        for employee in [None, Some(to)] {
            self.core
                .extension_grant_set(&self.owner, self.company, employee, &tool, true)
                .await
                .unwrap();
        }
    }
}

fn request(p: &SkillProposal, employee: EmployeeId) -> SkillScheduleRequest {
    SkillScheduleRequest {
        proposal_id: p.id.clone(),
        employee_id: employee,
        title: "Weekly release notes".into(),
        schedule: Schedule::daily_at("09:00").in_timezone("Europe/Warsaw"),
    }
}

#[tokio::test]
async fn an_approved_skill_is_scheduled_off_and_runs_with_the_skill() {
    let w = world().await;
    let p = w.approve(&w.saved().await).await;
    w.give(&p, w.ada).await;

    let made = w
        .core
        .skill_schedule_create(&w.owner, &request(&p, w.ada))
        .await
        .unwrap();
    assert!(!made.workflow.spec.enabled, "it must start switched off");
    assert_eq!(made.workflow.spec.company, Some(w.company));
    assert_eq!(made.next_runs.len(), 3);
    assert!(made.next_runs.is_sorted());

    let handle = w.core.start_automation().await.unwrap();
    let id = made.workflow.id;
    let off = w.core.automation_run_now(&w.owner, id).await.unwrap();
    assert!(off.run.is_none(), "a switched-off schedule does nothing");

    w.core
        .automation_set_enabled(&w.owner, id, true)
        .await
        .unwrap();
    w.mock.push(MockStep::Text("This week's notes.".into()));
    let before = w.mock.requests().len();
    let run = w.core.automation_run_now(&w.owner, id).await.unwrap();
    let run = run.run.expect("it runs once switched on").id;
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let now = w.core.automation_run(run).await.unwrap().run;
        if now.status == RunStatus::Succeeded {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{:?}: {:?}",
            now.status,
            now.error
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(w.core.wait_for_idle(WAIT).await, "work did not settle");

    let tasks = w.core.tasks.list_tasks(&Default::default()).await.unwrap();
    let task = tasks
        .iter()
        .find(|t| t.title == "Weekly release notes")
        .expect("the task was added");
    assert_eq!(task.assignee, Some(w.ada));
    let requests = w.mock.requests();
    let system = requests[before].system.clone().unwrap_or_default();
    assert!(
        system.contains(&format!("<skill name=\"{}\"", p.skill_name)),
        "the skill is not in the run: {system}"
    );
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_skill_nobody_approved_or_gave_cannot_be_scheduled() {
    let w = world().await;
    let saved = w.saved().await;
    let r = w
        .core
        .skill_schedule_create(&w.owner, &request(&saved, w.ada))
        .await;
    assert!(
        matches!(&r, Err(CoreError::Conflict(m)) if m.contains("not approved")),
        "{r:?}"
    );

    let p = w.approve(&saved).await;
    let r = w
        .core
        .skill_schedule_create(&w.owner, &request(&p, w.ada))
        .await;
    assert!(
        matches!(&r, Err(CoreError::Conflict(m)) if m.contains("Ada cannot use")),
        "{r:?}"
    );
    assert!(w.core.automations_list(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn scheduling_stays_in_the_company_and_with_the_owner() {
    let w = world().await;
    let p = w.approve(&w.saved().await).await;
    w.give(&p, w.ada).await;

    let other = w
        .core
        .org
        .create_company(NewCompany::named("Other"))
        .await
        .unwrap()
        .id;
    let eve = employee(&w.core, other, "Eve").await;
    let r = w
        .core
        .skill_schedule_create(&w.owner, &request(&p, eve))
        .await;
    assert!(matches!(r, Err(CoreError::Invalid(_))), "{r:?}");

    for actor in [
        aai_security::Actor::System,
        aai_security::Actor::Employee(w.ada),
    ] {
        let r = w
            .core
            .skill_schedule_create(&actor, &request(&p, w.ada))
            .await;
        assert!(r.is_err(), "{actor:?} made a schedule");
    }

    let mut often = request(&p, w.ada);
    often.schedule = Schedule::new(ScheduleSpec::EveryMinutes { minutes: 1 });
    let r = w.core.skill_schedule_create(&w.owner, &often).await;
    assert!(matches!(r, Err(CoreError::Invalid(_))), "{r:?}");
    assert!(w.core.automations_list(None).await.unwrap().is_empty());
}
