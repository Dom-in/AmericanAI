//! Rewind a run to step N (aai-app `rewind`), end to end against a mock
//! provider and an in-memory database: files and transcript go back to the
//! step, the cut-off part is archived, the run continues, and it is audited.

use aai_app::AppCore;
use aai_app::rewind::RewindRequest;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_runtime::AgentStatus;
use aai_tasks::{NewTask, TaskStatus};
use aai_undo::{RestoreOutcome, RewindAction};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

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
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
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
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn run_task(&self, who: EmployeeId) -> (TaskId, RunId) {
        let mut new = NewTask::new(self.company, "Write the notes");
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
        let view = self.core.task_view(t.id).await.unwrap();
        (t.id, view.runs[0].id)
    }

    fn file(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join(self.company.to_string()).join(rel)).ok()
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

fn write(id: &str, path: &str, content: &str) -> MockStep {
    call(id, "fs_write", json!({"path": path, "content": content}))
}

fn request(run_id: RunId, to_step: u32) -> RewindRequest {
    RewindRequest {
        run_id,
        to_step,
        instruction: Some("Keep it to one line".into()),
        force: false,
        resume: true,
    }
}

#[tokio::test]
async fn a_blocked_run_is_rewound_and_continues_from_the_step() {
    let w = world().await;
    let ada = w.employee().await;
    w.mock
        .push(write("c1", "notes.txt", "one\n"))
        .push(write("c2", "notes.txt", "two\n"))
        .push(write("c3", "extra.txt", "extra\n"))
        .push(call(
            "c4",
            "report_blocker",
            json!({"reason": "unsure which format"}),
        ));
    let (task, run) = w.run_task(ada).await;
    assert_eq!(w.file("notes.txt").as_deref(), Some("two\n"));

    let preview = w.core.rewind_preview(&w.owner, run, 1).await.unwrap();
    assert_eq!((preview.to_step, preview.from_step), (1, 4));
    let action = |name: &str| {
        preview
            .files
            .iter()
            .find(|f| f.file.rel_path.ends_with(name))
            .map(|f| f.action)
    };
    assert_eq!(action("notes.txt"), Some(RewindAction::Restore));
    assert_eq!(action("extra.txt"), Some(RewindAction::Remove));
    assert_eq!(preview.conflicts, 0);
    assert!(preview.not_undone.is_empty(), "{:?}", preview.not_undone);
    assert_eq!(preview.continue_blocker, None);

    // Only a person may rewind; nothing changes otherwise.
    let err = w
        .core
        .rewind_run(&aai_security::Actor::Employee(ada), request(run, 1))
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
    assert_eq!(w.file("notes.txt").as_deref(), Some("two\n"));

    w.mock.push(MockStep::Text("Wrote one line.".into()));
    let outcome = w.core.rewind_run(&w.owner, request(run, 1)).await.unwrap();
    assert!(outcome.resumed, "{:?}", outcome.resume_error);
    assert!(
        outcome.files.iter().all(|r| matches!(
            r.outcome,
            RestoreOutcome::Restored | RestoreOutcome::Removed
        )),
        "{:?}",
        outcome.files
    );
    assert!(w.core.wait_for_idle(WAIT).await);
    assert_eq!(w.file("notes.txt").as_deref(), Some("one\n"));
    assert_eq!(w.file("extra.txt"), None);

    let r = w.core.engine.store().get(run).await.unwrap();
    assert_eq!(r.status, AgentStatus::Completed);
    assert_eq!(r.state.steps, 2, "step 1 kept, one new step");
    assert_eq!(
        w.core.task_view(task).await.unwrap().detail.task.status,
        TaskStatus::Completed
    );

    // The cut-off branch is kept.
    let branches = w.core.run_rewinds(&w.owner, run).await.unwrap();
    assert_eq!(branches.len(), 1);
    assert_eq!((branches[0].to_step, branches[0].from_step), (1, 4));
    assert!(
        branches[0].messages.len() >= 6,
        "{}",
        branches[0].messages.len()
    );

    // Audited: the refused attempt, the rewind and each file.
    let audit = |action: &str, outcome: aai_security::AuditOutcome| {
        let q = aai_security::AuditQuery {
            action: Some(action.into()),
            outcome: Some(outcome),
            ..Default::default()
        };
        let core = w.core.clone();
        async move { core.security.audit().query(&q).await.unwrap().entries }
    };
    use aai_security::AuditOutcome::{Allowed, Denied};
    assert_eq!(audit("run.rewind", Denied).await.len(), 1);
    assert_eq!(audit("run.rewind", Allowed).await.len(), 1);
    assert_eq!(
        audit("files.restore", Allowed).await.len(),
        outcome.files.len()
    );
}

#[tokio::test]
async fn files_changed_after_the_run_stop_the_rewind_until_overwrite_is_confirmed() {
    let w = world().await;
    let ada = w.employee().await;
    w.mock
        .push(write("c1", "notes.txt", "one\n"))
        .push(write("c2", "notes.txt", "two\n"))
        .push(MockStep::Text("Done.".into()));
    let (_, run) = w.run_task(ada).await;
    let path = w.dir.path().join(w.company.to_string()).join("notes.txt");
    std::fs::write(&path, "owner's edit\n").unwrap();

    let preview = w.core.rewind_preview(&w.owner, run, 1).await.unwrap();
    assert_eq!(preview.conflicts, 1);
    assert!(
        preview.continue_blocker.is_some(),
        "the task is done, so the run cannot continue"
    );

    let err = w
        .core
        .rewind_run(&w.owner, request(run, 1))
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Conflict(_)), "{err}");
    assert_eq!(w.file("notes.txt").as_deref(), Some("owner's edit\n"));
    assert!(
        w.core.run_rewinds(&w.owner, run).await.unwrap().is_empty(),
        "nothing was cut"
    );

    let mut forced = request(run, 1);
    forced.force = true;
    let outcome = w.core.rewind_run(&w.owner, forced).await.unwrap();
    assert!(!outcome.resumed);
    assert!(outcome.resume_error.is_some());
    assert_eq!(w.file("notes.txt").as_deref(), Some("one\n"));
    let r = w.core.engine.store().get(run).await.unwrap();
    assert_eq!(r.status, AgentStatus::Paused);
}
