//! git.* through the registry gatekeeper, over the real GitService and
//! WorktreeManager, on throwaway repositories in a temp directory.

mod common;

use aai_core::ApprovalPolicy;
use aai_git::local::{CloneOptions, PushOptions};
use aai_git::provider::MergeStrategy;
use aai_git::service::NewConnectedRepo;
use aai_git::{
    DefaultProviderFactory, GitCli, GitService, Identity, MemoryTokenStore, PrMode, RepoPolicy,
    Templates, WorktreeManager,
};
use aai_toolkit::{GitTools, perm};
use aai_tools::{ApprovalId, ToolContext, ToolResult, ToolStatus};
use common::{Extra, Fx, code, message, ok};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

const ALL_GIT: &[&str] = &[
    perm::GIT_READ,
    perm::GIT_WRITE,
    perm::GIT_PUSH,
    perm::GIT_PR,
];

struct GitFx {
    fx: Fx,
    _repos: tempfile::TempDir,
    origin: PathBuf,
    cli: GitCli,
}

async fn git_fx() -> GitFx {
    let repos = tempfile::tempdir().unwrap();
    let cli = GitCli::new().hermetic(repos.path().join("gitconfig"));
    let origin = repos.path().join("origin.git");
    cli.init_bare(&origin, "main").await.unwrap();
    let seed = cli.init(&repos.path().join("seed"), "main").await.unwrap();
    std::fs::write(seed.dir().join("README.md"), "# Widgets\n").unwrap();
    seed.add_all().await.unwrap();
    seed.commit(
        "Initial commit",
        &Identity::new("Seed", "seed@example.invalid"),
    )
    .await
    .unwrap();
    seed.add_remote("origin", &origin.to_string_lossy())
        .await
        .unwrap();
    seed.push("origin", "main", &PushOptions::default())
        .await
        .unwrap();
    let clone = repos.path().join("clone");
    cli.clone_repo(
        &origin.to_string_lossy(),
        &clone,
        &CloneOptions {
            branch: None,
            depth: None,
            auth: None,
        },
    )
    .await
    .unwrap();

    let tool_cli = cli.clone();
    let fx = Fx::with(move |db, ws| {
        let tokens = Arc::new(MemoryTokenStore::default());
        let providers = Arc::new(DefaultProviderFactory::new(tokens.clone()).unwrap());
        let service = GitService::new(db, tokens, providers, tool_cli.clone());
        let worktrees = WorktreeManager::new(db.pool().clone(), tool_cli, ws.join("worktrees"));
        Extra {
            git: Some(GitTools::new(service, worktrees)),
            ..Extra::default()
        }
    })
    .await;
    fx.git
        .as_ref()
        .unwrap()
        .service
        .connect_repository(NewConnectedRepo {
            account_id: None,
            company_id: None,
            project_id: Some(fx.project),
            owner: "acme".into(),
            name: "widgets".into(),
            default_branch: Some("main".into()),
            local_path: Some(clone),
            pr_mode: PrMode::Manual,
            merge_strategy: MergeStrategy::default(),
            policy: RepoPolicy::default(),
            templates: Templates::default(),
        })
        .await
        .unwrap();
    GitFx {
        fx,
        _repos: repos,
        origin,
        cli,
    }
}

impl GitFx {
    /// Absolute path of Alice's worktree, from the worktree manager.
    async fn alice_worktree(&self) -> PathBuf {
        let w = self
            .fx
            .git
            .as_ref()
            .unwrap()
            .worktrees
            .for_task(self.fx.task)
            .await
            .unwrap();
        w.into_iter()
            .find(|w| w.employee_id == Some(self.fx.alice))
            .unwrap()
            .path
    }

    async fn start(&self) -> String {
        let r = self
            .fx
            .call(
                &self.fx.alice(ALL_GIT),
                "git.branch",
                json!({"action": "start"}),
            )
            .await;
        ok(&r);
        r.data["branch"].as_str().unwrap().to_string()
    }
}

