//! Repository actions: a setup script and named commands (run tests, start
//! the dev server) per connected repository, that the owner approves once,
//! word for word, and then runs with one click.
//!
//! - **Approving** ([`AppCore::repo_action_approve`]) is for the owner or an
//!   admin: an action runs as the Windows user of this computer, again and
//!   again. They see the checked text and its hash; the hash they send back
//!   must be the one of what is stored. The app seals it (HMAC, key and seal
//!   generation in the OS credential store) and checks the seal before every
//!   run, so a command written straight into the database, or an older
//!   approval put back into it, does not run.
//! - A run in a **task's folder** executes whatever the employee left there:
//!   changed source and tests, files like `package.json` scripts, `build.rs`
//!   or `conftest.py`, and ignored folders like `node_modules`. The person
//!   is shown every difference from where the task started, each with a
//!   hash ([`AppCore::repo_action_folder_changes`]), confirms that list, and
//!   the run is refused if the folder no longer matches it.
//! - **Running** (see [`run`]) goes through the same guard as an employee's
//!   `shell.run`: the command policy, the hard-refused list, the
//!   destructive-command guard, a scrubbed environment, a time limit and the
//!   process-tree job. A command that guard would hold for a person every
//!   time cannot become an action, because an action is approved once.
//! - Employees cannot approve, run or change actions: no tool leads here,
//!   and every entry point needs a signed-in person.
//!
//! What a command starts in turn runs as the person using the computer; the
//! approval says what is started, not what it does.

mod proof;
pub mod run;

use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult, RiskLevel};
use aai_git::worktree::WorktreeStatus;
use aai_git::{ConnectedRepo, GitCli, ManagedWorktree, RepositoryId, StartPoint, WorktreeManager};
use aai_projectkit::actions::{
    ActionDraft, ActionKind, ActionRun, ChangedFile, MAX_ACTIONS, PinnedFile, RepoAction,
    RepoActionStore, SERVER_LIMIT_SECS, SealKey, changed_pins, commit_of, folder_changes,
    objects_git, pin_files, seal,
};
use aai_projectkit::{ProjectKitError, StepKind, StepShell};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource, Role};
use aai_tools::builtin::shell::ShellRun;
use aai_tools::{
    GrantAction, GrantCall, ShellPolicy, Tool, ToolContext, ToolError, Workspace, perm,
};
use aai_workforce::CompanyGit;
use serde::Serialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub use aai_projectkit::actions::{
    ActionDraft as RepoActionDraft, ActionKind as RepoActionKind, ActionRun as RepoActionRun,
    ChangedFile as RepoFolderChange, PinnedFile as RepoActionPin, RepoAction as ApprovedRepoAction,
    RunStatus as RepoActionRunStatus,
};
pub use run::LiveRuns;
/// Id of an action or of one of its runs.
pub use uuid::Uuid as RepoActionId;

/// Credential store entry holding the key that seals approved actions.
pub const SEAL_SECRET_NAME: &str = "repo-actions.seal-key";
/// Credential store entry holding the generation of the seals.
pub const SEAL_GENERATION_NAME: &str = "repo-actions.seal-generation";
/// Random bytes in a new key (stored as hex).
const SEAL_KEY_BYTES: usize = 32;

/// Recent runs shown with the actions.
const RECENT_RUNS: u32 = 20;
const MAX_SUGGESTIONS: usize = 5;

/// What the owner is asked to approve, checked by the guard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepoActionCheck {
    /// The text as it would be stored and run.
    pub draft: ActionDraft,
    /// Files of the repository the command names; their content is approved too.
    pub pinned_files: Vec<PinnedFile>,
    /// Send this back to approve exactly this.
    pub sha256: String,
    /// Why this can never be an action. `None`: it can be approved.
    pub refused: Option<String>,
    /// The guard does not know this command as a developer tool.
    pub unusual: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepoActionView {
    #[serde(flatten)]
    pub action: RepoAction,
    /// Why it must be approved again before it runs in the repository's own folder.
    pub needs_approval: Option<String>,
}

