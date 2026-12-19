//! Undo snapshots before employee file writes (aai-app `undo_hooks`), end
//! to end against a mock provider and an in-memory database.

use aai_app::AppCore;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_tasks::{NewTask, TaskStatus};
use aai_undo::{ChangeKind, RestoreOptions, RestoreOutcome};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    company: CompanyId,
    owner: aai_security::Actor,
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
        owner,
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
async fn file_writes_are_snapshotted_and_can_be_undone() {
    let w = world().await;
    let (_, mock) = add_mock(&w.core, "Main", 1).await;
    let ada = w.employee(&["fs.read", "fs.write"]).await;
    std::fs::create_dir_all(w.workspace()).unwrap();
    std::fs::write(w.workspace().join("notes.txt"), "original\n").unwrap();
    mock.push(tool_call(
        "fs_write",
        json!({"path": "notes.txt", "content": "changed\n"}),
    ))
    .push(tool_call(
        "fs_write",
        json!({"path": "new.txt", "content": "fresh\n"}),
    ))
    .push(MockStep::Text("Updated the notes.".into()));

    let task = w.run_task("Update the notes", ada).await;
    let view = w.core.task_view(task).await.unwrap();
    assert_eq!(view.detail.task.status, TaskStatus::Completed);
    assert_eq!(
        std::fs::read_to_string(w.workspace().join("notes.txt")).unwrap(),
        "changed\n"
    );

    // Undo: both files are listed with what the run did to them.
    let run_id = view.runs[0].id;
    let changes = w.core.undo.changes(run_id).await.unwrap();
    let kind = |name: &str| {
        changes
            .files
            .iter()
            .find(|f| f.file.rel_path.ends_with(name))
            .map(|f| f.kind)
    };
    assert_eq!(kind("notes.txt"), Some(ChangeKind::Modified));
    assert_eq!(kind("new.txt"), Some(ChangeKind::Created));
    let records = w
        .core
        .undo
        .restore_run(run_id, &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert!(
        records.iter().all(|r| matches!(
            r.outcome,
            RestoreOutcome::Restored | RestoreOutcome::Removed
        )),
        "{records:?}"
    );
    assert_eq!(
        std::fs::read_to_string(w.workspace().join("notes.txt")).unwrap(),
        "original\n"
    );
    assert!(!w.workspace().join("new.txt").exists());
}

#[tokio::test]
async fn a_held_delete_approved_later_is_snapshotted_before_it_runs() {
    let w = world().await;
    let (_, mock) = add_mock(&w.core, "Main", 1).await;
    let ada = w.employee(&["fs.read", "fs.write"]).await;
    std::fs::create_dir_all(w.workspace()).unwrap();
    std::fs::write(w.workspace().join("old.txt"), "stale\n").unwrap();
    mock.push(tool_call("fs_delete", json!({"path": "old.txt"})))
        .push(MockStep::Text("Removed it.".into()));
    w.run_task("Remove the stale file", ada).await;
    let pending = w.core.approvals_pending(Some(w.company)).await.unwrap();
    assert_eq!(pending.len(), 1, "the delete is held for the owner");

    w.core
        .approve_tool_call(&w.owner, pending[0].request.id, None)
        .await
        .unwrap();
    assert!(w.core.wait_for_idle(WAIT).await);
    assert!(!w.workspace().join("old.txt").exists());

    let run_id = pending[0].request.run_id;
    let changes = w.core.undo.changes(run_id).await.unwrap();
    assert!(
        changes
            .files
            .iter()
            .any(|f| f.file.rel_path.ends_with("old.txt") && f.kind == ChangeKind::Deleted),
        "{changes:?}"
    );
    w.core
        .undo
        .restore_run(run_id, &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(w.workspace().join("old.txt")).unwrap(),
        "stale\n"
    );
}
