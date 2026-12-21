//! Local git operations against real repositories in temp directories.

mod support;

use aai_git::GitError;
use aai_git::local::*;
use std::sync::{Arc, Mutex};
use support::{cli, ident, init_repo, write};

#[tokio::test]
async fn git_is_available() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(
        cli(tmp.path())
            .version()
            .await
            .unwrap()
            .starts_with("git version")
    );
    let missing = GitCli::new().with_program("definitely-not-git-xyz");
    assert!(matches!(
        missing.version().await,
        Err(GitError::GitUnavailable(_))
    ));
}

#[tokio::test]
async fn status_reports_every_kind_of_change() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("repo");
    let repo = init_repo(&cli(tmp.path()), &dir).await;

    let clean = repo.status().await.unwrap();
    assert!(clean.is_clean());
    assert_eq!(clean.branch.head.as_deref(), Some("main"));
    assert_eq!(
        clean.branch.oid.as_deref(),
        Some(repo.head_commit().await.unwrap().as_str())
    );

    write(&dir, "src/lib.rs", "pub fn one() -> u32 {\n    11\n}\n"); // modified, unstaged
    write(&dir, "notes with space.txt", "x\n"); // untracked
    write(&dir, "staged.rs", "fn s() {}\n");
    repo.add(&["staged.rs"]).await.unwrap(); // added, staged
    std::fs::rename(dir.join("README.md"), dir.join("READ ME.md")).unwrap();
    repo.add(&["README.md", "READ ME.md"]).await.unwrap(); // renamed, staged

    let s = repo.status().await.unwrap();
    assert!(!s.is_clean() && s.has_staged_changes());
    let find = |p: &str| {
        s.entries
            .iter()
            .find(|e| e.path == p)
            .unwrap_or_else(|| panic!("no entry for {p}: {:?}", s.entries))
    };
    assert_eq!(
        (find("src/lib.rs").index, find("src/lib.rs").worktree),
        (FileState::Unmodified, FileState::Modified)
    );
    assert_eq!(find("staged.rs").index, FileState::Added);
    assert_eq!(find("notes with space.txt").kind, EntryKind::Untracked);
    let renamed = find("READ ME.md");
    assert_eq!(
        (renamed.kind, renamed.orig_path.as_deref()),
        (EntryKind::Renamed, Some("README.md"))
    );
    assert_eq!(s.untracked(), vec!["notes with space.txt"]);
}

#[tokio::test]
async fn branches_create_switch_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("repo");
    let repo = init_repo(&cli(tmp.path()), &dir).await;

    repo.create_branch("feature/a", None).await.unwrap();
    assert_eq!(
        repo.current_branch().await.unwrap().as_deref(),
        Some("main"),
        "create_branch does not switch"
    );
    repo.create_and_switch("feature/b", Some("main"))
        .await
        .unwrap();
    assert_eq!(
        repo.current_branch().await.unwrap().as_deref(),
        Some("feature/b")
    );
    assert!(repo.branch_exists("feature/a").await.unwrap());
    assert!(!repo.branch_exists("nope").await.unwrap());

    let names: Vec<(String, bool)> = repo
        .branches()
        .await
        .unwrap()
        .into_iter()
        .map(|b| (b.name, b.is_current))
        .collect();
    assert_eq!(
        names,
        vec![
            ("feature/a".to_string(), false),
            ("feature/b".to_string(), true),
            ("main".to_string(), false)
        ]
    );

    repo.switch("main").await.unwrap();
    repo.delete_branch("feature/a", false).await.unwrap();
    assert!(!repo.branch_exists("feature/a").await.unwrap());

    // Unmerged work is not deleted without force.
    repo.switch("feature/b").await.unwrap();
    write(&dir, "b.txt", "b\n");
    repo.add_all().await.unwrap();
    repo.commit("b", &ident("Ada")).await.unwrap();
    repo.switch("main").await.unwrap();
    assert!(matches!(
        repo.delete_branch("feature/b", false).await,
        Err(GitError::Command { .. })
    ));
    repo.delete_branch("feature/b", true).await.unwrap();

    // Names that git would parse as options are rejected before git runs.
    assert!(matches!(
        repo.create_branch("--force", None).await,
        Err(GitError::Invalid(_))
    ));
    assert!(matches!(repo.switch("-").await, Err(GitError::Invalid(_))));

    // Detached HEAD has no current branch.
    let head = repo.head_commit().await.unwrap();
    std::fs::write(dir.join(".git/HEAD"), format!("{head}\n")).unwrap();
    assert_eq!(repo.current_branch().await.unwrap(), None);
    assert_eq!(repo.status().await.unwrap().branch.head, None);
}

