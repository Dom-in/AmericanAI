//! Unauthenticated commands and repository config: what `-c` cannot switch
//! off (filters, `core.sshCommand`) is refused, and nothing is ever signed.

mod support;

use aai_git::GitError;
use aai_git::local::*;
use std::path::Path;
use support::{cli, ident, init_repo, write};

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// A `git` without this crate's hardening, isolated from machine config like `cli()`.
fn raw(tmp: &Path, dir: &Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", tmp.join("no-global-gitconfig"))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Probe")
        .env("GIT_AUTHOR_EMAIL", "probe@example.invalid")
        .env("GIT_COMMITTER_NAME", "Probe")
        .env("GIT_COMMITTER_EMAIL", "probe@example.invalid")
        .output()
        .expect("git runs")
}

fn raw_ok(tmp: &Path, dir: &Path, args: &[&str]) {
    let out = raw(tmp, dir, args);
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn refused(err: GitError, key: &str) {
    assert!(matches!(err, GitError::Invalid(_)), "{err}");
    assert!(err.to_string().contains(key), "{key} not named: {err}");
}

#[tokio::test]
async fn unauthenticated_commands_refuse_what_they_would_run() {
    let tmp = tempfile::tempdir().unwrap();
    let git = cli(tmp.path());
    let dir = tmp.path().join("repo");
    let repo = init_repo(&git, &dir).await;
    let origin = tmp.path().join("origin.git");
    git.init_bare(&origin, "main").await.unwrap();
    repo.add_remote("origin", &origin.to_string_lossy())
        .await
        .unwrap();
    let marker = tmp.path().join("ran.txt");
    let m = slash(&marker);

    // A clean filter planted in the local config and wired by an attribute.
    write(&dir, ".gitattributes", "*.txt filter=evil\n");
    raw_ok(
        tmp.path(),
        &dir,
        &[
            "config",
            "filter.evil.clean",
            &format!("sh -c 'echo clean >> {m}; cat'"),
        ],
    );
    write(&dir, "a.txt", "a\n");
    raw_ok(tmp.path(), &dir, &["add", "a.txt"]);
    assert!(marker.exists(), "test setup: the filter did not run");
    raw_ok(tmp.path(), &dir, &["reset", "-q"]);
    std::fs::remove_file(&marker).unwrap();

    refused(repo.status().await.unwrap_err(), "filter.evil.clean");
    refused(repo.add_all().await.unwrap_err(), "filter.evil.clean");
    // Reading history runs no filter and is unaffected.
    assert!(!repo.log("HEAD", 5).await.unwrap().is_empty());
    // Fetching runs no filter either.
    repo.fetch("origin", None).await.unwrap();
    assert!(
        !marker.exists(),
        "the filter ran: {:?}",
        std::fs::read(&marker)
    );
    raw_ok(
        tmp.path(),
        &dir,
        &["config", "--unset", "filter.evil.clean"],
    );

    // An ssh command: refused for transport, harmless for local work.
    raw_ok(
        tmp.path(),
        &dir,
        &[
            "config",
            "core.sshCommand",
            &format!("sh -c 'echo ssh >> {m}'"),
        ],
    );
    refused(
        repo.fetch("origin", None).await.unwrap_err(),
        "core.sshcommand",
    );
    refused(
        repo.push("origin", "main", &PushOptions::default())
            .await
            .unwrap_err(),
        "core.sshcommand",
    );
    repo.status().await.unwrap();
    assert!(!marker.exists());
}

#[tokio::test]
async fn commits_are_never_signed() {
    let tmp = tempfile::tempdir().unwrap();
    let git = cli(tmp.path());
    let dir = tmp.path().join("repo");
    let repo = init_repo(&git, &dir).await;
    let marker = tmp.path().join("gpg-ran.txt");
    let script = tmp.path().join("fake-gpg.sh");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho gpg >> '{}'\nexit 1\n", slash(&marker)),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    raw_ok(tmp.path(), &dir, &["config", "commit.gpgSign", "true"]);
    raw_ok(
        tmp.path(),
        &dir,
        &["config", "gpg.program", &slash(&script)],
    );
    let plain = raw(
        tmp.path(),
        &dir,
        &["commit", "--allow-empty", "-q", "-m", "p"],
    );
    assert!(!plain.status.success(), "test setup: signing did not fail");
    assert!(marker.exists(), "test setup: gpg.program did not run");
    std::fs::remove_file(&marker).unwrap();

    write(&dir, "b.rs", "pub fn b() {}\n");
    repo.add_all().await.unwrap();
    repo.commit("b", &ident("Ada")).await.unwrap();
    repo.create_and_switch("side", None).await.unwrap();
    write(&dir, "c.rs", "pub fn c() {}\n");
    repo.add_all().await.unwrap();
    repo.commit("c", &ident("Ada")).await.unwrap();
    repo.switch("main").await.unwrap();
    repo.merge(
        "side",
        &MergeOptions {
            no_ff: true,
            identity: Some(ident("Ada")),
            ..MergeOptions::default()
        },
    )
    .await
    .unwrap();
    raw_ok(tmp.path(), &dir, &["config", "log.showSignature", "true"]);
    repo.log("HEAD", 5).await.unwrap();
    assert!(!marker.exists(), "gpg.program ran");
}