#[tokio::test]
async fn status_before_start_explains_the_next_step() {
    let g = git_fx().await;
    let r =
        g.fx.call(&g.fx.alice(&[perm::GIT_READ]), "git.status", json!({}))
            .await;
    ok(&r);
    assert!(r.content.contains("action=start"), "{}", r.content);
    let log =
        g.fx.call(&g.fx.alice(&[perm::GIT_READ]), "git.log", json!({}))
            .await;
    ok(&log);
    assert!(log.content.contains("Initial commit"));
    assert!(log.untrusted, "commit messages are untrusted text");
}

#[tokio::test]
async fn start_commit_and_log_in_the_employees_own_worktree() {
    let g = git_fx().await;
    let branch = g.start().await;
    assert_ne!(branch, "main");
    let again =
        g.fx.call(
            &g.fx.alice(ALL_GIT),
            "git.branch",
            json!({"action": "start"}),
        )
        .await;
    ok(&again);
    assert_eq!(again.data["created"], false);

    let wt = g.alice_worktree().await;
    assert!(
        wt.starts_with(g.fx.dir.path()),
        "managed inside the workspace"
    );
    std::fs::write(wt.join("importer.rs"), "pub fn import() {}\n").unwrap();

    let status =
        g.fx.call(&g.fx.alice(ALL_GIT), "git.status", json!({}))
            .await;
    ok(&status);
    assert!(status.content.contains("importer.rs"), "{}", status.content);
    let diff =
        g.fx.call(
            &g.fx.alice(ALL_GIT),
            "git.diff",
            json!({"target": "working"}),
        )
        .await;
    ok(&diff);

    let r =
        g.fx.call(
            &g.fx.alice(ALL_GIT),
            "git.commit",
            json!({"message": "Add importer skeleton"}),
        )
        .await;
    assert_eq!(code(&r), "invalid_arguments");
    assert!(
        message(&r).contains("pass all: true or paths"),
        "{}",
        message(&r)
    );

    let r =
        g.fx.call(
            &g.fx.alice(ALL_GIT),
            "git.commit",
            json!({"message": "Add importer skeleton", "all": true}),
        )
        .await;
    ok(&r);
    assert_eq!(r.data["branch"], branch);
    let head = g.cli.open(&wt).await.unwrap();
    let commits = head.log("HEAD", 1).await.unwrap();
    assert_eq!(commits[0].subject, "Add importer skeleton");
    assert_eq!(commits[0].author_name, "Alice Smith");
    assert!(
        commits[0]
            .author_email
            .ends_with("employees.americanai.invalid")
    );

    let log = g.fx.call(&g.fx.alice(ALL_GIT), "git.log", json!({})).await;
    ok(&log);
    assert!(log.content.contains("Add importer skeleton"));
    assert!(!log.content.contains("Initial commit"), "branch scope only");

    let diff =
        g.fx.call(
            &g.fx.alice(ALL_GIT),
            "git.diff",
            json!({"target": "branch", "stat_only": true}),
        )
        .await;
    ok(&diff);
    assert!(diff.content.contains("importer.rs"));
}

#[tokio::test]
async fn policy_refusals_come_back_as_findings_and_nothing_is_committed() {
    let g = git_fx().await;
    g.start().await;
    let wt = g.alice_worktree().await;
    let before = g.cli.open(&wt).await.unwrap().head_commit().await.unwrap();
    std::fs::write(wt.join(".env"), "DATABASE_PASSWORD=hunter2hunter2\n").unwrap();
    let r =
        g.fx.call(
            &g.fx.alice(ALL_GIT),
            "git.commit",
            json!({"message": "Add config", "all": true}),
        )
        .await;
    assert_eq!(code(&r), "policy_denied");
    assert!(message(&r).contains(".env"), "{}", message(&r));
    assert!(message(&r).contains("BLOCKING"), "{}", message(&r));
    let after = g.cli.open(&wt).await.unwrap().head_commit().await.unwrap();
    assert_eq!(before, after);
}

