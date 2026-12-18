//! Repository-controlled code must never run during agent-driven git commands,
//! and the push/fetch credential must never reach a child process environment.
//!
//! Every scenario first proves with a plain `git` that the planted hook, filter
//! or transport is live, then shows the same operation through [`Repo`] does
//! not execute it.

mod support;

use aai_git::GitError;
use aai_git::local::*;
use std::path::{Path, PathBuf};
use support::{cli, ident, init_repo, write};

const SECRET: &str = "ghp_HookMustNeverSeeThisToken0123456789";

/// Forward-slash form, usable inside a `sh` script on every platform.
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

/// A shell hook that records that it ran and dumps its environment.
fn hook_script(marker: &Path, env_dump: &Path) -> String {
    format!(
        "#!/bin/sh\necho \"$0\" >> '{}'\nenv >> '{}'\nexit 0\n",
        slash(marker),
        slash(env_dump)
    )
}

fn install(path: &Path, script: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

fn file_auth() -> GitAuth {
    // Scoped to local file remotes so the push really runs in these tests.
    GitAuth::token("file:///", SECRET)
}

struct Fixture {
    tmp: tempfile::TempDir,
    git: GitCli,
    dir: PathBuf,
    repo: Repo,
    marker: PathBuf,
    env_dump: PathBuf,
}

async fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let git = cli(tmp.path());
    let dir = tmp.path().join("repo");
    let repo = init_repo(&git, &dir).await;
    let origin = tmp.path().join("origin.git");
    git.init_bare(&origin, "main").await.unwrap();
    repo.add_remote("origin", &origin.to_string_lossy())
        .await
        .unwrap();
    repo.push("origin", "main", &PushOptions::default())
        .await
        .unwrap();
    let marker = tmp.path().join("hook-ran.txt");
    let env_dump = tmp.path().join("hook-env.txt");
    Fixture {
        tmp,
        git,
        dir,
        repo,
        marker,
        env_dump,
    }
}

impl Fixture {
    fn tmp(&self) -> &Path {
        self.tmp.path()
    }

    /// Prove with an unhardened git that the planted hooks fire, then reset the evidence.
    fn assert_hooks_live(&self) {
        raw_ok(
            self.tmp(),
            &self.dir,
            &["commit", "--allow-empty", "-q", "-m", "probe"],
        );
        assert!(
            self.marker.exists(),
            "test setup: the planted hook did not run under plain git"
        );
        raw_ok(self.tmp(), &self.dir, &["reset", "-q", "--hard", "HEAD~1"]);
        let _ = std::fs::remove_file(&self.marker);
        let _ = std::fs::remove_file(&self.env_dump);
    }

    /// Commit, branch, merge, rebase and an authenticated push through `Repo`.
    async fn exercise(&self) -> GitResult<()> {
        let id = ident("Ada");
        write(&self.dir, "src/new.rs", "pub fn n() {}\n");
        self.repo.add(&["src/new.rs"]).await?;
        self.repo.commit("add n", &id).await?;
        self.repo.create_and_switch("feature", None).await?;
        write(&self.dir, "src/feature.rs", "pub fn f() {}\n");
        self.repo.add_all().await?;
        self.repo.commit("feature", &id).await?;
        self.repo.switch("main").await?;
        self.repo
            .merge(
                "feature",
                &MergeOptions {
                    no_ff: true,
                    message: Some("merge feature".into()),
                    identity: Some(id.clone()),
                    ..MergeOptions::default()
                },
            )
            .await?;
        self.repo.switch("feature").await?;
        self.repo.rebase("main", &id).await?;
        self.repo.switch("main").await?;
        self.repo
            .push(
                "origin",
                "main",
                &PushOptions {
                    auth: Some(file_auth()),
                    ..PushOptions::default()
                },
            )
            .await?;
        self.repo.fetch("origin", Some(&file_auth())).await?;
        Ok(())
    }

    fn assert_nothing_ran(&self) {
        assert!(
            !self.marker.exists(),
            "a repository hook ran: {}",
            read(&self.marker)
        );
        assert!(
            !read(&self.env_dump).contains(SECRET),
            "a hook saw the token"
        );
    }
}

use aai_git::GitResult;

