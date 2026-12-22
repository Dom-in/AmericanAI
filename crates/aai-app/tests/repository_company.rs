//! Whose repository is it? Everything here goes through what the desktop app
//! can do: create companies and projects, connect a repository, create a
//! task, choose the company. No project or company is written by hand into a
//! repository record. The repository is a local bare one; the outside agent
//! is the fake CLI.

mod repository_world;

use aai_app::Readable;
use aai_app::company_delete::CompanyDeletion;
use aai_app::ext_agents::PlaceChoice;
use aai_app::repos::ConnectRepositoryInput;
use aai_core::CoreError;
use aai_gateway::MockStep;
use aai_git::RepositoryId;
use aai_security::Actor;
use aai_storage::sqlx::{self, Row};
use aai_tasks::TaskStatus;
use repository_world::{World, call, world};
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
    w.company("Globex").await;
    assert_eq!(read().await, Some(acme));
    assert!(
        w.core
            .reading(&w.owner, Readable::Repository(repo))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_removed_repository_is_only_forgotten_and_never_under_unfinished_work() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let repo = w.connect("site", Some(acme), None).await;
    w.trust(acme, repo).await;
    let ada = w.outside_agent(acme, "Ada").await;
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);
    let clone = w.dir.path().join("clones").join("site");
    let work = w.core.task_work_place(&w.owner, task).await.unwrap();
    assert!(!work.choose);
    let branches = || {
        let out = std::process::Command::new("git")
            .args(["branch", "--list", "--format=%(refname) %(objectname)"])
            .current_dir(&clone)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let before = branches();
    assert_eq!(before.lines().count(), 2, "{before}");

    // Handed in, not accepted yet: it stays, and the work is named.
    let held = w.core.repository_forget(&w.owner, repo).await.unwrap();
    assert_eq!(held.held_by.len(), 1);
    assert_eq!(held.held_by[0].task_id, task);
    assert_eq!(w.repos_of(acme).await.len(), 1);
    w.core
        .owner_tasks()
        .cancel(task, "not needed")
        .await
        .unwrap();

    for nobody in [Actor::System, Actor::Employee(ada)] {
        assert!(matches!(
            w.core.repository_forget(&nobody, repo).await,
            Err(CoreError::PermissionDenied(_))
        ));
    }
    // One of its own actions is running.
    sqlx::query(
        "INSERT INTO repo_action_runs (id, repository_id, kind, name, command, sha256, folder,
             status, started_by, started_at)
         VALUES ('r', ?, 'run', 'Preview', 'x', 'x', 'x', 'running', 'x', 'x')",
    )
    .bind(repo.to_string())
    .execute(w.core.db.pool())
    .await
    .unwrap();
    let busy = w.core.repository_forget(&w.owner, repo).await.unwrap_err();
    assert!(busy.to_string().contains("stop it first"), "{busy}");
    sqlx::query("UPDATE repo_action_runs SET status = 'stopped'")
        .execute(w.core.db.pool())
        .await
        .unwrap();

    let done = w.core.repository_forget(&w.owner, repo).await.unwrap();
    assert!(done.held_by.is_empty());
    assert!(w.repos_of(acme).await.is_empty());
    assert!(w.core.git.list_repositories().await.unwrap().is_empty());
    let audited: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM security_audit WHERE action = 'git.repository.forget'",
    )
    .fetch_one(w.core.db.pool())
    .await
    .unwrap();
    assert_eq!(audited, 1);

    // Nothing on the disk is touched, not even when the app starts again.
    w.core.recover_interrupted_work().await.unwrap();
    assert!(clone.join("README.md").exists());
    assert_eq!(branches(), before);

    // The same repository can be connected again, in another folder.
    let again = w.core.connect_repository(
        &w.owner,
        ConnectRepositoryInput {
            account_id: None,
            owner: "acme".into(),
            name: "site".into(),
            local_path: w.dir.path().join("clones").join("site-again"),
            clone_url: Some(w.url.clone()),
            open_pull_requests: None,
            company_id: Some(acme),
            project_id: None,
        },
    );
    again.await.unwrap();
    assert_eq!(w.repos_of(acme).await.len(), 1);
}

/// Its automatic settings: checks, comments, employees, up to date, issues.
async fn automatic(w: &World, repo: RepositoryId) -> [bool; 5] {
    let id = repo.to_string();
    let r = sqlx::query(
        "SELECT (SELECT enabled FROM ci_watch_settings WHERE repository_id = ?1),
                (SELECT enabled FROM pr_comment_settings WHERE repository_id = ?1),
                (SELECT selected_for_agents FROM repo_sync_settings WHERE repository_id = ?1),
                (SELECT keep_up_to_date FROM repo_sync_settings WHERE repository_id = ?1),
                (SELECT enabled FROM git_issue_watches WHERE repository_id = ?1)",
    )
    .bind(&id)
    .fetch_one(w.core.db.pool())
    .await
    .unwrap();
    std::array::from_fn(|i| r.get::<bool, _>(i))
}

