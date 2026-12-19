//! Settings, work branch, branch rules, fork mode and the poller's back-off.

mod support;

use aai_core::id::TaskId;
use aai_git::{ConnectedRepo, RepoPolicy};
use aai_reposync::{
    BaseProbe, BranchClass, BranchVars, CheckResult, ProbeError, RemoteMode, RepoSync,
    SettingsPatch, SyncError, TaskServiceRebaseTasks,
};
use async_trait::async_trait;
use std::sync::Arc;
use support::*;

fn later(h: i64) -> chrono::DateTime<chrono::Utc> {
    aai_core::now() + chrono::Duration::hours(h)
}

struct RefusedCredential;

#[async_trait]
impl BaseProbe for RefusedCredential {
    async fn fetch(&self, _: &ConnectedRepo, _: &[String]) -> Result<(), ProbeError> {
        Err(ProbeError::Auth(
            "Authentication failed for 'https://example.invalid/'".into(),
        ))
    }
}

#[tokio::test]
async fn repeated_auth_failures_stop_polling_and_tell_the_owner() {
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    fx.keep_up_to_date().await;
    let sink = Arc::new(TaskServiceRebaseTasks::new(
        fx.tasks.clone(),
        fx.db.pool().clone(),
    ));
    let sync = RepoSync::new(&fx.db, fx.git.clone(), fx.guard.clone(), sink)
        .with_probe(Arc::new(RefusedCredential));
    for (i, h) in [1, 2, 3].into_iter().enumerate() {
        let report = sync.tick(later(h)).await.unwrap();
        match &report.checked[..] {
            [(_, CheckResult::AuthFailed { stopped, .. })] => assert_eq!(*stopped, i == 2),
            other => panic!("{other:?}"),
        }
    }
    let notices = fx.guard.notices.lock().unwrap().clone();
    assert_eq!(notices.len(), 1);
    assert!(
        notices[0]
            .message
            .contains("save the repository's settings")
    );
    // Stopped: later ticks do not even try.
    assert!(sync.tick(later(10)).await.unwrap().checked.is_empty());
    // A failure backs off: right after a failure nothing is due.
    let state = sync.list_repositories().await.unwrap().remove(0).state;
    assert!(state.stopped_at.is_some() && state.auth_failures == 3);
    // A person saving the settings resumes polling.
    let change = sync
        .set_settings(fx.repo.id, SettingsPatch::default(), &fx.owner)
        .await
        .unwrap();
    assert!(change.resumed_polling);
    assert_eq!(sync.tick(later(11)).await.unwrap().checked.len(), 1);
}

#[tokio::test]
async fn settings_need_a_person_and_valid_values() {
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    // Only a person with a session: the system and employees are refused.
    for not_a_person in [
        aai_security::Actor::System,
        aai_security::Actor::Employee(fx.ada),
    ] {
        let e = fx
            .sync
            .set_settings(fx.repo.id, SettingsPatch::default(), &not_a_person)
            .await;
        assert!(matches!(e, Err(SyncError::NotAuthorised(_))), "{e:?}");
        assert!(fx.sync.sync_now(fx.repo.id, &not_a_person).await.is_err());
    }
    let bad =
        |patch: SettingsPatch| async { fx.sync.set_settings(fx.repo.id, patch, &fx.owner).await };
    let e = bad(SettingsPatch {
        interval_seconds: Some(30),
        ..Default::default()
    })
    .await;
    assert!(matches!(e, Err(SyncError::Invalid(_))), "{e:?}");
    let e = bad(SettingsPatch {
        work_branch: Some(Some("dev".into())),
        ..Default::default()
    })
    .await;
    assert!(e.unwrap_err().to_string().contains("does not exist"));
    let e = bad(SettingsPatch {
        work_branch: Some(Some("dev/**".into())),
        ..Default::default()
    })
    .await;
    assert!(e.unwrap_err().to_string().contains("not a branch name"));
    let e = bad(SettingsPatch {
        branch_pattern: Some("x/{employee}".into()),
        ..Default::default()
    })
    .await;
    assert!(e.is_err());
    // Unselecting clears the tick.
    fx.keep_up_to_date().await;
    let change = bad(SettingsPatch {
        selected_for_agents: Some(false),
        ..Default::default()
    })
    .await
    .unwrap();
    assert!(change.before.keep_up_to_date && !change.after.keep_up_to_date);
    let human = fx.owner.human().unwrap();
    assert_eq!(change.actor.user, human.user_id().to_string());
    assert_eq!(change.actor.session, human.session_id().to_string());
}

