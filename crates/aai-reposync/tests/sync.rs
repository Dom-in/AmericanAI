//! Keeping agent branches up to date, against real git repositories.

mod support;

use aai_git::RepoPolicy;
use aai_reposync::{CheckResult, Outcome, SyncRun, TaskReason, UpdateKind};
use aai_tasks::TaskFilter;
use std::sync::atomic::Ordering;
use support::*;

fn later(h: i64) -> chrono::DateTime<chrono::Utc> {
    aai_core::now() + chrono::Duration::hours(h)
}

/// Tick once (as if the interval has passed) and return the run it made.
async fn sync(fx: &Fx, hours: i64) -> SyncRun {
    let report = fx.sync.tick(later(hours)).await.unwrap();
    match report.checked.into_iter().next() {
        Some((_, CheckResult::Synced(run))) => *run,
        other => panic!("expected a sync, got {other:?}"),
    }
}

fn outcome<'a>(run: &'a SyncRun, branch: &str) -> &'a Outcome {
    &run.outcomes
        .iter()
        .find(|o| o.branch == branch)
        .unwrap_or_else(|| panic!("no outcome for {branch}: {:?}", run.outcomes))
        .outcome
}

#[tokio::test]
async fn a_branch_without_own_commits_fast_forwards_and_the_clone_follows() {
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    let (w, wt) = fx.agent_branch("ai/ada/idle", Some(fx.ada), "").await;
    fx.keep_up_to_date().await;
    let main = fx.advance_main("docs.md", "new docs\n").await;
    let run = sync(&fx, 1).await;
    match outcome(&run, &w.branch) {
        Outcome::Updated {
            how: UpdateKind::FastForward,
            head,
            pushed: false,
        } => assert_eq!(head, &main),
        other => panic!("{other:?}"),
    }
    assert_eq!(wt.head_commit().await.unwrap(), main);
    // The clone's checked-out work branch was fast-forwarded too.
    assert_eq!(fx.clone.head_commit().await.unwrap(), main);
    // Nothing changed since: the next tick only checks.
    let report = fx.sync.tick(later(2)).await.unwrap();
    assert!(matches!(report.checked[0].1, CheckResult::Unchanged { .. }));
}

#[tokio::test]
async fn a_clean_rebase_updates_the_pr_with_force_with_lease() {
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    let (w, wt) = fx
        .agent_branch("ai/ada/feature", Some(fx.ada), "feature.txt")
        .await;
    fx.open_pr(&w, 1).await;
    fx.keep_up_to_date().await;
    let main = fx.advance_main("other.txt", "upstream\n").await;
    let run = sync(&fx, 1).await;
    let head = match outcome(&run, &w.branch) {
        Outcome::Updated {
            how: UpdateKind::Rebased,
            head,
            pushed: true,
        } => head.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(wt.head_commit().await.unwrap(), head);
    assert_eq!(
        wt.merge_base(&head, &main).await.unwrap().as_deref(),
        Some(main.as_str())
    );
    assert_eq!(
        fx.remote_sha(&w.branch).await.as_deref(),
        Some(head.as_str())
    );
    assert_eq!(run.settings.strategy, aai_reposync::UpdateStrategy::Rebase);
    let history = fx.sync.history(fx.repo.id, 10).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].base_sha, main);
    assert_eq!(outcome(&history[0], &w.branch), outcome(&run, &w.branch));
}