#[tokio::test]
async fn paths_outside_the_worktree_are_rejected() {
    let g = git_fx().await;
    g.start().await;
    for bad in [
        "../../outside.txt",
        "C:/Windows/win.ini",
        "/etc/passwd",
        ":(top)x",
        "--all",
    ] {
        let r =
            g.fx.call(
                &g.fx.alice(ALL_GIT),
                "git.commit",
                json!({"message": "sneaky", "paths": [bad]}),
            )
            .await;
        assert_eq!(code(&r), "path_rejected", "{bad}");
        let r =
            g.fx.call(&g.fx.alice(ALL_GIT), "git.diff", json!({"paths": [bad]}))
                .await;
        assert_eq!(code(&r), "path_rejected", "{bad}");
    }
    // No tool accepts a filesystem path for the repository itself.
    let r =
        g.fx.call(&g.fx.alice(ALL_GIT), "git.status", json!({"path": "C:/"}))
            .await;
    assert_eq!(code(&r), "invalid_arguments");
}

#[tokio::test]
async fn protected_and_foreign_branches_are_off_limits() {
    let g = git_fx().await;
    g.start().await;
    for name in ["main", "release/1.0"] {
        let r =
            g.fx.call(
                &g.fx.alice(ALL_GIT),
                "git.branch",
                json!({"action": "switch", "name": name}),
            )
            .await;
        assert_eq!(code(&r), "policy_denied", "{name}");
        let r =
            g.fx.call(
                &g.fx.alice(ALL_GIT),
                "git.branch",
                json!({"action": "create", "name": name}),
            )
            .await;
        assert_eq!(code(&r), "policy_denied", "{name}");
    }
    ok(&g
        .fx
        .call(
            &g.fx.alice(ALL_GIT),
            "git.branch",
            json!({"action": "create", "name": "alice/csv-errors"}),
        )
        .await);

    // Bob, on his own task, has no worktree here and cannot use Alice's.
    let bob = g.fx.ctx(g.fx.bob, Some(g.fx.bob_task), ALL_GIT);
    let r =
        g.fx.call(
            &bob,
            "git.commit",
            json!({"message": "hijack", "all": true}),
        )
        .await;
    assert_eq!(code(&r), "execution");
    assert!(message(&r).contains("action=start"));
    // Bob in a run claiming Alice's task is refused: it is not his.
    let bob_on_alice = g.fx.ctx(g.fx.bob, Some(g.fx.task), ALL_GIT);
    let r =
        g.fx.call(
            &bob_on_alice,
            "git.commit",
            json!({"message": "hijack", "all": true}),
        )
        .await;
    assert_ne!(r.status, ToolStatus::Success);
}

#[tokio::test]
async fn a_default_branch_moved_from_a_worktree_is_not_where_new_work_starts() {
    let g = git_fx().await;
    g.start().await;
    // Alice commits in her worktree and moves the shared default branch to it.
    let path = g.alice_worktree().await;
    let mine = g.cli.open(&path).await.unwrap();
    std::fs::write(path.join("README.md"), "# Widgets, changed\n").unwrap();
    mine.add_all().await.unwrap();
    let commit = mine
        .commit(
            "docs: tidy",
            &Identity::new("Alice", "alice@example.invalid"),
        )
        .await
        .unwrap();
    let moved = std::process::Command::new("git")
        .args(["update-ref", "refs/heads/main", &commit])
        .current_dir(&path)
        .output()
        .unwrap();
    assert!(moved.status.success(), "{moved:?}");

    // Bob's new worktree is refused, in plain words, not started from it.
    let bob = g.fx.ctx(g.fx.bob, Some(g.fx.bob_task), ALL_GIT);
    let r =
        g.fx.call(&bob, "git.branch", json!({"action": "start"}))
            .await;
    assert_ne!(r.status, ToolStatus::Success);
    assert!(message(&r).contains("was moved"), "{}", message(&r));
}

#[tokio::test]
async fn runs_without_a_project_repository_cannot_use_git() {
    let g = git_fx().await;
    let r =
        g.fx.call(
            &g.fx.ctx(g.fx.loner, None, ALL_GIT),
            "git.status",
            json!({}),
        )
        .await;
    assert_ne!(r.status, ToolStatus::Success);
    let r =
        g.fx.call(
            &g.fx.alice(ALL_GIT),
            "git.status",
            json!({"repository": "globex/merger"}),
        )
        .await;
    assert_eq!(code(&r), "not_found");
}