/// A task's own copy of the repository, where an action can run.
#[derive(Debug, Clone, Serialize)]
pub struct RepoWorkFolder {
    pub task_id: TaskId,
    pub task_title: String,
    pub branch: String,
    /// The task's acceptance criteria, for using a run as proof.
    pub criteria: Vec<String>,
}

/// Everything the Actions section shows.
#[derive(Debug, Clone, Serialize)]
pub struct RepoActionsView {
    pub repository_id: RepositoryId,
    pub actions: Vec<RepoActionView>,
    /// Newest first, without output.
    pub runs: Vec<ActionRun>,
    pub work_folders: Vec<RepoWorkFolder>,
    /// Commands found in the project's own checks, to start from. They come
    /// from repository files: nothing is approved by being listed.
    pub suggestions: Vec<ActionDraft>,
    /// False until the repository is cloned; nothing can be approved or run.
    pub has_clone: bool,
    pub max_actions: usize,
    /// Where new work folders start, as the app last read it; `None` until
    /// the first one is made.
    pub start_point: Option<StartPoint>,
    /// The local default branch no longer matches a start point read from
    /// it: new work folders are refused until it is read again.
    pub branch_moved: bool,
    /// The first line of the start point's commit message, so the owner can
    /// tell which commit it is.
    pub start_point_subject: Option<String>,
    /// The repository has a host account: start points are read from the
    /// host. Without one, the first is the local branch as it was then.
    pub has_host: bool,
}

/// The guard's answer about one command in one folder.
struct Guarded {
    tool: ShellRun,
    ctx: ToolContext,
    args: serde_json::Value,
    refused: Option<String>,
    unusual: bool,
}

impl AppCore {
    pub(crate) fn repo_action_store(&self) -> RepoActionStore {
        RepoActionStore::new(&self.db)
    }

    /// The key that seals approved actions, made at random on first use. It
    /// lives in the credential store, never in the database, and is never
    /// logged.
    pub(crate) fn repo_action_seal_key(&self) -> CoreResult<SealKey> {
        let generation = match self.secrets.get(SEAL_GENERATION_NAME).map_err(|e| {
            CoreError::Storage(format!(
                "the seal generation of repository actions could not be read from the credential store: {e}"
            ))
        })? {
            None => 0,
            Some(g) => g.trim().parse().map_err(|_| {
                CoreError::Storage(format!(
                    "the stored {SEAL_GENERATION_NAME} is unusable; remove it from the credential store and approve the actions again"
                ))
            })?,
        };
        Ok(SealKey {
            key: self.repo_action_raw_key()?,
            generation,
        })
    }

    fn repo_action_raw_key(&self) -> CoreResult<Vec<u8>> {
        let read = self.secrets.get(SEAL_SECRET_NAME).map_err(|e| {
            CoreError::Storage(format!(
                "the key for repository actions could not be read from the credential store: {e}"
            ))
        })?;
        let hex = match read {
            Some(hex) => hex,
            None => {
                let mut bytes = [0u8; SEAL_KEY_BYTES];
                getrandom::fill(&mut bytes)
                    .map_err(|e| CoreError::Internal(format!("random source: {e}")))?;
                let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                self.secrets.set(SEAL_SECRET_NAME, &hex).map_err(|e| {
                    CoreError::Storage(format!(
                        "the key for repository actions could not be saved in the credential store: {e}"
                    ))
                })?;
                hex
            }
        };
        let key: Option<Vec<u8>> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
            .collect();
        match key {
            Some(k) if hex.len() == SEAL_KEY_BYTES * 2 && k.len() == SEAL_KEY_BYTES => Ok(k),
            _ => Err(CoreError::Storage(format!(
                "the stored key for repository actions is unusable; remove the {SEAL_SECRET_NAME} entry from the credential store and approve the actions again"
            ))),
        }
    }

