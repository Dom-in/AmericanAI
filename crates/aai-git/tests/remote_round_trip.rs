//! End-to-end checks against throwaway local repositories and a local bare
//! "remote" (plus a loopback HTTP endpoint that demands Basic auth):
//!
//! - clone, fetch and push with a credential through the public API;
//! - hooks planted in a cloned repository never run;
//! - a hostile `.git/config` (`core.fsmonitor`, `core.sshCommand`,
//!   `credential.helper`, `includeIf.*.path`) is neutralised or makes an
//!   authenticated command refuse before git starts;
//! - the one-shot credential file is gone after every authenticated command,
//!   whether it succeeded, failed, was refused or the helper actually ran.
//!
//! The credential file lives in the process temp directory, so this binary
//! points `TMP`/`TEMP`/`TMPDIR` at a private directory and runs its tests one
//! at a time: any `aai-git-cred-*` left there is a leak.

mod support;

use aai_git::GitError;
use aai_git::local::*;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use support::{cli, ident, init_repo, write};

const SECRET: &str = "ghp_RoundTripTokenMustNotLeak0123456789";

/// The private temp directory, created and installed once for the whole binary.
fn private_tmp() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!(
            "aai-git-roundtrip-{}-{}",
            std::process::id(),
            uuid_like()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: every test calls this first and `OnceLock` blocks the others
        // until it returns, so no test thread reads the environment meanwhile.
        unsafe {
            std::env::set_var("TMP", &dir);
            std::env::set_var("TEMP", &dir);
            std::env::set_var("TMPDIR", &dir);
        }
        assert_eq!(std::env::temp_dir(), dir, "temp dir override did not apply");
        dir
    })
}

fn uuid_like() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

/// One test at a time, so a credential file seen in the private temp dir
/// belongs to the test that is looking.
async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    private_tmp();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await
}

fn leftover_credentials() -> Vec<String> {
    std::fs::read_dir(private_tmp())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("aai-git-cred-"))
        .collect()
}