#[tokio::test]
async fn commits_carry_the_employee_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("repo");
    let repo = init_repo(&cli(tmp.path()), &dir).await;

    let ada = Identity::no_reply("Ada Lovelace", "emp-123", "employees.americanai.invalid");
    assert_eq!(
        ada.email,
        "ada-lovelace+emp-123@employees.americanai.invalid"
    );
    write(&dir, "src/ada.rs", "pub fn ada() {}\n");
    repo.add(&["src/ada.rs"]).await.unwrap();
    let sha = repo
        .commit("Add ada module\n\nTask: T-1", &ada)
        .await
        .unwrap();
    assert_eq!(sha.len(), 40);

    let log = repo.log("HEAD", 10).await.unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].id, sha);
    assert_eq!(
        (log[0].author_name.as_str(), log[0].author_email.as_str()),
        ("Ada Lovelace", ada.email.as_str())
    );
    assert_eq!(
        (log[0].subject.as_str(), log[0].body.as_str()),
        ("Add ada module", "Task: T-1")
    );
    assert_eq!(log[0].parents, vec![log[1].id.clone()]);
    assert_eq!(log[1].author_name, "Test Owner");

    // Nothing staged / empty message / bad identity are refused up front.
    assert!(
        matches!(repo.commit("again", &ada).await, Err(GitError::Invalid(m)) if m.contains("nothing staged"))
    );
    write(&dir, "x.txt", "x\n");
    repo.add_all().await.unwrap();
    assert!(matches!(
        repo.commit("  ", &ada).await,
        Err(GitError::Invalid(_))
    ));
    assert!(matches!(
        repo.commit("m", &Identity::new("Eve <eve@x>", "e@x")).await,
        Err(GitError::Invalid(_))
    ));
    repo.unstage(&["x.txt"]).await.unwrap();
    assert!(!repo.status().await.unwrap().has_staged_changes());
}

