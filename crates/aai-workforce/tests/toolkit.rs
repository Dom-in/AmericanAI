//! Employees using the aai-toolkit tools (git, memory, tasks) through the
//! dispatcher and the registry, under permissions built from stored grants.

mod toolkit_support;

use aai_core::ApprovalPolicy;
use aai_tasks::TaskStatus;
use aai_tools::{ApprovalStatus, AuditOutcome, ToolContext, Workspace};
use aai_workforce::*;
use serde_json::json;
use toolkit_support::{call, world};

const DEV: &[&str] = &["fs.read", "fs.write", "git"];

/// Script: start a worktree on `ada/notes`, write a file in it with fs.write,
/// commit it.
fn script_write_and_commit(w: &toolkit_support::World) {
    w.mock
        .push(call(
            "git_branch",
            json!({"action": "start", "name": "ada/notes"}),
        ))
        .push(call(
            "fs_write",
            json!({"path": "worktrees/widgets/ada-notes/NOTES.md", "content": "# Release notes\n"}),
        ))
        .push(call(
            "git_commit",
            json!({"message": "Add release notes", "all": true}),
        ));
}

#[tokio::test]
async fn an_employee_with_git_writes_in_its_worktree_and_commits() {
    let w = world().await;
    let ada = w.employee(DEV).await;
    script_write_and_commit(&w);
    w.mock
        .push(aai_gateway::MockStep::Text("Committed.".into()));
    let out = w.dispatcher.work_on(w.task_for(ada).await).await.unwrap();
    assert_eq!(out.task.status, TaskStatus::Completed);

    // The worktree was created inside the company workspace, and said so.
    let started = w.results(1);
    assert!(
        started.contains("workspace path worktrees/widgets/ada-notes"),
        "{started}"
    );
    let worktree = w
        .workspace()
        .join("worktrees")
        .join("widgets")
        .join("ada-notes");
    assert_eq!(
        std::fs::read_to_string(worktree.join("NOTES.md")).unwrap(),
        "# Release notes\n"
    );

    // The commit is real, on the task branch, authored as the employee.
    let all = w.results(3);
    assert!(!all.contains("ERROR"), "{all}");
    let repo = w.cli.open(&worktree).await.unwrap();
    assert_eq!(
        repo.current_branch().await.unwrap().as_deref(),
        Some("ada/notes")
    );
    let head = repo.log("HEAD", 1).await.unwrap();
    assert_eq!(head[0].subject, "Add release notes");
    assert_eq!(head[0].author_name, "Ada Lovelace");
    assert!(
        repo.status().await.unwrap().is_clean(),
        "everything written was committed"
    );

    let audit = w.registry.audit().for_run(out.run.id).await.unwrap();
    let tools: Vec<&str> = audit.iter().map(|a| a.tool.as_str()).collect();
    assert_eq!(tools, ["git.branch", "fs.write", "git.commit"]);
    assert!(
        audit.iter().all(|a| a.outcome == AuditOutcome::Success),
        "{audit:?}"
    );
}

