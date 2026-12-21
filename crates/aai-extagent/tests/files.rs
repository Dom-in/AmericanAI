//! What Claude Code may do with files: the flags a launch passes, against a
//! fake that obeys them (`fake_cli/task.rs`).

mod support;

use aai_extagent::*;
use aai_gateway::MemorySecretStore;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use support::*;

fn fake_claude(dir: &Path) -> PathBuf {
    let exe = dir.join(format!("claude{}", std::env::consts::EXE_SUFFIX));
    if std::fs::hard_link(FAKE, &exe).is_err() {
        std::fs::copy(FAKE, &exe).unwrap();
    }
    exe
}

fn preset(exe: &Path) -> ExternalAgentSpec {
    let mut s = presets::claude_code_subscription();
    s.executable = exe.to_string_lossy().into_owned();
    s
}

/// A folder outside the work folder, reachable through `name` inside it.
fn link_out(wt: &Path, name: &str, target: &Path) {
    std::fs::create_dir_all(target).unwrap();
    let link = wt.join(name);
    #[cfg(windows)]
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(target)
        .stdout(Stdio::null())
        .status()
        .unwrap()
        .success();
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, &link).is_ok();
    assert!(made);
}

#[tokio::test]
async fn it_changes_files_in_the_work_folder_and_nowhere_else() {
    let store = store().await;
    let gate = Arc::new(Gate::default());
    let runner = ExternalAgentRunner::new(
        store.clone(),
        gate.clone(),
        Arc::new(MemorySecretStore::default()),
    );
    let (tmp, root, wt) = worktree();
    store
        .save_spec(&preset(&fake_claude(tmp.path())))
        .await
        .unwrap();
    let req = |prompt: &str| request("claude-code", &wt, prompt);

    // Not allowed to change files: nothing is asked and nothing starts.
    gate.files.store(false, Ordering::SeqCst);
    assert!(matches!(
        runner.run(req("x")).await.unwrap(),
        RunOutcome::FilesNotAllowed
    ));
    assert!(store.pending_approvals().await.unwrap().is_empty());
    gate.files.store(true, Ordering::SeqCst);
    let asked = runner.run(req("x")).await.unwrap();
    approve(&store, &asked).await;

    let outside = tmp.path().join("outside");
    link_out(wt.path(), "way-out", &outside);
    let absolute = outside.join("abs.txt");
    let task = format!(
        "fake:write src/new.txt\nfake:write ../beside.txt\nfake:write {}\n\
         fake:write way-out/linked.txt\nfake:write .git/hooks/x\nfake:write .claude/settings.json\n\
         fake:write .mcp.json\nfake:read ../../secret.txt",
        absolute.display()
    );
    let report = finished(runner.run(req(&task)).await.unwrap());
    let written = std::fs::read_to_string(wt.path().join("src/new.txt")).unwrap();
    assert!(written.contains("You cannot run commands"), "{written}");
    assert!(!root.join("beside.txt").exists());
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    assert!(!wt.path().join(".claude").exists() && !wt.path().join(".mcp.json").exists());
    let denied: Vec<_> = report
        .denials
        .iter()
        .map(|d| (d.tool.as_str(), d.target.as_deref().unwrap(), d.writes))
        .collect();
    assert_eq!(denied.len(), 7, "{denied:?}");
    assert!(denied.contains(&("Write", "way-out/linked.txt", true)));
    assert!(denied.contains(&("Read", "../../secret.txt", false)));
    assert!(!report.no_change_allowed, "one file was changed");

    // Every change denied, with an earlier run's file still in the folder.
    let report = finished(runner.run(req("fake:write ../beside.txt")).await.unwrap());
    assert!(!report.change_set.files.is_empty());
    assert!(report.no_change_allowed);
}

#[tokio::test]
async fn a_version_without_the_hard_limits_does_not_start() {
    let store = store().await;
    let runner = ExternalAgentRunner::new(
        store.clone(),
        Arc::new(Gate::default()),
        Arc::new(MemorySecretStore::default()),
    );
    let (tmp, _root, wt) = worktree();
    store
        .save_spec(&preset(&fake_claude(tmp.path())))
        .await
        .unwrap();
    let asked = runner.run(request("claude-code", &wt, "x")).await.unwrap();
    approve(&store, &asked).await;
    for old in ["2.1.313 (Claude Code)", "no number here"] {
        std::fs::write(tmp.path().join("version"), old).unwrap();
        match runner.run(request("claude-code", &wt, "x")).await.unwrap() {
            RunOutcome::TooOld { found } => assert_eq!(found, old),
            other => panic!("{other:?}"),
        }
    }
    assert!(!wt.path().join("hello.txt").exists());
}

/// The fault this fixes, and the proof that the fake would show it again:
/// started the way v0.1.2 did, it changes nothing.
#[test]
fn the_fake_writes_nothing_without_the_flags_that_allow_it() {
    let dir = tempfile::tempdir().unwrap();
    let exe = fake_claude(dir.path());
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let mut old = preset(&exe).args;
    old.extend(["--tools".into(), "default".into()]);
    let run = |args: &[String]| {
        let out = Command::new(&exe)
            .args(args)
            .current_dir(&work)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let said = run(&old);
    assert!(said.contains(r#""subtype":"permission_denied""#), "{said}");
    assert!(!work.join("hello.txt").exists());
    old.extend(["--allowedTools".into(), "Edit(./**)".into()]);
    run(&old);
    assert!(work.join("hello.txt").exists());
}
