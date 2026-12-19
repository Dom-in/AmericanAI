//! Listing agent branches and approved cleanup of stale ones.

mod support;

use support::*;

#[tokio::test]
async fn agent_branches_and_approved_cleanup_of_stale_branches() {
    use aai_git::pr::TracePrState;
    use aai_git::worktree::RemoveOptions;
    use aai_reposync::{CleanupStatus, SyncError};
    use std::sync::atomic::Ordering;
    let Some(fx) = fixture(force_policy()).await else {
        return;
    };
    let (done, _) = fx.agent_branch("ai/ada/done", Some(fx.ada), "d.txt").await;
    fx.open_pr(&done, 20).await;
    let (live, _) = fx.agent_branch("ai/ada/live", Some(fx.ada), "l.txt").await;
    fx.open_pr(&live, 21).await;
    let all = fx.sync.agent_branches(fx.repo.id).await.unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|b| b.base_branch == "main"));

    // PR 20 is merged and its worktree removed; PR 21 is merged but still checked out.
    for (w, n) in [(&done, 20), (&live, 21)] {
        fx.git
            .trace()
            .set_pull_request(fx.repo.id, &w.branch, Some(n), None, TracePrState::Merged)
            .await
            .unwrap();
    }
    fx.worktrees
        .remove(
            done.id,
            RemoveOptions {
                force: true,
                delete_branch: false,
            },
        )
        .await
        .unwrap();
    let stale = fx.sync.stale_branches(fx.repo.id).await.unwrap();
    assert_eq!(stale.len(), 2);
    let busy = fx
        .sync
        .request_branch_cleanup(fx.repo.id, std::slice::from_ref(&live.branch), &fx.owner)
        .await;
    assert!(busy.unwrap_err().to_string().contains("worktree"));

    let req = fx
        .sync
        .request_branch_cleanup(fx.repo.id, std::slice::from_ref(&done.branch), &fx.owner)
        .await
        .unwrap();
    assert_eq!(req.status, CleanupStatus::PendingApproval);
    assert!(
        fx.clone.branch_exists(&done.branch).await.unwrap(),
        "nothing deleted before approval"
    );
    let early = fx
        .sync
        .execute_branch_cleanup(&req.request_id, &fx.owner)
        .await;
    assert!(
        matches!(early, Err(SyncError::NotAuthorised(_))),
        "{early:?}"
    );

    fx.guard.cleanup_approved.store(true, Ordering::SeqCst);
    let result = fx
        .sync
        .execute_branch_cleanup(&req.request_id, &fx.owner)
        .await
        .unwrap();
    let b = &result.branches[0];
    assert!(
        b.local_deleted && b.remote_deleted && !b.remote_left,
        "{b:?}"
    );
    assert!(!fx.clone.branch_exists(&done.branch).await.unwrap());
    fx.outsider.fetch("origin", None).await.unwrap();
    assert!(
        fx.outsider
            .rev_parse(&format!("refs/remotes/origin/{}", done.branch))
            .await
            .is_err(),
        "the remote branch is gone"
    );
    assert!(
        fx.outsider
            .rev_parse(&format!("refs/remotes/origin/{}", live.branch))
            .await
            .is_ok(),
        "other branches stay"
    );
    assert!(
        fx.sync
            .execute_branch_cleanup(&req.request_id, &fx.owner)
            .await
            .is_err(),
        "runs once"
    );
}