#[tokio::test]
async fn git_push_is_held_for_approval_and_runs_once_approved() {
    let w = world().await;
    let ada = w.employee(DEV).await;
    script_write_and_commit(&w);
    w.mock
        .push(call("git_push", json!({})))
        .push(aai_gateway::MockStep::Text("Pushed the branch.".into()));
    let task = w.task_for(ada).await;
    let out = w.dispatcher.work_on(task).await.unwrap();

    // The run waits for the decision; the model is not asked to carry on without it.
    assert_eq!(out.run.status, aai_runtime::AgentStatus::WaitingForApproval);
    assert_eq!(out.task.status, TaskStatus::Waiting);
    assert_eq!(w.mock.requests().len(), 4);
    let origin = w.cli.open(&w.origin).await.unwrap();
    assert!(
        !origin.branch_exists("ada/notes").await.unwrap(),
        "nothing may be pushed before approval"
    );
    let pending = w
        .registry
        .approvals()
        .list_pending(Some(w.company))
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        (
            pending[0].tool.as_str(),
            pending[0].status,
            pending[0].run_id
        ),
        ("git.push", ApprovalStatus::Pending, out.run.id)
    );

    // A person approves; the held call runs through the same per-company tool.
    w.registry
        .approvals()
        .approve(pending[0].id, "owner", Some("ship it"))
        .await
        .unwrap();
    let ctx = ToolContext::new(out.run.id, ada, Workspace::new(w.workspace()).unwrap())
        .with_company(w.company)
        .with_task(task)
        .with_permissions(permissions_for(
            &DEV.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        ))
        .with_policy(ApprovalPolicy::AskForHighRisk);
    let pushed = w.registry.invoke_approved(&ctx, pending[0].id).await;
    assert_eq!(
        pushed.status,
        aai_tools::ToolStatus::Success,
        "{}",
        pushed.render_for_model()
    );
    assert!(origin.branch_exists("ada/notes").await.unwrap());

    // The run is told the real result at the held call, and finishes.
    let engine = w.dispatcher.engine();
    engine
        .resolve_approval(
            out.run.id,
            &pending[0].id.to_string(),
            aai_runtime::ApprovalResolution::Approved {
                output: tool_output(&pushed),
            },
        )
        .await
        .unwrap();
    let done = w.dispatcher.work_on(task).await.unwrap();
    assert_eq!(done.task.status, TaskStatus::Completed);
    assert_eq!(done.run.id, out.run.id);
    let shown: Vec<_> = w.mock.requests()[4]
        .messages
        .iter()
        .flat_map(|m| m.content.clone())
        .filter_map(|p| match p {
            aai_gateway::ContentPart::ToolResult {
                call_id,
                content,
                is_error,
            } if call_id == "c-git_push" => Some((content, is_error)),
            _ => None,
        })
        .collect();
    assert_eq!(shown.len(), 1);
    assert!(!shown[0].1, "{shown:?}");
    assert_eq!(
        shown[0].0,
        pushed.render_for_model(),
        "the real result of the approved call"
    );
}

#[tokio::test]
async fn an_employee_without_git_neither_sees_nor_runs_git_tools() {
    let w = world().await;
    let ada = w.employee(&["fs.read", "fs.write"]).await;
    w.mock
        .push(call(
            "git_branch",
            json!({"action": "start", "name": "ada/sneaky"}),
        ))
        .push(aai_gateway::MockStep::Text("Could not.".into()));
    let out = w.dispatcher.work_on(w.task_for(ada).await).await.unwrap();

    let offered = w.offered(0);
    assert!(
        !offered.iter().any(|n| n.starts_with("git_")),
        "{offered:?}"
    );
    assert!(offered.contains(&"fs_write".to_string()));
    assert!(
        w.results(1).contains("permission_denied"),
        "{}",
        w.results(1)
    );
    assert!(
        !w.workspace().join("worktrees").exists(),
        "no worktree was created"
    );
    let audit = w.registry.audit().for_run(out.run.id).await.unwrap();
    assert_eq!(audit.len(), 1);
    assert_ne!(audit[0].outcome, AuditOutcome::Success);
}

#[tokio::test]
async fn every_employee_with_tools_has_baseline_memory_and_task_tools() {
    let w = world().await;
    let ada = w.employee(&["fs.read"]).await;
    w.mock
        .push(call("memory_remember", json!({"content": "Release notes go in NOTES.md at the repository root", "kind": "fact"})))
        .push(call("memory_search", json!({"query": "release notes NOTES.md"})))
        .push(call("task_get", json!({})))
        .push(call("task_update_progress", json!({"note": "Found where the notes go."})))
        .push(aai_gateway::MockStep::Text("Done.".into()));
    let out = w.dispatcher.work_on(w.task_for(ada).await).await.unwrap();
    assert_eq!(out.task.status, TaskStatus::Completed);

    let offered = w.offered(0);
    for name in [
        "memory_remember",
        "memory_search",
        "task_get",
        "task_list",
        "task_update_progress",
        "task_record_result",
    ] {
        assert!(
            offered.contains(&name.to_string()),
            "{name} missing from {offered:?}"
        );
    }
    // task.propose needs the task.manage grant; git needs git.
    assert!(
        !offered
            .iter()
            .any(|n| n == "task_propose" || n.starts_with("git_")),
        "{offered:?}"
    );

    let results = w.results(4);
    assert!(!results.contains("ERROR"), "{results}");
    assert!(
        w.results(2).contains("NOTES.md at the repository root"),
        "{}",
        w.results(2)
    );
    assert!(
        w.results(3).contains("Write the release notes"),
        "{}",
        w.results(3)
    );
    let audit = w.registry.audit().for_run(out.run.id).await.unwrap();
    assert_eq!(audit.len(), 4);
    assert!(
        audit.iter().all(|a| a.outcome == AuditOutcome::Success),
        "{audit:?}"
    );
}

