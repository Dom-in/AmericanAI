//! The run report attached to a task when its run ends (aai-app
//! `run_report_hooks`), against a mock provider and an in-memory database.

use aai_app::AppCore;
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
    company: CompanyId,
    _owner: aai_security::Actor,
    dir: tempfile::TempDir,
}

async fn owner_session(core: &AppCore) -> aai_security::Actor {
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    session.actor()
}

async fn add_mock(core: &AppCore, name: &str, priority: i64) -> (ProviderAccount, MockProvider) {
    let mock = MockProvider::new(&["m"]);
    let acc = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: name.into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(priority),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
    core.gateway.discover_models(acc.id).await.unwrap();
    (acc, mock)
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let owner = owner_session(&core).await;
    World {
        core,
        company,
        _owner: owner,
        dir,
    }
}

impl World {
    async fn employee(&self, tools: &[&str]) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn run_task(&self, title: &str, who: EmployeeId) -> TaskId {
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
        t.id
    }

    fn workspace(&self) -> std::path::PathBuf {
        self.dir.path().join(self.company.to_string())
    }
}

fn tool_call(name: &str, args: serde_json::Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: format!("c-{name}-{}", args["path"].as_str().unwrap_or("")),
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
async fn a_finished_run_leaves_its_report_on_the_task() {
    let w = world().await;
    let (_, mock) = add_mock(&w.core, "Main", 1).await;
    let ada = w.employee(&["fs.read", "fs.write"]).await;
    std::fs::create_dir_all(w.workspace()).unwrap();
    mock.push(tool_call(
        "fs_write",
        json!({"path": "notes.txt", "content": "changed\n"}),
    ))
    .push(MockStep::Text("Updated the notes.".into()));

    let task = w.run_task("Update the notes", ada).await;
    let view = w.core.task_view(task).await.unwrap();
    assert_eq!(view.detail.task.status, TaskStatus::Completed);
    let run_id = view.runs[0].id;
    let result = view.detail.task.result.clone().unwrap();
    // The employee's own summary is kept; the report is added beside it.
    assert_eq!(result.summary, "Updated the notes.");
    assert!(
        result
            .deliverables
            .iter()
            .any(|d| d.kind == "run_report" && d.location == format!("run:{run_id}")),
        "{:?}",
        result.deliverables
    );
    let report = result.completion_report.expect("a completion report");
    assert!(
        report.what_changed.iter().any(|c| c.contains("notes.txt")),
        "{report:?}"
    );
}
