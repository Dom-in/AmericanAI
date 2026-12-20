//! Repository sync and CI watch through the application: connecting a
//! repository (cloned from a local bare repository, no network), the
//! AmericasM template defaults (work branch `dev`, a branch per change, PRs
//! into `dev`, skills for the named roles), owner-only settings with audit
//! entries, the emergency stop, and the approval queue for stale-branch
//! cleanup. Nothing here contacts GitHub.

use aai_app::AppCore;
use aai_app::repos::ConnectRepositoryInput;
use aai_app::repos::ci::{CommentSettings, WatchSettings};
use aai_app::repos::sync::SettingsPatch;
use aai_git::local::{GitCli, Identity, PushOptions};
use aai_git::pr::{BranchLink, TracePrState};
use aai_org::TemplateOptions;
use aai_security::{Actor, AuditQuery};
use std::path::Path;

async fn world() -> (AppCore, Actor, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("workspaces"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    (core, session.actor(), dir)
}

fn cli(tmp: &Path) -> GitCli {
    GitCli::new().hermetic(tmp.join("no-global-gitconfig"))
}

/// A bare "origin" with `main` and `dev` (one commit ahead), like AmericasM.
/// `None` when git is not installed.
async fn origin(tmp: &Path) -> Option<String> {
    let git = cli(tmp);
    if git.version().await.is_err() {
        eprintln!("SKIPPED: git is not installed");
        return None;
    }
    let who = Identity::new("Seed", "seed@test.invalid");
    let bare = tmp.join("origin.git");
    git.init_bare(&bare, "main").await.unwrap();
    let seed = git.init(&tmp.join("seed"), "main").await.unwrap();
    std::fs::write(tmp.join("seed/README.md"), "# AmericasM\n").unwrap();
    seed.add_all().await.unwrap();
    seed.commit("initial", &who).await.unwrap();
    seed.create_and_switch("dev", None).await.unwrap();
    std::fs::write(tmp.join("seed/dev.txt"), "dev\n").unwrap();
    seed.add_all().await.unwrap();
    seed.commit("dev work", &who).await.unwrap();
    let url = bare.to_string_lossy().into_owned();
    seed.add_remote("origin", &url).await.unwrap();
    for b in ["main", "dev"] {
        seed.push("origin", b, &PushOptions::default())
            .await
            .unwrap();
    }
    Some(url)
}

async fn audited(core: &AppCore, owner: &Actor, action: &str) -> usize {
    core.security
        .query_audit(
            owner,
            &AuditQuery {
                action: Some(action.into()),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .entries
        .len()
}

fn input(tmp: &Path, url: &str, owner: &str, name: &str) -> ConnectRepositoryInput {
    ConnectRepositoryInput {
        account_id: None,
        owner: owner.into(),
        name: name.into(),
        local_path: tmp.join(format!("clones/{name}")),
        clone_url: Some(url.into()),
    }
}

#[tokio::test]
async fn americasm_connects_on_dev_with_a_branch_per_change() {
    let (core, owner, tmp) = world().await;
    let Some(url) = origin(tmp.path()).await else {
        return;
    };
    let done = core
        .connect_repository(&owner, input(tmp.path(), &url, "Vonsek", "AmericasM"))
        .await
        .unwrap();
    assert_eq!(done.checked_out, "dev", "the clone follows the work branch");
    assert!(done.template_defaults_applied, "{done:?}");
    let id = done.repository.id;
    let settings = core.repos.sync.settings(id).await.unwrap();
    assert!(settings.selected_for_agents);
    assert_eq!(settings.work_branch.as_deref(), Some("dev"));
    assert!(settings.allow_new_branches);
    assert_eq!(settings.branch_pattern, "ai/{employee}/{task-slug}");
    let base = core.repos.sync.agent_work_base(id).await.unwrap();
    assert_eq!(base.pr_base, "dev", "PRs go into dev");
    assert!(base.base_ref.ends_with("/dev"), "{}", base.base_ref);
    assert_eq!(audited(&core, &owner, "repo_sync.settings.set").await, 1);
    assert_eq!(audited(&core, &owner, "git.repository.connect").await, 1);

    let rid = id.to_string();
    let list = core.repo_sync_list().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        core.repo_sync_remote_branches(&rid).await.unwrap(),
        vec!["dev".to_string(), "main".to_string()]
    );
    let plan = core.repo_sync_preview(&rid).await.unwrap();
    assert_eq!(plan.base_branch, "dev");

    // Keep it up to date, then sync by hand: recorded in the history.
    core.repo_sync_settings_set(
        &owner,
        &rid,
        SettingsPatch {
            keep_up_to_date: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    core.repo_sync_now(&owner, &rid).await.unwrap();
    assert_eq!(core.repo_sync_history(&rid, 10).await.unwrap().len(), 1);

    // The emergency stop holds manual syncs too.
    core.set_emergency_stop(true).await.unwrap();
    let err = core.repo_sync_now(&owner, &rid).await.unwrap_err();
    assert_eq!(err.code(), "permission_denied", "{err}");
    core.set_emergency_stop(false).await.unwrap();

    // Only a person changes settings.
    let err = core
        .repo_sync_settings_set(&Actor::System, &rid, SettingsPatch::default())
        .await
        .unwrap_err();
    assert_eq!(err.code(), "permission_denied");
}

#[tokio::test]
async fn other_repositories_keep_the_plain_defaults() {
    let (core, owner, tmp) = world().await;
    let Some(url) = origin(tmp.path()).await else {
        return;
    };
    let done = core
        .connect_repository(&owner, input(tmp.path(), &url, "acme", "widgets"))
        .await
        .unwrap();
    assert!(!done.template_defaults_applied);
    assert_eq!(done.checked_out, "main");
    let s = core.repos.sync.settings(done.repository.id).await.unwrap();
    assert!(!s.selected_for_agents && s.work_branch.is_none());

    // A clone folder that is in use is refused, and nothing stays connected.
    let busy = tmp.path().join("busy");
    std::fs::create_dir_all(&busy).unwrap();
    std::fs::write(busy.join("x"), "x").unwrap();
    let mut again = input(tmp.path(), &url, "acme", "gadgets");
    again.local_path = busy;
    assert!(core.connect_repository(&owner, again).await.is_err());
    let mut bad = input(tmp.path(), "not-a-repo-anywhere", "acme", "gizmos");
    bad.local_path = tmp.path().join("clones/gizmos");
    assert!(core.connect_repository(&owner, bad).await.is_err());
    assert_eq!(core.repo_sync_list().await.unwrap().len(), 1);
}

#[tokio::test]
async fn template_assigns_skills_and_cleanup_waits_for_approval() {
    let (core, owner, tmp) = world().await;
    let Some(url) = origin(tmp.path()).await else {
        return;
    };
    let repo = core
        .connect_repository(&owner, input(tmp.path(), &url, "Vonsek", "AmericasM"))
        .await
        .unwrap()
        .repository;
    let created = core
        .admin_create_company_from_template(&owner, "americasm_dev", TemplateOptions::default())
        .await
        .unwrap();
    let report = core
        .apply_template_extras(&owner, "americasm_dev", &created)
        .await
        .unwrap();
    assert!(report.roles_missing.is_empty(), "{report:?}");
    assert_eq!(report.skills_assigned.len(), 2, "{report:?}");
    assert!(
        report
            .skills_assigned
            .iter()
            .all(|(_, s)| s == "americasm-expert")
    );
    assert_eq!(report.repositories_configured, vec![repo.full_name()]);
    let assigned = core.skills.assignments(None).await.unwrap();
    for e in created
        .employees
        .iter()
        .filter(|e| e.title == "Researcher" || e.title == "Lua & Resource Scripter")
    {
        assert!(
            assigned.iter().any(|a| a.skill.name == "americasm-expert"
                && a.enabled
                && a.scope == aai_skills::Scope::Employee(e.id.to_string())),
            "{} has the skill",
            e.title
        );
    }

    // A merged agent branch still on the remote is stale. Cleaning it up
    // files an approval item; nothing is deleted until a person approves.
    let agent = created.employees[1].id;
    let clone = cli(tmp.path())
        .open(repo.local_path.as_ref().unwrap())
        .await
        .unwrap();
    clone
        .push_refspec("origin", "HEAD", "ai/ada/done", None)
        .await
        .unwrap();
    clone.fetch("origin", None).await.unwrap();
    let trace = core.git.trace();
    let link = BranchLink {
        employee_id: Some(agent),
        base_branch: Some("dev".into()),
        ..Default::default()
    };
    trace
        .link_branch(repo.id, "ai/ada/done", &link)
        .await
        .unwrap();
    trace
        .set_pull_request(repo.id, "ai/ada/done", Some(9), None, TracePrState::Merged)
        .await
        .unwrap();
    let rid = repo.id.to_string();
    let stale = core.repo_sync_stale_branches(&rid).await.unwrap();
    assert_eq!(stale.len(), 1);
    let req = core
        .repo_sync_request_cleanup(&owner, &rid, &["ai/ada/done".to_string()])
        .await
        .unwrap();
    let early = core
        .repo_sync_execute_cleanup(&owner, &req.request_id)
        .await
        .unwrap_err();
    assert_eq!(early.code(), "permission_denied", "{early}");
    let pending = core.repo_approvals(&rid, 10).await.unwrap();
    assert_eq!(pending.len(), 1);
    let approved = core
        .repo_approval_decide(&owner, &pending[0].id, true)
        .await
        .unwrap();
    assert_eq!(
        approved.approval.status,
        aai_app::repos::RepoApprovalStatus::Approved
    );
    // Approving carries the cleanup out.
    let result = approved.cleanup.expect("carried out");
    assert_eq!(result.request_id, req.request_id);
    assert!(result.branches[0].remote_deleted, "{result:?}");
    assert!(
        core.repo_approval_decide(&owner, &pending[0].id, true)
            .await
            .is_err(),
        "decided once"
    );
    assert!(
        core.repo_sync_execute_cleanup(&owner, &req.request_id)
            .await
            .is_err(),
        "carried out once"
    );
    assert!(
        core.repo_sync_stale_branches(&rid)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(audited(&core, &owner, "repo_sync.cleanup.execute").await, 1);
    assert_eq!(
        audited(&core, &owner, "repo_sync.approval.approve").await,
        1
    );
}

#[tokio::test]
async fn an_opened_pull_request_reaches_a_pr_opened_hook() {
    use aai_app::automations::{HookAction, HookSpec, OwnerEvent};
    let (core, owner, _tmp) = world().await;
    let handle = core.start_automation().await.unwrap();
    let wf = core
        .automation_create_hook(
            &owner,
            &HookSpec {
                name: "PR ping".into(),
                company: None,
                event: OwnerEvent::PrOpened,
                action: HookAction::Notify {
                    title: "PR opened".into(),
                    body: None,
                },
                max_runs_per_hour: None,
            },
        )
        .await
        .unwrap();
    core.automation_set_enabled(&owner, wf.id, true)
        .await
        .unwrap();
    let notice = aai_git::PullRequestOpened {
        repository_id: aai_git::RepositoryId::new(),
        number: 12,
        head: "ai/ada/fix".into(),
        base: "dev".into(),
        employee_id: None,
        task_id: None,
    };
    let signal = aai_app::repos::pr_opened_signal(&notice);
    assert_eq!(signal.topic, "pr.opened");
    assert_eq!(signal.payload["pr_number"], 12);
    core.announce_pull_request_opened(&notice).await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let runs = core.automation_runs(Some(wf.id), 5).await.unwrap();
        if runs
            .first()
            .is_some_and(|r| r.run.status == aai_automation::RunStatus::Succeeded)
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the hook did not run"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn ci_watch_settings_are_owner_only_and_a_tick_makes_no_request() {
    let (core, owner, tmp) = world().await;
    let Some(url) = origin(tmp.path()).await else {
        return;
    };
    let repo = core
        .connect_repository(&owner, input(tmp.path(), &url, "acme", "widgets"))
        .await
        .unwrap()
        .repository;
    let rid = repo.id.to_string();
    assert!(!core.ci_watch_settings(&rid).await.unwrap().enabled);
    let on = WatchSettings {
        enabled: true,
        max_fix_attempts: 2,
    };
    let saved = core.ci_watch_settings_set(&owner, &rid, on).await.unwrap();
    assert_eq!(saved, on);
    assert_eq!(audited(&core, &owner, "ci_watch.settings.set").await, 1);
    let too_many = WatchSettings {
        enabled: true,
        max_fix_attempts: 11,
    };
    assert!(
        core.ci_watch_settings_set(&owner, &rid, too_many)
            .await
            .is_err()
    );
    assert!(
        core.ci_watch_settings_set(&Actor::System, &rid, on)
            .await
            .is_err()
    );
    // No agent PRs and no account: the tick has nothing to ask GitHub.
    core.repo_tick().await;
    assert!(core.ci_watch_status(&rid).await.unwrap().is_empty());
    assert!(core.ci_watch_pr_status(&rid, 1).await.unwrap().is_none());
}

#[tokio::test]
async fn review_comment_settings_are_owner_only_checked_and_audited() {
    let (core, owner, tmp) = world().await;
    let Some(url) = origin(tmp.path()).await else {
        return;
    };
    let rid = core
        .connect_repository(&owner, input(tmp.path(), &url, "acme", "widgets"))
        .await
        .unwrap()
        .repository
        .id
        .to_string();
    assert!(!core.pr_comments_settings(&rid).await.unwrap().enabled);
    let on = |logins: &[&str]| CommentSettings {
        enabled: true,
        max_fix_tasks: 2,
        reviewers: logins.iter().map(|s| s.to_string()).collect(),
    };
    let saved = core
        .pr_comments_settings_set(&owner, &rid, on(&["@ann", "Ann"]))
        .await
        .unwrap();
    assert_eq!(saved, on(&["ann"]));
    for (actor, settings) in [
        (&owner, on(&[])),
        (&owner, on(&["not a login"])),
        (&Actor::System, on(&["eve"])),
    ] {
        assert!(
            core.pr_comments_settings_set(actor, &rid, settings)
                .await
                .is_err()
        );
    }
    assert_eq!(core.pr_comments_settings(&rid).await.unwrap(), saved);
    assert_eq!(audited(&core, &owner, "pr_comments.settings.set").await, 1);
    // No agent PRs and no account: the tick has nothing to ask GitHub.
    core.repo_tick().await;
    assert!(core.pr_comments_status(&rid).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_new_ci_failure_reaches_a_ci_failed_hook() {
    use aai_app::automations::{HookAction, HookSpec, OwnerEvent};
    let (core, owner, _tmp) = world().await;
    let handle = core.start_automation().await.unwrap();
    let wf = core
        .automation_create_hook(
            &owner,
            &HookSpec {
                name: "CI ping".into(),
                company: None,
                event: OwnerEvent::CiFailed,
                action: HookAction::Notify {
                    title: "CI failed".into(),
                    body: None,
                },
                max_runs_per_hour: None,
            },
        )
        .await
        .unwrap();
    core.automation_set_enabled(&owner, wf.id, true)
        .await
        .unwrap();
    core.bus.publish(aai_app::repos::ci_failed_event(
        aai_git::RepositoryId::new(),
        7,
    ));
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let runs = core.automation_runs(Some(wf.id), 5).await.unwrap();
        if runs
            .first()
            .is_some_and(|r| r.run.status == aai_automation::RunStatus::Succeeded)
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the hook did not run"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    handle.shutdown().await.unwrap();
}