#[tokio::test]
async fn the_registry_holds_builtins_toolkit_and_git() {
    let w = world().await;
    for id in [
        "fs.write",
        "shell.run",
        "http.fetch",
        "git.status",
        "git.commit",
        "git.push",
        "git.open_pull_request",
        "memory.remember",
        "task.get",
        "task.propose",
    ] {
        assert!(
            w.registered.iter().any(|r| r == id),
            "{id} not in {:?}",
            w.registered
        );
    }
    // No browser or comms service in this fixture: web and message grants are unbacked here.
    let grants: Vec<String> = ["git", "web.search", "message.send", "browser", "fs.read"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(
        unbacked_tools_in(&w.registry, &grants),
        ["web.search", "message.send", "browser"]
    );
    assert_eq!(unbacked_tools(&grants), ["browser"]);
}

/// The owner can edit what a pull request says, not where it goes. The
/// per-company git tool has to pass this on from the toolkit's tool.
#[tokio::test]
async fn only_the_text_of_a_pull_request_can_be_edited() {
    let w = world().await;
    let pr = w.registry.get("git.open_pull_request").unwrap();
    let args = json!({"summary": "Adds the notes page", "base": "main", "labels": ["docs"]});
    let fields = aai_tools::draft_fields(pr.as_ref(), &args);
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].name, "summary");
    let push = w.registry.get("git.push").unwrap();
    assert!(aai_tools::draft_fields(push.as_ref(), &json!({"branch": "x"})).is_empty());
}

async fn bare_git() -> (aai_storage::Db, aai_git::GitService, aai_git::GitCli) {
    let db = aai_storage::Db::open_in_memory().await.unwrap();
    let cli = aai_git::GitCli::new();
    let tokens = std::sync::Arc::new(aai_git::MemoryTokenStore::default());
    let providers =
        std::sync::Arc::new(aai_git::DefaultProviderFactory::new(tokens.clone()).unwrap());
    let service = aai_git::GitService::new(&db, tokens, providers, cli.clone());
    (db, service, cli)
}

#[tokio::test]
async fn git_is_refused_when_worktrees_would_fall_outside_the_run_workspace() {
    let (db, service, cli) = bare_git().await;
    let git_workspaces = tempfile::tempdir().unwrap();
    let run_workspace = tempfile::tempdir().unwrap();
    let mut registry = aai_tools::ToolRegistry::new(db.pool().clone());
    let git = CompanyGit::new(db.clone(), service, cli, git_workspaces.path());
    register_workforce_tools(
        &mut registry,
        WorkforceToolServices {
            builtins: Default::default(),
            toolkit: aai_toolkit::ToolkitServices::new(db.clone()),
            git: Some(git),
        },
    )
    .unwrap();
    let ctx = ToolContext::new(
        aai_core::id::RunId::new(),
        aai_core::id::EmployeeId::new(),
        Workspace::new(run_workspace.path()).unwrap(),
    )
    .with_company(aai_core::id::CompanyId::new())
    .with_permissions(["git.read"].into_iter().collect());
    let r = registry.invoke(&ctx, "git.status", json!({})).await;
    assert_eq!(
        r.error.as_ref().map(|e| e.code.as_str()),
        Some("policy_denied"),
        "{}",
        r.render_for_model()
    );
    assert!(r.render_for_model().contains("configuration error"));
}

#[tokio::test]
async fn toolkit_git_is_refused_in_favour_of_per_company_git() {
    let (db, service, cli) = bare_git().await;
    let dir = tempfile::tempdir().unwrap();
    let mut toolkit = aai_toolkit::ToolkitServices::new(db.clone());
    toolkit.git = Some(aai_toolkit::GitTools::new(
        service,
        aai_git::WorktreeManager::new(db.pool().clone(), cli, dir.path()),
    ));
    let mut registry = aai_tools::ToolRegistry::new(db.pool().clone());
    let err = register_workforce_tools(
        &mut registry,
        WorkforceToolServices {
            builtins: Default::default(),
            toolkit,
            git: None,
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("CompanyGit"), "{err}");
    assert!(registry.descriptors().is_empty(), "nothing registered");
}
