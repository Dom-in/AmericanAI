//! Ref listing, refspec pushes, remote branch deletion and PR retargeting,
//! against local bare repositories and the loopback GitHub stand-in. No
//! network.

mod support;

use aai_git::provider::GitProvider;
use aai_git::{GitError, GitHubProvider, RepoRef};
use serde_json::json;
use support::{TOKEN, cli, fake_github, ident, init_repo, pull, write};

/// A bare `origin` with `main` and `dev`, and a clone of it.
async fn origin_and_clone(tmp: &std::path::Path) -> (aai_git::local::Repo, aai_git::local::Repo) {
    let git = cli(tmp);
    let seed = init_repo(&git, &tmp.join("seed")).await;
    seed.create_branch("dev", None).await.unwrap();
    let bare = git
        .init_bare(&tmp.join("origin.git"), "main")
        .await
        .unwrap();
    seed.add_remote("origin", &bare.dir().to_string_lossy())
        .await
        .unwrap();
    for b in ["main", "dev"] {
        seed.push("origin", b, &Default::default()).await.unwrap();
    }
    let clone = git
        .clone_repo(
            &bare.dir().to_string_lossy(),
            &tmp.join("clone"),
            &Default::default(),
        )
        .await
        .unwrap();
    clone.set_identity(&ident("Test Owner")).await.unwrap();
    (bare, clone)
}

#[tokio::test]
async fn remote_branches_lists_tracking_refs_without_head() {
    let tmp = tempfile::tempdir().unwrap();
    let (_bare, clone) = origin_and_clone(tmp.path()).await;
    assert_eq!(
        clone.remote_branches("origin").await.unwrap(),
        vec!["dev".to_string(), "main".to_string()]
    );
    assert!(clone.remote_branches("nowhere").await.unwrap().is_empty());
    assert!(matches!(
        clone.remote_branches("--all").await,
        Err(GitError::Invalid(_))
    ));
}

#[tokio::test]
async fn push_refspec_fast_forwards_without_checkout_and_never_forces() {
    let tmp = tempfile::tempdir().unwrap();
    let (bare, clone) = origin_and_clone(tmp.path()).await;
    // A commit on a side branch; `dev` on origin is moved to it without checking it out.
    clone.create_and_switch("side", None).await.unwrap();
    write(clone.dir(), "side.txt", "side\n");
    clone.add_all().await.unwrap();
    let head = clone.commit("side", &ident("Test Owner")).await.unwrap();
    clone
        .push_refspec("origin", "side", "dev", None)
        .await
        .unwrap();
    assert_eq!(bare.rev_parse("refs/heads/dev").await.unwrap(), head);

    // Moving `dev` back to an older commit is not a fast-forward: refused.
    let older = clone.rev_parse("origin/main").await.unwrap();
    let err = clone
        .push_refspec("origin", &older, "dev", None)
        .await
        .unwrap_err();
    assert!(matches!(err, GitError::PushRejected(_)), "{err:?}");
    assert_eq!(bare.rev_parse("refs/heads/dev").await.unwrap(), head);

    for bad in ["+side", "side:main", "-x"] {
        assert!(
            clone
                .push_refspec("origin", bad, "dev", None)
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn delete_remote_branch_removes_only_that_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let (bare, clone) = origin_and_clone(tmp.path()).await;
    clone
        .push_refspec("origin", "origin/main", "ai/old", None)
        .await
        .unwrap();
    assert!(bare.branch_exists("ai/old").await.unwrap());
    clone
        .delete_remote_branch("origin", "ai/old", None)
        .await
        .unwrap();
    assert!(!bare.branch_exists("ai/old").await.unwrap());
    assert!(bare.branch_exists("dev").await.unwrap());
    assert!(
        clone
            .delete_remote_branch("origin", "--mirror", None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn retargets_a_pull_request_base() {
    let fake = fake_github().await;
    fake.lock().pulls = vec![pull(7, "ai/x", "headsha", "main")];
    let p = GitHubProvider::new(&fake.base(), TOKEN).unwrap();
    let repo = RepoRef::new("acme", "widgets");
    let pr = p.update_pull_request_base(&repo, 7, "dev").await.unwrap();
    assert_eq!(pr.base_ref, "dev");
    assert_eq!(
        fake.writes_to("PATCH", "/pulls/7"),
        vec![json!({"base": "dev"})]
    );
    assert!(matches!(
        p.update_pull_request_base(&repo, 7, "-x").await,
        Err(GitError::Invalid(_))
    ));
    assert!(matches!(
        p.update_pull_request_base(&repo, 99, "dev").await,
        Err(GitError::NotFound { .. })
    ));
}
