//! Worktree manager: parallel agents on isolated worktrees, the persisted
//! registry, reconciliation and overlap detection.

mod support;

use aai_core::id::{EmployeeId, TaskId};
use aai_git::local::{MergeOptions, MergeOutcome, Repo};
use aai_git::pr::TemplateVars;
use aai_git::worktree::{NewWorktree, RemoveOptions, WorktreeManager, WorktreeStatus};
use aai_git::{GitError, ManagedWorktree};
use aai_storage::Db;
use std::path::{Path, PathBuf};
use support::{cli, ident, init_repo, write};

struct Fixture {
    _tmp: tempfile::TempDir,
    db: Db,
    repo: Repo,
    root: PathBuf,
    managed: PathBuf,
    manager: WorktreeManager,
}

async fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("widgets");
    let managed = tmp.path().join("worktrees");
    let git = cli(tmp.path());
    let repo = init_repo(&git, &root).await;
    let db = Db::open_in_memory().await.unwrap();
    let manager = WorktreeManager::new(db.pool().clone(), git, &managed);
    Fixture {
        _tmp: tmp,
        db,
        repo,
        root,
        managed,
        manager,
    }
}

fn request(root: &Path, employee: &str, title: &str) -> NewWorktree {
    NewWorktree {
        repo_root: root.to_path_buf(),
        repository_id: None,
        base_ref: "main".into(),
        vars: TemplateVars {
            task_id: Some(TaskId::new()),
            title: title.into(),
            employee: employee.into(),
            employee_id: Some(EmployeeId::new()),
            ..TemplateVars::default()
        },
        branch: None,
    }
}

async fn commit_file(
    f: &Fixture,
    w: &ManagedWorktree,
    rel: &str,
    content: &str,
    who: &str,
) -> String {
    write(&w.path, rel, content);
    let repo = f.manager.repo(w);
    repo.add_all().await.unwrap();
    repo.commit(&format!("{who}: {rel}"), &ident(who))
        .await
        .unwrap()
}

#[tokio::test]
async fn two_agents_work_in_isolated_worktrees() {
    let f = fixture().await;
    let ada = f
        .manager
        .create(request(&f.root, "Ada Lovelace", "Add parser"))
        .await
        .unwrap();
    let grace = f
        .manager
        .create(request(&f.root, "Grace Hopper", "Fix compiler"))
        .await
        .unwrap();

    // Named from the template, each on its own branch under the managed directory.
    assert!(
        ada.branch.starts_with("aai/ada-lovelace/") && ada.branch.ends_with("-add-parser"),
        "{}",
        ada.branch
    );
    assert!(grace.branch.starts_with("aai/grace-hopper/"));
    assert!(
        ada.path.starts_with(&f.managed)
            && grace.path.starts_with(&f.managed)
            && ada.path != grace.path
    );
    assert_eq!(ada.base_commit, f.repo.head_commit().await.unwrap());
    assert_eq!(
        f.manager
            .repo(&ada)
            .current_branch()
            .await
            .unwrap()
            .as_deref(),
        Some(ada.branch.as_str())
    );

    // Each agent commits under its own identity without seeing the other's files.
    let a = commit_file(
        &f,
        &ada,
        "src/parser.rs",
        "pub fn parse() {}\n",
        "Ada Lovelace",
    )
    .await;
    write(&grace.path, "src/wip.rs", "// uncommitted\n");
    let g = commit_file(
        &f,
        &grace,
        "src/compiler.rs",
        "pub fn compile() {}\n",
        "Grace Hopper",
    )
    .await;
    assert_ne!(a, g);
    assert!(
        ada.path.join("src/parser.rs").exists()
            && !ada.path.join("src/compiler.rs").exists()
            && !ada.path.join("src/wip.rs").exists()
    );
    assert!(
        grace.path.join("src/compiler.rs").exists() && !grace.path.join("src/parser.rs").exists()
    );
    // The main checkout is untouched.
    assert!(!f.root.join("src/parser.rs").exists() && !f.root.join("src/compiler.rs").exists());
    assert!(f.repo.status().await.unwrap().is_clean());
    assert_eq!(
        f.repo.current_branch().await.unwrap().as_deref(),
        Some("main")
    );
    assert_eq!(
        f.repo.log(&ada.branch, 1).await.unwrap()[0].author_name,
        "Ada Lovelace"
    );
    assert_eq!(
        f.repo.log(&grace.branch, 1).await.unwrap()[0].author_name,
        "Grace Hopper"
    );

    // Disjoint work: no overlaps, and both integrate cleanly.
    assert!(f.manager.detect_overlaps(&f.root).await.unwrap().is_empty());
    assert!(matches!(
        f.repo
            .merge(&ada.branch, &MergeOptions::default())
            .await
            .unwrap(),
        MergeOutcome::FastForward { .. }
    ));
    assert!(matches!(
        f.repo
            .merge(
                &grace.branch,
                &MergeOptions {
                    identity: Some(ident("Integrator")),
                    ..MergeOptions::default()
                }
            )
            .await
            .unwrap(),
        MergeOutcome::Merged { .. }
    ));
}