#[tokio::test]
async fn changing_the_work_branch_never_retargets_open_prs_silently() {
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    let (w, wt) = fx.agent_branch("ai/ada/old", Some(fx.ada), "old.txt").await;
    fx.open_pr(&w, 9).await;
    let before = wt.head_commit().await.unwrap();
    // `dev/next` exists upstream; a nested name works as a work branch.
    fx.outsider
        .create_and_switch("dev/next", Some("main"))
        .await
        .unwrap();
    commit(&fx.outsider, "dev.txt", "dev\n", "dev work").await;
    push(&fx.outsider, "dev/next").await;
    assert!(
        fx.sync
            .remote_branches(fx.repo.id)
            .await
            .unwrap()
            .contains(&"dev/next".to_string())
    );
    let preview = fx
        .sync
        .preview_work_branch(fx.repo.id, "dev/next")
        .await
        .unwrap();
    assert!(preview.exists_on_remote);
    assert_eq!(preview.open_on_previous.len(), 1);

    fx.keep_up_to_date().await;
    let change = fx
        .sync
        .set_settings(
            fx.repo.id,
            SettingsPatch {
                work_branch: Some(Some("dev/next".into())),
                ..Default::default()
            },
            &fx.owner,
        )
        .await
        .unwrap();
    assert_eq!(change.left_on_previous_branch[0].pr_number, Some(9));
    let plan = fx.sync.preview(fx.repo.id).await.unwrap();
    let entry = plan.branches.iter().find(|b| b.branch == w.branch).unwrap();
    assert_eq!(
        entry.class,
        BranchClass::OtherBase {
            base: "main".into()
        }
    );
    let run = fx.sync.sync_now(fx.repo.id, &fx.owner).await.unwrap();
    assert!(run.outcomes.iter().any(|o| o.branch == w.branch));
    assert_eq!(wt.head_commit().await.unwrap(), before, "left on main");

    let confirmed = fx
        .sync
        .confirm_retarget(fx.repo.id, std::slice::from_ref(&w.branch), &fx.owner)
        .await
        .unwrap();
    assert_eq!(confirmed.to, "dev/next");
    fx.sync.sync_now(fx.repo.id, &fx.owner).await.unwrap(); // retargets the PR
    fx.sync.sync_now(fx.repo.id, &fx.owner).await.unwrap(); // then updates it
    let dev = fx.remote_sha("dev/next").await.unwrap();
    let head = wt.head_commit().await.unwrap();
    assert_eq!(
        wt.merge_base(&head, &dev).await.unwrap().as_deref(),
        Some(dev.as_str())
    );
}