#[tokio::test]
async fn diff_stat_patch_and_size_cap() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("repo");
    let repo = init_repo(&cli(tmp.path()), &dir).await;

    write(
        &dir,
        "src/lib.rs",
        "pub fn one() -> u32 {\n    100\n}\npub fn two() {}\n",
    );
    write(&dir, "data.bin", "\u{0}\u{1}\u{2}binary\u{0}");
    repo.add_all().await.unwrap();

    assert!(
        repo.diff(&DiffTarget::WorkingTree, &DiffOptions::default())
            .await
            .unwrap()
            .stat
            .is_empty(),
        "everything is staged"
    );
    let d = repo
        .diff(&DiffTarget::Staged, &DiffOptions::default())
        .await
        .unwrap();
    assert_eq!(d.files_changed(), 2);
    let lib = d.stat.iter().find(|s| s.path == "src/lib.rs").unwrap();
    assert_eq!((lib.added, lib.deleted, lib.binary), (2, 1, false));
    assert!(d.stat.iter().find(|s| s.path == "data.bin").unwrap().binary);
    assert!(d.patch.contains("+    100") && d.patch.contains("-    1") && !d.patch_truncated);

    let parsed = parse_patch(&d.patch);
    let lib = parsed.iter().find(|f| f.path == "src/lib.rs").unwrap();
    assert_eq!(
        lib.added_lines,
        vec![
            (2, "    100".to_string()),
            (4, "pub fn two() {}".to_string())
        ]
    );

    // A large change is cut at the cap; the stat stays complete.
    write(&dir, "big.txt", &"line of text that repeats\n".repeat(5000));
    repo.add_all().await.unwrap();
    let capped = repo
        .diff(
            &DiffTarget::Staged,
            &DiffOptions {
                max_patch_bytes: 2000,
                ..DiffOptions::default()
            },
        )
        .await
        .unwrap();
    assert!(capped.patch_truncated);
    assert_eq!(capped.patch.len(), 2000);
    assert_eq!(
        capped
            .stat
            .iter()
            .find(|s| s.path == "big.txt")
            .unwrap()
            .added,
        5000
    );

    let stat_only = repo
        .diff(
            &DiffTarget::Staged,
            &DiffOptions {
                stat_only: true,
                ..DiffOptions::default()
            },
        )
        .await
        .unwrap();
    assert!(stat_only.patch.is_empty() && stat_only.files_changed() == 3);
    let limited = repo
        .diff(
            &DiffTarget::Staged,
            &DiffOptions {
                paths: vec!["src".into()],
                ..DiffOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(limited.files_changed(), 1);
}

#[tokio::test]
async fn changed_files_are_relative_to_the_merge_base() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("repo");
    let repo = init_repo(&cli(tmp.path()), &dir).await;

    repo.create_and_switch("feature", None).await.unwrap();
    write(&dir, "feature.rs", "fn f() {}\n");
    std::fs::rename(dir.join("README.md"), dir.join("GUIDE.md")).unwrap();
    repo.add_all().await.unwrap();
    repo.commit("feature work", &ident("Ada")).await.unwrap();

    // main moves on independently; that must not show up as a change of `feature`.
    repo.switch("main").await.unwrap();
    write(&dir, "main-only.txt", "m\n");
    repo.add_all().await.unwrap();
    repo.commit("main work", &ident("Grace")).await.unwrap();

    let mut changed = repo.changed_files("main", "feature").await.unwrap();
    changed.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(changed.len(), 2, "{changed:?}");
    assert_eq!(
        (
            changed[0].path.as_str(),
            changed[0].kind,
            changed[0].old_path.as_deref()
        ),
        ("GUIDE.md", ChangeKind::Renamed, Some("README.md"))
    );
    assert_eq!(
        (changed[1].path.as_str(), changed[1].kind),
        ("feature.rs", ChangeKind::Added)
    );

    let base = repo.merge_base("main", "feature").await.unwrap().unwrap();
    assert_eq!(repo.log("main", 10).await.unwrap()[1].id, base);
    assert!(matches!(
        repo.rev_parse("no-such-ref").await,
        Err(GitError::Command { .. })
    ));
}

#[tokio::test]
async fn merge_fast_forward_merge_commit_and_up_to_date() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("repo");
    let repo = init_repo(&cli(tmp.path()), &dir).await;

    repo.create_and_switch("a", None).await.unwrap();
    write(&dir, "a.txt", "a\n");
    repo.add_all().await.unwrap();
    let a = repo.commit("a", &ident("Ada")).await.unwrap();
    repo.switch("main").await.unwrap();

    assert_eq!(
        repo.merge("a", &MergeOptions::default()).await.unwrap(),
        MergeOutcome::FastForward { head: a }
    );
    assert_eq!(
        repo.merge("a", &MergeOptions::default()).await.unwrap(),
        MergeOutcome::AlreadyUpToDate
    );

    repo.create_and_switch("b", None).await.unwrap();
    write(&dir, "b.txt", "b\n");
    repo.add_all().await.unwrap();
    repo.commit("b", &ident("Ada")).await.unwrap();
    repo.switch("main").await.unwrap();
    let opts = MergeOptions {
        no_ff: true,
        message: Some("Merge b".into()),
        identity: Some(ident("Merge Bot")),
        ..MergeOptions::default()
    };
    let MergeOutcome::Merged { commit } = repo.merge("b", &opts).await.unwrap() else {
        panic!("expected a merge commit")
    };
    let top = &repo.log("HEAD", 1).await.unwrap()[0];
    assert_eq!(
        (
            top.id.as_str(),
            top.parents.len(),
            top.author_name.as_str(),
            top.subject.as_str()
        ),
        (commit.as_str(), 2, "Merge Bot", "Merge b")
    );
}