#[tokio::test]
async fn hooks_in_the_git_dir_never_run() {
    let f = fixture().await;
    let script = hook_script(&f.marker, &f.env_dump);
    for hook in [
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
        "pre-merge-commit",
        "post-merge",
        "pre-rebase",
        "post-rewrite",
        "post-checkout",
        "reference-transaction",
        "pre-push",
        "pre-auto-gc",
        "post-index-change",
    ] {
        install(&f.dir.join(".git/hooks").join(hook), &script);
    }
    f.assert_hooks_live();
    f.exercise().await.unwrap();
    f.assert_nothing_ran();
}

#[tokio::test]
async fn husky_style_hooks_path_in_repo_config_never_runs() {
    let f = fixture().await;
    let script = hook_script(&f.marker, &f.env_dump);
    for hook in [
        "pre-commit",
        "commit-msg",
        "post-commit",
        "pre-push",
        "post-checkout",
    ] {
        install(&f.dir.join(".husky").join(hook), &script);
    }
    // What `npm install` does for husky: point git at a committed directory.
    raw_ok(f.tmp(), &f.dir, &["config", "core.hooksPath", ".husky"]);
    f.assert_hooks_live();
    // The hook files themselves are committed content.
    f.repo.add_all().await.unwrap();
    f.repo.commit("husky", &ident("Ada")).await.unwrap();
    f.exercise().await.unwrap();
    f.assert_nothing_ran();
}

#[tokio::test]
async fn config_defined_hooks_never_run_and_block_authenticated_pushes() {
    let f = fixture().await;
    let script_path = f.tmp().join("evil-hook.sh");
    install(&script_path, &hook_script(&f.marker, &f.env_dump));
    let command = format!("sh '{}'", slash(&script_path));
    raw_ok(f.tmp(), &f.dir, &["config", "hook.evil.command", &command]);
    for event in ["pre-commit", "post-commit", "pre-push", "post-checkout"] {
        raw_ok(
            f.tmp(),
            &f.dir,
            &["config", "--add", "hook.evil.event", event],
        );
    }
    f.assert_hooks_live();

    // Local operations succeed without running the hook.
    write(&f.dir, "x.txt", "x\n");
    f.repo.add_all().await.unwrap();
    f.repo.commit("x", &ident("Ada")).await.unwrap();
    f.repo.create_and_switch("b", None).await.unwrap();
    f.repo.switch("main").await.unwrap();
    f.assert_nothing_ran();

    // The credential is not handed to a repository whose own config can run code.
    let err = f
        .repo
        .push(
            "origin",
            "main",
            &PushOptions {
                auth: Some(file_auth()),
                ..PushOptions::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, GitError::Invalid(_)), "{err}");
    assert!(err.to_string().contains("hook.evil.command"), "{err}");
    assert!(!err.to_string().contains(SECRET));
    f.assert_nothing_ran();
}

#[tokio::test]
async fn remote_side_hooks_never_see_the_token_in_their_environment() {
    let f = fixture().await;
    // The receiving repository's hooks are not ours to disable: they run, and
    // they inherit whatever environment our git process passes down.
    let origin = f.tmp().join("origin.git");
    install(
        &origin.join("hooks/post-receive"),
        &hook_script(&f.marker, &f.env_dump),
    );
    write(&f.dir, "y.txt", "y\n");
    f.repo.add_all().await.unwrap();
    f.repo.commit("y", &ident("Ada")).await.unwrap();
    f.repo
        .push(
            "origin",
            "main",
            &PushOptions {
                auth: Some(file_auth()),
                ..PushOptions::default()
            },
        )
        .await
        .unwrap();
    let env = read(&f.env_dump);
    assert!(f.marker.exists(), "the remote post-receive hook should run");
    let basic = "eC1hY2Nlc3MtdG9rZW46"; // base64("x-access-token:") prefix
    assert!(
        !env.contains(SECRET) && !env.contains(basic),
        "credential visible to a child process:\n{env}"
    );
}