#[tokio::test]
async fn registry_survives_a_restart() {
    let f = fixture().await;
    let ada = f
        .manager
        .create(request(&f.root, "Ada", "One"))
        .await
        .unwrap();
    let task = ada.task_id.unwrap();

    // A new manager over the same database (as after an application restart).
    let restarted = WorktreeManager::new(
        f.db.pool().clone(),
        cli(f.managed.parent().unwrap()),
        &f.managed,
    );
    let listed = restarted.list(&f.root).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (
            listed[0].id,
            &listed[0].branch,
            &listed[0].base_commit,
            listed[0].employee_id,
            listed[0].task_id
        ),
        (
            ada.id,
            &ada.branch,
            &ada.base_commit,
            ada.employee_id,
            ada.task_id
        )
    );
    assert_eq!(listed[0].status, WorktreeStatus::Active);
    assert_eq!(restarted.for_task(task).await.unwrap().len(), 1);
    assert_eq!(restarted.list_active().await.unwrap().len(), 1);
    assert_eq!(restarted.get(ada.id).await.unwrap().unwrap().path, ada.path);
    let report = restarted.reconcile(&f.root).await.unwrap();
    assert!(report.stale.is_empty() && report.untracked.is_empty() && report.revived.is_empty());
}

#[tokio::test]
async fn overlapping_changes_are_reported_before_integration() {
    let f = fixture().await;
    let ada = f
        .manager
        .create(request(&f.root, "Ada", "Change one"))
        .await
        .unwrap();
    let grace = f
        .manager
        .create(request(&f.root, "Grace", "Also change one"))
        .await
        .unwrap();
    let linus = f
        .manager
        .create(request(&f.root, "Linus", "Docs"))
        .await
        .unwrap();

    // Ada commits a change to src/lib.rs; Grace has an UNCOMMITTED change to the same file.
    commit_file(
        &f,
        &ada,
        "src/lib.rs",
        "pub fn one() -> u32 {\n    111\n}\n",
        "Ada",
    )
    .await;
    commit_file(&f, &ada, "src/ada_only.rs", "// ada\n", "Ada").await;
    write(
        &grace.path,
        "src/lib.rs",
        "pub fn one() -> u32 {\n    222\n}\n",
    );
    // Both create the same new file: Ada untracked, Grace staged.
    write(&ada.path, "src/shared_new.rs", "// a\n");
    write(&grace.path, "src/shared_new.rs", "// g\n");
    f.manager
        .repo(&grace)
        .add(&["src/shared_new.rs"])
        .await
        .unwrap();
    // Linus only touches docs.
    commit_file(&f, &linus, "README.md", "# widgets\n\nDocs.\n", "Linus").await;

    assert_eq!(
        f.manager.changed_paths(&ada).await.unwrap(),
        vec!["src/ada_only.rs", "src/lib.rs", "src/shared_new.rs"]
    );
    assert_eq!(
        f.manager.changed_paths(&linus).await.unwrap(),
        vec!["README.md"]
    );

    let overlaps = f.manager.detect_overlaps(&f.root).await.unwrap();
    let paths: Vec<&str> = overlaps.iter().map(|o| o.path.as_str()).collect();
    assert_eq!(paths, vec!["src/lib.rs", "src/shared_new.rs"]);
    for o in &overlaps {
        let mut branches: Vec<&str> = o.holders.iter().map(|h| h.branch.as_str()).collect();
        branches.sort();
        let mut expected = vec![ada.branch.as_str(), grace.branch.as_str()];
        expected.sort();
        assert_eq!(branches, expected);
        assert!(
            o.holders
                .iter()
                .all(|h| h.employee_id.is_some() && h.task_id.is_some())
        );
    }

    // The warning was right: integrating both branches conflicts, and the
    // conflict is reported with the file rather than left half-merged.
    let grace_repo = f.manager.repo(&grace);
    grace_repo.add_all().await.unwrap();
    grace_repo
        .commit("grace: change one", &ident("Grace"))
        .await
        .unwrap();
    f.manager.repo(&ada).add_all().await.unwrap();
    f.manager
        .repo(&ada)
        .commit("ada: shared", &ident("Ada"))
        .await
        .unwrap();
    f.repo
        .merge(&ada.branch, &MergeOptions::default())
        .await
        .unwrap();
    let outcome = f
        .repo
        .merge(&grace.branch, &MergeOptions::default())
        .await
        .unwrap();
    assert_eq!(
        outcome,
        MergeOutcome::Conflicted {
            files: vec!["src/lib.rs".into(), "src/shared_new.rs".into()],
            aborted: true
        }
    );
    assert!(f.repo.status().await.unwrap().is_clean());

    // A removed worktree no longer counts.
    f.manager
        .remove(
            grace.id,
            RemoveOptions {
                force: true,
                delete_branch: true,
            },
        )
        .await
        .unwrap();
    assert!(f.manager.detect_overlaps(&f.root).await.unwrap().is_empty());
}

