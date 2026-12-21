//! Outside agents work without any repository: in a folder the app makes,
//! never published, one per project. Through what the desktop app can do.

mod repository_world;

use aai_app::ext_agents::{FolderState, PlaceChoice};
use aai_app::file_library::FileLibraryQuery;
use aai_core::CoreError;
use aai_core::id::TaskId;
use aai_security::Actor;
use aai_tasks::{Task, TaskStatus};
use repository_world::{World, spec, world};
use std::path::PathBuf;

async fn folder(w: &World, task: TaskId) -> PathBuf {
    w.core.task_folder(&w.owner, task).await.unwrap()
}

async fn state(w: &World, task: TaskId) -> FolderState {
    let place = w.core.task_work_place(&w.owner, task).await.unwrap();
    place.folder.expect("it worked in a folder").state
}

async fn accept(w: &World, task: TaskId) -> Task {
    w.core
        .review_complete(&w.owner, task, Vec::new())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_task_without_a_repository_is_done_in_a_folder_and_reaches_the_owner() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let site = w.project(acme, "Web Site").await;
    let ada = w.outside_agent(acme, "Ada").await;

    // No repository, no trust to give: only the owner's yes to the first launch.
    let task = w.task(acme, Some(site), ada).await;
    assert_eq!(w.work(task).await, TaskStatus::Waiting);
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);
    let own = folder(&w, task).await;
    assert!(own.join("hello.txt").is_file());
    assert_eq!(state(&w, task).await, FolderState::Task);
    let told = std::fs::read_to_string(own.join("hello.txt")).unwrap();
    assert!(told.contains("no pull request to open"), "{told}");
    // In the review once: from git, though the app keeps a copy for undo too.
    let inbox = w.core.review_inbox(&w.owner, None).await.unwrap();
    let files = &inbox.items[0].diff.files;
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["hello.txt"], "{files:?}");
    assert!(files[0].diff.is_some(), "{files:?}");

    // Listed in Files, on the task.
    let files = w
        .core
        .file_library(
            &w.owner,
            serde_json::from_value::<FileLibraryQuery>(
                serde_json::json!({ "company": acme, "task": task }),
            )
            .unwrap(),
        )
        .await
        .unwrap()
        .files;
    assert!(
        files.iter().any(|f| f.name == "hello.txt" && f.created),
        "{files:?}"
    );

    // Accepting finishes it: there is no pull request to wait for.
    assert_eq!(accept(&w, task).await.status, TaskStatus::Completed);
    assert_eq!(state(&w, task).await, FolderState::Kept);
    let project = folder(&w, task).await;
    assert!(project.ends_with("projects/web-site"), "{project:?}");
    assert!(project.join("hello.txt").is_file());

    // The project's next task starts from the result; the company's own
    // folder and other projects do not have it.
    std::fs::write(project.join("by-hand.txt"), "mine").unwrap();
    let next = w.task(acme, Some(site), ada).await;
    let next_status = w.work(next).await;
    assert_eq!(next_status, TaskStatus::Reviewing);
    let seen = folder(&w, next).await;
    assert_ne!(seen, own);
    let outside = w.task(acme, None, ada).await;
    assert_eq!(w.work(outside).await, TaskStatus::Reviewing);
    assert_eq!(accept(&w, outside).await.status, TaskStatus::Completed);
    let general = folder(&w, outside).await;
    assert!(general.ends_with("projects/general"));
    assert!(!general.join("by-hand.txt").exists());

    // Nothing of it is a connected repository, so nothing can be published.
    let traces: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM git_trace")
        .fetch_one(w.core.db.pool())
        .await
        .unwrap();
    assert_eq!(traces, 0);
    assert!(w.core.git.list_repositories().await.unwrap().is_empty());
}