#[tokio::test]
async fn push_is_held_for_approval_and_never_forced() {
    let g = git_fx().await;
    let branch = g.start().await;
    let wt = g.alice_worktree().await;
    std::fs::write(wt.join("importer.rs"), "pub fn import() {}\n").unwrap();
    ok(&g
        .fx
        .call(
            &g.fx.alice(ALL_GIT),
            "git.commit",
            json!({"message": "Add importer", "all": true}),
        )
        .await);

    let ctx =
        g.fx.alice(ALL_GIT)
            .with_policy(ApprovalPolicy::AskForHighRisk);
    let held = g.fx.call(&ctx, "git.push", json!({})).await;
    assert_eq!(held.status, ToolStatus::ApprovalPending);
    let origin = g.cli.open(&g.origin).await.unwrap();
    assert!(
        !origin.branch_exists(&branch).await.unwrap(),
        "nothing pushed yet"
    );

    let pending = g.fx.registry.approvals().list_pending(None).await.unwrap();
    let approval = pending.iter().find(|a| a.run_id == ctx.run_id).unwrap();
    g.fx.registry
        .approvals()
        .approve(approval.id, "owner", Some("ok"))
        .await
        .unwrap();
    let pushed = g.fx.registry.invoke_approved(&ctx, approval.id).await;
    ok(&pushed);
    assert!(origin.branch_exists(&branch).await.unwrap());

    let r =
        g.fx.call(&g.fx.alice(ALL_GIT), "git.push", json!({"force": true}))
            .await;
    assert_eq!(code(&r), "invalid_arguments", "there is no force option");

    let r =
        g.fx.call(
            &g.fx.alice(&[perm::GIT_READ, perm::GIT_WRITE]),
            "git.push",
            json!({}),
        )
        .await;
    assert_eq!(r.status, ToolStatus::Denied);
}

#[tokio::test]
async fn manual_mode_prepares_the_pull_request_without_opening_it() {
    let g = git_fx().await;
    g.start().await;
    let wt = g.alice_worktree().await;
    std::fs::write(wt.join("importer.rs"), "pub fn import() {}\n").unwrap();
    ok(&g
        .fx
        .call(
            &g.fx.alice(ALL_GIT),
            "git.commit",
            json!({"message": "Add importer", "all": true}),
        )
        .await);
    ok(&g.fx.call(&g.fx.alice(ALL_GIT), "git.push", json!({})).await);
    let r =
        g.fx.call(
            &g.fx.alice(ALL_GIT),
            "git.open_pull_request",
            json!({"summary": "Adds the CSV importer skeleton; tested with cargo test."}),
        )
        .await;
    ok(&r);
    assert_eq!(r.data["opened"], false);
    assert!(r.content.contains("NOT opened"));

    let ctx =
        g.fx.alice(ALL_GIT)
            .with_policy(ApprovalPolicy::AskForHighRisk);
    let held =
        g.fx.call(
            &ctx,
            "git.open_pull_request",
            json!({"summary": "Adds the CSV importer skeleton."}),
        )
        .await;
    assert_eq!(held.status, ToolStatus::ApprovalPending);
}

#[tokio::test]
async fn there_is_no_merge_tool() {
    let g = git_fx().await;
    assert!(g.fx.registered.iter().all(|id| !id.contains("merge")));
    let r =
        g.fx.call(&g.fx.alice(ALL_GIT), "git.merge", json!({}))
            .await;
    assert_ne!(r.status, ToolStatus::Success);
}