fn assert_no_credential_file() {
    let left = leftover_credentials();
    assert!(left.is_empty(), "credential file left behind: {left:?}");
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn file_auth() -> GitAuth {
    GitAuth::token("file:///", SECRET)
}

fn push_auth() -> PushOptions {
    PushOptions {
        auth: Some(file_auth()),
        ..PushOptions::default()
    }
}

/// A `git` without this crate's hardening, isolated from machine config.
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

/// An executable shell script that appends its name to `marker`.
fn install_script(path: &Path, marker: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        path,
        format!("#!/bin/sh\necho \"$0\" >> '{}'\nexit 0\n", slash(marker)),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// A seeded working repository, a bare `origin.git` holding `main`, and a
/// clone of that remote made with a credential.
struct World {
    tmp: tempfile::TempDir,
    git: GitCli,
    seed: Repo,
    origin: PathBuf,
    clone: Repo,
    marker: PathBuf,
}

impl World {
    fn tmp(&self) -> &Path {
        self.tmp.path()
    }
}

async fn world() -> World {
    let tmp = tempfile::tempdir_in(private_tmp()).unwrap();
    let git = cli(tmp.path());
    let seed = init_repo(&git, &tmp.path().join("seed")).await;
    let origin = tmp.path().join("origin.git");
    git.init_bare(&origin, "main").await.unwrap();
    seed.add_remote("origin", &origin.to_string_lossy())
        .await
        .unwrap();
    seed.push("origin", "main", &push_auth()).await.unwrap();
    assert_no_credential_file();

    let url = format!("file:///{}", slash(&origin).trim_start_matches('/'));
    let clone = git
        .clone_repo(
            &url,
            &tmp.path().join("clone"),
            &CloneOptions {
                auth: Some(file_auth()),
                ..CloneOptions::default()
            },
        )
        .await
        .unwrap();
    assert_no_credential_file();
    clone.set_identity(&ident("Cloner")).await.unwrap();
    let marker = tmp.path().join("ran.txt");
    World {
        tmp,
        git,
        seed,
        origin,
        clone,
        marker,
    }
}

#[tokio::test]
async fn clone_fetch_and_push_round_trip_through_a_bare_remote() {
    let _g = serial().await;
    let w = world().await;
    assert_eq!(
        w.clone.head_commit().await.unwrap(),
        w.seed.head_commit().await.unwrap(),
        "the clone starts at the seed's main"
    );

    // Push from the clone with the credential.
    write(w.clone.dir(), "src/two.rs", "pub fn two() -> u32 { 2 }\n");
    w.clone.add_all().await.unwrap();
    let pushed = w.clone.commit("add two", &ident("Ada")).await.unwrap();
    w.clone.push("origin", "main", &push_auth()).await.unwrap();
    assert_no_credential_file();
    let remote = w.git.at(&w.origin);
    assert_eq!(remote.rev_parse("main").await.unwrap(), pushed);

    // Fetch it back into the seed with the credential.
    w.seed.fetch("origin", Some(&file_auth())).await.unwrap();
    assert_no_credential_file();
    assert_eq!(w.seed.rev_parse("origin/main").await.unwrap(), pushed);

    // A new branch with upstream tracking, then a leased force-push.
    w.clone.create_and_switch("feature/x", None).await.unwrap();
    write(w.clone.dir(), "x.txt", "x\n");
    w.clone.add_all().await.unwrap();
    let first = w.clone.commit("x", &ident("Ada")).await.unwrap();
    w.clone
        .push(
            "origin",
            "feature/x",
            &PushOptions {
                set_upstream: true,
                auth: Some(file_auth()),
                ..PushOptions::default()
            },
        )
        .await
        .unwrap();
    write(w.clone.dir(), "x.txt", "x2\n");
    w.clone.add_all().await.unwrap();
    w.clone.commit("x2", &ident("Ada")).await.unwrap();
    w.clone
        .push_with_lease("origin", "feature/x", &first, &push_auth())
        .await
        .unwrap();
    assert_no_credential_file();

    // A stale lease is a rejection, not a silent overwrite. (A new local
    // commit is needed: a push that changes nothing is "up to date" whatever
    // the lease says.)
    write(w.clone.dir(), "x.txt", "x3\n");
    w.clone.add_all().await.unwrap();
    w.clone.commit("x3", &ident("Ada")).await.unwrap();
    let err = w
        .clone
        .push_with_lease("origin", "feature/x", &first, &push_auth())
        .await;
    assert!(matches!(err, Err(GitError::PushRejected(_))), "{err:?}");
    assert_no_credential_file();
}

#[tokio::test]
async fn hooks_planted_in_a_clone_never_run() {
    let _g = serial().await;
    let w = world().await;
    let hooks = w.clone.dir().join(".git/hooks");
    for hook in [
        "pre-commit",
        "commit-msg",
        "post-commit",
        "post-checkout",
        "reference-transaction",
        "pre-push",
    ] {
        install_script(&hooks.join(hook), &w.marker);
    }
    raw_ok(w.tmp(), w.clone.dir(), &["checkout", "-q", "-b", "probe"]);
    assert!(
        w.marker.exists(),
        "test setup: post-checkout did not run under plain git"
    );
    raw_ok(w.tmp(), w.clone.dir(), &["checkout", "-q", "main"]);
    raw_ok(w.tmp(), w.clone.dir(), &["branch", "-q", "-D", "probe"]);
    std::fs::remove_file(&w.marker).unwrap();

    w.clone.create_and_switch("topic", None).await.unwrap();
    write(w.clone.dir(), "t.txt", "t\n");
    w.clone.add_all().await.unwrap();
    w.clone.commit("t", &ident("Ada")).await.unwrap();
    w.clone.switch("main").await.unwrap();
    w.clone.push("origin", "topic", &push_auth()).await.unwrap();
    w.clone.fetch("origin", Some(&file_auth())).await.unwrap();
    assert!(!w.marker.exists(), "a hook ran: {}", read(&w.marker));
    assert_no_credential_file();
}

#[tokio::test]
async fn a_repository_fsmonitor_is_neutralised_not_refused() {
    let _g = serial().await;
    let w = world().await;
    let monitor = w.tmp().join("fsmonitor.sh");
    install_script(&monitor, &w.marker);
    raw_ok(
        w.tmp(),
        w.clone.dir(),
        &["config", "core.fsmonitor", &slash(&monitor)],
    );
    let _ = raw(w.tmp(), w.clone.dir(), &["status", "--porcelain"]);
    assert!(
        w.marker.exists(),
        "test setup: core.fsmonitor did not run under plain git"
    );
    std::fs::remove_file(&w.marker).unwrap();

    write(w.clone.dir(), "f.txt", "f\n");
    w.clone.status().await.unwrap();
    w.clone.add_all().await.unwrap();
    w.clone.commit("f", &ident("Ada")).await.unwrap();
    // Overridden on every command, so the credential is still usable.
    w.clone.push("origin", "main", &push_auth()).await.unwrap();
    w.clone.fetch("origin", Some(&file_auth())).await.unwrap();
    assert!(!w.marker.exists(), "fsmonitor ran: {}", read(&w.marker));
    assert_no_credential_file();
}

/// Plants `key = value` in the clone's local config and checks that every
/// authenticated entry point refuses (naming `expect_in_error`) before git
/// runs anything, leaves no credential file and never prints the token.
async fn assert_refused(w: &World, key: &str, value: &str, expect_in_error: &[&str]) {
    raw_ok(w.tmp(), w.clone.dir(), &["config", key, value]);
    let errors = [
        w.clone
            .fetch("origin", Some(&file_auth()))
            .await
            .unwrap_err(),
        w.clone
            .push("origin", "main", &push_auth())
            .await
            .unwrap_err(),
        w.clone
            .push_with_lease(
                "origin",
                "main",
                &w.clone.head_commit().await.unwrap(),
                &push_auth(),
            )
            .await
            .unwrap_err(),
    ];
    for err in errors {
        assert!(matches!(err, GitError::Invalid(_)), "{key}: {err}");
        let shown = err.to_string();
        for needle in expect_in_error {
            assert!(shown.contains(needle), "{key}: {shown}");
        }
        assert!(!shown.contains(SECRET), "{shown}");
    }
    assert_no_credential_file();
    // Unauthenticated work on the same repository is unaffected.
    w.clone.status().await.unwrap();
    raw_ok(w.tmp(), w.clone.dir(), &["config", "--unset-all", key]);
    w.clone.fetch("origin", Some(&file_auth())).await.unwrap();
    assert_no_credential_file();
}

#[tokio::test]
async fn hostile_ssh_command_and_credential_helper_are_refused() {
    let _g = serial().await;
    let w = world().await;
    let evil = w.tmp().join("evil.sh");
    install_script(&evil, &w.marker);
    let evil = format!("sh '{}'", slash(&evil));

    assert_refused(&w, "core.sshCommand", &evil, &["core.sshcommand"]).await;
    assert_refused(
        &w,
        "credential.helper",
        &format!("!{evil}"),
        &["credential.helper"],
    )
    .await;
    assert_refused(
        &w,
        "credential.file:///.helper",
        &format!("!{evil}"),
        &["credential.file:///.helper"],
    )
    .await;
    assert!(
        !w.marker.exists(),
        "hostile config ran: {}",
        read(&w.marker)
    );
}

#[tokio::test]
async fn include_if_is_refused_together_with_what_it_includes() {
    let _g = serial().await;
    let w = world().await;
    let included = w.tmp().join("included.cfg");
    let evil = w.tmp().join("evil.sh");
    install_script(&evil, &w.marker);
    std::fs::write(
        &included,
        format!(
            "[core]\n\tsshCommand = sh '{}'\n[credential]\n\thelper = !sh '{}'\n",
            slash(&evil),
            slash(&evil)
        ),
    )
    .unwrap();
    // Unconditional include and two conditional ones that match this repo.
    // A glob, not the clone's full path: git matches `gitdir` against the
    // resolved path, and Windows temp folders can be spelled short
    // (`RUNNER~1`), which would make a literal path never match.
    assert!(w.clone.dir().ends_with("clone"));
    for key in [
        "include.path",
        "includeIf.onbranch:main.path",
        "includeIf.gitdir:**/clone/.path",
    ] {
        raw_ok(w.tmp(), w.clone.dir(), &["config", key, &slash(&included)]);
        let shown = w
            .clone
            .fetch("origin", Some(&file_auth()))
            .await
            .unwrap_err()
            .to_string();
        // git lower-cases the section and variable name, not the subsection
        // (here a path, whose case depends on the temp directory).
        assert!(
            shown
                .to_ascii_lowercase()
                .contains(&key.to_ascii_lowercase()),
            "{key} not named: {shown}"
        );
        // The included settings are read through the include, in local scope.
        assert!(shown.contains("core.sshcommand"), "{key}: {shown}");
        assert!(shown.contains("credential.helper"), "{key}: {shown}");
        assert_no_credential_file();
        raw_ok(w.tmp(), w.clone.dir(), &["config", "--unset-all", key]);
    }
    w.clone.fetch("origin", Some(&file_auth())).await.unwrap();
    assert!(!w.marker.exists(), "{}", read(&w.marker));
}

#[tokio::test]
async fn the_credential_file_is_removed_when_the_command_fails() {
    let _g = serial().await;
    let w = world().await;
    // Remote that does not exist: git fails after the credential was written.
    w.clone
        .add_remote("gone", &w.tmp().join("missing.git").to_string_lossy())
        .await
        .unwrap();
    let err = w.clone.fetch("gone", Some(&file_auth())).await.unwrap_err();
    assert!(!err.to_string().contains(SECRET), "{err}");
    assert_no_credential_file();
    assert!(w.clone.push("gone", "main", &push_auth()).await.is_err());
    assert_no_credential_file();
    let err = w
        .git
        .clone_repo(
            "file:///definitely/not/a/repo.git",
            &w.tmp().join("nope"),
            &CloneOptions {
                auth: Some(file_auth()),
                ..CloneOptions::default()
            },
        )
        .await
        .unwrap_err();
    assert!(!err.to_string().contains(SECRET), "{err}");
    assert_no_credential_file();

    // A timeout kills git mid-command; the file still goes.
    let slow = w
        .git
        .clone()
        .with_timeout(std::time::Duration::from_millis(1));
    let _ = slow
        .at(w.clone.dir())
        .fetch("origin", Some(&file_auth()))
        .await;
    assert_no_credential_file();
}

/// What the loopback HTTP endpoint saw.
#[derive(Default)]
struct Seen {
    authorizations: Vec<String>,
    requests: usize,
}

/// A smart-HTTP endpoint that always answers 401 + `WWW-Authenticate: Basic`,
/// so git asks the credential helper, retries once with it, and fails.
async fn basic_auth_wall() -> (String, Arc<Mutex<Seen>>) {
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s = seen.clone();
    let app = axum::Router::new().fallback(move |headers: HeaderMap| {
        let s = s.clone();
        async move {
            let mut g = s.lock().unwrap();
            g.requests += 1;
            if let Some(a) = headers.get("authorization") {
                g.authorizations
                    .push(a.to_str().unwrap_or_default().to_string());
            }
            (
                StatusCode::UNAUTHORIZED,
                [("www-authenticate", "Basic realm=\"test\"")],
                "auth required",
            )
                .into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}/"), seen)
}

#[tokio::test]
async fn the_helper_hands_over_the_token_once_and_deletes_its_file() {
    let _g = serial().await;
    let tmp = tempfile::tempdir_in(private_tmp()).unwrap();
    let git = cli(tmp.path());
    let (base, seen) = basic_auth_wall().await;
    let err = git
        .clone_repo(
            &format!("{base}acme/widgets.git"),
            &tmp.path().join("w"),
            &CloneOptions {
                auth: Some(GitAuth::token(base.clone(), SECRET)),
                ..CloneOptions::default()
            },
        )
        .await
        .unwrap_err();
    let shown = err.to_string();
    assert!(!shown.contains(SECRET), "{shown}");
    assert_no_credential_file();

    let seen = seen.lock().unwrap();
    assert!(seen.requests >= 2, "git never retried with credentials");
    // base64("x-access-token:" + SECRET)
    let expected = format!(
        "Basic {}",
        b64(format!("x-access-token:{SECRET}").as_bytes())
    );
    assert_eq!(
        seen.authorizations,
        vec![expected],
        "the credential is sent exactly once (the file is gone after the first read)"
    );
}

#[tokio::test]
async fn a_credential_for_another_host_is_never_offered() {
    let _g = serial().await;
    let tmp = tempfile::tempdir_in(private_tmp()).unwrap();
    let git = cli(tmp.path());
    let (base, seen) = basic_auth_wall().await;
    // Scoped to a different origin than the one git talks to.
    let other = GitAuth::token("http://127.0.0.2:9/", SECRET);
    let _ = git
        .clone_repo(
            &format!("{base}acme/widgets.git"),
            &tmp.path().join("w"),
            &CloneOptions {
                auth: Some(other),
                ..CloneOptions::default()
            },
        )
        .await
        .unwrap_err();
    assert_no_credential_file();
    let seen = seen.lock().unwrap();
    assert!(seen.requests >= 1);
    assert!(
        seen.authorizations.is_empty(),
        "credential sent to the wrong host: {:?}",
        seen.authorizations
    );
}

fn b64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}
