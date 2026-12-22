use crate::world::*;
use aai_app::automations::{CheckProblem, CheckResult, CheckSource};
use aai_automation::{RunStatus, WorkflowId};
use aai_browser::BrowserConfig;
use aai_core::ApprovalPolicy;
use aai_core::id::EmployeeId;
use aai_gateway::{ChatResponse, ContentPart, Message, MockStep, Role, StopReason, Usage};
use aai_git::{AccountStore, AuthKind, ConnectedRepo, GitAccount, GitAccountId, ProviderKind};
use aai_git::{RepoStore, RepositoryId};
use aai_org::CompanyPatch;
use axum::response::IntoResponse;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

impl World {
    /// The newest run's status and what its look came to.
    async fn last(&self, id: WorkflowId) -> (RunStatus, CheckResult, Option<CheckProblem>) {
        let run = self.runs(id).await.remove(0);
        let check = run.check.expect("the run looked first");
        assert!(check.checked_at.is_some(), "the history shows when");
        (run.run.status, check.result, check.problem)
    }

    fn write(&self, name: &str, text: &str) {
        let file = self.folder().join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn folder(&self) -> std::path::PathBuf {
        aai_workforce::company_workspace(self.dir.path(), Some(self.company))
    }

    async fn refused(&self, who: EmployeeId, check: Option<CheckSource>) -> String {
        let e = self.create(&self.draft(who, check)).await.unwrap_err();
        assert!(
            self.core.automations_list(None).await.unwrap().is_empty(),
            "nothing is saved"
        );
        e.to_string()
    }
}

const QUIET: (RunStatus, CheckResult, Option<CheckProblem>) =
    (RunStatus::SucceededSilently, CheckResult::NothingNew, None);
const CHANGED: (RunStatus, CheckResult, Option<CheckProblem>) =
    (RunStatus::Succeeded, CheckResult::Changed, None);

/// Only what screens can do, from a fresh profile: a company, an employee, a
/// connected account and an automation made with the form.
#[tokio::test]
async fn a_page_is_watched_without_a_model_and_work_starts_only_on_a_change() {
    let w = world().await;
    let (_, model) = w.account("Main", 1, None).await;
    let ada = w.hire(&["web.fetch"]).await;
    let (url, page) = site().await;
    page.html("<p>Office hours</p><p>Nine to five</p>");
    let id = w.create(&w.draft(ada, web(&url))).await.unwrap();
    assert!(
        w.view(id).await.check.unwrap().last.is_none(),
        "not checked yet"
    );

    w.hour().await;
    assert_eq!(w.last(id).await, QUIET);
    w.hour().await;
    assert_eq!(w.last(id).await, QUIET);
    assert!(w.tasks().await.is_empty(), "nothing changed, so no work");

    page.html("<p>Office hours</p><p>Ten to six</p>");
    w.hour().await;
    assert_eq!(w.last(id).await, CHANGED);
    let tasks = w.tasks().await;
    assert_eq!(tasks.len(), 1);
    let text = &tasks[0].description;
    assert!(
        text.contains("Ten to six") && text.contains("Nine to five"),
        "{text}"
    );
    assert!(!text.contains("Office hours"), "only what changed: {text}");
    let (ours, theirs) = text.split_once("<untrusted_content").unwrap();
    assert!(
        !ours.contains("Ten to six") && theirs.contains("Ten to six"),
        "{text}"
    );
    assert!(model.requests().is_empty(), "looking needs no model");

    // The employee is told what changed.
    model.push(MockStep::Text("They open an hour later.".into()));
    w.work(tasks[0].id).await;
    let asked = serde_json::to_string(&model.requests()).unwrap();
    assert!(asked.contains("Ten to six"), "{asked}");

    // The same change does not start work twice.
    w.hour().await;
    assert_eq!(w.last(id).await, QUIET);
    assert_eq!(w.tasks().await.len(), 1);
    let v = w.view(id).await;
    let last = v.check.unwrap().last.unwrap();
    assert_eq!(last.result, CheckResult::NothingNew);
    assert_eq!(last.checked_at, Some(aai_automation::Clock::now(&w.clock)));
}

#[tokio::test]
async fn a_failed_check_is_shown_as_failed_and_loses_no_change() {
    let w = world().await;
    let ada = w.hire(&["web.fetch"]).await;
    let (url, page) = site().await;

    page.broken();
    let e = w.refused(ada, web(&url)).await;
    assert!(e.contains("the first check did not work"), "{e}");

    page.html("<p>One</p>");
    let id = w.create(&w.draft(ada, web(&url))).await.unwrap();
    page.broken();
    w.hour().await;
    let (status, result, problem) = w.last(id).await;
    assert_eq!((status, result), (RunStatus::Failed, CheckResult::Failed));
    assert!(problem.is_some());
    let check = w.view(id).await.check.unwrap();
    assert_eq!(check.last.unwrap().result, CheckResult::Failed);
    assert!(check.not_before.is_some(), "it says when it tries again");
    assert!(w.tasks().await.is_empty());

    page.html("<p>One</p><p>Two</p>");
    w.hour().await;
    assert_eq!(w.last(id).await, CHANGED);
    assert!(w.tasks().await[0].description.contains("Two"));
    assert!(w.view(id).await.check.unwrap().not_before.is_none());
}

#[tokio::test]
async fn private_addresses_stay_blocked() {
    let w = world_with(BrowserConfig::default()).await;
    let ada = w.hire(&["web.fetch"]).await;
    let (url, page) = site().await;
    page.html("<p>Router settings</p>");
    for address in [
        url.as_str(),
        "http://192.168.0.1/",
        "http://169.254.169.254/latest/",
    ] {
        let e = w.refused(ada, web(address)).await;
        assert!(e.contains("safety rules do not allow"), "{address}: {e}");
        assert!(!e.contains("Router settings"));
    }
}

#[tokio::test]
async fn a_check_may_do_no_more_than_the_employee() {
    let w = world().await;
    let (url, page) = site().await;
    page.html("<p>One</p>");
    let nobody = w.hire(&[]).await;
    let e = w.refused(nobody, web(&url)).await;
    assert!(e.contains("the employee may not read this"), "{e}");
    let mut draft = w.draft(nobody, web(&url));
    draft.employee_id = None;
    assert!(w.create(&draft).await.is_err(), "nobody to look");

    // Taken away later: the next look fails and says why.
    let ada = w.hire(&["web.fetch"]).await;
    let id = w.create(&w.draft(ada, web(&url))).await.unwrap();
    let mut profile = w.core.org.get_employee(ada).await.unwrap().profile;
    profile.tool_permissions.clear();
    w.core.org.update_profile(ada, profile).await.unwrap();
    page.html("<p>Two</p>");
    w.hour().await;
    let (status, _, problem) = w.last(id).await;
    assert_eq!(
        (status, problem),
        (RunStatus::Failed, Some(CheckProblem::NotAllowed))
    );
    assert!(w.tasks().await.is_empty());
}

/// Reading never asks, whatever the company's policy; anything that would ask
/// is a failed check (aai-tools tests that part of the gatekeeper).
#[tokio::test]
async fn the_strictest_company_policy_still_lets_an_employee_look() {
    let w = world().await;
    let ada = w.hire(&["web.fetch"]).await;
    let mut policy = w.core.org.get_company(w.company).await.unwrap().policy;
    policy.approval_policy = ApprovalPolicy::AlwaysAsk;
    let patch = CompanyPatch {
        policy: Some(policy),
        ..CompanyPatch::default()
    };
    w.core
        .admin_update_company(&w.owner, w.company, patch)
        .await
        .unwrap();
    let (url, page) = site().await;
    page.html("<p>One</p>");
    let id = w.create(&w.draft(ada, web(&url))).await.unwrap();
    w.hour().await;
    assert_eq!(w.last(id).await, QUIET);
    // Nothing is left waiting for the owner.
    assert!(w.core.approvals_pending(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_feed_lists_its_new_entries_only() {
    let w = world().await;
    let ada = w.hire(&["web.fetch"]).await;
    let (url, page) = site().await;
    page.feed(&["alpha", "beta"]);
    let id = w.create(&w.draft(ada, web(&url))).await.unwrap();
    // An old entry dropping off the end is not news.
    page.feed(&["alpha"]);
    w.hour().await;
    assert_eq!(w.last(id).await.1, CheckResult::NothingNew);
    page.feed(&["gamma", "alpha"]);
    w.hour().await;
    assert_eq!(w.last(id).await, CHANGED);
    let text = w.tasks().await[0].description.clone();
    assert!(text.contains("gamma") && !text.contains("alpha"), "{text}");
}

#[tokio::test]
async fn files_and_folders_in_the_work_folder_are_watched() {
    let w = world().await;
    let ada = w.hire(&["fs.read"]).await;
    w.write("in/prices.csv", "apple,1\npear,2\n");
    let file = w
        .create(&w.draft(ada, path("in/prices.csv")))
        .await
        .unwrap();
    let folder = w.create(&w.draft(ada, path("in"))).await.unwrap();
    let offered = w
        .core
        .automation_check_choices(&w.owner, w.company)
        .await
        .unwrap();
    let names: Vec<_> = offered.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, ["in", "in/prices.csv"]);

    w.hour().await;
    assert_eq!((w.last(file).await, w.last(folder).await), (QUIET, QUIET));

    // Another file: news for the folder only.
    w.write("in/new.txt", "hello");
    w.hour().await;
    assert_eq!((w.last(file).await, w.last(folder).await), (QUIET, CHANGED));
    let text = w.tasks().await[0].description.clone();
    assert!(
        text.contains("new.txt") && !text.contains("prices.csv"),
        "{text}"
    );

    w.write("in/prices.csv", "apple,1\npear,3\n");
    w.hour().await;
    assert_eq!(
        (w.last(file).await, w.last(folder).await),
        (CHANGED, CHANGED)
    );
    assert!(
        w.tasks()
            .await
            .iter()
            .any(|t| t.description.contains("pear,3") && !t.description.contains("apple"))
    );

    std::fs::remove_file(w.folder().join("in/prices.csv")).unwrap();
    w.hour().await;
    assert_eq!(
        w.last(file).await,
        (
            RunStatus::Failed,
            CheckResult::Failed,
            Some(CheckProblem::Missing)
        )
    );
    assert_eq!(w.last(folder).await, CHANGED);
}

#[tokio::test]
async fn nothing_outside_the_work_folder_or_not_there_can_be_watched() {
    let w = world().await;
    let ada = w.hire(&["fs.read"]).await;
    std::fs::write(w.dir.path().join("secret.txt"), "mine").unwrap();
    let outside = w.dir.path().join("secret.txt").display().to_string();
    for bad in [
        "../secret.txt",
        "../..",
        outside.as_str(),
        "gone.txt",
        "no/such/folder",
    ] {
        let e = w.refused(ada, path(bad)).await;
        assert!(!e.contains("mine"), "{bad}: {e}");
    }
}

/// The app stops while it is looking: the look is made again and the change
/// starts exactly one piece of work.
#[tokio::test]
async fn a_restart_in_the_middle_of_a_look_starts_the_work_once() {
    let w = world().await;
    let ada = w.hire(&["web.fetch"]).await;
    let slow = Arc::new(AtomicBool::new(false));
    let text = Arc::new(Mutex::new("One".to_string()));
    let (s, t) = (slow.clone(), text.clone());
    let app = axum::Router::new().fallback(move || {
        let (slow, body) = (s.load(Ordering::SeqCst), t.lock().unwrap().clone());
        async move {
            if slow {
                std::future::pending::<()>().await;
            }
            axum::response::Html(body).into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let id = w.create(&w.draft(ada, web(&url))).await.unwrap();

    *text.lock().unwrap() = "Two".into();
    slow.store(true, Ordering::SeqCst);
    let now = w.clock.advance(chrono::Duration::hours(1));
    let cut = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        w.core.automation.tick(now),
    )
    .await;
    assert!(cut.is_err(), "still looking when the app stops");
    let run = w.runs(id).await.remove(0);
    assert!(
        run.check.is_none(),
        "nothing is claimed about a look that did not end"
    );

    slow.store(false, Ordering::SeqCst);
    let mut browser = BrowserConfig {
        network: aai_browser::NetworkPolicy::loopback_for_tests(),
        ..BrowserConfig::default()
    };
    browser.rate.min_interval_per_host = std::time::Duration::ZERO;
    let core = assemble(&w.db, w.dir.path(), &w.clock, browser).await;
    core.automation.recover().await.unwrap();
    for _ in 0..3 {
        let now = w.clock.advance(chrono::Duration::hours(1));
        core.automation.tick(now).await.unwrap();
    }
    let tasks = core.tasks.list_tasks(&Default::default()).await.unwrap();
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    assert!(tasks[0].description.contains("Two"));
}

/// Between two starts of the app the last look is kept.
#[tokio::test]
async fn a_change_while_the_app_was_closed_is_found() {
    let w = world().await;
    let ada = w.hire(&["fs.read"]).await;
    w.write("a.txt", "one");
    let id = w.create(&w.draft(ada, path("a.txt"))).await.unwrap();
    w.hour().await;
    w.write("a.txt", "two");
    let core = assemble(&w.db, w.dir.path(), &w.clock, BrowserConfig::default()).await;
    core.automation.recover().await.unwrap();
    let now = w.clock.advance(chrono::Duration::hours(1));
    core.automation.tick(now).await.unwrap();
    let runs = core.automation_runs(Some(id), 5).await.unwrap();
    assert_eq!(runs[0].check.as_ref().unwrap().result, CheckResult::Changed);
    assert_eq!(
        core.tasks
            .list_tasks(&Default::default())
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn the_choice_can_be_changed_on_an_existing_automation() {
    let w = world().await;
    let ada = w.hire(&["fs.read"]).await;
    w.write("a.txt", "one");
    w.write("b.txt", "other");
    let id = w.create(&w.draft(ada, None)).await.unwrap();
    let v = w.view(id).await;
    assert!(v.can_check && v.can_choose_model && v.check.is_none() && v.model.is_none());
    w.hour().await;
    assert_eq!(w.tasks().await.len(), 1, "every time, as before");
    assert!(w.runs(id).await[0].check.is_none());

    let set = async |source: Option<CheckSource>| {
        w.core
            .automation_check_set(&w.owner, id, source.as_ref())
            .await
            .map(|_| ())
    };
    set(path("a.txt")).await.unwrap();
    w.hour().await;
    assert_eq!(w.last(id).await, QUIET);

    // Another file is not a change of the first one.
    set(path("b.txt")).await.unwrap();
    w.hour().await;
    assert_eq!(w.last(id).await, QUIET);

    // A choice that cannot work is refused and leaves the old one.
    assert!(set(path("gone.txt")).await.is_err());
    assert_eq!(
        w.view(id).await.check.unwrap().source,
        path("b.txt").unwrap()
    );

    // Saving the same choice again does not swallow a change.
    w.write("b.txt", "changed");
    set(path("b.txt")).await.unwrap();
    w.hour().await;
    assert_eq!(w.last(id).await, CHANGED);

    // "Run now" is the owner's word: no look.
    let run = w.core.automation_run_now(&w.owner, id).await.unwrap();
    assert!(run.run.is_some());
    w.core
        .automation
        .tick(aai_automation::Clock::now(&w.clock))
        .await
        .unwrap();
    assert_eq!(w.tasks().await.len(), 3);

    set(None).await.unwrap();
    w.hour().await;
    assert_eq!(w.tasks().await.len(), 4, "every time again");
    let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM automation_check_snapshots")
        .fetch_one(w.db.pool())
        .await
        .unwrap();
    assert_eq!(kept, 0, "what was seen is forgotten");

    // Only a signed-in person may change it.
    let system = aai_security::Actor::System;
    assert!(
        w.core
            .automation_check_set(&system, id, path("a.txt").as_ref())
            .await
            .is_err()
    );
    assert!(
        w.core
            .automation_check_choices(&system, w.company)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn new_commits_of_a_connected_repository_start_work() {
    let w = world().await;
    let commits = Arc::new(Mutex::new(vec!["aaa"]));
    let shown = commits.clone();
    let app = axum::Router::new().route(
        "/repos/acme/widgets/commits",
        axum::routing::get(move || {
            let list: Vec<_> = shown
                .lock()
                .unwrap()
                .iter()
                .map(|sha| json!({ "sha": sha, "commit": { "message": format!("Work {sha}\n\nbody") }, "author": { "login": "bo" } }))
                .collect();
            async move { axum::Json(list) }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let now = chrono::Utc::now();
    let account = GitAccount {
        id: GitAccountId::new(),
        provider: ProviderKind::GitHub,
        display_name: "stand-in".into(),
        auth_kind: AuthKind::PersonalAccessToken,
        base_url: Some(base),
        login: Some("alice".into()),
        has_token: true,
        enabled: true,
        created_at: now,
        updated_at: now,
    };
    let pool = w.db.pool().clone();
    AccountStore::new(pool.clone())
        .insert(&account)
        .await
        .unwrap();
    w.core
        .git_tokens
        .set(&account.token_ref(), "stand-in-token")
        .unwrap();
    let repo = ConnectedRepo {
        id: RepositoryId::new(),
        account_id: Some(account.id),
        company_id: Some(w.company),
        project_id: None,
        owner: "acme".into(),
        name: "widgets".into(),
        default_branch: "main".into(),
        local_path: None,
        pr_mode: Default::default(),
        merge_strategy: Default::default(),
        policy: Default::default(),
        templates: Default::default(),
        created_at: now,
        updated_at: now,
    };
    RepoStore::new(pool).insert(&repo).await.unwrap();
    let source = Some(CheckSource::Repository {
        repository_id: repo.id,
    });

    let reader = w.hire(&["web.fetch"]).await;
    let e = w.refused(reader, source.clone()).await;
    assert!(e.contains("may not read this"), "{e}");

    let ada = w.hire(&["git"]).await;
    let id = w.create(&w.draft(ada, source)).await.unwrap();
    assert_eq!(
        w.view(id).await.check.unwrap().repository.as_deref(),
        Some("acme/widgets")
    );
    w.hour().await;
    assert_eq!(w.last(id).await, QUIET);
    commits.lock().unwrap().splice(0..0, ["ccc", "bbb"]);
    w.hour().await;
    assert_eq!(w.last(id).await, CHANGED);
    let text = w.tasks().await[0].description.clone();
    assert!(
        text.contains("Work ccc") && text.contains("Work bbb") && !text.contains("Work aaa"),
        "{text}"
    );

    // Disconnected: a failed check, not "nothing new".
    sqlx::query("DELETE FROM git_repositories")
        .execute(w.db.pool())
        .await
        .unwrap();
    w.hour().await;
    assert_eq!(w.last(id).await.2, Some(CheckProblem::RepositoryGone));
}

#[tokio::test]
async fn the_emergency_stop_stops_looking_too() {
    let w = world().await;
    let ada = w.hire(&["web.fetch"]).await;
    let (url, page) = site().await;
    page.html("<p>One</p>");
    let id = w.create(&w.draft(ada, web(&url))).await.unwrap();
    let _ = w.core.engage_emergency_stop().await;
    page.html("<p>Two</p>");
    w.hour().await;
    assert!(w.tasks().await.is_empty());
    assert!(w.runs(id).await.iter().all(|r| r.check.is_none()));
}

/// The work a change starts can use the employee's tools like any other.
#[tokio::test]
async fn the_work_can_read_what_the_employee_may_read() {
    let w = world().await;
    let (_, model) = w.account("Main", 1, None).await;
    let ada = w.hire(&["fs.read"]).await;
    w.write("a.txt", "one");
    w.create(&w.draft(ada, path("a.txt"))).await.unwrap();
    w.write("a.txt", "two");
    w.write("details.txt", "the full story");
    w.hour().await;
    model.push(MockStep::Respond(ChatResponse {
        model: "main".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: "c1".into(),
                name: "fs_read".into(),
                arguments: json!({ "path": "details.txt" }),
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage::default(),
    }));
    model.push(MockStep::Text("Done.".into()));
    w.work(w.tasks().await[0].id).await;
    let asked = serde_json::to_string(&model.requests()).unwrap();
    assert!(asked.contains("the full story"), "{asked}");
}
