//! Repository actions: a setup script and named commands (run tests, start
//! the dev server) per connected repository, that the owner approves once,
//! word for word, and then runs with one click.
//!
//! - **Approving** ([`AppCore::repo_action_approve`]) needs the right to
//!   approve high-risk work. The owner sees the checked text and its hash;
//!   the hash they send back must be the one of what is stored.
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
use aai_git::{ConnectedRepo, GitCli, ManagedWorktree, RepositoryId};
use aai_projectkit::actions::{
    ActionDraft, ActionKind, ActionRun, MAX_ACTIONS, PinnedFile, RepoAction, RepoActionStore,
    SERVER_LIMIT_SECS, changed_pins, pin_files,
};
use aai_projectkit::{ProjectKitError, StepKind, StepShell};
use aai_security::{Action, Actor, Resource};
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
    RepoAction as ApprovedRepoAction, RunStatus as RepoActionRunStatus,
};
pub use run::LiveRuns;
/// Id of an action or of one of its runs.
pub use uuid::Uuid as RepoActionId;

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
    fn repo_action_store(&self) -> RepoActionStore {
        RepoActionStore::new(&self.db)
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
        let repo = self.git.get_repository(id).await?;
        let company = self.repo_company(&repo).await?;
        self.repo_action_require_view(actor, company).await?;
        self.settle_interrupted_actions().await?;
        let store = self.repo_action_store();
        let root = repo.local_path.clone().filter(|p| p.is_dir());
        let actions = store.list(id).await?;
        let suggestions = self.repo_action_suggestions(id, &actions).await?;
        Ok(RepoActionsView {
            repository_id: id,
            actions: actions
                .into_iter()
                .map(|action| RepoActionView {
                    needs_approval: root
                        .as_deref()
                        .and_then(|r| approval_problem(r, &action).err())
                        .map(|e| e.to_string()),
                    action,
                })
                .collect(),
            runs: store.runs(id, RECENT_RUNS).await?,
            work_folders: match (&root, company) {
                (Some(_), Some(c)) => self.repo_action_work_folders(&repo, c).await?,
                _ => Vec::new(),
            },
            suggestions,
            has_clone: root.is_some(),
            max_actions: MAX_ACTIONS,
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
        let action = RepoAction {
            id: action_id,
            repository_id: id,
            draft: check.draft,
            pinned_files: check.pinned_files,
            sha256: check.sha256,
            approved_by: by,
            approved_at: aai_core::now(),
        };
        store
            .save(&action, old.as_ref().map(|a| a.sha256.as_str()))
            .await?;
        Ok(action)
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
        Ok(store.remove(action_id).await?)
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

/// Whether what would run in `root` is what was approved.
fn approval_problem(root: &Path, action: &RepoAction) -> CoreResult<()> {
    action.verify()?;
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