#[tokio::test]
async fn remove_protects_unfinished_work_unless_forced() {
    let f = fixture().await;
    let ada = f
        .manager
        .create(request(&f.root, "Ada", "Work"))
        .await
        .unwrap();
    write(&ada.path, "unsaved.txt", "important\n");

    assert!(
        matches!(
            f.manager.remove(ada.id, RemoveOptions::default()).await,
            Err(GitError::Command { .. })
        ),
        "dirty worktree must not be removed silently"
    );
    assert!(ada.path.join("unsaved.txt").exists());
    assert_eq!(
        f.manager.get(ada.id).await.unwrap().unwrap().status,
        WorktreeStatus::Active
    );

    f.manager
        .remove(
            ada.id,
            RemoveOptions {
                force: true,
                delete_branch: true,
            },
        )
        .await
        .unwrap();
    assert!(!ada.path.exists());
    assert!(!f.repo.branch_exists(&ada.branch).await.unwrap());
    assert_eq!(
        f.manager.get(ada.id).await.unwrap().unwrap().status,
        WorktreeStatus::Removed
    );
    assert!(f.manager.list(&f.root).await.unwrap().is_empty());
    // Removing again is a no-op; unknown ids are reported.
    f.manager
        .remove(ada.id, RemoveOptions::default())
        .await
        .unwrap();
    assert!(matches!(
        f.manager
            .remove(aai_git::WorktreeId::new(), RemoveOptions::default())
            .await,
        Err(GitError::NotFound { .. })
    ));

    // A clean worktree is removed without force and its branch is kept by default.
    let grace = f
        .manager
        .create(request(&f.root, "Grace", "Done"))
        .await
        .unwrap();
    commit_file(&f, &grace, "done.txt", "d\n", "Grace").await;
    f.manager
        .remove(grace.id, RemoveOptions::default())
        .await
        .unwrap();
    assert!(!grace.path.exists() && f.repo.branch_exists(&grace.branch).await.unwrap());
}

