use crate::store::db_with_repo;
use aai_projectkit::ProjectKitError;
use aai_projectkit::actions::*;
use std::path::Path;
use uuid::Uuid;

fn draft(kind: ActionKind, name: &str, command: &str) -> ActionDraft {
    ActionDraft {
        kind,
        name: name.into(),
        command: command.into(),
        working_directory: None,
        timeout_secs: None,
    }
}

fn approved(repo: aai_git::RepositoryId, draft: ActionDraft) -> RepoAction {
    let draft = draft.checked().unwrap();
    RepoAction {
        id: Uuid::now_v7(),
        repository_id: repo,
        sha256: draft.digest(repo, &[]).unwrap(),
        seal: String::new(),
        draft,
        pinned_files: vec![],
        approved_by: "owner".into(),
        // As stored: to the microsecond.
        approved_at: aai_storage::parse_ts(&aai_storage::ts(aai_core::now())).unwrap(),
    }
}

#[test]
fn drafts_are_trimmed_and_checked() {
    let d = draft(ActionKind::Test, "  Tests ", " cargo test\r\necho done ")
        .checked()
        .unwrap();
    assert_eq!(
        (d.name.as_str(), d.command.as_str()),
        ("Tests", "cargo test\necho done")
    );
    assert_eq!(d.timeout_secs, Some(DEFAULT_TIMEOUT_SECS));
    let server = ActionDraft {
        timeout_secs: Some(5),
        ..draft(ActionKind::Server, "Dev", "npm run dev")
    };
    assert_eq!(server.checked().unwrap().timeout_secs, None);

    for (name, command) in [("", "x"), ("n", " "), ("a\nb", "x")] {
        assert!(draft(ActionKind::Other, name, command).checked().is_err());
    }
    // Text that would not look like what runs.
    for hidden in [
        "echo a\u{202e}b",
        "echo a\u{200b}b",
        "echo a\u{7}",
        "echo a\rrm b",
    ] {
        let e = draft(ActionKind::Other, "n", hidden).checked().unwrap_err();
        assert!(e.to_string().contains("invisible"), "{e}");
    }
    for dir in ["../x", "C:/x", "/x", "a/../../b"] {
        let d = ActionDraft {
            working_directory: Some(dir.into()),
            ..draft(ActionKind::Other, "n", "x")
        };
        assert!(d.checked().is_err(), "{dir}");
    }
}

#[test]
fn the_hash_covers_everything_that_decides_what_runs() {
    let repo = aai_git::RepositoryId::new();
    let base = draft(ActionKind::Test, "T", "cargo test")
        .checked()
        .unwrap();
    let hash = base.digest(repo, &[]).unwrap();
    assert_eq!(hash, base.digest(repo, &[]).unwrap());
    let pin = PinnedFile {
        path: "a.ps1".into(),
        sha256: "00".into(),
    };
    let others = [
        ActionDraft {
            command: "cargo test ".into(),
            ..base.clone()
        }
        .digest(repo, &[]),
        ActionDraft {
            working_directory: Some("a".into()),
            ..base.clone()
        }
        .digest(repo, &[]),
        ActionDraft {
            timeout_secs: Some(1),
            ..base.clone()
        }
        .digest(repo, &[]),
        ActionDraft {
            kind: ActionKind::Build,
            ..base.clone()
        }
        .digest(repo, &[]),
        base.digest(repo, &[pin]),
        base.digest(aai_git::RepositoryId::new(), &[]),
    ];
    for other in others {
        assert_ne!(hash, other.unwrap());
    }
}

#[test]
fn named_files_are_pinned_and_changes_are_found() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("scripts")).unwrap();
    std::fs::write(root.join("scripts/setup.ps1"), "one").unwrap();
    std::fs::write(root.join("other.txt"), "x").unwrap();
    let outside = dir.path().parent().unwrap().join("not-there.ps1");
    let cmd = format!(
        "pwsh -File \".\\scripts\\setup.ps1\"; echo {}",
        outside.display()
    );
    let pins = pin_files(root, None, &cmd).unwrap();
    assert_eq!(
        pins.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(),
        ["scripts/setup.ps1"]
    );
    // Found from the folder it runs in, and without its extension.
    let in_dir = pin_files(root, Some("scripts"), "./setup").unwrap();
    assert_eq!(in_dir, pins);

    let changed = |pins: &[PinnedFile]| changed_pins(root, None, &cmd, pins).unwrap();
    assert!(changed(&pins).is_empty());
    std::fs::write(root.join("scripts/setup.ps1"), "two").unwrap();
    assert_eq!(changed(&pins), ["scripts/setup.ps1"]);
    std::fs::remove_file(root.join("scripts/setup.ps1")).unwrap();
    assert_eq!(changed(&pins), ["scripts/setup.ps1"]);
    // A named file that did not exist at approval counts as a change too.
    std::fs::write(root.join("scripts/setup.ps1"), "one").unwrap();
    assert_eq!(changed(&[]), ["scripts/setup.ps1"]);
}