#[tokio::test]
async fn conflicts_abort_cleanly_and_create_exactly_one_task() {
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    let (w, wt) = fx
        .agent_branch("ai/ada/clash", Some(fx.ada), "src/lib.rs")
        .await;
    fx.open_pr(&w, 7).await;
    let before = wt.head_commit().await.unwrap();
    fx.keep_up_to_date().await;
    fx.advance_main("src/lib.rs", "pub fn one() -> u32 { 2 }\n")
        .await;
    let run = sync(&fx, 1).await;
    let task_id = match outcome(&run, &w.branch) {
        Outcome::RebaseTask {
            reason: TaskReason::Conflicts { files },
            task_id,
            created: true,
        } => {
            assert_eq!(files, &vec!["src/lib.rs".to_string()]);
            *task_id
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(wt.head_commit().await.unwrap(), before, "branch unchanged");
    assert!(
        wt.status().await.unwrap().is_clean(),
        "worktree clean after abort"
    );
    let task = fx.tasks.get_task(task_id).await.unwrap();
    assert_eq!(task.assignee, Some(fx.ada));
    assert_eq!(
        task.title,
        "Rebase PR #7 onto main: conflicts in src/lib.rs"
    );

    // The base moves again: the same open task is reused, not a second one.
    fx.advance_main("src/lib.rs", "pub fn one() -> u32 { 3 }\n")
        .await;
    let run = sync(&fx, 2).await;
    match outcome(&run, &w.branch) {
        Outcome::RebaseTask {
            task_id: again,
            created: false,
            ..
        } => assert_eq!(*again, task_id),
        other => panic!("{other:?}"),
    }
    let all = fx.tasks.list_tasks(&TaskFilter::default()).await.unwrap();
    assert_eq!(
        all.iter()
            .filter(|t| t.title.starts_with("Rebase PR #7"))
            .count(),
        1
    );
    let views = fx.sync.list_repositories().await.unwrap();
    assert_eq!(views[0].pending_conflicts, 1);
}

#[tokio::test]
async fn a_busy_branch_is_deferred_and_retried() {
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    let (w, wt) = fx
        .agent_branch("ai/ada/busy", Some(fx.ada), "busy.txt")
        .await;
    let before = wt.head_commit().await.unwrap();
    fx.keep_up_to_date().await;
    fx.guard.busy.lock().unwrap().insert(w.branch.clone());
    let main = fx.advance_main("x.txt", "x\n").await;
    let run = sync(&fx, 1).await;
    assert!(matches!(outcome(&run, &w.branch), Outcome::Deferred { .. }));
    assert_eq!(
        wt.head_commit().await.unwrap(),
        before,
        "never rebased under a run"
    );
    let state = fx.sync.list_repositories().await.unwrap().remove(0).state;
    assert_eq!(state.last_seen_sha.as_deref(), Some(main.as_str()));
    assert_eq!(
        state.last_synced_sha, None,
        "deferred work keeps the sync open"
    );

    fx.guard.busy.lock().unwrap().clear();
    let run = sync(&fx, 2).await;
    assert!(matches!(
        outcome(&run, &w.branch),
        Outcome::Updated {
            how: UpdateKind::Rebased,
            ..
        }
    ));
}

#[tokio::test]
async fn owner_branches_are_never_touched() {
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    let (w, wt) = fx.agent_branch("owner/experiment", None, "mine.txt").await;
    let before = wt.head_commit().await.unwrap();
    fx.outsider
        .create_and_switch("feature/owner", Some("main"))
        .await
        .unwrap();
    commit(&fx.outsider, "owner.txt", "o\n", "owner work").await;
    push(&fx.outsider, "feature/owner").await;
    let owner_sha = fx.remote_sha("feature/owner").await;
    fx.keep_up_to_date().await;
    fx.advance_main("y.txt", "y\n").await;
    let run = sync(&fx, 1).await;
    assert!(matches!(
        outcome(&run, &w.branch),
        Outcome::NotAgentOwned { .. }
    ));
    assert!(run.outcomes.iter().all(|o| o.branch != "feature/owner"));
    assert_eq!(wt.head_commit().await.unwrap(), before);
    assert_eq!(fx.remote_sha("feature/owner").await, owner_sha);
}

#[tokio::test]
async fn someone_elses_push_fails_the_lease_and_asks_the_employee() {
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    let (w, wt) = fx
        .agent_branch("ai/ada/shared", Some(fx.ada), "shared.txt")
        .await;
    fx.open_pr(&w, 3).await;
    let before = wt.head_commit().await.unwrap();
    // A contributor pushes onto the agent's PR branch.
    fx.outsider.fetch("origin", None).await.unwrap();
    fx.outsider
        .create_and_switch(&w.branch, Some(&format!("origin/{}", w.branch)))
        .await
        .unwrap();
    let theirs = commit(&fx.outsider, "review.txt", "fixup\n", "reviewer fixup").await;
    push(&fx.outsider, &w.branch).await;
    fx.keep_up_to_date().await;
    fx.advance_main("z.txt", "z\n").await;
    let run = sync(&fx, 1).await;
    match outcome(&run, &w.branch) {
        Outcome::RebaseTask {
            reason: TaskReason::LeaseFailed { found, .. },
            created: true,
            ..
        } => {
            assert_eq!(found, &theirs)
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        fx.remote_sha(&w.branch).await.as_deref(),
        Some(theirs.as_str()),
        "nothing force-pushed"
    );
    assert_eq!(wt.head_commit().await.unwrap(), before);
}

#[tokio::test]
async fn policy_and_approval_gate_the_push() {
    // Default policy: no force pushes, so a pushed branch cannot be rebased.
    let Some(fx) = fixture(RepoPolicy::default()).await else {
        return;
    };
    let (w, wt) = fx.agent_branch("ai/ada/gated", Some(fx.ada), "g.txt").await;
    fx.open_pr(&w, 4).await;
    let before = wt.head_commit().await.unwrap();
    fx.keep_up_to_date().await;
    fx.advance_main("w.txt", "w\n").await;
    let run = sync(&fx, 1).await;
    assert!(
        matches!(outcome(&run, &w.branch), Outcome::Blocked { .. }),
        "{:?}",
        run.outcomes
    );
    assert_eq!(wt.head_commit().await.unwrap(), before);

    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    let (w, wt) = fx
        .agent_branch("ai/ada/approve", Some(fx.ada), "a.txt")
        .await;
    fx.open_pr(&w, 5).await;
    let before = wt.head_commit().await.unwrap();
    fx.guard.needs_approval.store(true, Ordering::SeqCst);
    fx.keep_up_to_date().await;
    fx.advance_main("v.txt", "v\n").await;
    let run = sync(&fx, 1).await;
    assert!(matches!(
        outcome(&run, &w.branch),
        Outcome::AwaitingApproval { .. }
    ));
    assert_eq!(fx.guard.approvals.lock().unwrap().len(), 1);
    assert_eq!(
        wt.head_commit().await.unwrap(),
        before,
        "not rebased before approval"
    );
}

#[tokio::test]
async fn the_emergency_stop_halts_ticks_and_preview_changes_nothing() {
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    let (w, wt) = fx
        .agent_branch("ai/ada/preview", Some(fx.ada), "p.txt")
        .await;
    let before = wt.head_commit().await.unwrap();
    fx.keep_up_to_date().await;
    fx.advance_main("src/lib.rs", "changed\n").await;
    let plan = fx.sync.preview(fx.repo.id).await.unwrap();
    let entry = plan.branches.iter().find(|b| b.branch == w.branch).unwrap();
    assert_eq!(entry.class, aai_reposync::BranchClass::CleanRebase);
    assert_eq!(plan.settings.branch_pattern, "ai/{employee}/{task-slug}");
    assert!(plan.settings.allow_new_branches);
    assert_eq!(wt.head_commit().await.unwrap(), before);

    fx.guard.stopped.store(true, Ordering::SeqCst);
    let report = fx.sync.tick(later(1)).await.unwrap();
    assert!(report.emergency_stop && report.checked.is_empty());
    assert!(fx.sync.sync_now(fx.repo.id, &fx.owner).await.is_err());
    assert_eq!(wt.head_commit().await.unwrap(), before);
    assert!(fx.sync.history(fx.repo.id, 5).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_lease_is_the_planned_sha_even_after_a_later_fetch() {
    // A maintainer pushes after the plan was made and the clone fetches it:
    // a bare --force-with-lease would now overwrite it; the planned lease must not.
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    let (w, wt) = fx
        .agent_branch("ai/ada/race", Some(fx.ada), "race.txt")
        .await;
    fx.open_pr(&w, 30).await;
    let planned = fx.remote_sha(&w.branch).await.unwrap();
    fx.outsider.fetch("origin", None).await.unwrap();
    fx.outsider
        .create_and_switch(&w.branch, Some(&format!("origin/{}", w.branch)))
        .await
        .unwrap();
    let maintainer = commit(&fx.outsider, "maint.txt", "m\n", "maintainer fix").await;
    push(&fx.outsider, &w.branch).await;
    wt.fetch("origin", None).await.unwrap(); // tracking ref now at the maintainer's commit
    commit(&wt, "more.txt", "more\n", "agent rewrite").await;
    let err = fx
        .git
        .push_with_lease(&fx.repo, &w.path, &w.branch, &planned)
        .await
        .unwrap_err();
    assert!(matches!(err, aai_git::GitError::PushRejected(_)), "{err:?}");
    assert_eq!(
        fx.remote_sha(&w.branch).await.as_deref(),
        Some(maintainer.as_str())
    );
    // The lease must be a full commit id.
    assert!(
        wt.push_with_lease("origin", &w.branch, "not-a-sha", &Default::default())
            .await
            .is_err()
    );
}