/// Two branches change the same line. Returns the repo on `main` with `ours` merged.
async fn conflicting(tmp: &std::path::Path) -> (Repo, std::path::PathBuf) {
    let dir = tmp.join("repo");
    let repo = init_repo(&cli(tmp), &dir).await;
    for (branch, value, extra) in [("ours", "111", "ours.txt"), ("theirs", "222", "theirs.txt")] {
        repo.create_and_switch(branch, Some("main")).await.unwrap();
        write(
            &dir,
            "src/lib.rs",
            &format!("pub fn one() -> u32 {{\n    {value}\n}}\n"),
        );
        write(&dir, extra, "x\n");
        repo.add_all().await.unwrap();
        repo.commit(&format!("{branch} change"), &ident("Ada"))
            .await
            .unwrap();
    }
    repo.switch("main").await.unwrap();
    repo.merge("ours", &MergeOptions::default()).await.unwrap();
    (repo, dir)
}

#[tokio::test]
async fn merge_conflicts_are_reported_and_rolled_back() {
    let tmp = tempfile::tempdir().unwrap();
    let (repo, dir) = conflicting(tmp.path()).await;
    let before = repo.head_commit().await.unwrap();

    let outcome = repo
        .merge("theirs", &MergeOptions::default())
        .await
        .unwrap();
    assert_eq!(
        outcome,
        MergeOutcome::Conflicted {
            files: vec!["src/lib.rs".into()],
            aborted: true
        }
    );
    // No half-merge is left behind.
    assert!(repo.status().await.unwrap().is_clean());
    assert_eq!(repo.head_commit().await.unwrap(), before);
    assert!(!dir.join(".git/MERGE_HEAD").exists());
    assert!(!dir.join("theirs.txt").exists());

    // Opting out of the rollback leaves the conflict visible in status.
    let left = repo
        .merge(
            "theirs",
            &MergeOptions {
                abort_on_conflict: false,
                ..MergeOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        left,
        MergeOutcome::Conflicted {
            files: vec!["src/lib.rs".into()],
            aborted: false
        }
    );
    let status = repo.status().await.unwrap();
    assert_eq!(status.conflicted(), vec!["src/lib.rs"]);
    assert!(dir.join(".git/MERGE_HEAD").exists());
    assert_eq!(
        repo.head_commit().await.unwrap(),
        before,
        "nothing was committed"
    );
}

#[tokio::test]
async fn rebase_conflict_is_aborted_and_clean_rebase_works() {
    let tmp = tempfile::tempdir().unwrap();
    let (repo, dir) = conflicting(tmp.path()).await;

    repo.switch("theirs").await.unwrap();
    let before = repo.head_commit().await.unwrap();
    assert_eq!(
        repo.rebase("main", &ident("Ada")).await.unwrap(),
        RebaseOutcome::Conflicted {
            files: vec!["src/lib.rs".into()]
        }
    );
    assert_eq!(repo.head_commit().await.unwrap(), before);
    assert!(repo.status().await.unwrap().is_clean());
    assert!(!dir.join(".git/rebase-merge").exists() && !dir.join(".git/rebase-apply").exists());

    repo.create_and_switch("clean", Some("ours~1"))
        .await
        .unwrap();
    write(&dir, "clean.txt", "c\n");
    repo.add_all().await.unwrap();
    repo.commit("clean", &ident("Ada")).await.unwrap();
    assert!(matches!(
        repo.rebase("main", &ident("Ada")).await.unwrap(),
        RebaseOutcome::Rebased { .. }
    ));
    assert_eq!(
        repo.merge_base("main", "clean").await.unwrap().unwrap(),
        repo.rev_parse("main").await.unwrap()
    );
    assert_eq!(
        repo.rebase("main", &ident("Ada")).await.unwrap(),
        RebaseOutcome::UpToDate
    );
}

#[tokio::test]
async fn clone_fetch_and_push_never_force_by_default() {
    let tmp = tempfile::tempdir().unwrap();
    let git = cli(tmp.path());
    let origin = tmp.path().join("origin.git");
    git.init_bare(&origin, "main").await.unwrap();
    let seed_dir = tmp.path().join("seed");
    let seed = init_repo(&git, &seed_dir).await;
    seed.add_remote("origin", &origin.to_string_lossy())
        .await
        .unwrap();
    seed.push(
        "origin",
        "main",
        &PushOptions {
            set_upstream: true,
            ..PushOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        seed.status().await.unwrap().branch.upstream.as_deref(),
        Some("origin/main")
    );

    // A second clone pushes first...
    let other_dir = tmp.path().join("other");
    let other = git
        .clone_repo(
            &origin.to_string_lossy(),
            &other_dir,
            &CloneOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        other.remote_url("origin").await.unwrap().as_deref(),
        Some(origin.to_string_lossy().as_ref())
    );
    write(&other_dir, "other.txt", "o\n");
    other.add_all().await.unwrap();
    other.commit("other", &ident("Grace")).await.unwrap();
    other
        .push("origin", "main", &PushOptions::default())
        .await
        .unwrap();

    // ...so the first clone's divergent push is rejected, not forced.
    write(&seed_dir, "seed.txt", "s\n");
    seed.add_all().await.unwrap();
    let local = seed.commit("seed", &ident("Ada")).await.unwrap();
    assert!(matches!(
        seed.push("origin", "main", &PushOptions::default()).await,
        Err(GitError::PushRejected(_))
    ));

    // Fetch shows the divergence.
    seed.fetch("origin", None).await.unwrap();
    let st = seed.status().await.unwrap();
    assert_eq!((st.branch.ahead, st.branch.behind), (1, 1));

    // Only the explicit flag overwrites (with lease, after the fetch).
    seed.push(
        "origin",
        "main",
        &PushOptions {
            force: true,
            ..PushOptions::default()
        },
    )
    .await
    .unwrap();
    other.fetch("origin", None).await.unwrap();
    assert_eq!(other.rev_parse("origin/main").await.unwrap(), local);

    // Shallow single-branch clone.
    let shallow = git
        .clone_repo(
            &format!(
                "file:///{}",
                origin
                    .to_string_lossy()
                    .replace('\\', "/")
                    .trim_start_matches('/')
            ),
            &tmp.path().join("shallow"),
            &CloneOptions {
                branch: Some("main".into()),
                depth: Some(1),
                auth: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(shallow.log("HEAD", 10).await.unwrap().len(), 1);
}

#[tokio::test]
async fn credentials_stay_out_of_urls_config_and_errors() {
    use axum::http::HeaderMap;
    // A server that records what git sends, asks for credentials and then refuses access.
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen2 = seen.clone();
    let app = axum::Router::new().fallback(move |headers: HeaderMap| {
        let seen = seen2.clone();
        async move {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string();
            seen.lock().unwrap().push(auth.clone());
            if auth.is_empty() {
                (
                    axum::http::StatusCode::UNAUTHORIZED,
                    [("www-authenticate", "Basic realm=\"git\"")],
                    "credentials required",
                )
            } else {
                (
                    axum::http::StatusCode::FORBIDDEN,
                    [("x-denied", "1")],
                    "access denied",
                )
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("repo");
    let git = cli(tmp.path()).with_timeout(std::time::Duration::from_secs(30));
    let repo = init_repo(&git, &dir).await;
    let token = "ghp_SuperSecretTokenValue1234567890abcdef";

    // Credentials embedded in a URL are refused outright.
    let with_creds = format!("http://x-access-token:{token}@{addr}/acme/widgets.git");
    assert!(matches!(
        repo.add_remote("origin", &with_creds).await,
        Err(GitError::Invalid(_))
    ));
    assert!(matches!(
        git.clone_repo(&with_creds, &tmp.path().join("c"), &CloneOptions::default())
            .await,
        Err(GitError::Invalid(_))
    ));

    repo.add_remote("origin", &format!("http://{addr}/acme/widgets.git"))
        .await
        .unwrap();
    let auth = GitAuth::token(format!("http://{addr}/"), token);
    let err = repo.fetch("origin", Some(&auth)).await.unwrap_err();

    // The server received the credential (through the one-shot helper)...
    let basic = {
        let sent = seen.lock().unwrap().clone();
        assert!(!sent.is_empty(), "git never contacted the server: {err}");
        let basic = sent
            .iter()
            .find_map(|a| a.strip_prefix("Basic "))
            .unwrap_or_else(|| panic!("no credential was sent: {sent:?}"))
            .to_string();
        assert_eq!(
            basic,
            aai_git_base64(format!("x-access-token:{token}").as_bytes())
        );
        basic
    };
    // ...and it appears nowhere else.
    let shown = format!("{err} {err:?}");
    assert!(matches!(err, GitError::Command { .. }), "{shown}");
    assert!(
        !shown.contains(token) && !shown.contains(&basic),
        "error leaks the credential: {shown}"
    );
    let config = std::fs::read_to_string(dir.join(".git/config")).unwrap();
    assert!(
        !config.contains(token)
            && !config.contains(&basic)
            && !config.to_lowercase().contains("extraheader"),
        "{config}"
    );
    assert!(!format!("{auth:?}").contains(token));
    // The one-shot credential file is gone once the command has finished.
    for entry in std::fs::read_dir(std::env::temp_dir()).unwrap().flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("aai-git-cred-")
        {
            let left = std::fs::read_to_string(entry.path()).unwrap_or_default();
            assert!(!left.contains(token), "credential file left behind");
        }
    }

    // The header is scoped: a different host prefix means it is not sent here.
    seen.lock().unwrap().clear();
    let elsewhere = GitAuth::token("http://127.0.0.1:9/", token);
    assert!(repo.fetch("origin", Some(&elsewhere)).await.is_err());
    assert!(
        seen.lock().unwrap().iter().all(String::is_empty),
        "token sent to a host it was not scoped to"
    );
}

#[tokio::test]
async fn commands_time_out_and_fail_with_structure() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("repo");
    let repo = init_repo(&cli(tmp.path()), &dir).await;
    match repo.switch("does-not-exist").await {
        Err(GitError::Command {
            command,
            code,
            stderr,
        }) => {
            assert!(command.starts_with("switch"));
            assert!(code.is_some_and(|c| c != 0));
            assert!(stderr.contains("does-not-exist"), "{stderr}");
        }
        other => panic!("expected a command error, got {other:?}"),
    }
    assert!(matches!(
        cli(tmp.path()).open(&tmp.path().join("missing")).await,
        Err(GitError::NotFound { .. })
    ));
    let not_a_repo = tmp.path().join("plain");
    std::fs::create_dir_all(&not_a_repo).unwrap();
    assert!(matches!(
        cli(tmp.path())
            .with_env("GIT_CEILING_DIRECTORIES", tmp.path())
            .open(&not_a_repo)
            .await,
        Err(GitError::Command { .. })
    ));
}

/// Standard base64, for checking the Basic credential git sent.
fn aai_git_base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in input.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// ssh addresses are refused before git runs, with words the app can show.
#[tokio::test]
async fn ssh_remotes_are_refused_when_added_or_cloned() {
    let tmp = tempfile::tempdir().unwrap();
    let git = cli(tmp.path());
    let repo = init_repo(&git, &tmp.path().join("repo")).await;
    for url in [
        "git@github.com:acme/widgets.git",
        "ssh://git@github.com/acme/widgets.git",
    ] {
        let added = repo.add_remote("upstream", url).await.unwrap_err();
        assert!(added.to_string().contains(SSH_REMOTE_REFUSED), "{added}");
        let cloned = git
            .clone_repo(url, &tmp.path().join("c"), &CloneOptions::default())
            .await
            .unwrap_err();
        assert!(cloned.to_string().contains(SSH_REMOTE_REFUSED), "{cloned}");
        assert!(!tmp.path().join("c").exists());
    }
    assert_eq!(repo.remote_url("upstream").await.unwrap(), None);
    // A local folder is still a fine remote, also on a Windows drive.
    let origin = tmp.path().join("origin.git");
    std::fs::create_dir_all(&origin).unwrap();
    repo.add_remote("origin", &origin.to_string_lossy())
        .await
        .unwrap();
}

#[tokio::test]
async fn files_leave_the_history_and_the_history_moves_without_touching_the_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("repo");
    let repo = init_repo(&cli(tmp.path()), &dir).await;
    let start = repo.head_commit().await.unwrap();
    write(&dir, "a[1].txt", "one\r\n");
    write(&dir, "a1.txt", "other");
    repo.add_all().await.unwrap();
    // The name is literal: `a[1].txt` as a pattern would match `a1.txt`.
    repo.forget(&["a[1].txt", "never-there.txt"]).await.unwrap();
    repo.commit("a1 only", &ident("Ada")).await.unwrap();
    let names = async |c: &str| -> Vec<String> {
        let tree = repo.ls_tree(c).await.unwrap();
        tree.into_iter().map(|e| e.path).collect()
    };
    let now = names("HEAD").await;
    assert!(now.contains(&"a1.txt".into()) && !now.contains(&"a[1].txt".into()));
    assert!(dir.join("a[1].txt").is_file());

    let id = repo
        .ls_tree("HEAD")
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.path == "a1.txt")
        .unwrap()
        .id;
    assert_eq!(repo.blob(&id, 100).await.unwrap(), b"other");
    assert!(repo.blob(&id, 2).await.is_err(), "too large");

    repo.reset_to(&start).await.unwrap();
    assert_eq!(repo.head_commit().await.unwrap(), start);
    assert!(dir.join("a1.txt").is_file());
    assert!(repo.reset_to("--hard").await.is_err());
}

#[cfg(windows)]
#[tokio::test]
async fn files_behind_a_junction_that_leads_out_are_not_staged() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("repo");
    let repo = init_repo(&cli(tmp.path()), &dir).await;
    let outside = tmp.path().join("outside");
    write(&outside, "private.txt", "private");
    write(&dir, "docs/real.txt", "mine");
    let out = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(dir.join("docs").join("linked"))
        .arg(&outside)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let staged = async || {
        let entries = repo.status().await.unwrap().entries;
        let mut paths: Vec<_> = entries.into_iter().filter(|e| e.is_staged()).collect();
        paths.sort_by(|a, b| a.path.cmp(&b.path));
        paths.into_iter().map(|e| e.path).collect::<Vec<_>>()
    };
    // Plain `git add --all` takes them: the reason for this function.
    repo.add_all().await.unwrap();
    assert!(staged().await.contains(&"docs/linked/private.txt".into()));

    assert_eq!(repo.add_all_inside().await.unwrap(), ["docs/linked"]);
    assert_eq!(staged().await, ["docs/real.txt"]);
    assert!(outside.join("private.txt").is_file());
}