/// Git follows a Windows junction and would commit the files behind it.
#[cfg(windows)]
#[tokio::test]
async fn a_commit_leaves_out_files_behind_a_junction_and_says_so() {
    let g = git_fx().await;
    g.start().await;
    let wt = g.alice_worktree().await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("private.txt"), "private").unwrap();
    std::fs::write(wt.join("importer.rs"), "pub fn import() {}\n").unwrap();
    let link = wt.join("linked");
    let out = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link.to_string_lossy().trim_start_matches(r"\\?\"))
        .arg(outside.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");

    let commit = async |args: serde_json::Value| {
        let ctx = g.fx.alice(ALL_GIT);
        g.fx.call(&ctx, "git.commit", args).await
    };
    let left_out = |r: &ToolResult| {
        let said = r.render_for_model();
        assert!(said.contains("outside your worktree: "), "{said}");
    };
    // By name, in any spelling: nothing is left to commit.
    for path in [
        "linked/private.txt",
        "LINKED/private.txt",
        "linked",
        "linked/",
    ] {
        let r = commit(json!({"message": "Add it", "paths": [path]})).await;
        assert_ne!(r.status, ToolStatus::Success, "{path}: {r:?}");
        left_out(&r);
    }
    // Beside a real file, inside a wider path, or staged before.
    let git = g.cli.open(&wt).await.unwrap();
    git.add(&["linked"]).await.unwrap();
    let r = commit(json!({"message": "Add importer", "paths": [".", "linked/private.txt"]})).await;
    ok(&r);
    left_out(&r);
    git.add(&["linked"]).await.unwrap();
    left_out(&commit(json!({"message": "What is staged"})).await);
    std::fs::write(wt.join("second.rs"), "\n").unwrap();
    let r = commit(json!({"message": "Add second", "all": true})).await;
    ok(&r);
    left_out(&r);
    let tree = g.cli.open(&wt).await.unwrap().ls_tree("HEAD").await;
    let names: Vec<_> = tree.unwrap().into_iter().map(|e| e.path).collect();
    assert_eq!(names, ["README.md", "importer.rs", "second.rs"]);
}

// ---- secrets in what leaves ----------------------------------------------------------

/// Assembled at run time: no secret scanner should flag this file.
fn fake_key() -> String {
    ["ghp_", "aB3dE5gH7jK9mN1pQ2rS4tU6vW8xY0zC1dEf"].concat()
}

impl GitFx {
    /// Commit outside the tools, as a program an employee started could.
    async fn commit_file(&self, name: &str, text: &str, message: &str) {
        let git = self.cli.open(&self.alice_worktree().await).await.unwrap();
        std::fs::write(git.dir().join(name), text).unwrap();
        git.add_all().await.unwrap();
        let who = Identity::new("Alice", "alice@example.invalid");
        git.commit(message, &who).await.unwrap();
    }

    fn held(&self, r: &ToolResult) -> ApprovalId {
        assert_eq!(r.status, ToolStatus::ApprovalPending, "{r:?}");
        r.approval_id.unwrap()
    }

    async fn send_once(&self, ctx: &ToolContext, id: ApprovalId) -> ToolResult {
        let registry = &self.fx.registry;
        let store = registry.approvals();
        store.approve(id, "owner", None).await.unwrap();
        registry.invoke_approved(ctx, id).await
    }

    async fn on_origin(&self, branch: &str) -> bool {
        let git = self.cli.open(&self.alice_worktree().await).await.unwrap();
        git.ls_remote_branch(&self.origin.to_string_lossy(), branch, None)
            .await
            .unwrap()
            .is_some()
    }
}

#[tokio::test]
async fn a_push_with_a_secret_is_held_and_sent_once() {
    let g = git_fx().await;
    let branch = g.start().await;
    let ctx = g.fx.alice(ALL_GIT);
    g.commit_file("a.rs", &format!("let t = \"{}\";\n", fake_key()), "Add a")
        .await;
    let id = g.held(&g.fx.call(&ctx, "git.push", json!({})).await);
    assert!(!g.on_origin(&branch).await);
    let request = g.fx.registry.approvals().get(id).await.unwrap().unwrap();
    let why = request.outgoing.clone().unwrap();
    assert!(why.kinds.contains(&"github_token".into()), "{why:?}");
    assert_eq!(why.destination.as_deref(), Some("acme/widgets"));
    assert!(!format!("{request:?}").contains(&fake_key()[..12]));

    // The repository's own rule does not refuse what a person allowed.
    ok(&g.send_once(&ctx, id).await);
    assert!(g.on_origin(&branch).await);
}

/// Only the repository's own rule finds this one: no known format.
fn odd_secret(seed: &str) -> String {
    format!("password = \"{seed}kT9vQ2mZx7Lp4W\"\n")
}

#[tokio::test]
async fn what_is_committed_while_a_push_waits_is_not_sent_with_it() {
    let g = git_fx().await;
    let branch = g.start().await;
    let ctx = g.fx.alice(ALL_GIT);
    for (second, text) in [("b.txt", odd_secret("bB")), ("c.txt", "harmless\n".into())] {
        g.commit_file("a.txt", &odd_secret(second), "Add a").await;
        let id = g.held(&g.fx.call(&ctx, "git.push", json!({})).await);
        g.commit_file(second, &text, "Add more").await;
        let r = g.send_once(&ctx, id).await;
        assert_eq!(r.status, ToolStatus::Denied, "{r:?}");
        assert!(!g.on_origin(&branch).await);
        // The next push is a question again.
        let r = g.fx.call(&ctx, "git.push", json!({})).await;
        assert_ne!(g.held(&r), id);
    }

    // What the person now sees may go, up to that commit.
    let r = g.fx.call(&ctx, "git.push", json!({})).await;
    ok(&g.send_once(&ctx, g.held(&r)).await);
    assert!(g.on_origin(&branch).await);
    let git = g.cli.open(&g.alice_worktree().await).await.unwrap();
    assert_eq!(
        git.rev_parse(&format!("origin/{branch}")).await.unwrap(),
        git.head_commit().await.unwrap()
    );
}

#[tokio::test]
async fn a_held_pull_request_is_bound_to_its_commits() {
    let g = git_fx().await;
    g.start().await;
    let ctx = g.fx.alice(ALL_GIT);
    g.commit_file("a.txt", "a\n", "Add a").await;
    ok(&g.fx.call(&ctx, "git.push", json!({})).await);
    let args = json!({"summary": format!("Adds a. Test it with {}", fake_key())});
    let id = g.held(&g.fx.call(&ctx, "git.open_pull_request", args.clone()).await);
    g.commit_file("b.txt", &odd_secret("bB"), "Add b").await;
    let r = g.send_once(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Denied, "{r:?}");
    let id = g.held(&g.fx.call(&ctx, "git.open_pull_request", args).await);
    ok(&g.send_once(&ctx, id).await);
}

#[tokio::test]
async fn a_secret_that_a_later_commit_removes_is_still_found() {
    let g = git_fx().await;
    g.start().await;
    g.commit_file("a.txt", &format!("key {}\n", fake_key()), "Add a")
        .await;
    g.commit_file("a.txt", "no key\n", "Remove it").await;
    let r = g.fx.call(&g.fx.alice(ALL_GIT), "git.push", json!({})).await;
    g.held(&r);
}

#[tokio::test]
async fn a_secret_in_a_commit_message_a_binary_file_or_utf16_is_found() {
    let wide: String = fake_key().chars().flat_map(|c| [c, '\0']).collect();
    for (name, text, message) in [
        ("a.txt", "x\n".to_string(), format!("Use {}", fake_key())),
        ("notes.md", wide, "Add notes".into()),
        (
            "b.dat",
            format!("\0\u{1}{}\0", fake_key()),
            "Add data".into(),
        ),
    ] {
        let g = git_fx().await;
        g.start().await;
        // The employee marks everything as binary.
        g.commit_file(".gitattributes", "* -diff\n", "Attributes")
            .await;
        g.commit_file(name, &text, &message).await;
        let r = g.fx.call(&g.fx.alice(ALL_GIT), "git.push", json!({})).await;
        g.held(&r);
    }
}

#[tokio::test]
async fn commit_messages_and_pull_request_texts_are_checked() {
    let g = git_fx().await;
    g.start().await;
    let ctx = g.fx.alice(ALL_GIT);
    let wt = g.alice_worktree().await;
    std::fs::write(wt.join("a.rs"), "pub fn a() {}\n").unwrap();
    let message = format!("Sign in with {}", fake_key());
    let args = json!({"message": message, "all": true});
    g.held(&g.fx.call(&ctx, "git.commit", args).await);

    let args = json!({"message": "Add a", "all": true});
    ok(&g.fx.call(&ctx, "git.commit", args).await);
    ok(&g.fx.call(&ctx, "git.push", json!({})).await);
    let summary = format!("Adds a. Test it with {}", fake_key());
    let args = json!({ "summary": summary });
    g.held(&g.fx.call(&ctx, "git.open_pull_request", args).await);
    let args = json!({"summary": "Adds a, tested by hand."});
    ok(&g.fx.call(&ctx, "git.open_pull_request", args).await);
}