#[tokio::test]
async fn branch_names_rules_and_assignments() {
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    fx.keep_up_to_date().await;
    let vars = BranchVars {
        employee: "Ada".into(),
        task_id: TaskId::new(),
        task_title: "Fix login".into(),
    };
    let first = fx.sync.new_branch_name(fx.repo.id, &vars).await.unwrap();
    assert_eq!(first, "ai/ada/fix-login");
    // Taken on the remote (someone else's commits): never reused.
    fx.outsider
        .create_and_switch(&first, Some("main"))
        .await
        .unwrap();
    commit(&fx.outsider, "o.txt", "o\n", "theirs").await;
    push(&fx.outsider, &first).await;
    fx.sync.remote_branches(fx.repo.id).await.unwrap();
    assert_eq!(
        fx.sync.new_branch_name(fx.repo.id, &vars).await.unwrap(),
        "ai/ada/fix-login-2"
    );

    let task = TaskId::new();
    let p = fx
        .sync
        .branch_permission(fx.repo.id, &first, fx.ada, Some(task))
        .await
        .unwrap();
    assert!(!p.is_allowed(), "not created by Ada, not assigned");
    let main = fx
        .sync
        .branch_permission(fx.repo.id, "main", fx.ada, Some(task))
        .await
        .unwrap();
    assert!(!main.is_allowed());

    fx.sync
        .set_settings(
            fx.repo.id,
            SettingsPatch {
                allow_new_branches: Some(false),
                branch_pattern: Some("dom/{task-slug}".into()),
                ..Default::default()
            },
            &fx.owner,
        )
        .await
        .unwrap();
    assert!(fx.sync.new_branch_name(fx.repo.id, &vars).await.is_err());
    assert!(
        fx.sync
            .assign_branch(fx.repo.id, "main", task, fx.ada, &fx.owner)
            .await
            .is_err()
    );
    let rec = fx
        .sync
        .assign_branch(fx.repo.id, &first, task, fx.ada, &fx.owner)
        .await
        .unwrap();
    assert!(rec.assigned);
    assert!(
        fx.sync
            .branch_permission(fx.repo.id, &first, fx.ada, Some(task))
            .await
            .unwrap()
            .is_allowed()
    );
    let other = fx
        .sync
        .branch_permission(fx.repo.id, &first, fx.ada, Some(TaskId::new()))
        .await
        .unwrap();
    assert!(!other.is_allowed());
}

#[tokio::test]
async fn fork_mode_tracks_upstream_and_fast_forwards_the_forks_work_branch() {
    let policy = RepoPolicy {
        allow_force_push: true,
        allow_direct_push: true,
        ..RepoPolicy::default()
    };
    let Some(fx) = fixture(policy).await else {
        return;
    };
    // The fixture's remote plays the fork; make an upstream from it.
    let upstream = fx.path("upstream.git");
    fx.cli.init_bare(&upstream, "main").await.unwrap();
    fx.outsider
        .add_remote("up", &upstream.to_string_lossy())
        .await
        .unwrap();
    fx.outsider
        .push("up", "main", &Default::default())
        .await
        .unwrap();
    let (w, wt) = fx
        .agent_branch("ai/ada/forked", Some(fx.ada), "f.txt")
        .await;
    fx.open_pr(&w, 11).await;
    let mode = RemoteMode::Fork {
        upstream_remote: "upstream".into(),
        upstream_url: Some(upstream.to_string_lossy().into_owned()),
    };
    fx.sync
        .set_settings(
            fx.repo.id,
            SettingsPatch {
                selected_for_agents: Some(true),
                keep_up_to_date: Some(true),
                mode: Some(mode),
                ..Default::default()
            },
            &fx.owner,
        )
        .await
        .unwrap();
    let base = fx.sync.agent_work_base(fx.repo.id).await.unwrap();
    assert!(base.fork && base.base_ref == "refs/remotes/upstream/main" && base.pr_base == "main");
    // Upstream moves; the fork does not.
    fx.outsider.switch("main").await.unwrap();
    let up = commit(&fx.outsider, "up.txt", "up\n", "upstream work").await;
    fx.outsider
        .push("up", "main", &Default::default())
        .await
        .unwrap();
    let report = fx.sync.tick(later(1)).await.unwrap();
    let run = match report.checked.into_iter().next() {
        Some((_, CheckResult::Synced(run))) => *run,
        other => panic!("{other:?}"),
    };
    assert_eq!(run.base_sha, up);
    assert_eq!(
        fx.remote_sha("main").await.as_deref(),
        Some(up.as_str()),
        "fork's main fast-forwarded: {:?}",
        run.outcomes
    );
    let head = wt.head_commit().await.unwrap();
    assert_eq!(
        wt.merge_base(&head, &up).await.unwrap().as_deref(),
        Some(up.as_str())
    );
    assert_eq!(
        fx.remote_sha(&w.branch).await.as_deref(),
        Some(head.as_str())
    );
}
