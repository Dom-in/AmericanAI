//! The destructive-command guard in the gatekeeper (FG-03): destructive
//! calls always wait for a person, whatever the approval policy or a
//! standing grant says; the hard-refused list still wins; and the files they
//! touch are snapshotted before an approved call runs.

mod common;

use aai_core::ApprovalPolicy;
use aai_tools::{
    ApprovalId, GrantAnswer, GrantCall, GrantCheck, GrantRefusal, ToolContext, ToolRegistry,
    ToolResult, ToolStatus, UndoSnapshot, perm,
};
use async_trait::async_trait;
use common::Fixture;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Grants everything it is asked about, except the hard-refused text.
#[derive(Default)]
struct GrantEverything {
    asked: AtomicUsize,
}

#[async_trait]
impl GrantCheck for GrantEverything {
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if let Some(reason) = self.hard_refusal(call) {
            return Ok(GrantAnswer::Refused {
                kind: GrantRefusal::HardRefused,
                reason,
            });
        }
        Ok(GrantAnswer::Allowed {
            grant_id: "g-always".into(),
        })
    }

    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.check(call).await
    }

    fn hard_refusal(&self, call: &GrantCall) -> Option<String> {
        call.arguments
            .to_string()
            .to_lowercase()
            .contains("forbidden-marker")
            .then(|| "this marker is never allowed".into())
    }
}

#[derive(Default)]
struct Snapshots {
    taken: Mutex<Vec<PathBuf>>,
    fail: AtomicBool,
}

#[async_trait]
impl UndoSnapshot for Snapshots {
    async fn capture(&self, _ctx: &ToolContext, paths: &[PathBuf]) -> Result<usize, String> {
        if self.fail.load(Ordering::SeqCst) {
            return Err("the snapshot store is full".into());
        }
        self.taken.lock().unwrap().extend(paths.iter().cloned());
        Ok(paths.len())
    }
}

struct Setup {
    f: Fixture,
    grants: Arc<GrantEverything>,
    snapshots: Arc<Snapshots>,
}

async fn setup() -> Setup {
    let mut f = Fixture::new().await;
    let snapshots = Arc::new(Snapshots::default());
    let registry = std::mem::replace(&mut f.registry, ToolRegistry::new(f.db.pool().clone()));
    let as_dyn: Arc<dyn UndoSnapshot> = snapshots.clone();
    f.registry = registry.with_undo_snapshots(as_dyn);
    Setup {
        f,
        grants: Arc::new(GrantEverything::default()),
        snapshots,
    }
}

impl Setup {
    /// The loosest context there is: everything below Critical runs, every
    /// grant is given, and the employee may run any command.
    fn ctx(&self) -> ToolContext {
        let grants: Arc<dyn GrantCheck> = self.grants.clone();
        self.f
            .ctx(&[
                perm::SHELL_RUN,
                perm::SHELL_UNRESTRICTED,
                perm::FS_DELETE,
                perm::FS_READ,
            ])
            .with_policy(ApprovalPolicy::AllowWithinLimits)
            .with_grants(grants)
    }

    async fn invoke(&self, ctx: &ToolContext, tool: &str, args: Value) -> ToolResult {
        self.f.registry.invoke(ctx, tool, args).await
    }

    async fn approve(&self, id: ApprovalId) {
        self.f
            .registry
            .approvals()
            .approve(id, "owner", None)
            .await
            .unwrap();
    }
}

fn command(cmd: &str) -> Value {
    json!({ "command": cmd })
}

#[tokio::test]
async fn a_destructive_command_asks_even_when_everything_is_allowed() {
    let s = setup().await;
    s.f.write("build/a.txt", "a");
    s.f.write("build/sub/b.txt", "b");
    let ctx = s.ctx();
    for cmd in [
        "Remove-Item -Recurse -Force build",
        "rm -rf build",
        "cmd /c \"rmdir /s /q build\"",
        "git reset --hard",
        "git clean -fdx",
        "git push --force origin main",
        "sqlite3 app.db \"DROP TABLE users\"",
        "r`m -rf build",
        "& $tool -rf build",
    ] {
        let r = s.invoke(&ctx, "shell.run", command(cmd)).await;
        assert_eq!(r.status, ToolStatus::ApprovalPending, "{cmd}: {r:?}");
        let note = r.data["grant_note"].as_str().unwrap_or_default();
        assert!(note.contains("Destructive action"), "{cmd}: {note}");
        assert_eq!(r.data[aai_tools::HELD_BY_GUARD], true, "{cmd}");
        assert!(note.contains("standing approvals do not apply"), "{cmd}");
        assert!(
            r.data["summary"]
                .as_str()
                .unwrap()
                .starts_with("DESTRUCTIVE"),
            "{cmd}"
        );
    }
    assert_eq!(
        s.grants.asked.load(Ordering::SeqCst),
        0,
        "grants are never consulted"
    );
    assert!(s.f.path("build/a.txt").exists(), "nothing ran");
}