    /// Store or remove an action under a new seal generation: `change`
    /// writes it, sealed with the new key it is given; then every other
    /// action that is still valid is sealed again, and the new generation is
    /// saved. An older sealed row put back into the database then no longer
    /// verifies. Should this stop half-way, actions must be approved again:
    /// it never makes an invalid one valid.
    async fn repo_action_new_generation<F, Fut, T>(&self, change: F) -> CoreResult<T>
    where
        F: FnOnce(SealKey) -> Fut,
        Fut: std::future::Future<Output = CoreResult<T>>,
    {
        static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _turn = ONE_AT_A_TIME.lock().await;
        let old = self.repo_action_seal_key()?;
        let new = SealKey {
            key: old.key.clone(),
            generation: old.generation + 1,
        };
        let store = self.repo_action_store();
        // Only rows valid now are carried over; read before the change.
        let valid: Vec<RepoAction> = store
            .all()
            .await?
            .into_iter()
            .filter(|a| a.verify_sealed(&old).is_ok())
            .collect();
        let out = change(new.clone()).await?;
        let mut seals = Vec::with_capacity(valid.len());
        for a in valid {
            let resealed = seal(&new, a.id, a.repository_id, &a.sha256)?;
            seals.push((a.id, a.seal, resealed));
        }
        store.reseal(&seals).await?;
        self.secrets
            .set(SEAL_GENERATION_NAME, &new.generation.to_string())
            .map_err(|e| {
                CoreError::Storage(format!(
                    "the seal generation of repository actions could not be saved in the credential store: {e}"
                ))
            })?;
        Ok(out)
    }

