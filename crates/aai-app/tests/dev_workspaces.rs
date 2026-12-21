//! Development workspaces through AppCore with a real git checkout: what is
//! listed, what a diff shows, and that cleaning up never loses work the
//! person was not shown.

use aai_app::AppCore;
use aai_app::dev_workspaces::{DevWorkspaceId, WorkspaceChange, WorkspaceDiff};
use aai_app::repo_actions::{
    RepoActionDraft, RepoActionKind, RepoActionPin, RepoActionRun, RepoActionRunStatus,
};
use aai_app::repos::ConnectRepositoryInput;
use aai_core::CoreError;
use aai_core::id::{CompanyId, TaskId};
use aai_git::pr::TemplateVars;
use aai_git::service::NewConnectedRepo;
use aai_git::worktree::NewWorktree;
use aai_git::{GitCli, ManagedWorktree, PrMode, RepoPolicy, RepositoryId, Templates};
use aai_org::NewCompany;
use aai_security::{
    Actor, AuditQuery, CompanyScope, NewCredential, NewUser, Role, Secret, SessionAuthority,
};
use aai_tasks::NewTask;
use aai_workforce::CompanyGit;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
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
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

struct World {
    core: AppCore,
    owner: Actor,
    authority: SessionAuthority,
    company: CompanyId,
    repo: RepositoryId,
    clone: PathBuf,
    dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let password = "Owner-long-Passw0rd".to_string();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password.clone())))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password))
        .await
        .unwrap()
        .0
        .actor();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let clone = dir.path().join("clone");
    std::fs::create_dir_all(&clone).unwrap();
    std::fs::write(clone.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(clone.join("b.txt"), "b\n").unwrap();
    std::fs::write(clone.join(".gitignore"), "node_modules/\n").unwrap();
    git(&clone, &["init", "-q", "-b", "main"]);
    git(&clone, &["add", "."]);
    git(&clone, &["commit", "-q", "-m", "feat: start"]);
    let project = core
        .owner_tasks()
        .create_project(aai_tasks::NewProject::new(company, "Site"))
        .await
        .unwrap()
        .id;
    let repo = core
        .git
        .connect_repository(NewConnectedRepo {
            account_id: None,
            company_id: None,
            project_id: Some(project),
            owner: "acme".into(),
            name: "demo".into(),
            default_branch: Some("main".into()),
            local_path: Some(clone.clone()),
            pr_mode: PrMode::AutoPr,
            merge_strategy: aai_git::provider::MergeStrategy::Squash,
            policy: RepoPolicy::default(),
            templates: Templates::default(),
        })
        .await
        .unwrap()
        .id;
    World {
        core,
        owner,
        authority,
        company,
        repo,
        clone,
        dir,
    }
}

impl World {
    async fn task(&self) -> TaskId {
        self.core
            .owner_tasks()
            .create_task(NewTask::new(self.company, "Fix it"))
            .await
            .unwrap()
            .id
    }

    /// The task's work folder, made (or made again) the way the app does.
    async fn folder(&self, task: TaskId) -> ManagedWorktree {
        CompanyGit::new(
            self.core.db.clone(),
            self.core.git.clone(),
            GitCli::new(),
            self.core.workspaces_dir(),
        )
        .worktrees(self.company)
        .unwrap()
        .create(NewWorktree {
            repo_root: self.clone.clone(),
            repository_id: Some(self.repo),
            base_ref: "main".into(),
            vars: TemplateVars {
                task_id: Some(task),
                title: "Fix it".into(),
                employee: "Ada".into(),
                ..TemplateVars::default()
            },
            branch: None,
        })
        .await
        .unwrap()
    }

    async fn diff(&self, id: DevWorkspaceId, path: &str) -> WorkspaceDiff {
        self.core
            .dev_workspace_diff(&self.owner, self.company, id, path)
            .await
            .unwrap()
    }