#[tokio::test]
async fn the_hard_refused_list_still_refuses_first() {
    let s = setup().await;
    let ctx = s.ctx();
    let r = s
        .invoke(
            &ctx,
            "shell.run",
            command("rm -rf build; echo forbidden-marker"),
        )
        .await;
    assert_eq!(r.status, ToolStatus::Denied, "{r:?}");
    assert!(r.error.unwrap().message.contains("never allowed"));
}

#[tokio::test]
async fn a_policy_denial_still_denies() {
    let s = setup().await;
    let ctx = s.ctx();
    ctx.emergency_stop.store(true, Ordering::SeqCst);
    let r = s.invoke(&ctx, "shell.run", command("rm -rf build")).await;
    assert_eq!(r.status, ToolStatus::Denied);
}

#[tokio::test]
async fn ordinary_commands_are_not_held_by_the_guard() {
    let s = setup().await;
    let ctx = s.ctx();
    let r = s
        .invoke(
            &ctx,
            "shell.run",
            json!({"program": "git", "args": ["--version"]}),
        )
        .await;
    assert_ne!(r.status, ToolStatus::ApprovalPending, "{r:?}");
}

#[tokio::test]
async fn an_approved_recursive_delete_is_snapshotted_first() {
    let s = setup().await;
    s.f.write("old/a.txt", "a");
    s.f.write("old/deep/b.txt", "b");
    s.f.write("keep.txt", "k");
    let ctx = s.ctx();
    let args = json!({"path": "old", "recursive": true});
    let held = s.invoke(&ctx, "fs.delete", args).await;
    assert_eq!(held.status, ToolStatus::ApprovalPending, "{held:?}");
    let note = held.data["grant_note"].as_str().unwrap().to_string();
    assert!(note.contains("2 file(s) will be snapshotted"), "{note}");
    assert!(s.f.path("old/a.txt").exists());

    let id = held.approval_id.unwrap();
    s.approve(id).await;
    let ran = s.f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(ran.status, ToolStatus::Success, "{ran:?}");
    assert!(!s.f.path("old").exists());
    let mut taken: Vec<String> = s
        .snapshots
        .taken
        .lock()
        .unwrap()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    taken.sort();
    assert_eq!(taken, ["a.txt", "b.txt"]);
}

#[tokio::test]
async fn no_snapshot_means_no_destruction() {
    let s = setup().await;
    s.f.write("old/a.txt", "a");
    s.snapshots.fail.store(true, Ordering::SeqCst);
    let ctx = s.ctx();
    let held = s
        .invoke(&ctx, "fs.delete", json!({"path": "old", "recursive": true}))
        .await;
    let id = held.approval_id.unwrap();
    s.approve(id).await;
    let refused = s.f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(refused.status, ToolStatus::Denied, "{refused:?}");
    assert!(refused.error.unwrap().message.contains("undo snapshot"));
    assert!(s.f.path("old/a.txt").exists());

    // The approval was not used up: once snapshots work, it runs.
    s.snapshots.fail.store(false, Ordering::SeqCst);
    let ran = s.f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(ran.status, ToolStatus::Success, "{ran:?}");
}

#[tokio::test]
async fn the_card_says_what_cannot_be_undone() {
    let s = setup().await;
    let ctx = s.ctx();
    let push = s.invoke(&ctx, "shell.run", command("git push -f")).await;
    let note = push.data["grant_note"].as_str().unwrap();
    assert!(note.contains("Not undoable"), "{note}");

    s.f.write("logs/a.log", "1");
    s.f.write("logs/b.log", "2");
    s.f.write("logs/keep.txt", "3");
    let glob = s.invoke(&ctx, "shell.run", command("rm logs/*.log")).await;
    let note = glob.data["grant_note"].as_str().unwrap();
    assert!(note.contains("2 file(s) will be snapshotted"), "{note}");

    let outside = s
        .invoke(&ctx, "shell.run", command("rm -rf ../elsewhere"))
        .await;
    let note = outside.data["grant_note"].as_str().unwrap();
    assert!(note.contains("outside the workspace"), "{note}");
}