    /// Where an action runs: the repository's own clone, or the work folder
    /// of `task` (which must belong to the repository's company); with the
    /// company and the commit the folder is compared with: the clone's
    /// `HEAD`, or the tip of the branch the app recorded for the task. Both
    /// come from the app's own records, never from git settings inside the
    /// folder.
    pub(crate) async fn repo_action_folder(
        &self,
        actor: &Actor,
        repo: &ConnectedRepo,
        task: Option<TaskId>,
    ) -> CoreResult<(PathBuf, Option<CompanyId>, String)> {
        let company = self.repo_company(repo).await?;
        let clone = clone_of(repo)?;
        let Some(t) = task else {
            let head = commit_of(&clone, "HEAD").await?;
            return Ok((clone, company, head));
        };
        let task = self.tasks.get_task(t).await?;
        // Before anything about the task is told.
        self.repo_action_require_view(actor, Some(task.company))
            .await?;
        if company.is_some_and(|c| c != task.company) {
            return Err(CoreError::PermissionDenied(
                "the task belongs to another company than the repository".into(),
            ));
        }
        let w = self
            .repo_action_worktrees(repo, task.company)
            .await?
            .into_iter()
            .find(|w| w.task_id == Some(t))
            .ok_or_else(|| {
                CoreError::Invalid("this task has no work folder for this repository yet".into())
            })?;
        // The commit the app recorded when it made the folder, never a ref:
        // the folder shares branches with the clone and can move any of
        // them. A full object id names one commit for good.
        let base = &w.base_commit;
        if !(base.len() == 40 || base.len() == 64) || !base.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(CoreError::Invalid(
                "the task's work folder has no recorded start commit".into(),
            ));
        }
        let base = commit_of(&clone, base).await?;
        Ok((w.path, Some(task.company), base))
    }

    /// Everything that differs in a task's work folder from where the task
    /// started, each with the hash of what is there now. A run there executes
    /// all of it; [`Self::repo_action_run`] takes this list back as what the
    /// person confirmed.
    pub async fn repo_action_folder_changes(
        &self,
        actor: &Actor,
        id: RepositoryId,
        task: TaskId,
    ) -> CoreResult<Vec<ChangedFile>> {
        let repo = self.git.get_repository(id).await?;
        // Allowed first: a refusal must not tell whether the task exists.
        self.repo_action_require_view(actor, self.repo_company(&repo).await?)
            .await?;
        let (folder, _, base) = self.repo_action_folder(actor, &repo, Some(task)).await?;
        Ok(folder_changes(&clone_of(&repo)?, &folder, &base).await?)
    }

    /// Read again, for the owner or an admin, the commit new work folders
    /// of `id` start from: asked of the remote at the address the app keeps
    /// for the repository (its provider) and fetched into a ref of the app's
    /// own; for a repository with no such address (no account), the local
    /// default branch as it is now. Work folders share the clone's branches and can move them,
    /// so a folder is refused while the branch differs from the record; this
    /// is how the record is renewed. Audited.
    pub async fn repo_refresh_start_point(
        &self,
        actor: &Actor,
        id: RepositoryId,
    ) -> CoreResult<StartPoint> {
        owner_or_admin(actor)?;
        if self
            .emergency_stop_flag()
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err(CoreError::PermissionDenied(
                "the emergency stop is on; nothing is fetched".into(),
            ));
        }
        let repo = self.git.get_repository(id).await?;
        let company = self.repo_company(&repo).await?;
        let clone = clone_of(&repo)?;
        let approval = Uuid::new_v4();
        self.repo_action_authorise(
            actor,
            company,
            approval,
            json!({ "repo_action": "start_point", "repository": id.to_string() }),
        )
        .await?;
        // From the app's own record of the repository (its provider account),
        // never from the clone's git settings.
        let host = self.git.host_address(&repo).await?;
        let point = self
            .repo_start_points()
            .refresh_start_point(
                &clone,
                id,
                &repo.default_branch,
                host.as_ref().map(|(u, auth)| (u.as_str(), auth.as_ref())),
            )
            .await?;
        let resource = Resource::Approval {
            company,
            id: Some(approval.to_string()),
        };
        let entry = AuditEntry::new(actor, Action::ApproveHigh, &resource, AuditOutcome::Allowed)
            .with_details(json!({
                "repo_action": "start_point",
                "repository": id.to_string(),
                "branch": point.branch,
                "commit": point.commit,
                "fetched": point.fetched,
            }));
        if let Err(e) = self.security.audit().record(entry).await {
            tracing::error!(error = %e, "could not record the new start point");
        }
        Ok(point)
    }

    fn repo_start_points(&self) -> WorktreeManager {
        WorktreeManager::new(
            self.db.pool().clone(),
            self.git.cli().clone(),
            self.workspaces_dir(),
        )
        .with_hosts(std::sync::Arc::new(self.git.clone()))
    }

    /// The signed-in person, allowed to approve high-risk work here.
    async fn repo_action_authorise(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
        id: Uuid,
        details: serde_json::Value,
    ) -> CoreResult<String> {
        let human = actor.human().ok_or_else(|| {
            CoreError::PermissionDenied(
                "repository actions are approved and run by a signed-in person".into(),
            )
        })?;
        let resource = Resource::Approval {
            company,
            id: Some(id.to_string()),
        };
        self.security
            .require_and_record(actor, Action::ApproveHigh, &resource, details)
            .await?;
        Ok(human.user_id().to_string())
    }

    async fn repo_action_require_view(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
    ) -> CoreResult<()> {
        let resource = company.map_or(Resource::App, Resource::Company);
        self.security
            .require(actor, Action::CompanyView, &resource)
            .await?;
        Ok(())
    }

    /// Ask the shell guard about `draft` in `root`. Starts nothing.
    fn repo_action_guard(
        &self,
        company: Option<CompanyId>,
        root: &Path,
        draft: &ActionDraft,
    ) -> CoreResult<Guarded> {
        let policy = ShellPolicy {
            max_timeout_secs: SERVER_LIMIT_SECS,
            ..ShellPolicy::default()
        };
        let tool = ShellRun::with_guard(policy, self.guard_extras.clone());
        // The call belongs to no employee and no run: these ids are made up
        // for this one check and stored nowhere.
        let (employee, run) = (EmployeeId::new(), RunId::new());
        let mut ctx = ToolContext::new(run, employee, Workspace::new(root)?)
            .with_permissions(
                [perm::SHELL_RUN, perm::SHELL_UNRESTRICTED]
                    .into_iter()
                    .collect(),
            )
            .with_emergency_stop(self.emergency_stop_flag());
        ctx.company_id = company;
        let args = draft.shell_args();

        let mut unusual = false;
        let mut refused = self.grant_check.hard_refusal(&GrantCall {
            company,
            employee,
            run,
            tool: "shell.run".into(),
            action: GrantAction::Execute,
            // As the registry's gate decides it for this tool.
            goes_online: tool.descriptor().environment == aai_tools::ExecEnvironment::Network,
            risk: RiskLevel::High,
            arguments: args.clone(),
            working_folder: ctx.workspace.root().display().to_string(),
            summary: draft.name.clone(),
            delegated_by: Vec::new(),
            attendance: aai_tools::Attendance::Attended,
        });
        if refused.is_none() {
            match tool.assess(&ctx, &args) {
                Ok(a) => {
                    unusual = a
                        .extra_permissions
                        .iter()
                        .any(|p| p == perm::SHELL_UNRESTRICTED);
                }
                Err(ToolError::PolicyDenied(why) | ToolError::InvalidArguments(why)) => {
                    refused = Some(why);
                }
                Err(e) => return Err(e.into()),
            }
        }
        if refused.is_none()
            && let Some(d) = tool.destructive(&ctx, &args)
        {
            refused = Some(format!(
                "it can destroy work ({}), which always needs your approval at that moment, so it cannot be approved once for later",
                d.summary.join("; ")
            ));
        }
        Ok(Guarded {
            tool,
            ctx,
            args,
            refused,
            unusual,
        })
    }

    fn repo_action_checked(
        &self,
        repo: &ConnectedRepo,
        company: Option<CompanyId>,
        draft: ActionDraft,
    ) -> CoreResult<RepoActionCheck> {
        let root = clone_of(repo)?;
        let draft = draft.checked()?;
        let pinned_files = pin_files(&root, draft.working_directory.as_deref(), &draft.command)?;
        let guarded = self.repo_action_guard(company, &root, &draft)?;
        Ok(RepoActionCheck {
            sha256: draft.digest(repo.id, &pinned_files)?,
            draft,
            pinned_files,
            refused: guarded.refused,
            unusual: guarded.unusual,
        })
    }

    /// The actions of a repository, their recent runs and where they can run.
    pub async fn repo_actions(
        &self,
        actor: &Actor,
        id: RepositoryId,
    ) -> CoreResult<RepoActionsView> {
        self.repo_actions_for(actor, id, None).await
    }

    /// [`Self::repo_actions`]; with `task`, only the runs in its folder.
    pub async fn repo_actions_for(
        &self,
        actor: &Actor,
        id: RepositoryId,
        task: Option<TaskId>,
    ) -> CoreResult<RepoActionsView> {
        let repo = self.git.get_repository(id).await?;
        let company = self.repo_company(&repo).await?;
        self.repo_action_require_view(actor, company).await?;
        self.settle_interrupted_actions().await?;
        let store = self.repo_action_store();
        let root = repo.local_path.clone().filter(|p| p.is_dir());
        let actions = store.list(id).await?;
        let key = self.repo_action_seal_key()?;
        let suggestions = self.repo_action_suggestions(id, &actions).await?;
        let start_point = self
            .repo_start_points()
            .start_point(id, &repo.default_branch)
            .await?;
        let branch_moved = match (&start_point, &root) {
            (Some(p), Some(r)) if !p.fetched => {
                let now = commit_of(r, &format!("refs/heads/{}", repo.default_branch)).await;
                now.map_or(true, |c| c != p.commit)
            }
            _ => false,
        };
        let start_point_subject = match (&start_point, &root) {
            (Some(p), Some(r)) => objects_git(r)?
                .log(&p.commit, 1)
                .await?
                .into_iter()
                .next()
                .map(|c| c.subject),
            _ => None,
        };
        Ok(RepoActionsView {
            repository_id: id,
            actions: actions
                .into_iter()
                .map(|action| RepoActionView {
                    needs_approval: root
                        .as_deref()
                        .and_then(|r| approval_problem(r, &action, &key).err())
                        .map(|e| e.to_string()),
                    action,
                })
                .collect(),
            runs: store.runs(id, task, RECENT_RUNS).await?,
            work_folders: match (&root, company) {
                (Some(_), Some(c)) => self.repo_action_work_folders(&repo, c).await?,
                _ => Vec::new(),
            },
            suggestions,
            has_clone: root.is_some(),
            max_actions: MAX_ACTIONS,
            start_point,
            branch_moved,
            start_point_subject,
            has_host: repo.account_id.is_some(),
        })
    }

    async fn repo_action_work_folders(
        &self,
        repo: &ConnectedRepo,
        company: CompanyId,
    ) -> CoreResult<Vec<RepoWorkFolder>> {
        let mut out = Vec::new();
        for w in self.repo_action_worktrees(repo, company).await? {
            let Some(task_id) = w.task_id else { continue };
            let task = match self.tasks.get_task(task_id).await {
                Ok(t) if t.company == company => t,
                Ok(_) => continue,
                Err(e) => {
                    tracing::warn!(task = %task_id, error = %e, "a work folder's task could not be read; it is not offered");
                    continue;
                }
            };
            out.push(RepoWorkFolder {
                task_id,
                task_title: task.title,
                branch: w.branch,
                criteria: task.spec.acceptance_criteria,
            });
        }
        Ok(out)
    }

    /// The company's active task worktrees of this repository that exist on
    /// disk, inside the company's own folder.
    async fn repo_action_worktrees(
        &self,
        repo: &ConnectedRepo,
        company: CompanyId,
    ) -> CoreResult<Vec<ManagedWorktree>> {
        let git = CompanyGit::new(
            self.db.clone(),
            self.git.clone(),
            GitCli::new(),
            self.workspaces_dir(),
        );
        let managed_root = git.worktree_root(company)?;
        Ok(git
            .worktrees(company)?
            .list(&clone_of(repo)?)
            .await?
            .into_iter()
            .filter(|w| {
                w.status == WorktreeStatus::Active
                    && w.task_id.is_some()
                    && w.path.is_dir()
                    && w.path.starts_with(&managed_root)
            })
            .collect())
    }

    /// Test and build commands of the detected checks that are not actions yet.
    async fn repo_action_suggestions(
        &self,
        id: RepositoryId,
        have: &[RepoAction],
    ) -> CoreResult<Vec<ActionDraft>> {
        let Some(plan) = self.project_setup.store.plan(id).await? else {
            return Ok(Vec::new());
        };
        Ok(plan
            .effective
            .steps
            .into_iter()
            .filter(|s| {
                s.enabled
                    && s.needs_review.is_none()
                    && s.env.is_empty()
                    && matches!(s.shell, StepShell::Direct | StepShell::Pwsh)
            })
            .filter_map(|s| {
                let kind = match s.kind {
                    StepKind::Test => ActionKind::Test,
                    StepKind::Build => ActionKind::Build,
                    _ => return None,
                };
                ActionDraft {
                    kind,
                    name: s.title.chars().take(60).collect(),
                    command: s.command,
                    working_directory: s.working_directory,
                    timeout_secs: None,
                }
                .checked()
                .ok()
            })
            .filter(|d| !have.iter().any(|a| a.draft.command == d.command))
            .take(MAX_SUGGESTIONS)
            .collect())
    }

    /// Check a command without storing it: what the approval would cover.
    pub async fn repo_action_check(
        &self,
        actor: &Actor,
        id: RepositoryId,
        draft: ActionDraft,
    ) -> CoreResult<RepoActionCheck> {
        let repo = self.git.get_repository(id).await?;
        let company = self.repo_company(&repo).await?;
        self.repo_action_require_view(actor, company).await?;
        self.repo_action_checked(&repo, company, draft)
    }

    /// Approve exactly what [`Self::repo_action_check`] showed: `sha256` is
    /// its hash. With `replaces`, the new text takes the place of that action.
    pub async fn repo_action_approve(
        &self,
        actor: &Actor,
        id: RepositoryId,
        draft: ActionDraft,
        sha256: &str,
        replaces: Option<Uuid>,
    ) -> CoreResult<RepoAction> {
        let repo = self.git.get_repository(id).await?;
        let company = self.repo_company(&repo).await?;
        owner_or_admin(actor)?;
        let store = self.repo_action_store();
        let old = match replaces {
            Some(old) => Some(
                Some(store.get(old).await?)
                    .filter(|a| a.repository_id == id)
                    .ok_or_else(|| ProjectKitError::NotFound(old.to_string()))?,
            ),
            None => None,
        };
        let action_id = old.as_ref().map_or_else(Uuid::now_v7, |a| a.id);
        let check = self.repo_action_checked(&repo, company, draft)?;
        if let Some(why) = check.refused {
            return Err(CoreError::PermissionDenied(format!(
                "this command cannot be an action: {why}"
            )));
        }
        if check.sha256 != sha256 {
            return Err(CoreError::Conflict(
                "the command or a file it names changed since you looked at it; look again before approving".into(),
            ));
        }
        let by = self
            .repo_action_authorise(
                actor,
                company,
                action_id,
                json!({
                    "repo_action": "approve",
                    "repository_id": id.to_string(),
                    "kind": check.draft.kind,
                    "name": check.draft.name,
                    "command": check.draft.command,
                    "working_directory": check.draft.working_directory,
                    "sha256": check.sha256,
                    "replaces": old.as_ref().map(|a| a.sha256.clone()),
                }),
            )
            .await?;
        let replaces = old.as_ref().map(|a| a.sha256.clone());
        self.repo_action_new_generation(|key| async move {
            let action = RepoAction {
                id: action_id,
                repository_id: id,
                draft: check.draft,
                pinned_files: check.pinned_files,
                seal: seal(&key, action_id, id, &check.sha256)?,
                sha256: check.sha256,
                approved_by: by,
                approved_at: aai_core::now(),
            };
            store.save(&action, replaces.as_deref()).await?;
            Ok(action)
        })
        .await
    }

    /// Remove an action. A run in progress goes on; its record stays.
    pub async fn repo_action_remove(&self, actor: &Actor, action_id: Uuid) -> CoreResult<()> {
        let store = self.repo_action_store();
        let action = store.get(action_id).await?;
        let repo = self.git.get_repository(action.repository_id).await?;
        let company = self.repo_company(&repo).await?;
        self.repo_action_authorise(
            actor,
            company,
            action_id,
            json!({
                "repo_action": "remove",
                "repository_id": repo.id.to_string(),
                "name": action.draft.name,
                "sha256": action.sha256,
            }),
        )
        .await?;
        self.repo_action_new_generation(|_| async move { Ok(store.remove(action_id).await?) })
            .await
    }
}

