//! `git.commit` and `git.push` through the lease check, with a real
//! repository, a registered task worktree and a stand-in for the git tool
//! underneath (nothing is committed or pushed by these tests).

use crate::AppCore;
use crate::overlap_tools::{LeaseContext, LeaseTools};
use aai_core::OverlapMode;
use aai_core::id::{EmployeeId, TaskId};
use aai_gateway::ToolSpec;
use aai_git::local::{GitCli, Identity};
use aai_git::pr::TemplateVars;
use aai_git::worktree::{NewWorktree, WorktreeManager};
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_runtime::{AgentStatus, Run, RunState, ToolEffect, ToolExecutor, ToolOutput};
use aai_tasks::overlap::{OverlapKind, WorkLeases};
use aai_tasks::{NewTask, TaskStatus};
use async_trait::async_trait;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Counts the calls that reached it.
#[derive(Default)]
struct Underneath(AtomicUsize);

#[async_trait]
impl ToolExecutor for Underneath {
    fn specs(&self, _run: &Run) -> Vec<ToolSpec> {
        Vec::new()
    }
    fn effect(&self, _tool: &str) -> ToolEffect {
        ToolEffect::Write
    }
    async fn execute(&self, _run: &Run, tool: &str, _args: &serde_json::Value) -> ToolOutput {
        self.0.fetch_add(1, Ordering::SeqCst);
        ToolOutput::ok(format!("{tool} ran"))
    }
}

struct Fixture {
    _tmp: tempfile::TempDir,
    core: AppCore,
    company: aai_core::id::CompanyId,
    a: TaskId,
    b: TaskId,
    bob: EmployeeId,
    worktree: std::path::PathBuf,
    underneath: Arc<Underneath>,
    tools: LeaseTools,
}