    /// What the person is shown before cleaning up: paths, and the list they send back.
    async fn shown(&self, id: DevWorkspaceId) -> (Vec<(String, bool)>, Vec<RepoActionPin>) {
        let p = self
            .core
            .dev_workspace_cleanup_preview(&self.owner, self.company, id)
            .await
            .unwrap();
        assert_eq!(p.blocked, None);
        p.unsaved
            .into_iter()
            .map(|u| {
                (
                    (u.path.clone(), u.ignored),
                    RepoActionPin {
                        path: u.path,
                        sha256: u.sha256,
                    },
                )
            })
            .unzip()
    }

    async fn blocked(&self, id: DevWorkspaceId) -> Option<String> {
        self.core
            .dev_workspace_cleanup_preview(&self.owner, self.company, id)
            .await
            .unwrap()
            .blocked
    }

    async fn clean_up(&self, id: DevWorkspaceId, seen: &[RepoActionPin]) -> Result<(), CoreError> {
        self.core
            .dev_workspace_clean_up(&self.owner, self.company, id, seen)
            .await
    }

    async fn listed(&self) -> usize {
        self.core
            .dev_workspaces(&self.owner, self.company)
            .await
            .unwrap()
            .len()
    }

    async fn ended(&self, run: &RepoActionRun) -> RepoActionRun {
        let start = Instant::now();
        loop {
            let r = self
                .core
                .repo_action_run_get(&self.owner, run.id)
                .await
                .unwrap();
            if r.status != RepoActionRunStatus::Running {
                return r;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{r:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Start an approved server in the task's folder.
    async fn serve(&self, task: TaskId) -> RepoActionRun {
        let draft = RepoActionDraft {
            kind: RepoActionKind::Server,
            name: "Serve".into(),
            command: if cfg!(windows) {
                "ping -n 60 127.0.0.1".into()
            } else {
                "sleep 60".into()
            },
            working_directory: None,
            timeout_secs: None,
        };
        let check = self
            .core
            .repo_action_check(&self.owner, self.repo, draft)
            .await
            .unwrap();
        assert_eq!(check.refused, None);
        let a = self
            .core
            .repo_action_approve(&self.owner, self.repo, check.draft, &check.sha256, None)
            .await
            .unwrap();
        self.core
            .repo_action_run(&self.owner, a.id, &a.sha256, Some(task), &[])
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_workspace_lists_what_changed_and_shows_each_file() {
    let w = world().await;
    let task = w.task().await;
    let f = w.folder(task).await;
    std::fs::write(f.path.join("a.txt"), "one\n2\n").unwrap();
    git(&f.path, &["commit", "-q", "-am", "fix: two"]);
    std::fs::remove_file(f.path.join("b.txt")).unwrap();
    std::fs::create_dir(f.path.join("src")).unwrap();
    std::fs::write(f.path.join("src/new.txt"), "hello\n").unwrap();
    std::fs::write(f.path.join(".env"), "PASSWORD=hunter2\n").unwrap();
    std::fs::write(f.path.join("pic.bin"), [0u8, 1, 2]).unwrap();
    // Named like a pattern for every file: it must only mean itself.
    std::fs::write(f.path.join("[ab].txt"), "x\n").unwrap();
    git(&f.path, &["add", "[ab].txt"]);
    std::fs::create_dir(f.path.join("node_modules")).unwrap();
    std::fs::write(f.path.join("node_modules/x.js"), "x").unwrap();

    let rows = w.core.dev_workspaces(&w.owner, w.company).await.unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.repository, "acme/demo");
    assert_eq!(row.project.as_deref(), Some("Site"));
    assert_eq!(row.task_title.as_deref(), Some("Fix it"));
    assert_eq!(row.branch, f.branch);
    assert_eq!(row.changed_files, Some(6));
    assert!(row.can_run_actions && !row.working && row.running.is_empty());
    assert!(!row.missing && row.problem.is_none());

    let d = w
        .core
        .dev_workspace(&w.owner, w.company, f.id)
        .await
        .unwrap();
    let files: Vec<_> = d
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.change, f.committed))
        .collect();
    assert_eq!(
        files,
        [
            (".env", WorkspaceChange::Added, false),
            ("[ab].txt", WorkspaceChange::Added, false),
            ("a.txt", WorkspaceChange::Modified, true),
            ("b.txt", WorkspaceChange::Deleted, false),
            ("pic.bin", WorkspaceChange::Added, false),
            ("src/new.txt", WorkspaceChange::Added, false),
        ]
    );

    let patch = |text: &str| WorkspaceDiff::Patch {
        text: text.into(),
        truncated: false,
    };
    assert_eq!(
        w.diff(f.id, "a.txt").await,
        patch("@@ -1,2 +1,2 @@\n one\n-two\n+2\n")
    );
    assert_eq!(w.diff(f.id, "b.txt").await, patch("@@ -1 +0,0 @@\n-b\n"));
    assert_eq!(w.diff(f.id, "[ab].txt").await, patch("@@ -0,0 +1 @@\n+x\n"));
    assert_eq!(
        w.diff(f.id, "src/new.txt").await,
        WorkspaceDiff::NewFile {
            text: "hello\n".into(),
            truncated: false
        }
    );
    assert_eq!(w.diff(f.id, ".env").await, WorkspaceDiff::Sensitive);
    assert_eq!(w.diff(f.id, "pic.bin").await, WorkspaceDiff::NotText);
    // Only files on the list are read, wherever the path leads.
    for path in ["../../../../clone/a.txt", "node_modules/x.js", ".git", ""] {
        assert_eq!(w.diff(f.id, path).await, WorkspaceDiff::Unchanged, "{path}");
    }
}

#[tokio::test]
async fn cleaning_up_shows_everything_unsaved_and_keeps_the_branch() {
    let w = world().await;
    let task = w.task().await;
    let f = w.folder(task).await;
    std::fs::write(f.path.join("done.txt"), "done\n").unwrap();
    git(&f.path, &["add", "."]);
    git(&f.path, &["commit", "-q", "-m", "feat: done"]);
    let commit = git(&f.path, &["rev-parse", "HEAD"]);
    std::fs::write(f.path.join("draft.txt"), "draft\n").unwrap();
    std::fs::create_dir(f.path.join("node_modules")).unwrap();
    std::fs::write(f.path.join("node_modules/x.js"), "x").unwrap();
    // Git is told not to look at this one; it is unsaved work all the same.
    git(&f.path, &["update-index", "--skip-worktree", "b.txt"]);
    std::fs::write(f.path.join("b.txt"), "hidden work\n").unwrap();

    let detail = w
        .core
        .dev_workspace(&w.owner, w.company, f.id)
        .await
        .unwrap();
    assert_eq!(detail.unreported, ["b.txt"]);

    let (mut paths, seen) = w.shown(f.id).await;
    paths.sort();
    assert_eq!(
        paths,
        [
            ("b.txt".to_string(), false),
            ("draft.txt".to_string(), false),
            ("node_modules/".to_string(), true),
        ]
    );

    // Not confirmed, or changed since: nothing is deleted.
    assert!(matches!(
        w.clean_up(f.id, &[]).await,
        Err(CoreError::Conflict(_))
    ));
    std::fs::write(f.path.join("draft.txt"), "a better draft\n").unwrap();
    assert!(matches!(
        w.clean_up(f.id, &seen).await,
        Err(CoreError::Conflict(_))
    ));
    assert_eq!(
        std::fs::read_to_string(f.path.join("draft.txt")).unwrap(),
        "a better draft\n"
    );

    let (_, seen) = w.shown(f.id).await;
    w.clean_up(f.id, &seen).await.unwrap();
    assert!(!f.path.exists());
    assert_eq!(w.listed().await, 0);
    assert_eq!(git(&w.clone, &["rev-parse", &f.branch]), commit);
    let audit = w
        .core
        .security
        .query_audit(&w.owner, &AuditQuery::default())
        .await
        .unwrap();
    let entry = audit
        .entries
        .iter()
        .find(|e| e.details["branch"] == f.branch.as_str())
        .expect("audited");
    assert_eq!(
        entry.details["unsaved_files_deleted"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    // The task goes on: the same folder and branch, with its commit.
    let again = w.folder(task).await;
    assert_eq!((again.id, &again.path), (f.id, &f.path));
    assert_eq!(git(&again.path, &["rev-parse", "HEAD"]), commit);
    assert!(again.path.join("done.txt").is_file());
    let row = &w.core.dev_workspaces(&w.owner, w.company).await.unwrap()[0];
    assert_eq!(row.changed_files, Some(1), "still counted from the start");
}

#[tokio::test]
async fn nothing_is_cleaned_up_while_something_runs_or_the_stop_is_on() {
    let w = world().await;
    let task = w.task().await;
    let f = w.folder(task).await;
    let run = w.serve(task).await;

    let row = &w.core.dev_workspaces(&w.owner, w.company).await.unwrap()[0];
    assert_eq!(row.running.len(), 1);
    assert_eq!(row.running[0].run_id, run.id);
    assert_eq!(row.running[0].name, "Serve");
    assert!(w.blocked(f.id).await.unwrap().contains("stop it first"));
    assert!(matches!(
        w.clean_up(f.id, &[]).await,
        Err(CoreError::Conflict(_))
    ));

    // The emergency stop ends what runs here, and nothing is deleted under it.
    w.core.set_emergency_stop(true).await.unwrap();
    assert_eq!(w.ended(&run).await.status, RepoActionRunStatus::Stopped);
    let refused = w.clean_up(f.id, &[]).await.unwrap_err();
    assert!(
        refused.is_refused_for(aai_core::RefusalCode::EmergencyStop),
        "{refused}"
    );
    assert!(f.path.is_dir());

    w.core.set_emergency_stop(false).await.unwrap();
    w.clean_up(f.id, &[]).await.unwrap();
    assert!(!f.path.exists());
}

/// Connected the way the dialog does it, with nothing set by hand: such a
/// repository has no project, and its work folders work all the same.
#[tokio::test]
async fn a_repository_connected_in_the_app_works_from_change_to_clean_up() {
    let mut w = world().await;
    let done = w
        .core
        .connect_repository(
            &w.owner,
            ConnectRepositoryInput {
                account_id: None,
                owner: "acme".into(),
                name: "shop".into(),
                local_path: w.dir.path().join("shop"),
                clone_url: Some(w.clone.display().to_string()),
                open_pull_requests: None,
                company_id: None,
                project_id: None,
            },
        )
        .await
        .unwrap()
        .repository;
    assert_eq!(done.project_id, None);
    w.repo = done.id;
    w.clone = done.local_path.unwrap();

    let task = w.task().await;
    let f = w.folder(task).await;
    let run = w.serve(task).await;
    let row = &w.core.dev_workspaces(&w.owner, w.company).await.unwrap()[0];
    assert_eq!(
        (row.repository.as_str(), &row.project),
        ("acme/shop", &None)
    );
    assert!(row.can_run_actions && row.problem.is_none());
    assert_eq!(row.running.len(), 1);
    w.core.repo_action_run_stop(&w.owner, run.id).await.unwrap();
    assert_eq!(w.ended(&run).await.status, RepoActionRunStatus::Stopped);

    std::fs::write(f.path.join("a.txt"), "one\nthree\n").unwrap();
    let WorkspaceDiff::Patch { text, .. } = w.diff(f.id, "a.txt").await else {
        panic!("a patch");
    };
    assert!(text.contains("+three"), "{text}");
    let (_, seen) = w.shown(f.id).await;
    w.clean_up(f.id, &seen).await.unwrap();
    assert_eq!(w.listed().await, 0);
}

#[tokio::test]
async fn commits_on_no_branch_are_not_deleted() {
    let w = world().await;
    let f = w.folder(w.task().await).await;
    git(&f.path, &["checkout", "-q", "--detach"]);
    // On no branch, but nothing new there.
    assert_eq!(w.blocked(f.id).await, None);
    std::fs::write(f.path.join("lost.txt"), "work\n").unwrap();
    git(&f.path, &["add", "."]);
    git(&f.path, &["commit", "-q", "-m", "feat: lost"]);
    std::fs::remove_file(f.path.join("lost.txt")).unwrap();
    git(&f.path, &["commit", "-q", "-am", "chore: gone again"]);

    let why = w.blocked(f.id).await.unwrap();
    assert!(why.contains("on no branch"), "{why}");
    assert!(w.clean_up(f.id, &[]).await.is_err());
    assert!(f.path.is_dir());
}

#[tokio::test]
async fn a_folder_deleted_by_hand_is_listed_and_can_be_taken_off_the_list() {
    let w = world().await;
    let f = w.folder(w.task().await).await;
    std::fs::remove_dir_all(&f.path).unwrap();
    let row = &w.core.dev_workspaces(&w.owner, w.company).await.unwrap()[0];
    assert!(row.missing && row.changed_files.is_none() && !row.can_run_actions);
    assert!(
        w.core
            .dev_workspace_folder(&w.owner, w.company, f.id)
            .await
            .is_err()
    );
    w.clean_up(f.id, &[]).await.unwrap();
    assert_eq!(w.listed().await, 0);
}

#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        // cmd takes a forward slash for a switch.
        .arg(link.to_string_lossy().replace('/', "\\"))
        .arg(target.to_string_lossy().replace('/', "\\"))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[cfg(windows)]
#[tokio::test]
async fn a_link_to_another_place_is_never_followed() {
    let w = world().await;
    let outside = w.dir.path().join("private");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("keep.txt"), "keep\n").unwrap();

    // Inside a workspace: the link goes, what it leads to stays.
    let f = w.folder(w.task().await).await;
    junction(&f.path.join("out"), &outside);
    std::fs::create_dir(f.path.join("dir")).unwrap();
    junction(&f.path.join("dir/out"), &outside);
    let (_, seen) = w.shown(f.id).await;
    w.clean_up(f.id, &seen).await.unwrap();
    assert!(!f.path.exists());
    assert!(outside.join("keep.txt").is_file());

    // In place of a workspace: not read, not opened, not deleted.
    let g = w.folder(w.task().await).await;
    std::fs::remove_dir_all(&g.path).unwrap();
    junction(&g.path, &outside);
    let d = w
        .core
        .dev_workspace(&w.owner, w.company, g.id)
        .await
        .unwrap();
    assert!(d.files.is_empty() && !d.workspace.can_run_actions);
    assert!(d.workspace.problem.unwrap().contains("replaced by a link"));
    assert!(
        w.core
            .dev_workspace_folder(&w.owner, w.company, g.id)
            .await
            .is_err()
    );
    assert!(w.blocked(g.id).await.is_some());
    assert!(w.clean_up(g.id, &[]).await.is_err());
    assert!(outside.join("keep.txt").is_file());
}

#[tokio::test]
async fn another_company_and_a_person_outside_see_nothing() {
    let w = world().await;
    let f = w.folder(w.task().await).await;
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Other"))
        .await
        .unwrap()
        .id;
    assert!(
        w.core
            .dev_workspaces(&w.owner, other)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        w.core.dev_workspace(&w.owner, other, f.id).await,
        Err(CoreError::NotFound { .. })
    ));

    let person = |name: &'static str, role, company| {
        let w = &w;
        async move {
            let password = format!("{name}-long-Passw0rd");
            let user = w
                .core
                .security
                .create_user(
                    &w.owner,
                    NewUser {
                        display_name: name.into(),
                        role,
                        scope: CompanyScope::only([company]),
                        credential: NewCredential::password(password.clone()),
                    },
                )
                .await
                .unwrap();
            w.authority
                .login(user.id, &Secret::new(password))
                .await
                .unwrap()
                .0
                .actor()
        }
    };
    let outsider = person("Eve", Role::Manager, other).await;
    assert!(w.core.dev_workspaces(&outsider, w.company).await.is_err());
    assert!(
        w.core
            .dev_workspace_diff(&outsider, w.company, f.id, "a.txt")
            .await
            .is_err()
    );
    // Looking is allowed to a viewer, deleting is not.
    let viewer = person("Vic", Role::Viewer, w.company).await;
    assert_eq!(
        w.core
            .dev_workspaces(&viewer, w.company)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        w.core
            .dev_workspace_clean_up(&viewer, w.company, f.id, &[])
            .await
            .is_err()
    );
    assert!(f.path.is_dir());
}