#[tokio::test]
async fn a_deleted_companys_repositories_wait_for_the_owner_with_everything_automatic_off() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let globex = w.company("Globex").await;
    let web = w.project(acme, "Web").await;
    let whole = w.connect("whole", Some(acme), None).await;
    let of_project = w.connect("of-project", Some(acme), Some(web)).await;
    let theirs = w.connect("theirs", Some(globex), None).await;
    for repo in [whole, of_project, theirs] {
        for sql in [
            "INSERT INTO ci_watch_settings (repository_id, enabled, updated_at) VALUES (?1, 1, 'x')
             ON CONFLICT DO UPDATE SET enabled = 1",
            "INSERT INTO pr_comment_settings (repository_id, enabled, updated_at) VALUES (?1, 1, 'x')
             ON CONFLICT DO UPDATE SET enabled = 1",
            "INSERT INTO repo_sync_settings (repository_id, selected_for_agents, keep_up_to_date,
                 updated_by_user, updated_by_session, updated_at) VALUES (?1, 1, 1, 'x', 'x', 'x')
             ON CONFLICT DO UPDATE SET selected_for_agents = 1, keep_up_to_date = 1",
            "INSERT INTO git_issue_watches (id, repository_id, config, started_at, created_at, updated_at)
             VALUES (?1, ?1, '{}', 'x', 'x', 'x')",
        ] {
            sqlx::query(sql)
                .bind(repo.to_string())
                .execute(w.core.db.pool())
                .await
                .unwrap();
        }
    }
    let read = async |repo| w.core.git.get_repository(repo).await.unwrap();
    let delete = async |company, name| {
        w.core
            .company_delete(&w.owner, company, name)
            .await
            .unwrap()
    };

    let done = delete(acme, "Acme").await;
    assert!(matches!(done, CompanyDeletion::Deleted { .. }), "{done:?}");
    for repo in [whole, of_project] {
        let r = read(repo).await;
        assert_eq!((r.company_id, r.project_id), (None, None), "{}", r.name);
        assert_eq!(automatic(&w, repo).await, [false; 5], "{}", r.name);
        assert!(r.local_path.unwrap().join("README.md").exists());
    }
    // The company that is left has its own repository as it was, no more.
    assert_eq!(read(theirs).await.company_id, Some(globex));
    assert_eq!(automatic(&w, theirs).await, [true; 5]);
    assert_eq!(w.repos_of(globex).await.len(), 1);

    // The owner chooses; that alone turns nothing on.
    let given = w.assign(whole, globex).await;
    assert_eq!(given.repository.company_id, Some(globex));
    assert_eq!(automatic(&w, whole).await, [false; 5]);

    // A company made after the last one was deleted gets none of them
    // either, but does get one connected without a company.
    delete(globex, "Globex").await;
    let fresh = w.connect("fresh", None, None).await;
    let next = w.company("Initech").await;
    assert_eq!(read(fresh).await.company_id, Some(next));
    for repo in [whole, of_project, theirs] {
        assert_eq!(read(repo).await.company_id, None);
        assert_eq!(automatic(&w, repo).await, [false; 5]);
    }
}

#[tokio::test]
async fn nobody_works_in_a_repository_the_owner_has_not_opened_to_employees() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let repo = w.connect_closed("site", None, None).await;
    w.trust(acme, repo).await;
    let ada = w.outside_agent(acme, "Ada").await;
    let task = w.task(acme, None, ada).await;

    let folders = async || {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM git_worktrees WHERE repository_id=?")
            .bind(repo.to_string())
            .fetch_one(w.core.db.pool())
            .await
            .unwrap()
    };
    assert_eq!(w.work(task).await, TaskStatus::Blocked);
    assert_eq!(w.reason(task).await, "repository_closed");
    let place = w.core.task_work_place(&w.owner, task).await.unwrap();
    assert!(place.choose && place.repositories[0].closed);
    // It stands still: a pass starts nothing, and no copy of the code was made.
    let passed = w.core.start_waiting_for_repository().await.unwrap();
    assert!(passed.is_empty());
    assert_eq!(folders().await, 0);

    // The app's own employees are held to the same rule.
    let bob = w.hire(acme, "Bob", &["git"]).await;
    w.mock.push(call("git_branch", json!({"action": "start"})));
    w.mock.push(MockStep::Text("I could not.".into()));
    let own = w.task(acme, None, bob).await;
    w.work(own).await;
    assert_eq!(folders().await, 0);

    // A repository is never needed: the owner may choose to work without it.
    let without = w.task(acme, None, ada).await;
    assert_eq!(w.work(without).await, TaskStatus::Blocked);
    w.core
        .task_work_place_choose(&w.owner, without, PlaceChoice::OwnFolder)
        .await
        .unwrap();
    assert_eq!(w.settled(without).await, TaskStatus::Waiting);
    assert_eq!(folders().await, 0);

    // The owner lets employees work here: the held task goes on by itself.
    w.let_employees_work(repo).await;
    assert_eq!(w.settled(task).await, TaskStatus::Waiting);
    assert_eq!(folders().await, 1);
}

#[tokio::test]
async fn a_repository_nobody_trusted_yet_is_asked_about_on_the_task() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let repo = w.connect("site", None, None).await;
    let ada = w.outside_agent(acme, "Ada").await;
    let task = w.task(acme, None, ada).await;

    assert_eq!(w.work(task).await, TaskStatus::Blocked);
    assert_eq!(w.reason(task).await, "repository_not_trusted");
    let place = w.core.task_work_place(&w.owner, task).await.unwrap();
    let asked = place.trust.expect("the task asks for the trust");
    assert_eq!((asked.repository_id, asked.company_id), (repo, acme));
    assert_eq!(asked.repository, "acme/site");
    assert!(!place.choose);
    // It stands still until a person answers.
    let passed = w.core.start_waiting_for_repository().await.unwrap();
    assert!(passed.is_empty());
    assert!(matches!(
        w.core
            .ext_agent_set_repo_trusted(&Actor::Employee(ada), acme, &repo.to_string(), true)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));

    // "I trust acme/site": the task goes on by itself, to the first-use question.
    w.trust(acme, repo).await;
    assert_eq!(w.settled(task).await, TaskStatus::Waiting);
    let place = w.core.task_work_place(&w.owner, task).await.unwrap();
    assert!(place.trust.is_none());
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);
}