#[tokio::test]
async fn a_plain_delete_is_not_destructive() {
    let s = setup().await;
    s.f.write("one.txt", "1");
    let ctx = s.ctx();
    let r = s
        .invoke(&ctx, "fs.delete", json!({"path": "one.txt"}))
        .await;
    assert_eq!(r.status, ToolStatus::Success, "{r:?}");
}

/// Like the install pre-approvals in front of the grant policy (aai-app
/// `project_setup::gate`): one exact `winget` call is pre-approved and runs
/// as a grant.
#[derive(Default)]
struct PreApprovedWinget {
    asked: AtomicUsize,
}

#[async_trait]
impl GrantCheck for PreApprovedWinget {
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if call.arguments["program"] == "winget" {
            return Ok(GrantAnswer::Allowed {
                grant_id: "install-preapproval:winget".into(),
            });
        }
        Ok(GrantAnswer::NeedsHuman {
            reason: "not pre-approved".into(),
        })
    }

    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.check(call).await
    }

    fn hard_refusal(&self, _call: &GrantCall) -> Option<String> {
        None
    }
}

#[tokio::test]
async fn a_pre_approved_install_command_that_uninstalls_still_asks() {
    let s = setup().await;
    let install = Arc::new(PreApprovedWinget::default());
    let as_dyn: Arc<dyn GrantCheck> = install.clone();
    let ctx = s.ctx().with_grants(as_dyn);

    let uninstall = json!({"program": "winget", "args": ["uninstall", "--id", "Git.Git", "-e"]});
    let r = s.invoke(&ctx, "shell.run", uninstall).await;
    assert_eq!(r.status, ToolStatus::ApprovalPending, "{r:?}");
    let note = r.data["grant_note"].as_str().unwrap_or_default();
    assert!(note.contains("uninstalls software"), "{note}");
    assert_eq!(
        install.asked.load(Ordering::SeqCst),
        0,
        "the pre-approval is never consulted"
    );

    // The same layer still lets an install it pre-approved through.
    let install_call = json!({"program": "winget", "args": ["install", "--id", "Git.Git", "-e"]});
    let r = s.invoke(&ctx, "shell.run", install_call).await;
    assert_ne!(r.status, ToolStatus::ApprovalPending, "{r:?}");
    assert_eq!(install.asked.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_git_alias_from_the_repository_config_is_read() {
    let s = setup().await;
    // An employee could have written this with `git config alias.tidy ...`.
    s.f.write(
        ".git/config",
        "[alias]\n\ttidy = clean -fdx\n\tsafe = push --force\n",
    );
    let ctx = s.ctx();
    for cmd in ["git tidy", "git safe origin main"] {
        let r = s.invoke(&ctx, "shell.run", command(cmd)).await;
        assert_eq!(r.status, ToolStatus::ApprovalPending, "{cmd}: {r:?}");
    }
    let r = s
        .invoke(
            &ctx,
            "shell.run",
            json!({"program": "git", "args": ["tidy"]}),
        )
        .await;
    assert_eq!(r.status, ToolStatus::ApprovalPending, "{r:?}");
}

#[tokio::test]
async fn the_owners_extra_patterns_always_ask() {
    let mut s = setup().await;
    let extras = aai_tools::GuardExtras::default();
    let mut registry = ToolRegistry::new(s.f.db.pool().clone());
    aai_tools::register_builtins(
        &mut registry,
        aai_tools::BuiltinConfig {
            guard_extras: extras.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    let as_dyn: Arc<dyn UndoSnapshot> = s.snapshots.clone();
    s.f.registry = registry.with_undo_snapshots(as_dyn);
    let ctx = s.ctx();
    let cmd = "sudo terraform -chdir=infra destroy -auto-approve";

    // Set after the registry was built: the shared list is read per call.
    extras.set(aai_tools::parse_patterns(&["terraform destroy".into()]).unwrap());
    let r = s.invoke(&ctx, "shell.run", command(cmd)).await;
    assert_eq!(r.status, ToolStatus::ApprovalPending, "{r:?}");
    let note = r.data["grant_note"].as_str().unwrap();
    assert!(note.contains("terraform destroy"), "{note}");
    // Standing grants are not consulted for it.
    assert_eq!(s.grants.asked.load(Ordering::SeqCst), 0);
}