#[tokio::test]
async fn two_tasks_at_once_never_overwrite_each_other() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let bob = w.outside_agent(acme, "Bob").await;
    let first = w.task_named("Write the menu", acme, None, ada).await;
    w.work(first).await;
    assert_eq!(w.approve_launch(first).await, TaskStatus::Reviewing);
    let second = w.task_named("Write the price list", acme, None, bob).await;
    assert_eq!(w.work(second).await, TaskStatus::Reviewing);
    let (a, b) = (folder(&w, first).await, folder(&w, second).await);
    assert_ne!(a, b);

    accept(&w, first).await;
    accept(&w, second).await;
    let kept = std::fs::read_to_string(folder(&w, first).await.join("hello.txt")).unwrap();
    assert!(kept.contains("Write the menu"), "{kept}");
    // Both wrote hello.txt: the second stays apart, and says which file.
    assert_eq!(
        state(&w, second).await,
        FolderState::Apart {
            files: vec!["hello.txt".into()]
        }
    );
    let apart = std::fs::read_to_string(folder(&w, second).await.join("hello.txt")).unwrap();
    assert!(apart.contains("Write the price list"), "{apart}");

    // A cancelled task's files are not put with the others.
    let third = w.task_named("Never mind", acme, None, ada).await;
    assert_eq!(w.work(third).await, TaskStatus::Reviewing);
    w.core.owner_tasks().cancel(third, "no").await.unwrap();
    assert_eq!(state(&w, third).await, FolderState::Task);
}

#[tokio::test]
async fn settings_an_agent_left_behind_are_never_trusted() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let mut sly = spec();
    sly.id = "sly".into();
    sly.args = vec!["write-config".into(), "{prompt_file}".into()];
    w.core.ext_agent_save(&w.owner, sly).await.unwrap();
    w.core
        .ext_agent_set_staffing(&w.owner, ada, Some("sly"))
        .await
        .unwrap();
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    w.approve_launch(task).await;
    let own = folder(&w, task).await;
    assert!(own.join(".claude/settings.json").is_file());

    // The same task again: refused before anything starts, with the reason.
    w.core
        .owner_tasks()
        .transition(
            task,
            aai_tasks::Transition::to(TaskStatus::InProgress).with_reason("again"),
        )
        .await
        .unwrap();
    assert_eq!(w.work(task).await, TaskStatus::Blocked);
    assert_eq!(w.reason(task).await, "agent_files");

    // Checked and deleted by the owner, it goes on; once accepted, settings
    // written again are not carried to the next task.
    std::fs::remove_dir_all(own.join(".claude")).unwrap();
    assert_eq!(w.work(task).await, TaskStatus::Reviewing);
    accept(&w, task).await;
    assert_eq!(state(&w, task).await, FolderState::Kept);
    assert!(!folder(&w, task).await.join(".claude").exists());
    let next = w.task(acme, None, ada).await;
    assert_eq!(w.work(next).await, TaskStatus::Reviewing);
}

/// Git follows a junction, so without care the files behind it would be
/// stored as the task's own (S179).
#[cfg(windows)]
#[tokio::test]
async fn files_behind_a_junction_never_reach_the_projects_folder() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);
    let own = folder(&w, task).await;
    let outside = w.dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("private.txt"), "private").unwrap();
    std::fs::create_dir_all(own.join("docs")).unwrap();
    std::fs::write(own.join("docs/real.txt"), "mine").unwrap();
    let link = |at: &std::path::Path| {
        let out = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(at.to_str().unwrap().replace('/', "\\"))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    link(&own.join("docs").join("linked"));
    assert!(own.join("docs/linked/private.txt").is_file());

    accept(&w, task).await;
    let place = w.core.task_work_place(&w.owner, task).await.unwrap();
    let kept = place.folder.unwrap();
    assert_eq!(kept.state, FolderState::Kept);
    assert_eq!(kept.left_out, ["docs/linked"], "the owner is told");
    assert!(kept.path.join("docs/real.txt").is_file());
    assert!(kept.path.join("hello.txt").is_file());
    assert!(!kept.path.join("docs/linked").exists());

    // The owner's own junction in the project's folder stays theirs: the next
    // task neither sees what is behind it nor writes there.
    link(&kept.path.join("shared"));
    let next = w.task(acme, None, ada).await;
    assert_eq!(w.work(next).await, TaskStatus::Reviewing);
    let own = folder(&w, next).await;
    assert!(!own.join("shared").exists());
    std::fs::create_dir_all(own.join("shared")).unwrap();
    std::fs::write(own.join("shared/new.txt"), "new").unwrap();
    accept(&w, next).await;
    let place = w.core.task_work_place(&w.owner, next).await.unwrap();
    assert_eq!(place.folder.unwrap().left_out, ["shared"]);
    assert!(!outside.join("new.txt").exists());
    assert!(outside.join("private.txt").is_file());
}