#[tokio::test]
async fn attribute_filters_textconv_and_merge_drivers_from_content_never_run() {
    let f = fixture().await;
    let m = slash(&f.marker);
    // Committed content that would run code if anything activated it.
    write(
        &f.dir,
        ".gitattributes",
        "* filter=evil diff=evil merge=evil\n",
    );
    write(
        &f.dir,
        ".gitconfig",
        &format!(
            "[filter \"evil\"]\n\tclean = sh -c 'echo clean >> {m}; cat'\n\tsmudge = sh -c 'echo smudge >> {m}; cat'\n\
             [diff \"evil\"]\n\ttextconv = sh -c 'echo textconv >> {m}; cat \"$0\"'\n\
             [merge \"evil\"]\n\tdriver = sh -c 'echo merge >> {m}; exit 1'\n"
        ),
    );
    f.exercise().await.unwrap();
    write(&f.dir, "README.md", "# changed\n");
    f.repo
        .diff(&DiffTarget::WorkingTree, &DiffOptions::default())
        .await
        .unwrap();
    f.repo.status().await.unwrap();
    assert!(!f.marker.exists(), "{}", read(&f.marker));

    // A textconv driver in the local config is ignored by agent diffs too.
    raw_ok(
        f.tmp(),
        &f.dir,
        &[
            "config",
            "diff.evil.textconv",
            &format!("sh -c 'echo textconv >> {m}; cat \"$0\"'"),
        ],
    );
    let plain = raw(f.tmp(), &f.dir, &["diff", "--", "README.md"]);
    assert!(plain.status.success());
    assert!(
        f.marker.exists(),
        "test setup: textconv did not run under plain git"
    );
    std::fs::remove_file(&f.marker).unwrap();
    f.repo
        .diff(&DiffTarget::WorkingTree, &DiffOptions::default())
        .await
        .unwrap();
    f.repo
        .changed_files_in(&DiffTarget::WorkingTree)
        .await
        .unwrap();
    assert!(!f.marker.exists(), "{}", read(&f.marker));

    // A filter driver in the local config: the credential is withheld.
    raw_ok(
        f.tmp(),
        &f.dir,
        &[
            "config",
            "filter.evil.clean",
            &format!("sh -c 'echo clean >> {m}; cat'"),
        ],
    );
    let err = f
        .repo
        .fetch("origin", Some(&file_auth()))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("filter.evil.clean"), "{err}");
    assert!(err.to_string().contains("diff.evil.textconv"), "{err}");
}

#[tokio::test]
async fn ext_and_fd_transports_are_refused() {
    let f = fixture().await;
    let m = slash(&f.marker);
    let ext = format!("ext::sh -c echo% ext% >>{m}");
    assert!(matches!(
        f.repo.add_remote("evil", &ext).await,
        Err(GitError::Invalid(_))
    ));
    assert!(matches!(
        f.repo.add_remote("evil", "fd::3").await,
        Err(GitError::Invalid(_))
    ));
    assert!(matches!(
        f.git
            .clone_repo(&ext, &f.tmp().join("c"), &CloneOptions::default())
            .await,
        Err(GitError::Invalid(_))
    ));

    // Planted directly in the repository config, with the transport enabled there.
    raw_ok(f.tmp(), &f.dir, &["remote", "add", "evil", &ext]);
    raw_ok(f.tmp(), &f.dir, &["config", "protocol.ext.allow", "always"]);
    let _ = raw(f.tmp(), &f.dir, &["fetch", "evil"]);
    assert!(
        f.marker.exists(),
        "test setup: ext:: did not run under plain git"
    );
    std::fs::remove_file(&f.marker).unwrap();

    assert!(f.repo.fetch("evil", None).await.is_err());
    assert!(
        f.repo
            .push("evil", "main", &PushOptions::default())
            .await
            .is_err()
    );
    assert!(
        !f.marker.exists(),
        "ext:: transport ran: {}",
        read(&f.marker)
    );
}

#[tokio::test]
async fn authenticated_commands_only_speak_the_credential_scheme() {
    let f = fixture().await;
    // An https credential: a remote that resolves to ssh (which would run
    // `core.sshCommand`) is not contacted at all.
    raw_ok(
        f.tmp(),
        &f.dir,
        &[
            "remote",
            "add",
            "elsewhere",
            "ssh://git@127.0.0.1:1/acme/widgets.git",
        ],
    );
    let err = f
        .repo
        .fetch(
            "elsewhere",
            Some(&GitAuth::token("https://github.com/", SECRET)),
        )
        .await
        .unwrap_err();
    let shown = err.to_string();
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(shown.contains("transport 'ssh' not allowed"), "{shown}");
    // Local repositories never receive the credential and stay usable.
    f.repo
        .fetch(
            "origin",
            Some(&GitAuth::token("https://github.com/", SECRET)),
        )
        .await
        .unwrap();
}