fn clone_of(repo: &ConnectedRepo) -> CoreResult<PathBuf> {
    repo.local_path
        .clone()
        .filter(|p| p.is_dir())
        .ok_or_else(|| {
            CoreError::Invalid(format!(
                "{} is not on this computer yet; clone it first",
                repo.full_name()
            ))
        })
}

/// Approving is for the owner or an admin: what they approve runs as the
/// Windows user of this computer, every time someone presses Run.
fn owner_or_admin(actor: &Actor) -> CoreResult<()> {
    let role = actor.human().map(|h| h.role());
    if matches!(role, Some(Role::Owner | Role::Admin)) {
        return Ok(());
    }
    Err(CoreError::PermissionDenied(match role {
        Some(r) => format!(
            "a {} cannot approve repository actions; ask the owner or an admin",
            r.as_str()
        ),
        None => "repository actions are approved by a signed-in person".into(),
    }))
}

/// Whether what would run in `root` is what was approved.
pub(crate) fn approval_problem(root: &Path, action: &RepoAction, key: &SealKey) -> CoreResult<()> {
    action.verify_sealed(key)?;
    let changed = changed_pins(
        root,
        action.draft.working_directory.as_deref(),
        &action.draft.command,
        &action.pinned_files,
    )?;
    if changed.is_empty() {
        return Ok(());
    }
    Err(CoreError::Conflict(format!(
        "{} changed since you approved \"{}\"; look at the change and approve the action again",
        changed.join(", "),
        action.draft.name
    )))
}