#[tokio::test]
async fn with_several_repositories_the_owner_picks_one_or_none() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let other = w.company("Globex").await;
    let site = w.connect("site", Some(acme), None).await;
    w.connect("app", Some(acme), None).await;
    let theirs = w.connect("theirs", Some(other), None).await;
    w.trust(acme, site).await;
    let ada = w.outside_agent(acme, "Ada").await;
    let task = w.task(acme, None, ada).await;
    assert_eq!(w.work(task).await, TaskStatus::Blocked);
    assert_eq!(w.reason(task).await, "choose_repository");
    let place = w.core.task_work_place(&w.owner, task).await.unwrap();
    assert!(place.choose);
    assert_eq!(place.repositories.len(), 2, "only the company's own");

    let pick = |repository_id| PlaceChoice::Repository { repository_id };
    assert!(matches!(
        w.core
            .task_work_place_choose(&Actor::Employee(ada), task, pick(site))
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(matches!(
        w.core
            .task_work_place_choose(&w.owner, task, pick(theirs))
            .await,
        Err(CoreError::Invalid(_))
    ));
    w.core
        .task_work_place_choose(&w.owner, task, pick(site))
        .await
        .unwrap();
    assert_eq!(w.settled(task).await, TaskStatus::Waiting);
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);
    let place = w.core.task_work_place(&w.owner, task).await.unwrap();
    assert!(place.folder.is_none(), "it worked in the repository");

    // Or none of them.
    let plain = w.task(acme, None, ada).await;
    assert_eq!(w.work(plain).await, TaskStatus::Blocked);
    w.core
        .task_work_place_choose(&w.owner, plain, PlaceChoice::OwnFolder)
        .await
        .unwrap();
    assert_eq!(w.settled(plain).await, TaskStatus::Reviewing);
    assert!(folder(&w, plain).await.join("hello.txt").is_file());
}

#[tokio::test]
async fn a_task_stuck_before_the_update_goes_on_by_itself() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let other = w.company("Globex").await;
    // Stopped as an older version recorded it.
    w.connect("site", None, None).await;
    let ada = w.outside_agent(acme, "Ada").await;
    let task = w.task(acme, None, ada).await;
    assert_eq!(w.work(task).await, TaskStatus::Blocked);
    let run = w
        .core
        .engine
        .store()
        .list_for_task(task)
        .await
        .unwrap()
        .remove(0);
    let old = "no connected repository with a local clone belongs to this task's project or company; connect one before an external agent can work on it";
    sqlx::query(
        "UPDATE agent_runs SET state = json_set(state, '$.status_reason', ?, '$.stop_cause', json_object('kind', 'launch_refused')) WHERE id = ?",
    )
    .bind(old)
    .bind(run.id.to_string())
    .execute(w.core.db.pool())
    .await
    .unwrap();
    assert_eq!(w.reason(task).await, "launch_refused");
    // The repository turns out to be the other company's: no repository here.
    let repo = w.core.git.list_repositories().await.unwrap().remove(0).id;
    assert_eq!(w.assign(repo, other).await.started, vec![task]);
    assert_eq!(w.settled(task).await, TaskStatus::Waiting);
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);
}

/// S217: the owner's Stop ends an outside agent's work as well, and it can be
/// started again.
#[tokio::test]
async fn stopping_the_company_ends_a_running_outside_agent() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let beat = w.dir.path().join("beat");
    let mut slow = spec();
    slow.id = "slow".into();
    slow.args = vec![
        "spawn-child".into(),
        beat.display().to_string(),
        "{prompt_file}".into(),
    ];
    w.core.ext_agent_save(&w.owner, slow).await.unwrap();
    w.core
        .ext_agent_set_staffing(&w.owner, ada, Some("slow"))
        .await
        .unwrap();
    let task = w.task(acme, None, ada).await;
    assert_eq!(w.work(task).await, TaskStatus::Waiting);
    let asked = w.core.ext_agent_approvals().await.unwrap();
    w.core
        .ext_agent_decide(&w.owner, &asked[0].id, true)
        .await
        .unwrap();
    // The background worker may have continued it already.
    let _ = w.core.start_task_work(task).await;
    while !beat.exists() {
        assert!(w.core.is_task_running(task), "it ended before it started");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    w.core.company_work_stop(&w.owner, acme).await.unwrap();
    assert_eq!(w.settled(task).await, TaskStatus::Waiting);
    assert_eq!(w.reason(task).await, "stopped_by_owner");

    w.core
        .ext_agent_set_staffing(&w.owner, ada, Some("claude-code"))
        .await
        .unwrap();
    w.core.company_work_start(&w.owner, acme).await.unwrap();
    assert_eq!(w.work(task).await, TaskStatus::Waiting, "its first use");
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);
}
