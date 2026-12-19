//! "Save this run as a skill" through the application: the proposal is built
//! from the run's recorded tool calls and its task, its permission ceiling is
//! what the tool registry let the run use, saving twice changes nothing, and
//! only a signed-in person may do it.

use aai_app::AppCore;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, RunId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_skills::{ProposalOrigin, ProposalState};
use aai_tasks::{NewTask, TaskStatus};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

fn tool_call(name: &str, args: serde_json::Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: format!("c-{name}"),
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

struct World {
    core: AppCore,
    company: CompanyId,
    owner: aai_security::Actor,
    mock: MockProvider,
    dir: tempfile::TempDir,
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
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    World {
        core,
        company,
        owner,
        mock,
        dir,
    }
}

impl World {
    async fn employee(&self) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Writer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn finished_run(&self) -> RunId {
        let ada = self.employee().await;
        let ws = self.dir.path().join(self.company.to_string());
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("notes.txt"), "draft\n").unwrap();
        self.mock
            .push(tool_call("fs_read", json!({ "path": "notes.txt" })))
            .push(tool_call(
                "fs_write",
                json!({ "path": "notes.txt", "content": "final\n" }),
            ))
            .push(MockStep::Text("Release notes written.".into()));
        let mut new = NewTask::new(self.company, "Write the release notes");
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, ada).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
        self.core.task_view(t.id).await.unwrap().runs[0].id
    }
}

#[tokio::test]
async fn a_finished_run_becomes_a_pending_proposal_from_recorded_calls() {
    let w = world().await;
    let run = w.finished_run().await;

    let saved = w
        .core
        .skill_save_run(&w.owner, run, "Release notes")
        .await
        .unwrap();
    assert!(saved.created);
    let p = &saved.proposal;
    assert_eq!(p.origin, ProposalOrigin::SavedRun);
    assert_eq!(p.state, ProposalState::Pending);
    assert_eq!(p.source_ref, format!("run:{run}"));
    assert_eq!(p.company_id, w.company.to_string());
    // The ceiling is exactly the tools the registry let this run use.
    let ceiling: Vec<&str> = p.ceiling.tools.iter().map(String::as_str).collect();
    assert_eq!(ceiling, vec!["fs.read", "fs.write"]);

    // Saving the same run again returns the same proposal.
    let again = w
        .core
        .skill_save_run(&w.owner, run, "Release notes")
        .await
        .unwrap();
    assert!(!again.created);
    assert_eq!(again.proposal.id, p.id);
}

#[tokio::test]
async fn only_a_person_can_save_a_run() {
    let w = world().await;
    let run = w.finished_run().await;
    for actor in [
        aai_security::Actor::System,
        aai_security::Actor::Employee(EmployeeId::new()),
    ] {
        let r = w.core.skill_save_run(&actor, run, "x").await;
        assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    }
    assert!(
        w.core
            .skills
            .skill_proposals(None)
            .await
            .unwrap()
            .is_empty()
    );
}