async fn fixture(mode: OverlapMode) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&tmp.path().join("ws"))
        .await
        .unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap();
    let mut policy = company.policy.clone();
    policy.parallel_overlap = mode;
    core.org
        .update_company(
            company.id,
            CompanyPatch {
                policy: Some(policy),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let hire = |name: &str| NewEmployee::new(company.id, name, "Developer", RoleKind::Specialist);
    let ada = core.org.hire_employee(hire("Ada")).await.unwrap().id;
    let bob = core.org.hire_employee(hire("Bob")).await.unwrap().id;
    let task = |title: &str| {
        let mut t = NewTask::new(company.id, title);
        t.status = Some(TaskStatus::Ready);
        t
    };
    let a = core
        .owner_tasks()
        .create_task(task("Rework the pool"))
        .await
        .unwrap()
        .id;
    let b = core
        .owner_tasks()
        .create_task(task("Tidy up"))
        .await
        .unwrap()
        .id;
    core.owner_tasks().assign(a, ada).await.unwrap();
    core.owner_tasks().assign(b, bob).await.unwrap();

    // A repository and Bob's worktree for task B, under the managed layout.
    let cli = GitCli::new().hermetic(tmp.path().join("no-global-gitconfig"));
    let root = tmp.path().join("repo");
    let repo = cli.init(&root, "main").await.unwrap();
    let owner = Identity::new("Owner", "owner@example.invalid");
    repo.set_identity(&owner).await.unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/db.rs"), "pub fn pool() {}\n").unwrap();
    std::fs::write(root.join("README.md"), "# repo\n").unwrap();
    repo.add_all().await.unwrap();
    repo.commit("initial", &owner).await.unwrap();
    let manager = WorktreeManager::new(core.db.pool().clone(), cli, tmp.path().join("wt"));
    let w = manager
        .create(NewWorktree {
            repo_root: root.clone(),
            repository_id: None,
            base_ref: "main".into(),
            vars: TemplateVars {
                task_id: Some(b),
                title: "Tidy up".into(),
                employee: "Bob".into(),
                employee_id: Some(bob),
                ..TemplateVars::default()
            },
            branch: Some("bob-tidy".into()),
        })
        .await
        .unwrap();

    // Task A holds src/db.rs.
    WorkLeases::new(&core.db)
        .lease_written(
            company.id,
            a,
            None,
            &["src/db.rs".into()],
            chrono::Utc::now(),
        )
        .await
        .unwrap();

    let underneath = Arc::new(Underneath::default());
    let tools = LeaseTools::new(
        underneath.clone(),
        crate::undo_hooks::UndoGuard::new(core.undo.clone(), core.tools.clone()),
        core.workspaces_dir().to_path_buf(),
        core.tools.clone(),
        LeaseContext {
            db: core.db.clone(),
            org: core.org.clone(),
            tasks: core.tasks.clone(),
            bus: core.bus.clone(),
            worktrees: Some(manager),
        },
    );
    Fixture {
        _tmp: tmp,
        core,
        company: company.id,
        a,
        b,
        bob,
        worktree: w.path,
        underneath,
        tools,
    }
}

impl Fixture {
    fn run(&self) -> Run {
        let now = chrono::Utc::now();
        Run {
            id: aai_core::id::RunId::new(),
            employee_id: self.bob,
            company_id: Some(self.company),
            task_id: Some(self.b),
            status: AgentStatus::Working,
            objective: "Tidy up".into(),
            state: RunState::default(),
            created_at: now,
            updated_at: now,
            finished_at: None,
        }
    }

    fn calls(&self) -> usize {
        self.underneath.0.load(Ordering::SeqCst)
    }

    async fn leased_to_b(&self) -> Vec<String> {
        WorkLeases::new(&self.core.db)
            .live(self.company, chrono::Utc::now())
            .await
            .unwrap()
            .into_iter()
            .filter(|l| l.task == self.b)
            .map(|l| l.path)
            .collect()
    }
}

#[tokio::test]
async fn a_commit_of_a_file_another_task_holds_is_held_and_others_go_ahead() {
    let f = fixture(OverlapMode::Serialize).await;
    // Bob changed src/db.rs outside the file tools (a shell command or a build).
    std::fs::write(f.worktree.join("src/db.rs"), "pub fn pool() { todo!() }\n").unwrap();
    let run = f.run();
    let out = f
        .tools
        .execute(&run, "git_commit", &json!({"message": "tidy", "all": true}))
        .await;
    assert!(
        out.is_error && out.content.contains("NOT COMMITTED") && out.content.contains("src/db.rs"),
        "{}",
        out.content
    );
    assert!(out.content.contains("Rework the pool"), "{}", out.content);
    assert_eq!(f.calls(), 0, "the commit must not reach the git tool");
    let notices = f.core.work_overlaps(f.company).await.unwrap();
    assert!(
        notices.iter().any(|n| n.task_id == f.b
            && n.other_task_id == f.a
            && n.kind == OverlapKind::WriteHeld),
        "{notices:?}"
    );

    // A commit of other files only goes ahead, and those files are leased to B.
    std::fs::write(f.worktree.join("README.md"), "# tidy\n").unwrap();
    let out = f
        .tools
        .execute(
            &run,
            "git_commit",
            &json!({"message": "readme", "paths": ["README.md"]}),
        )
        .await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(f.calls(), 1);
    assert_eq!(f.leased_to_b().await, ["README.md"]);
}

#[tokio::test]
async fn in_warn_mode_a_commit_runs_with_a_warning_and_a_push_is_never_held() {
    let f = fixture(OverlapMode::Warn).await;
    std::fs::write(f.worktree.join("src/db.rs"), "pub fn pool() { todo!() }\n").unwrap();
    let run = f.run();
    let out = f
        .tools
        .execute(&run, "git_commit", &json!({"message": "tidy", "all": true}))
        .await;
    assert!(
        !out.is_error && out.content.starts_with("WARNING [lease_overlap]"),
        "{}",
        out.content
    );
    assert_eq!(f.calls(), 1);
    assert!(f.leased_to_b().await.contains(&"src/db.rs".to_string()));
}

#[tokio::test]
async fn a_push_of_a_branch_that_changes_a_held_file_is_warned_about_not_held() {
    let f = fixture(OverlapMode::Serialize).await;
    // The branch changed src/db.rs (committed by a shell command, unseen).
    std::fs::write(f.worktree.join("src/db.rs"), "pub fn pool() { todo!() }\n").unwrap();
    let wt = aai_git::local::GitCli::new()
        .hermetic(f._tmp.path().join("no-global-gitconfig"))
        .open(&f.worktree)
        .await
        .unwrap();
    wt.add_all().await.unwrap();
    wt.commit("shell commit", &Identity::new("Bob", "bob@example.invalid"))
        .await
        .unwrap();
    let out = f.tools.execute(&f.run(), "git_push", &json!({})).await;
    assert!(
        !out.is_error && out.content.contains("push went ahead"),
        "{}",
        out.content
    );
    assert_eq!(f.calls(), 1);
}

#[tokio::test]
async fn a_task_without_a_worktree_or_with_nothing_shared_is_not_held() {
    let f = fixture(OverlapMode::Serialize).await;
    // Nothing changed in the worktree: nothing to check.
    let out = f
        .tools
        .execute(&f.run(), "git_commit", &json!({"message": "noop"}))
        .await;
    assert!(!out.is_error, "{}", out.content);
    // Another task (no worktree) committing: not checked here.
    let mut other = f.run();
    other.task_id = Some(f.a);
    let out = f
        .tools
        .execute(&other, "git_commit", &json!({"message": "x", "all": true}))
        .await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(f.calls(), 2);
}