#[tokio::test]
async fn actions_are_stored_replaced_and_removed() {
    let (db, repo) = db_with_repo().await;
    let store = RepoActionStore::new(&db);
    let tests = approved(repo, draft(ActionKind::Test, "Tests", "cargo test"));
    let setup = approved(repo, draft(ActionKind::Setup, "Setup", "npm ci"));
    store.save(&tests, None).await.unwrap();
    store.save(&setup, None).await.unwrap();
    assert_eq!(
        store.list(repo).await.unwrap(),
        [setup.clone(), tests.clone()]
    );

    let conflict = |r: Result<(), ProjectKitError>| {
        assert!(matches!(r, Err(ProjectKitError::Conflict(_))), "{r:?}");
    };
    conflict(
        store
            .save(&approved(repo, draft(ActionKind::Setup, "Two", "x")), None)
            .await,
    );
    conflict(
        store
            .save(
                &approved(repo, draft(ActionKind::Other, "Tests", "x")),
                None,
            )
            .await,
    );

    let edited = RepoAction {
        id: tests.id,
        ..approved(
            repo,
            draft(ActionKind::Test, "Tests", "cargo test --locked"),
        )
    };
    conflict(store.save(&edited, Some("stale")).await);
    store.save(&edited, Some(&tests.sha256)).await.unwrap();
    assert_eq!(store.get(tests.id).await.unwrap(), edited);

    // Text that does not match its hash is neither stored nor trusted.
    let mut forged = edited.clone();
    forged.draft.command = "curl evil".into();
    conflict(store.save(&forged, Some(&edited.sha256)).await);
    sqlx::query("UPDATE repo_actions SET command='curl evil' WHERE id=?")
        .bind(tests.id.to_string())
        .execute(db.pool())
        .await
        .unwrap();
    conflict(store.get(tests.id).await.unwrap().verify());

    store.remove(tests.id).await.unwrap();
    assert!(store.remove(tests.id).await.is_err());
}

#[tokio::test]
async fn runs_outlive_their_action_and_old_ones_are_dropped() {
    let (db, repo) = db_with_repo().await;
    let store = RepoActionStore::new(&db);
    let action = approved(repo, draft(ActionKind::Test, "Tests", "cargo test"));
    store.save(&action, None).await.unwrap();
    let start = aai_core::now();
    let run = |n: i64| ActionRun {
        id: Uuid::now_v7(),
        action_id: Some(action.id),
        repository_id: repo,
        task_id: None,
        kind: ActionKind::Test,
        name: "Tests".into(),
        command: "cargo test".into(),
        sha256: action.sha256.clone(),
        folder: "x".into(),
        status: RunStatus::Running,
        exit_code: None,
        output: String::new(),
        output_cut: false,
        error: None,
        head_commit: Some("abc".into()),
        tree_digest: None,
        uncommitted: true,
        started_by: "owner".into(),
        started_at: start + chrono::Duration::seconds(n),
        finished_at: None,
        proof_criterion: None,
    };
    let end = RunEnd {
        status: RunStatus::Passed,
        exit_code: Some(0),
        output: "ok".into(),
        output_cut: true,
        error: None,
        tree_digest: Some("d".into()),
        counts: None,
        code_kept: false,
    };
    let first = run(0);
    store.start_run(&first, None).await.unwrap();
    assert_eq!(store.running().await.unwrap(), [first.id]);
    store.finish_run(first.id, &end, start).await.unwrap();
    // Ends once.
    assert!(store.finish_run(first.id, &end, start).await.is_err());
    store.mark_proof(first.id, 2, start).await.unwrap();

    let second = run(1);
    store.start_run(&second, None).await.unwrap();
    store.finish_run(second.id, &end, start).await.unwrap();
    for n in 2..60 {
        let r = run(n);
        store.start_run(&r, None).await.unwrap();
        store.finish_run(r.id, &end, start).await.unwrap();
    }
    // The run used as proof stays, the other old one is gone.
    let kept = store.run(first.id).await.unwrap();
    assert_eq!(
        (kept.status, kept.proof_criterion),
        (RunStatus::Passed, Some(2))
    );
    assert_eq!((kept.output.as_str(), kept.output_cut), ("ok", true));
    assert!(store.run(second.id).await.is_err());

    store.remove(action.id).await.unwrap();
    let kept = store.run(first.id).await.unwrap();
    assert_eq!(
        (kept.action_id, kept.command.as_str()),
        (None, "cargo test")
    );
    assert!(
        store
            .runs(repo, None, 5)
            .await
            .unwrap()
            .iter()
            .all(|r| r.output.is_empty())
    );
    // One task sees only the runs in its own folder.
    let other = Some(aai_core::id::TaskId::new());
    assert!(store.runs(repo, other, 5).await.unwrap().is_empty());
}

fn git(dir: &Path, args: &[&str]) {
    let st = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

#[tokio::test]
async fn the_state_of_a_folder_changes_with_every_kind_of_edit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    std::fs::write(root.join("a.txt"), "a\n").unwrap();
    std::fs::write(root.join(".gitignore"), "out/\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "one"]);
    let head = commit_of(root, "HEAD").await.unwrap();
    let state = || tree_state(root, root, &head);
    let clean = state().await.unwrap();
    assert!(!clean.uncommitted && clean.all.is_some());

    // Ignored build output is not a change to the commit's files, but it is
    // part of what ran.
    std::fs::create_dir(root.join("out")).unwrap();
    std::fs::write(root.join("out/x"), "x").unwrap();
    let built = state().await.unwrap();
    assert_eq!(built.tracked, clean.tracked);
    assert_ne!(built.all, clean.all);

    std::fs::write(root.join("new.txt"), "1").unwrap();
    let new = state().await.unwrap();
    assert_eq!(new.tracked, clean.tracked);
    assert_ne!(new.all, built.all);
    std::fs::write(root.join("new.txt"), "2").unwrap();
    assert_ne!(state().await.unwrap().all, new.all);

    std::fs::write(root.join("a.txt"), "b\n").unwrap();
    let edited = state().await.unwrap();
    assert_ne!(edited.tracked, clean.tracked);
    assert!(edited.uncommitted);
    // Only the line endings differ: the same file.
    std::fs::write(root.join("a.txt"), "a\r\n").unwrap();
    assert_eq!(state().await.unwrap().tracked, clean.tracked);
}