#[tokio::test]
async fn reconcile_finds_stale_and_untracked_worktrees() {
    let f = fixture().await;
    let ada = f
        .manager
        .create(request(&f.root, "Ada", "Vanishes"))
        .await
        .unwrap();
    let grace = f
        .manager
        .create(request(&f.root, "Grace", "Stays"))
        .await
        .unwrap();

    // Someone deletes Ada's directory behind our back...
    std::fs::remove_dir_all(&ada.path).unwrap();
    // ...and creates a worktree in the managed directory without registering it.
    let rogue = f.managed.join("widgets").join("rogue");
    f.repo
        .worktree_add(&rogue, "rogue-branch", "main")
        .await
        .unwrap();

    let report = f.manager.reconcile(&f.root).await.unwrap();
    assert_eq!(
        report.stale.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![ada.id]
    );
    assert_eq!(report.untracked.len(), 1);
    assert_eq!(report.untracked[0].branch.as_deref(), Some("rogue-branch"));
    assert_eq!(
        f.manager.get(ada.id).await.unwrap().unwrap().status,
        WorktreeStatus::Stale
    );
    assert_eq!(
        f.manager.get(grace.id).await.unwrap().unwrap().status,
        WorktreeStatus::Active
    );
    // Stale worktrees are not consulted for overlaps (their directory is gone).
    assert!(f.manager.detect_overlaps(&f.root).await.unwrap().is_empty());
    // Reconciling again changes nothing.
    assert!(f.manager.reconcile(&f.root).await.unwrap().stale.is_empty());

    // Prune drops git's dangling entry; the stale record can then be removed.
    f.manager.prune(&f.root).await.unwrap();
    assert!(
        f.repo
            .worktree_list()
            .await
            .unwrap()
            .iter()
            .all(|w| w.branch.as_deref() != Some(ada.branch.as_str()))
    );
    f.manager
        .remove(
            ada.id,
            RemoveOptions {
                force: true,
                delete_branch: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        f.manager.get(ada.id).await.unwrap().unwrap().status,
        WorktreeStatus::Removed
    );
    assert!(!f.repo.branch_exists(&ada.branch).await.unwrap());
}

#[tokio::test]
async fn branch_collisions_and_bad_bases_are_refused() {
    let f = fixture().await;
    let mut req = request(&f.root, "Ada", "Same");
    req.branch = Some("aai/shared/name".into());
    f.manager.create(req.clone()).await.unwrap();
    assert!(
        matches!(
            f.manager.create(req.clone()).await,
            Err(GitError::Conflict(_))
        ),
        "a branch belongs to exactly one worktree"
    );

    let mut bad_base = request(&f.root, "Ada", "Other");
    bad_base.base_ref = "no-such-branch".into();
    assert!(matches!(
        f.manager.create(bad_base).await,
        Err(GitError::Command { .. })
    ));
    // Nothing was registered or left on disk for the failed attempts.
    assert_eq!(f.manager.list(&f.root).await.unwrap().len(), 1);
    assert_eq!(
        f.repo.worktree_list().await.unwrap().len(),
        2,
        "main checkout + one worktree"
    );

    // An explicit branch name is sanitised like a template result.
    let mut odd = request(&f.root, "Ada", "Odd");
    odd.branch = Some("--weird name/..".into());
    assert_eq!(f.manager.create(odd).await.unwrap().branch, "weird-name");
}

#[tokio::test]
async fn work_for_a_connected_repository_starts_only_from_a_branch_or_a_commit() {
    let f = fixture().await;
    // A remote-tracking or other ref has no recorded start point and can be
    // moved from a work folder: refused in plain words, nothing is made.
    for base in ["origin/main", "refs/remotes/origin/main", "refs/tags/v1"] {
        let mut new = request(&f.root, "Ada Lovelace", "Add parser");
        new.repository_id = Some(aai_git::RepositoryId::new());
        new.base_ref = base.into();
        let err = f.manager.create(new).await.unwrap_err();
        assert!(matches!(err, GitError::Invalid(_)), "{base}: {err:?}");
    }
    assert!(f.manager.list(&f.root).await.unwrap().is_empty());
}
