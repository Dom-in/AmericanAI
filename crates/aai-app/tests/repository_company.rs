//! Whose repository is it? Everything here goes through what the desktop app
//! can do: create companies and projects, connect a repository, create a
//! task, choose the company. No project or company is written by hand into a
//! repository record. The repository is a local bare one; the outside agent
//! is the fake CLI.

mod repository_world;

use aai_app::Readable;
use aai_core::CoreError;
use aai_gateway::MockStep;
use aai_security::Actor;
use aai_tasks::TaskStatus;
use repository_world::{call, world};
use serde_json::json;

#[tokio::test]
async fn both_kinds_of_employee_reach_the_companys_repository_with_and_without_a_project() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    // Connected as the dialog does with one company: nothing to choose.
    let repo = w.connect("site", None, None).await;
    w.trust(acme, repo).await;
    let project = w.project(acme, "Website").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let bob = w.hire(acme, "Bob", &["git"]).await;

    let mut approved = false;
    for place in [None, Some(project)] {
        let task = w.task(acme, place, ada).await;
        let mut status = w.work(task).await;
        if !approved {
            status = w.approve_launch(task).await;
            approved = true;
        }
        assert_eq!(status, TaskStatus::Reviewing, "{:?}", w.reason(task).await);

        w.mock.push(call("git_branch", json!({"action": "start"})));
        w.mock.push(MockStep::Text("Done.".into()));
        let task = w.task(acme, place, bob).await;
        w.work(task).await;
        let calls = w
            .core
            .task_view_for(&w.owner, task)
            .await
            .unwrap()
            .tool_calls;
        let folders: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM git_worktrees WHERE task_id=? AND repository_id=?",
        )
        .bind(task.to_string())
        .bind(repo.to_string())
        .fetch_one(w.core.db.pool())
        .await
        .unwrap();
        assert_eq!(folders, 1, "project {place:?}: {calls:?}");
    }
}

#[tokio::test]
async fn with_two_companies_the_owner_chooses_and_the_waiting_task_goes_on() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let other = w.company("Globex").await;
    let repo = w.connect("site", None, None).await;
    let row = w.core.repo_sync_list_for(&w.owner).await.unwrap().remove(0);
    assert_eq!(row.company_id, None, "two companies: never guessed");
    assert!(w.repos_of(acme).await.is_empty() && w.repos_of(other).await.is_empty());

    let ada = w.outside_agent(acme, "Ada").await;
    let task = w.task(acme, None, ada).await;
    assert_eq!(w.work(task).await, TaskStatus::Blocked);
    assert_eq!(w.reason(task).await, "repository_company");
    // Nothing to go on with yet: a pass leaves it alone.
    assert!(
        w.core
            .start_waiting_for_repository()
            .await
            .unwrap()
            .is_empty()
    );

    // Only a person with the settings permission chooses, and only a
    // project of that company.
    assert!(matches!(
        w.core
            .repository_assign(&Actor::Employee(ada), repo, acme, None)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    let theirs = w.project(other, "Theirs").await;
    assert!(matches!(
        w.core
            .repository_assign(&w.owner, repo, acme, Some(theirs))
            .await,
        Err(CoreError::Invalid(_))
    ));

    w.trust(acme, repo).await;
    let done = w.assign(repo, acme).await;
    assert_eq!(done.repository.company_id, Some(acme));
    assert_eq!(done.started, vec![task], "the same task goes on");
    assert_eq!(w.settled(task).await, TaskStatus::Waiting);
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);

    // The other company still sees nothing and cannot work in it.
    assert!(w.repos_of(other).await.is_empty());
    let eve = w.outside_agent(other, "Eve").await;
    let without = w.task(other, None, eve).await;
    // It works without one, in a folder of the app's own.
    assert_eq!(w.work(without).await, TaskStatus::Waiting);
    let place = w.core.task_work_place(&w.owner, without).await.unwrap();
    assert!(!place.choose && place.folder.is_some());

    // Ada's work is not finished, so the repository stays, and says why.
    let refused = w.assign(repo, other).await;
    assert_eq!(refused.repository.company_id, Some(acme));
    assert_eq!(refused.held_by.len(), 1);
    assert_eq!(refused.held_by[0].task_id, task);
    assert!(refused.started.is_empty());
    assert_eq!(w.repos_of(acme).await.len(), 1);

    // Once it is over the repository moves; trust does not move with it.
    w.core
        .owner_tasks()
        .cancel(task, "not needed")
        .await
        .unwrap();
    let moved = w.assign(repo, other).await;
    assert!(moved.held_by.is_empty());
    assert_eq!(moved.repository.company_id, Some(other));
    assert!(moved.started.is_empty(), "nobody waits for it");
    assert!(w.repos_of(acme).await.is_empty());
    let theirs = w.repos_of(other).await;
    assert!(theirs.len() == 1 && !theirs[0].trusted);
}

#[tokio::test]
async fn a_projects_own_repository_comes_first_and_stays_with_its_project() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let web = w.project(acme, "Web").await;
    let shop = w.project(acme, "Shop").await;
    let of = async |project| {
        let mut names: Vec<_> = w
            .core
            .git
            .repositories_for_work(acme, project)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect();
        names.sort();
        names
    };
    w.connect("webrepo", Some(acme), Some(web)).await;
    assert_eq!(of(Some(web)).await, ["webrepo"]);
    // The web project's repository is not the shop's.
    assert!(of(Some(shop)).await.is_empty());
    assert_eq!(of(None).await, ["webrepo"]);
    let common = w.connect("common", Some(acme), None).await;
    assert_eq!(of(Some(web)).await, ["webrepo"]);
    assert_eq!(of(Some(shop)).await, ["common"]);
    assert_eq!(of(None).await, ["common", "webrepo"]);

    // Saving settings read before the owner chose does not undo the choice.
    let before = w.core.git.get_repository(common).await.unwrap();
    let globex = w.company("Globex").await;
    assert_eq!(
        w.assign(common, globex).await.repository.company_id,
        Some(globex)
    );
    w.core.git.update_repository(&before).await.unwrap();
    let after = w.core.git.get_repository(common).await.unwrap();
    assert_eq!(after.company_id, Some(globex));
}

#[tokio::test]
async fn the_only_company_gets_the_repositories_nobody_was_chosen_for() {
    let Some(w) = world().await else { return };
    // Connected before there was any company.
    let repo = w.connect("site", None, None).await;
    let read = async || w.core.git.get_repository(repo).await.unwrap().company_id;
    assert_eq!(read().await, None);
    let acme = w.company("Acme").await;
    assert_eq!(read().await, Some(acme));
    // A second company changes nothing.
    let other = w.company("Globex").await;
    assert_eq!(read().await, Some(acme));
    assert!(
        w.core
            .reading(&w.owner, Readable::Repository(repo))
            .await
            .is_ok()
    );
    // When its company is deleted, the one that is left gets it.
    w.core.org.delete_company(acme).await.unwrap();
    assert_eq!(read().await, Some(other));
}
