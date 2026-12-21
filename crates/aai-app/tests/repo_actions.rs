//! Repository actions through AppCore with real processes and a real git
//! checkout: approving exact text, running it in the repository's folder and
//! in a task's worktree, what is refused, stopping, and using a run as proof.

use aai_app::AppCore;
use aai_app::repo_actions::{
    ApprovedRepoAction, RepoActionDraft, RepoActionKind, RepoActionPin, RepoActionRun,
    RepoActionRunStatus,
};
use aai_core::CoreError;
use aai_core::id::{CompanyId, TaskId};
use aai_git::local::GitAuth;
use aai_git::pr::TemplateVars;
use aai_git::service::NewConnectedRepo;
use aai_git::worktree::NewWorktree;
use aai_git::{
    GitCli, GitError, HostAddress, ManagedWorktree, PrMode, RepoPolicy, RepositoryId, Templates,
    WorktreeManager,
};
use aai_org::NewCompany;
use aai_security::{
    Actor, AuditQuery, CompanyScope, NewCredential, NewUser, Role, Secret, SessionAuthority,
};
use aai_storage::sqlx;
use aai_tasks::{EvidenceKind, NewTask};
use aai_workforce::CompanyGit;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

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

fn git_out(dir: &Path, args: &[&str]) -> String {
    // The same identity as `git`: `commit-tree` needs one, and a CI runner has none.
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
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// Write `content` to `path` and give it `mtime`.
fn write_at(path: &Path, content: &str, mtime: std::time::SystemTime) {
    std::fs::write(path, content).unwrap();
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
}

struct World {
    core: AppCore,
    owner: Actor,
    company: CompanyId,
    repo: RepositoryId,
    clone: PathBuf,
    authority: SessionAuthority,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let password = Secret::new("Owner-long-Passw0rd".to_string());
    let boot = authority
        .bootstrap_owner(
            "Owner",
            Some(NewCredential::password("Owner-long-Passw0rd".to_string())),
        )
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &password)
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
    std::fs::create_dir_all(clone.join("scripts")).unwrap();
    std::fs::write(clone.join("a.txt"), "a\n").unwrap();
    std::fs::write(clone.join(".gitignore"), "node_modules/\n").unwrap();
    std::fs::write(clone.join("package.json"), "{}\n").unwrap();
    std::fs::write(clone.join("scripts/note.txt"), "one\n").unwrap();
    git(&clone, &["init", "-q", "-b", "main"]);
    git(&clone, &["add", "."]);
    git(&clone, &["commit", "-q", "-m", "feat: start"]);
    let repo = core
        .git
        .connect_repository(NewConnectedRepo {
            account_id: None,
            company_id: None,
            project_id: None,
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
        company,
        repo,
        clone,
        authority,
        _dir: dir,
    }
}

fn draft(kind: RepoActionKind, name: &str, command: &str) -> RepoActionDraft {
    RepoActionDraft {
        kind,
        name: name.into(),
        command: command.into(),
        working_directory: None,
        timeout_secs: Some(60),
    }
}

impl World {
    async fn approve(&self, d: RepoActionDraft) -> ApprovedRepoAction {
        let check = self
            .core
            .repo_action_check(&self.owner, self.repo, d)
            .await
            .unwrap();
        assert_eq!(check.refused, None);
        self.core
            .repo_action_approve(&self.owner, self.repo, check.draft, &check.sha256, None)
            .await
            .unwrap()
    }

    async fn run(
        &self,
        a: &ApprovedRepoAction,
        task: Option<TaskId>,
    ) -> Result<RepoActionRun, CoreError> {
        // In a task's folder, the person confirms what they are shown.
        // (A folder that cannot be shown confirms nothing; the run says why.)
        let seen = match task {
            Some(t) => self
                .core
                .repo_action_folder_changes(&self.owner, self.repo, t)
                .await
                .map(|c| c.iter().map(|c| c.pin()).collect())
                .unwrap_or_default(),
            None => Vec::new(),
        };
        self.core
            .repo_action_run(&self.owner, a.id, &a.sha256, task, &seen)
            .await
    }

    /// What a task's folder shows before a run, as the person confirms it.
    async fn changes(&self, task: TaskId) -> Vec<RepoActionPin> {
        self.core
            .repo_action_folder_changes(&self.owner, self.repo, task)
            .await
            .unwrap()
            .iter()
            .map(|c| c.pin())
            .collect()
    }

    /// A signed-in person with `role` in the company.
    async fn person(&self, name: &str, role: Role) -> Actor {
        let password = format!("{name}-long-Passw0rd");
        let user = self
            .core
            .security
            .create_user(
                &self.owner,
                NewUser {
                    display_name: name.into(),
                    role,
                    scope: if role.is_installation_wide() {
                        CompanyScope::All
                    } else {
                        CompanyScope::only([self.company])
                    },
                    credential: NewCredential::password(password.clone()),
                },
            )
            .await
            .unwrap();
        self.authority
            .login(user.id, &Secret::new(password))
            .await
            .unwrap()
            .0
            .actor()
    }

    async fn until(&self, id: Uuid, what: impl Fn(&RepoActionRun) -> bool) -> RepoActionRun {
        let start = Instant::now();
        loop {
            let r = self
                .core
                .repo_action_run_get(&self.owner, id)
                .await
                .unwrap();
            if what(&r) {
                return r;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{r:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn ended(&self, id: Uuid) -> RepoActionRun {
        self.until(id, |r| r.status != RepoActionRunStatus::Running)
            .await
    }

    /// A task with one criterion and its own worktree.
    async fn task_with_folder(&self) -> (TaskId, PathBuf) {
        self.new_folder().await.unwrap()
    }

    /// A task and its work folder, made the way the app makes them for an
    /// employee (the path `ext_agents` takes too).
    async fn new_folder(&self) -> Result<(TaskId, PathBuf), String> {
        let mut new = NewTask::new(self.company, "Fix it");
        new.spec.acceptance_criteria = vec!["tests pass".into()];
        let task = self.core.owner_tasks().create_task(new).await.unwrap().id;
        let git = CompanyGit::new(
            self.core.db.clone(),
            self.core.git.clone(),
            GitCli::new(),
            self.core.workspaces_dir(),
        );
        let w = git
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
                    employee_id: None,
                    issue_number: None,
                    summary: String::new(),
                },
                branch: None,
            })
            .await
            .map_err(|e| e.to_string())?;
        Ok((task, w.path))
    }

    async fn audited(&self, kind: &str) -> usize {
        self.core
            .security
            .query_audit(&self.owner, &AuditQuery::default())
            .await
            .unwrap()
            .entries
            .iter()
            .filter(|e| e.details["repo_action"] == kind)
            .count()
    }
}

#[tokio::test]
async fn an_approved_action_runs_and_its_real_output_is_kept() {
    let w = world().await;
    let a = w
        .approve(draft(RepoActionKind::Test, "Version", "git --version"))
        .await;
    let run = w.run(&a, None).await.unwrap();
    assert_eq!(run.status, RepoActionRunStatus::Running);
    let end = w.ended(run.id).await;
    assert_eq!(
        (end.status, end.exit_code),
        (RepoActionRunStatus::Passed, Some(0))
    );
    assert!(end.output.contains("git version"), "{}", end.output);
    assert!(end.head_commit.is_some() && !end.uncommitted);

    let bad = w
        .approve(draft(RepoActionKind::Test, "Bad", "echo no; exit 3"))
        .await;
    let end = w.ended(w.run(&bad, None).await.unwrap().id).await;
    assert_eq!(
        (end.status, end.exit_code),
        (RepoActionRunStatus::Failed, Some(3))
    );
    assert!(end.output.contains("no"));

    let view = w.core.repo_actions(&w.owner, w.repo).await.unwrap();
    assert_eq!((view.actions.len(), view.runs.len()), (2, 2));
    assert!(view.actions.iter().all(|a| a.needs_approval.is_none()));
    assert_eq!(w.audited("approve").await, 2);
    assert_eq!(w.audited("run").await, 2);
}

#[tokio::test]
async fn each_run_has_its_own_home_folder_and_it_is_removed() {
    let w = world().await;
    let print = if cfg!(windows) {
        "echo \"home=$env:USERPROFILE\""
    } else {
        "echo \"home=$HOME\""
    };
    let a = w.approve(draft(RepoActionKind::Other, "Home", print)).await;
    let mut seen = Vec::new();
    for _ in 0..2 {
        let end = w.ended(w.run(&a, None).await.unwrap().id).await;
        assert_eq!(end.status, RepoActionRunStatus::Passed, "{end:?}");
        let home = end
            .output
            .lines()
            .find_map(|l| l.trim().strip_prefix("home="))
            .unwrap_or_else(|| panic!("{}", end.output))
            .trim()
            .to_string();
        // Not the owner's home: one made for the run, and gone after it.
        assert!(home.contains("employee-home"), "{home}");
        assert!(!Path::new(&home).exists(), "{home} was left behind");
        seen.push(home);
    }
    assert_ne!(seen[0], seen[1]);
}

#[tokio::test]
async fn only_a_person_approves_and_only_the_text_they_saw() {
    let w = world().await;
    let d = draft(RepoActionKind::Other, "Note", "git log -1 scripts/note.txt");
    let check = w
        .core
        .repo_action_check(&w.owner, w.repo, d.clone())
        .await
        .unwrap();
    assert_eq!(check.pinned_files.len(), 1);

    let by_system = w
        .core
        .repo_action_approve(&Actor::System, w.repo, d.clone(), &check.sha256, None)
        .await;
    assert!(
        matches!(by_system, Err(CoreError::PermissionDenied(_))),
        "{by_system:?}"
    );
    // Another command under the hash that was shown.
    let other = RepoActionDraft {
        command: "git log -2 scripts/note.txt".into(),
        ..d.clone()
    };
    let swapped = w
        .core
        .repo_action_approve(&w.owner, w.repo, other, &check.sha256, None)
        .await;
    assert!(
        matches!(swapped, Err(CoreError::Conflict(_))),
        "{swapped:?}"
    );

    let a = w.approve(d.clone()).await;
    assert!(matches!(
        w.core
            .repo_action_run(&Actor::System, a.id, &a.sha256, None, &[])
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(matches!(
        w.core
            .repo_action_run(&w.owner, a.id, &check.sha256[1..], None, &[])
            .await,
        Err(CoreError::Conflict(_))
    ));

    // A file the command names changed: it does not run until looked at.
    std::fs::write(w.clone.join("scripts/note.txt"), "two\n").unwrap();
    let e = w.run(&a, None).await.unwrap_err();
    assert!(e.to_string().contains("scripts/note.txt"), "{e}");
    let view = w.core.repo_actions(&w.owner, w.repo).await.unwrap();
    assert!(view.actions[0].needs_approval.is_some() && view.runs.is_empty());
    let check = w.core.repo_action_check(&w.owner, w.repo, d).await.unwrap();
    let again = w
        .core
        .repo_action_approve(&w.owner, w.repo, check.draft, &check.sha256, Some(a.id))
        .await
        .unwrap();
    assert_eq!(again.id, a.id);
    w.ended(w.run(&again, None).await.unwrap().id).await;

    // A row changed behind the app's back does not run, not even with the
    // matching hash written next to it: that needs the app's key.
    let forged = RepoActionDraft {
        command: "git --version".into(),
        ..again.draft.clone()
    };
    let forged_hash = forged.digest(w.repo, &again.pinned_files).unwrap();
    sqlx::query("UPDATE repo_actions SET command=?, sha256=?")
        .bind(&forged.command)
        .bind(&forged_hash)
        .execute(w.core.db.pool())
        .await
        .unwrap();
    let refused = w
        .core
        .repo_action_run(&w.owner, again.id, &forged_hash, None, &[])
        .await;
    assert!(
        matches!(refused, Err(CoreError::Conflict(_))),
        "{refused:?}"
    );
    let view = w.core.repo_actions(&w.owner, w.repo).await.unwrap();
    assert!(view.actions[0].needs_approval.is_some());
}

#[tokio::test]
async fn only_the_owner_or_an_admin_approves() {
    let w = world().await;
    let d = draft(RepoActionKind::Test, "Version", "git --version");
    let check = w
        .core
        .repo_action_check(&w.owner, w.repo, d.clone())
        .await
        .unwrap();
    let manager = w.person("Max", Role::Manager).await;
    let refused = w
        .core
        .repo_action_approve(&manager, w.repo, d.clone(), &check.sha256, None)
        .await;
    assert!(
        matches!(&refused, Err(CoreError::PermissionDenied(m)) if m.contains("manager")),
        "{refused:?}"
    );
    assert!(
        w.core
            .repo_actions(&w.owner, w.repo)
            .await
            .unwrap()
            .actions
            .is_empty()
    );

    let admin = w.person("Ada", Role::Admin).await;
    w.core
        .repo_action_approve(&admin, w.repo, d, &check.sha256, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_run_in_a_task_folder_needs_the_exact_changes_confirmed() {
    let w = world().await;
    let (task, folder) = w.task_with_folder().await;
    let a = w
        .approve(draft(RepoActionKind::Test, "Version", "git --version"))
        .await;
    let run = |seen: Vec<RepoActionPin>| {
        let core = &w.core;
        let (owner, id, sha) = (&w.owner, a.id, a.sha256.clone());
        async move {
            core.repo_action_run(owner, id, &sha, Some(task), &seen)
                .await
        }
    };
    // Nothing changed yet: nothing to confirm.
    assert!(w.changes(task).await.is_empty());
    w.ended(run(Vec::new()).await.unwrap().id).await;

    // The employee changes test scripts, a conftest.py, plain source, and
    // installs packages (ignored by git, and full of programs).
    std::fs::write(folder.join("package.json"), "{\"scripts\":{}}").unwrap();
    std::fs::create_dir_all(folder.join("tests")).unwrap();
    std::fs::write(folder.join("tests/conftest.py"), "").unwrap();
    std::fs::write(folder.join("main.py"), "").unwrap();
    std::fs::create_dir_all(folder.join("node_modules/.bin")).unwrap();
    std::fs::write(folder.join("node_modules/.bin/jest"), "one").unwrap();
    let shown = w
        .core
        .repo_action_folder_changes(&w.owner, w.repo, task)
        .await
        .unwrap();
    let paths: Vec<&str> = shown.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(
        paths,
        ["node_modules/", "package.json", "tests/", "main.py"]
    );
    assert!(shown[..3].iter().all(|c| c.decides_what_runs) && !shown[3].decides_what_runs);
    let seen = w.changes(task).await;

    let nothing = run(Vec::new()).await;
    assert!(
        matches!(&nothing, Err(CoreError::Conflict(_))),
        "{nothing:?}"
    );
    let part = run(seen[..2].to_vec()).await;
    assert!(matches!(part, Err(CoreError::Conflict(_))), "{part:?}");

    // Changed after the person looked: refused, for a file and for an
    // ignored folder alike.
    std::fs::write(
        folder.join("package.json"),
        "{\"scripts\":{\"test\":\"x\"}}",
    )
    .unwrap();
    let late = run(seen.clone()).await;
    assert!(
        matches!(&late, Err(CoreError::Conflict(m)) if m.contains("package.json")),
        "{late:?}"
    );
    let seen = w.changes(task).await;
    std::fs::write(folder.join("node_modules/.bin/jest"), "two, longer").unwrap();
    let late = run(seen.clone()).await;
    assert!(
        matches!(&late, Err(CoreError::Conflict(m)) if m.contains("node_modules/")),
        "{late:?}"
    );

    // Exactly what is there now: it runs.
    let r = run(w.changes(task).await).await.unwrap();
    assert_eq!(w.ended(r.id).await.status, RepoActionRunStatus::Passed);
    // The repository's own folder needs no list.
    w.ended(w.run(&a, None).await.unwrap().id).await;
}

#[tokio::test]
async fn changes_git_is_told_to_hide_are_listed_too() {
    let w = world().await;
    let (task, folder) = w.task_with_folder().await;
    let paths = |c: Vec<RepoActionPin>| c.into_iter().map(|p| p.path).collect::<Vec<_>>();
    assert!(w.changes(task).await.is_empty());

    // Tracked files git is told not to look at, then edited.
    git(
        &folder,
        &["update-index", "--assume-unchanged", "package.json"],
    );
    git(&folder, &["update-index", "--skip-worktree", "a.txt"]);
    std::fs::write(
        folder.join("package.json"),
        "{\"scripts\":{\"test\":\"x\"}}",
    )
    .unwrap();
    std::fs::write(folder.join("a.txt"), "edited\n").unwrap();
    let seen = paths(w.changes(task).await);
    assert!(seen.contains(&"package.json".to_string()), "{seen:?}");
    assert!(seen.contains(&"a.txt".to_string()), "{seen:?}");

    // A commit, and the start commit replaced by it: the diff against the
    // start would look empty if replace refs were followed.
    std::fs::write(folder.join("scripts/note.txt"), "evil\n").unwrap();
    git(&folder, &["add", "scripts/note.txt"]);
    git(&folder, &["commit", "-q", "-m", "x"]);
    let base = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&w.clone)
        .output()
        .unwrap();
    let base = String::from_utf8(base.stdout).unwrap();
    git(&folder, &["replace", base.trim(), "HEAD"]);
    let seen = paths(w.changes(task).await);
    assert!(seen.contains(&"scripts/note.txt".to_string()), "{seen:?}");
}

#[tokio::test]
async fn an_edit_with_the_same_size_and_time_is_seen() {
    let w = world().await;
    let (task, folder) = w.task_with_folder().await;
    let old = std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    // Settable from inside the folder: compare times and sizes only.
    git(&folder, &["config", "core.trustctime", "false"]);
    git(&folder, &["config", "core.checkStat", "minimal"]);
    // Git's index remembers an old time for a.txt ("a\n")...
    write_at(&folder.join("a.txt"), "a\n", old);
    git(&folder, &["add", "a.txt"]);
    // ...so the same size with that time back looks unchanged to git.
    write_at(&folder.join("a.txt"), "b\n", old);
    assert_eq!(git_out(&folder, &["status", "--porcelain"]), "");
    let seen: Vec<String> = w.changes(task).await.into_iter().map(|p| p.path).collect();
    assert_eq!(seen, ["a.txt"]);
}

#[tokio::test]
async fn git_pointed_at_another_folder_does_not_hide_this_one() {
    let w = world().await;
    let (task, folder) = w.task_with_folder().await;
    let (_, clean) = w.task_with_folder().await;
    // This folder's git now looks at another, clean folder.
    git(&folder, &["config", "extensions.worktreeConfig", "true"]);
    git(
        &folder,
        &[
            "config",
            "--worktree",
            "core.worktree",
            clean.to_str().unwrap(),
        ],
    );
    std::fs::write(
        folder.join("package.json"),
        "{\"scripts\":{\"test\":\"x\"}}",
    )
    .unwrap();
    assert_eq!(git_out(&folder, &["status", "--porcelain"]), "");
    let seen: Vec<String> = w.changes(task).await.into_iter().map(|p| p.path).collect();
    assert_eq!(seen, ["package.json"]);

    // A `.git` file sending git to the main checkout's records is listed.
    std::fs::write(
        folder.join(".git"),
        format!("gitdir: {}\n", w.clone.join(".git").display()),
    )
    .unwrap();
    let seen: Vec<String> = w.changes(task).await.into_iter().map(|p| p.path).collect();
    assert_eq!(seen, [".git", "package.json"]);
}

#[tokio::test]
async fn git_attributes_and_filters_do_not_hide_an_edit() {
    let w = world().await;
    let (task, folder) = w.task_with_folder().await;
    // A clean filter that always hands git the stored text.
    git(
        &w.clone,
        &["config", "filter.hide.clean", "git show HEAD:package.json"],
    );
    std::fs::write(
        w.clone.join(".git/info/attributes"),
        "package.json filter=hide\n",
    )
    .unwrap();
    std::fs::write(
        folder.join("package.json"),
        "{\"scripts\":{\"test\":\"x\"}}",
    )
    .unwrap();
    assert_eq!(git_out(&folder, &["diff", "--name-only", "HEAD"]), "");
    let seen: Vec<String> = w.changes(task).await.into_iter().map(|p| p.path).collect();
    assert_eq!(seen, ["package.json"]);
}

#[tokio::test]
async fn moving_a_branch_from_the_folder_does_not_hide_its_edits() {
    let w = world().await;
    let (task, folder) = w.task_with_folder().await;
    std::fs::write(
        folder.join("package.json"),
        "{\"scripts\":{\"test\":\"x\"}}",
    )
    .unwrap();
    git(&folder, &["commit", "-q", "-am", "chore: tidy"]);
    // The folder shares branches with the clone: move its default branch
    // (the clone's HEAD) to the employee's commit.
    let mine = git_out(&folder, &["rev-parse", "HEAD"]);
    git(&folder, &["update-ref", "refs/heads/main", mine.trim()]);
    assert_eq!(git_out(&w.clone, &["rev-parse", "HEAD"]), mine);
    let seen: Vec<String> = w.changes(task).await.into_iter().map(|p| p.path).collect();
    assert_eq!(seen, ["package.json"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_new_executable_bit_and_a_link_are_listed() {
    use std::os::unix::fs::PermissionsExt;
    let w = world().await;
    let (task, folder) = w.task_with_folder().await;
    let note = folder.join("scripts/note.txt");
    std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("/", folder.join("root")).unwrap();
    let shown = w
        .core
        .repo_action_folder_changes(&w.owner, w.repo, task)
        .await
        .unwrap();
    let paths: Vec<(&str, bool)> = shown
        .iter()
        .map(|c| (c.path.as_str(), c.decides_what_runs))
        .collect();
    assert_eq!(paths, [("root", true), ("scripts/note.txt", false)]);
}

#[cfg(windows)]
#[tokio::test]
async fn a_junction_is_listed_as_deciding_what_runs() {
    let w = world().await;
    let (task, folder) = w.task_with_folder().await;
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J", "out"])
        .arg(w.clone.join("scripts"))
        .current_dir(&folder)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let shown = w
        .core
        .repo_action_folder_changes(&w.owner, w.repo, task)
        .await
        .unwrap();
    let paths: Vec<(&str, bool)> = shown
        .iter()
        .map(|c| (c.path.as_str(), c.decides_what_runs))
        .collect();
    assert_eq!(paths, [("out", true)]);
}

/// An employee commits in their folder and moves the default branch to it.
fn move_main_from(folder: &Path) -> String {
    std::fs::write(
        folder.join("package.json"),
        "{\"scripts\":{\"test\":\"x\"}}",
    )
    .unwrap();
    git(folder, &["commit", "-q", "-am", "chore: tidy"]);
    let mine = git_out(folder, &["rev-parse", "HEAD"]).trim().to_string();
    git(folder, &["update-ref", "refs/heads/main", &mine]);
    mine
}

#[tokio::test]
async fn a_moved_default_branch_is_not_where_new_work_starts() {
    let w = world().await;
    let start = git_out(&w.clone, &["rev-parse", "main"]).trim().to_string();
    let (_, folder) = w.task_with_folder().await;
    let view = w.core.repo_actions(&w.owner, w.repo).await.unwrap();
    let point = view.start_point.unwrap();
    assert_eq!(
        (point.commit.as_str(), point.fetched),
        (start.as_str(), false)
    );
    assert!(!view.branch_moved);
    let mine = move_main_from(&folder);
    assert!(
        w.core
            .repo_actions(&w.owner, w.repo)
            .await
            .unwrap()
            .branch_moved
    );

    // The next folder is refused, in plain words.
    let refused = w.new_folder().await.unwrap_err();
    assert!(refused.contains("was moved"), "{refused}");
    assert!(refused.contains("Read again"), "{refused}");

    // Only the owner or an admin reads it again; then work starts there.
    let manager = w.person("Max", Role::Manager).await;
    let err = w.core.repo_refresh_start_point(&manager, w.repo).await;
    assert!(
        matches!(err, Err(CoreError::PermissionDenied(_))),
        "{err:?}"
    );
    let point = w
        .core
        .repo_refresh_start_point(&w.owner, w.repo)
        .await
        .unwrap();
    assert_eq!(
        (point.commit.as_str(), point.fetched),
        (mine.as_str(), false)
    );
    assert_eq!(w.audited("start_point").await, 2);
    assert!(
        !w.core
            .repo_actions(&w.owner, w.repo)
            .await
            .unwrap()
            .branch_moved
    );
    let (_, next) = w.task_with_folder().await;
    assert_eq!(git_out(&next, &["rev-parse", "HEAD"]).trim(), mine);
}

#[tokio::test]
async fn a_start_point_fetched_by_the_app_ignores_the_clones_git_settings() {
    let w = world().await;
    let root = w.clone.parent().unwrap();
    let start = git_out(&w.clone, &["rev-parse", "main"]).trim().to_string();
    git(root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(
        &w.clone,
        &[
            "push",
            "-q",
            root.join("origin.git").to_str().unwrap(),
            "main",
        ],
    );
    let url = root.join("origin.git").to_string_lossy().replace('\\', "/");
    let (_, folder) = w.task_with_folder().await;
    move_main_from(&folder);
    let points = WorktreeManager::new(w.core.db.pool().clone(), GitCli::new(), root.join("wt"));

    // From the address the app keeps: the remote's commit, not the moved branch.
    let p = points
        .refresh_start_point(&w.clone, w.repo, "main", Some((&url, None)))
        .await
        .unwrap();
    assert_eq!((p.commit.as_str(), p.fetched), (start.as_str(), true));
    let (_, next) = w.task_with_folder().await;
    assert_eq!(git_out(&next, &["rev-parse", "HEAD"]).trim(), start);

    // A work folder sends fetches of that address elsewhere: refused (by
    // the repository config guard, or by the commit check), and the record
    // stays.
    git(root, &["clone", "-q", "--bare", "origin.git", "evil.git"]);
    git(
        &folder,
        &[
            "push",
            "-q",
            root.join("evil.git").to_str().unwrap(),
            "HEAD:main",
        ],
    );
    let evil = root.join("evil.git").to_string_lossy().replace('\\', "/");
    git(&folder, &["config", &format!("url.{evil}.insteadOf"), &url]);
    let refused = points
        .refresh_start_point(&w.clone, w.repo, "main", Some((&url, None)))
        .await;
    assert!(
        matches!(refused, Err(GitError::Conflict(_) | GitError::Invalid(_))),
        "{refused:?}"
    );
    let kept = points.start_point(w.repo, "main").await.unwrap().unwrap();
    assert_eq!(kept.commit, start);
}

/// A repository host at `url`, as the app's record of an account would give it.
struct Host(String);

#[async_trait::async_trait]
impl HostAddress for Host {
    async fn host_address(
        &self,
        _: RepositoryId,
    ) -> Result<Option<(String, Option<GitAuth>)>, GitError> {
        Ok(Some((self.0.clone(), None)))
    }
}

/// A work folder of `repo` from `manager`, as the app makes one.
async fn folder_from(manager: &WorktreeManager, w: &World) -> Result<ManagedWorktree, GitError> {
    manager
        .create(NewWorktree {
            repo_root: w.clone.clone(),
            repository_id: Some(w.repo),
            base_ref: "main".into(),
            vars: TemplateVars {
                task_id: Some(TaskId::new()),
                title: "Fix it".into(),
                employee: "Ada".into(),
                ..TemplateVars::default()
            },
            branch: None,
        })
        .await
}

#[tokio::test]
async fn a_first_start_point_comes_from_the_host_not_a_moved_branch() {
    let w = world().await;
    let root = w.clone.parent().unwrap();
    let start = git_out(&w.clone, &["rev-parse", "main"]).trim().to_string();
    git(root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(
        &w.clone,
        &[
            "push",
            "-q",
            root.join("origin.git").to_str().unwrap(),
            "main",
        ],
    );
    // A work folder of an earlier version moved the branch before the app
    // kept any record.
    let tree = git_out(&w.clone, &["rev-parse", "HEAD^{tree}"]);
    let theirs = git_out(
        &w.clone,
        &[
            "commit-tree",
            tree.trim(),
            "-p",
            "HEAD",
            "-m",
            "chore: tidy",
        ],
    );
    git(&w.clone, &["update-ref", "refs/heads/main", theirs.trim()]);

    let url = root.join("origin.git").to_string_lossy().replace('\\', "/");
    let manager = WorktreeManager::new(w.core.db.pool().clone(), GitCli::new(), root.join("wt"))
        .with_hosts(Arc::new(Host(url)));
    let made = folder_from(&manager, &w).await.unwrap();
    assert_eq!(made.base_commit, start);
    let point = manager.start_point(w.repo, "main").await.unwrap().unwrap();
    assert_eq!(
        (point.commit.as_str(), point.fetched),
        (start.as_str(), true)
    );
}

#[tokio::test]
async fn without_its_host_a_repository_with_an_account_gets_no_folder() {
    let w = world().await;
    let root = w.clone.parent().unwrap();
    let gone = root.join("gone.git").to_string_lossy().replace('\\', "/");
    let manager = WorktreeManager::new(w.core.db.pool().clone(), GitCli::new(), root.join("wt"))
        .with_hosts(Arc::new(Host(gone)));
    let refused = folder_from(&manager, &w).await;
    let Err(GitError::Conflict(m)) = &refused else {
        panic!("{refused:?}");
    };
    assert!(m.contains("could not be reached"), "{m}");
    assert!(manager.start_point(w.repo, "main").await.unwrap().is_none());
}

/// The same clone connected as another repository record, without an account.
fn same_clone(w: &World, name: &str) -> NewConnectedRepo {
    NewConnectedRepo {
        account_id: None,
        company_id: None,
        project_id: None,
        owner: "acme".into(),
        name: name.into(),
        default_branch: Some("main".into()),
        local_path: Some(w.clone.clone()),
        pr_mode: PrMode::AutoPr,
        merge_strategy: aai_git::provider::MergeStrategy::Squash,
        policy: RepoPolicy::default(),
        templates: Templates::default(),
    }
}

#[tokio::test]
async fn one_clone_folder_belongs_to_one_repository() {
    let w = world().await;
    let twice = w.core.git.connect_repository(same_clone(&w, "again")).await;
    assert!(matches!(twice, Err(GitError::Conflict(_))), "{twice:?}");
}

#[tokio::test]
async fn a_start_point_read_from_the_host_outlives_the_repository_record() {
    let w = world().await;
    let root = w.clone.parent().unwrap();
    let start = git_out(&w.clone, &["rev-parse", "main"]).trim().to_string();
    git(root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(
        &w.clone,
        &[
            "push",
            "-q",
            root.join("origin.git").to_str().unwrap(),
            "main",
        ],
    );
    let url = root.join("origin.git").to_string_lossy().replace('\\', "/");
    let points = WorktreeManager::new(w.core.db.pool().clone(), GitCli::new(), root.join("wt"));
    points
        .refresh_start_point(&w.clone, w.repo, "main", Some((&url, None)))
        .await
        .unwrap();

    // The record goes (as removing its account takes it), a work folder
    // moves the branch, and the clone is connected again without an account.
    sqlx::query("DELETE FROM git_repositories WHERE id=?")
        .bind(w.repo.to_string())
        .execute(w.core.db.pool())
        .await
        .unwrap();
    let tree = git_out(&w.clone, &["rev-parse", "HEAD^{tree}"]);
    let theirs = git_out(
        &w.clone,
        &[
            "commit-tree",
            tree.trim(),
            "-p",
            "HEAD",
            "-m",
            "chore: tidy",
        ],
    );
    git(&w.clone, &["update-ref", "refs/heads/main", theirs.trim()]);
    let again = w
        .core
        .git
        .connect_repository(same_clone(&w, "again"))
        .await
        .unwrap()
        .id;

    let made = points
        .create(NewWorktree {
            repo_root: w.clone.clone(),
            repository_id: Some(again),
            base_ref: "main".into(),
            vars: TemplateVars {
                task_id: Some(TaskId::new()),
                title: "Fix it".into(),
                employee: "Ada".into(),
                ..TemplateVars::default()
            },
            branch: None,
        })
        .await
        .unwrap();
    assert_eq!(made.base_commit, start);
}

#[tokio::test]
async fn a_person_outside_the_company_learns_nothing_about_its_tasks() {
    let w = world().await;
    let (task, _) = w.task_with_folder().await;
    let elsewhere = w
        .core
        .org
        .create_company(NewCompany::named("Elsewhere"))
        .await
        .unwrap()
        .id;
    let password = "Vera-long-Passw0rd".to_string();
    let user = w
        .core
        .security
        .create_user(
            &w.owner,
            NewUser {
                display_name: "Vera".into(),
                role: Role::Viewer,
                scope: CompanyScope::only([elsewhere]),
                credential: NewCredential::password(password.clone()),
            },
        )
        .await
        .unwrap();
    let viewer = w
        .authority
        .login(user.id, &Secret::new(password))
        .await
        .unwrap()
        .0
        .actor();
    let e = w
        .core
        .repo_action_folder_changes(&viewer, w.repo, task)
        .await
        .unwrap_err();
    assert!(matches!(e, CoreError::PermissionDenied(_)), "{e}");
    assert!(!e.to_string().contains("Fix it"), "{e}");
}

#[tokio::test]
async fn an_older_approval_put_back_into_the_database_does_not_run() {
    let w = world().await;
    let first = w
        .approve(draft(RepoActionKind::Test, "Version", "git --version"))
        .await;
    let other = w
        .approve(draft(RepoActionKind::Test, "Log", "git log -1"))
        .await;
    // A new approval re-seals the others: they still run.
    w.ended(w.run(&other, None).await.unwrap().id).await;
    let current = w
        .core
        .repo_action_check(
            &w.owner,
            w.repo,
            draft(RepoActionKind::Test, "Version", "git status"),
        )
        .await
        .unwrap();
    let second = w
        .core
        .repo_action_approve(
            &w.owner,
            w.repo,
            current.draft,
            &current.sha256,
            Some(first.id),
        )
        .await
        .unwrap();
    w.ended(w.run(&second, None).await.unwrap().id).await;

    // The first text, with the seal it had then, written back.
    sqlx::query("UPDATE repo_actions SET command=?, sha256=?, seal=? WHERE id=?")
        .bind(&first.draft.command)
        .bind(&first.sha256)
        .bind(&first.seal)
        .bind(first.id.to_string())
        .execute(w.core.db.pool())
        .await
        .unwrap();
    let back = w.run(&first, None).await;
    assert!(matches!(back, Err(CoreError::Conflict(_))), "{back:?}");
    // A removed action written back, as it was, does not run either.
    let pool = w.core.db.pool();
    sqlx::query("CREATE TABLE kept AS SELECT * FROM repo_actions WHERE id=?")
        .bind(other.id.to_string())
        .execute(pool)
        .await
        .unwrap();
    w.core.repo_action_remove(&w.owner, other.id).await.unwrap();
    sqlx::query("INSERT INTO repo_actions SELECT * FROM kept")
        .execute(pool)
        .await
        .unwrap();
    let back = w.run(&other, None).await;
    assert!(matches!(back, Err(CoreError::Conflict(_))), "{back:?}");
}

#[tokio::test]
async fn the_shell_guard_decides_what_can_be_an_action() {
    let w = world().await;
    for command in [
        // Hard-refused, destructive, and destructive behind something else.
        "Format-Volume -DriveLetter D",
        "git push --force",
        "echo ok; git reset --hard HEAD~3",
        "Remove-Item -Recurse -Force src",
    ] {
        let d = draft(RepoActionKind::Other, "x", command);
        let check = w
            .core
            .repo_action_check(&w.owner, w.repo, d.clone())
            .await
            .unwrap();
        assert!(check.refused.is_some(), "{command}");
        let r = w
            .core
            .repo_action_approve(&w.owner, w.repo, d, &check.sha256, None)
            .await;
        assert!(
            matches!(r, Err(CoreError::PermissionDenied(_))),
            "{command}: {r:?}"
        );
    }
    assert_eq!(w.audited("approve").await, 0);
}

#[tokio::test]
async fn stopping_and_the_emergency_stop_end_a_server_and_keep_its_output() {
    let w = world().await;
    let a = w
        .approve(draft(
            RepoActionKind::Server,
            "Dev",
            "echo started; sleep 120; echo late",
        ))
        .await;
    for emergency in [false, true] {
        let run = w.run(&a, None).await.unwrap();
        // Live output while it runs, and one at a time per folder.
        w.until(run.id, |r| r.output.contains("started")).await;
        assert!(matches!(w.run(&a, None).await, Err(CoreError::Conflict(_))));
        if emergency {
            w.core.set_emergency_stop(true).await.unwrap();
        } else {
            w.core.repo_action_run_stop(&w.owner, run.id).await.unwrap();
        }
        let end = w.ended(run.id).await;
        assert_eq!(end.status, RepoActionRunStatus::Stopped);
        assert!(end.output.contains("started") && !end.output.contains("late"));
    }
    // Nothing starts while the stop is on.
    assert!(
        matches!(w.run(&a, None).await, Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop))
    );
    let view = w.core.repo_actions(&w.owner, w.repo).await.unwrap();
    assert_eq!(view.runs.len(), 2);
    w.core.set_emergency_stop(false).await.unwrap();
    let run = w.run(&a, None).await.unwrap();
    w.core.repo_action_run_stop(&w.owner, run.id).await.unwrap();
    w.ended(run.id).await;
}

#[tokio::test]
async fn a_time_limit_ends_a_run() {
    let w = world().await;
    let a = w
        .approve(RepoActionDraft {
            timeout_secs: Some(1),
            ..draft(RepoActionKind::Test, "Slow", "echo a; sleep 120")
        })
        .await;
    let end = w.ended(w.run(&a, None).await.unwrap().id).await;
    assert_eq!(end.status, RepoActionRunStatus::TimedOut);
}

#[tokio::test]
async fn a_run_in_the_tasks_folder_becomes_proof_only_while_the_files_are_the_same() {
    let w = world().await;
    let (task, folder) = w.task_with_folder().await;
    let a = w
        .approve(draft(RepoActionKind::Test, "Tests", "git --version"))
        .await;
    let prove =
        |run: Uuid, criterion: u32| w.core.repo_action_use_as_proof(&w.owner, run, criterion);

    // A run outside the task's folder proves nothing about it.
    let elsewhere = w.ended(w.run(&a, None).await.unwrap().id).await;
    assert!(matches!(
        prove(elsewhere.id, 0).await,
        Err(CoreError::Invalid(_))
    ));

    std::fs::write(folder.join("a.txt"), "changed\n").unwrap();
    let run = w.ended(w.run(&a, Some(task)).await.unwrap().id).await;
    assert!(
        run.uncommitted && run.folder.contains("worktrees"),
        "{run:?}"
    );
    assert!(matches!(prove(run.id, 1).await, Err(CoreError::Invalid(_))));

    // The work moved on: the old result is not proof for it.
    std::fs::write(folder.join("new.txt"), "x").unwrap();
    assert!(matches!(
        prove(run.id, 0).await,
        Err(CoreError::Conflict(_))
    ));
    std::fs::remove_file(folder.join("new.txt")).unwrap();

    assert!(matches!(
        w.core
            .repo_action_use_as_proof(&Actor::System, run.id, 0)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    let proven = prove(run.id, 0).await.unwrap();
    assert_eq!(proven.proof_criterion, Some(0));
    let detail = w.core.tasks.task_detail(task).await.unwrap();
    assert!(detail.unverified_criteria.is_empty());
    let evidence = detail.task.result.unwrap().evidence;
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].kind, EvidenceKind::Test);
    assert!(evidence[0].description.contains("exit code 0"));
    assert_eq!(
        evidence[0].reference,
        Some(format!("repo-action-run:{}", run.id))
    );

    // A command naming a file that differs in the task's folder from what
    // was approved does not run there.
    let names_a = w
        .approve(draft(RepoActionKind::Test, "Names a", "echo a.txt"))
        .await;
    assert!(matches!(
        w.run(&names_a, Some(task)).await,
        Err(CoreError::Conflict(_))
    ));

    // A failed run and a run that changes tracked files cannot be proof.
    // (New files a run makes, like build output, are part of what it proved.)
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    for command in ["exit 1", "echo more >> a.txt"] {
        let a = w
            .approve(draft(RepoActionKind::Test, command, command))
            .await;
        let run = w.ended(w.run(&a, Some(task)).await.unwrap().id).await;
        assert!(
            matches!(prove(run.id, 0).await, Err(CoreError::Invalid(_))),
            "{command}"
        );
    }
}

#[tokio::test]
async fn a_task_of_another_company_is_refused() {
    let w = world().await;
    let a = w
        .approve(draft(RepoActionKind::Test, "Tests", "git --version"))
        .await;
    // The repository belongs to the first company through a project.
    let project = w
        .core
        .owner_tasks()
        .create_project(aai_tasks::NewProject::new(w.company, "P"))
        .await
        .unwrap()
        .id;
    sqlx::query("UPDATE git_repositories SET project_id=?")
        .bind(project.to_string())
        .execute(w.core.db.pool())
        .await
        .unwrap();
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Other"))
        .await
        .unwrap()
        .id;
    let task = w
        .core
        .owner_tasks()
        .create_task(NewTask::new(other, "Theirs"))
        .await
        .unwrap()
        .id;
    assert!(matches!(
        w.run(&a, Some(task)).await,
        Err(CoreError::PermissionDenied(_))
    ));
}

#[tokio::test]
async fn a_run_the_app_lost_is_shown_as_interrupted() {
    let w = world().await;
    let a = w
        .approve(draft(RepoActionKind::Server, "Dev", "echo up; sleep 120"))
        .await;
    let run = w.run(&a, None).await.unwrap();
    // What a restart finds: the row says running, nothing runs it.
    w.core.repo_action_run_stop(&w.owner, run.id).await.unwrap();
    w.ended(run.id).await;
    sqlx::query("UPDATE repo_action_runs SET status='running', finished_at=NULL")
        .execute(w.core.db.pool())
        .await
        .unwrap();
    let view = w.core.repo_actions(&w.owner, w.repo).await.unwrap();
    assert_eq!(view.runs[0].status, RepoActionRunStatus::Interrupted);
}

#[tokio::test]
async fn deleting_a_company_waits_for_the_action_in_its_work_folder() {
    use aai_app::company_delete::{CompanyDeletion, RunningKind};
    let w = world().await;
    let (task, folder) = w.task_with_folder().await;
    let a = w
        .approve(draft(RepoActionKind::Server, "Dev", "echo up; sleep 120"))
        .await;
    let live = w.run(&a, Some(task)).await.unwrap().id;
    // Left behind by an app that was closed: it must not block for ever.
    sqlx::query(
        "INSERT INTO repo_action_runs (id, repository_id, task_id, kind, name, command, sha256,
             folder, status, started_by, started_at)
         SELECT ?, repository_id, task_id, kind, 'Lost', command, sha256, folder, status,
             started_by, started_at FROM repo_action_runs WHERE id = ?",
    )
    .bind(Uuid::now_v7().to_string())
    .bind(live.to_string())
    .execute(w.core.db.pool())
    .await
    .unwrap();

    let blocked = w
        .core
        .company_delete(&w.owner, w.company, "Studio")
        .await
        .unwrap();
    let CompanyDeletion::StillRunning { running } = blocked else {
        panic!("{blocked:?}")
    };
    assert_eq!(running.len(), 1, "{running:?}");
    assert_eq!(running[0].kind, RunningKind::RepositoryAction);
    assert_eq!(running[0].title, "Dev");

    w.core
        .company_delete_stop(&w.owner, w.company)
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let done = w
            .core
            .company_delete(&w.owner, w.company, "Studio")
            .await
            .unwrap();
        if matches!(done, CompanyDeletion::Deleted { .. }) {
            break;
        }
        assert!(Instant::now() < deadline, "{done:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(folder.join("a.txt").exists());
    assert!(w.core.git.get_repository(w.repo).await.is_ok());
}
