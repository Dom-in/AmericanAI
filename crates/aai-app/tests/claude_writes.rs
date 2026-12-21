//! An employee working through Claude Code really changes files, and only
//! where the owner allowed it. From a fresh profile, through what the desktop
//! app can do; the fake Claude Code obeys the flags it is started with.

mod repository_world;

use aai_core::CoreError;
use aai_core::id::{EmployeeId, TaskId};
use aai_extagent::{PERM_CHANGE_FILES, PERM_EXTERNAL_AGENT};
use aai_org::CompanyPatch;
use aai_security::Actor;
use aai_tasks::TaskStatus;
use repository_world::{World, world};

async fn detail(w: &World, task: TaskId) -> String {
    let runs = w.core.engine.store().list_for_task(task).await.unwrap();
    let line = w
        .core
        .run_status(&w.owner, runs.last().unwrap().id)
        .await
        .unwrap();
    line.detail.unwrap_or_default()
}

#[tokio::test]
async fn a_missing_permission_holds_the_task_and_the_owners_yes_ends_in_a_changed_file() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    // As the first-run screens hire: the app, and no other tool.
    let ada = w.on_claude(acme, "Ada", &[PERM_EXTERNAL_AGENT]).await;
    let task = w.task(acme, None, ada).await;
    assert_eq!(w.work(task).await, TaskStatus::Blocked);
    assert_eq!(w.reason(task).await, "files_not_allowed");
    assert!(w.core.ext_agent_approvals().await.unwrap().is_empty());

    for nobody in [Actor::System, Actor::Employee(EmployeeId::new())] {
        assert!(matches!(
            w.core.ext_agent_allow_files(&nobody, ada).await,
            Err(CoreError::PermissionDenied(_))
        ));
    }
    let started = w.core.ext_agent_allow_files(&w.owner, ada).await.unwrap();
    assert_eq!(started, [task], "the held task goes on by itself");
    // The first use in this company is still the owner's to approve.
    assert_eq!(w.settled(task).await, TaskStatus::Waiting);
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);
    assert_eq!(w.reason(task).await, "in_review");
    let folder = w.core.task_folder(&w.owner, task).await.unwrap();
    let text = std::fs::read_to_string(folder.join("hello.txt")).unwrap();
    assert!(text.contains("Greet the visitors"), "{text}");
}

#[tokio::test]
async fn allowing_it_also_changes_company_rules_that_forbid_it() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.on_claude(acme, "Ada", &[PERM_EXTERNAL_AGENT]).await;
    let mut policy = w.core.org.get_company(acme).await.unwrap().policy;
    policy.allowed_tools.retain(|t| t != PERM_CHANGE_FILES);
    let patch = CompanyPatch {
        policy: Some(policy),
        ..Default::default()
    };
    w.core
        .admin_update_company(&w.owner, acme, patch)
        .await
        .unwrap();
    let task = w.task(acme, None, ada).await;
    assert_eq!(w.work(task).await, TaskStatus::Blocked);
    assert_eq!(w.reason(task).await, "files_not_allowed_company");
    w.core.ext_agent_allow_files(&w.owner, ada).await.unwrap();
    let tools = w.core.org.effective_tools(ada).await.unwrap();
    assert!(tools.iter().any(|t| t == PERM_CHANGE_FILES), "{tools:?}");
}

#[tokio::test]
async fn denied_changes_and_no_changes_are_not_shown_as_finished_work() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let task = w
        .task_named("fake:write ../outside.txt", acme, None, ada)
        .await;
    w.work(task).await;
    assert_eq!(w.approve_launch(task).await, TaskStatus::Blocked);
    assert_eq!(w.reason(task).await, "changes_denied");
    assert_eq!(detail(&w, task).await, "../outside.txt");

    let some = w
        .task_saying("fake:write in.txt", "fake:write .mcp.json", acme, None, ada)
        .await;
    assert_eq!(w.work(some).await, TaskStatus::Reviewing);
    assert_eq!(w.reason(some).await, "some_changes_denied");
    assert_eq!(detail(&w, some).await, ".mcp.json");
    let result = w.core.tasks.get_task(some).await.unwrap().result.unwrap();
    assert!(
        result
            .summary
            .contains("wanted to change .mcp.json but was not allowed"),
        "{}",
        result.summary
    );
    // The agent chose the name: it stays inside the untrusted fence.
    let fence_end = result.summary.rfind("</").unwrap();
    assert!(result.summary.find("wanted to change").unwrap() < fence_end);

    let none = w.task_named("fake:nothing", acme, None, ada).await;
    assert_eq!(w.work(none).await, TaskStatus::Reviewing);
    assert_eq!(w.reason(none).await, "nothing_changed");
}

#[tokio::test]
async fn an_old_claude_code_has_to_be_updated_first() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let version = w.dir.path().join("version");
    std::fs::write(&version, "2.1.100 (Claude Code)").unwrap();
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    assert_eq!(w.approve_launch(task).await, TaskStatus::Blocked);
    assert_eq!(w.reason(task).await, "agent_too_old");

    std::fs::remove_file(&version).unwrap();
    let runs = w.core.engine.store().list_for_task(task).await.unwrap();
    w.core
        .keep_going(&w.owner, runs.last().unwrap().id)
        .await
        .unwrap();
    assert_eq!(w.settled(task).await, TaskStatus::Reviewing);
}
