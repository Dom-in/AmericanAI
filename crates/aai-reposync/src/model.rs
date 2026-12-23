//! Settings, the human actor, poll state and the Repositories screen row.

use crate::error::{SyncError, SyncResult};
use aai_core::id::{CompanyId, EmployeeId, ProjectId};
use aai_git::{ConnectedRepo, RepositoryId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Default time between checks of a kept-up-to-date repository.
pub const DEFAULT_INTERVAL_SECS: u32 = 300;
/// Shortest allowed interval: one minute.
pub const MIN_INTERVAL_SECS: u32 = 60;
/// Longest allowed interval: one day.
pub const MAX_INTERVAL_SECS: u32 = 86_400;
/// The remote agents push to (the clone's `origin`).
pub const PUSH_REMOTE: &str = "origin";
/// Default name pattern for branches agents create.
pub const DEFAULT_BRANCH_PATTERN: &str = "ai/{employee}/{task-slug}";

/// How an agent branch is brought onto a new base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStrategy {
    /// Replay the branch onto the new base; a pushed branch is updated with
    /// `--force-with-lease`, which the repository policy must allow.
    #[default]
    Rebase,
    /// Merge the new base into the branch; never needs a forced push.
    Merge,
}

impl UpdateStrategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rebase => "rebase",
            Self::Merge => "merge",
        }
    }

    pub fn parse(s: &str) -> SyncResult<Self> {
        match s {
            "rebase" => Ok(Self::Rebase),
            "merge" => Ok(Self::Merge),
            other => Err(SyncError::invalid(format!("unknown strategy {other:?}"))),
        }
    }
}

/// Where agents push and where the work branch lives.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RemoteMode {
    /// The connected repository is the upstream; agents push branches to it
    /// (`origin`) and the work branch is `origin/<work branch>`.
    #[default]
    Direct,
    /// The connected repository is the owner's fork (`origin`); agents push
    /// there and open PRs against the upstream's work branch. The work branch
    /// is tracked on `upstream_remote`, and keeping up to date also
    /// fast-forwards the fork's own work branch from upstream.
    Fork {
        /// Name of the git remote for the upstream repository (e.g. `upstream`).
        upstream_remote: String,
        /// URL to add as that remote when the clone does not have it yet.
        #[serde(default)]
        upstream_url: Option<String>,
    },
}

impl RemoteMode {
    /// The remote the work branch is tracked on.
    pub fn base_remote(&self) -> &str {
        match self {
            Self::Direct => PUSH_REMOTE,
            Self::Fork {
                upstream_remote, ..
            } => upstream_remote,
        }
    }
}

/// Who made a change, for audit records: the verified session's user and
/// session ids. It proves nothing by itself; every entry point takes an
/// `aai_security::Actor` and builds this with [`require_person`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActorRecord {
    pub user: String,
    pub session: String,
}

/// Only a person with a verified session may change repository sync
/// settings or start manual actions. Employees, automations and the system
/// are refused.
pub fn require_person(actor: &aai_security::Actor) -> SyncResult<ActorRecord> {
    let human = actor.human().ok_or_else(|| {
        SyncError::NotAuthorised(
            "repository sync settings and manual actions need a person with a verified session"
                .into(),
        )
    })?;
    Ok(ActorRecord {
        user: human.user_id().to_string(),
        session: human.session_id().to_string(),
    })
}

/// The owner's choices for one connected repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSyncSettings {
    pub repository_id: RepositoryId,
    /// Agents may work on this repository.
    pub selected_for_agents: bool,
    /// Watch the work branch and update agent branches when it moves.
    pub keep_up_to_date: bool,
    /// The branch the clone follows, agents branch from, PRs target and
    /// branches are kept up to date with (e.g. `dev`, `dev/next`).
    /// `None` = the repository's default branch.
    pub work_branch: Option<String>,
    pub mode: RemoteMode,
    pub interval_seconds: u32,
    pub strategy: UpdateStrategy,
    /// Agents may create a fresh branch per task (named by `branch_pattern`),
    /// push it and open a PR into the work branch. When off, agents only work
    /// on existing branches the owner assigned to a task.
    pub allow_new_branches: bool,
    /// Pattern for new branch names. Variables: `{employee}`, `{task-slug}`,
    /// `{task-id}` (short). A prefix such as `dom/` is part of the pattern.
    pub branch_pattern: String,
    /// `None` until a person first saves settings.
    pub updated_by: Option<ActorRecord>,
    pub updated_at: Option<DateTime<Utc>>,
}

impl RepoSyncSettings {
    pub fn defaults(repository_id: RepositoryId) -> Self {
        Self {
            repository_id,
            selected_for_agents: false,
            keep_up_to_date: false,
            work_branch: None,
            mode: RemoteMode::Direct,
            interval_seconds: DEFAULT_INTERVAL_SECS,
            strategy: UpdateStrategy::Rebase,
            allow_new_branches: true,
            branch_pattern: DEFAULT_BRANCH_PATTERN.to_string(),
            updated_by: None,
            updated_at: None,
        }
    }

    /// The branch agent work starts from and is kept up to date with.
    pub fn effective_work_branch(&self, repo: &ConnectedRepo) -> String {
        self.work_branch
            .clone()
            .unwrap_or_else(|| repo.default_branch.clone())
    }

    /// `refs/remotes/<remote>/<work branch>`: what agent branches start from
    /// and are updated onto.
    pub fn base_ref(&self, repo: &ConnectedRepo) -> String {
        format!(
            "refs/remotes/{}/{}",
            self.mode.base_remote(),
            self.effective_work_branch(repo)
        )
    }

    pub fn interval(&self) -> chrono::Duration {
        chrono::Duration::seconds(i64::from(self.interval_seconds.max(MIN_INTERVAL_SECS)))
    }
}

/// A change to settings; `None` leaves a field as it is. `work_branch:
/// Some(None)` goes back to the repository's default branch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SettingsPatch {
    pub selected_for_agents: Option<bool>,
    pub keep_up_to_date: Option<bool>,
    pub work_branch: Option<Option<String>>,
    pub mode: Option<RemoteMode>,
    pub interval_seconds: Option<u32>,
    pub strategy: Option<UpdateStrategy>,
    pub allow_new_branches: Option<bool>,
    pub branch_pattern: Option<String>,
}

/// An agent branch (with or without an open PR) and the branch it is based on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenAgentBranch {
    pub branch: String,
    pub pr_number: Option<u64>,
    pub employee_id: Option<EmployeeId>,
    /// The branch it is based on / its PR targets.
    pub base_branch: String,
}

/// What changing the work branch would do. Open PRs are never retargeted
/// silently: they stay where they are until the owner confirms each one
/// (`RepoSync::confirm_retarget`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkBranchPreview {
    pub repository_id: RepositoryId,
    pub from: String,
    pub to: String,
    /// The new branch exists on the remote it is tracked on.
    pub exists_on_remote: bool,
    /// Agent branches/PRs on the old work branch, left there unless confirmed.
    pub open_on_previous: Vec<OpenAgentBranch>,
}

/// Audit-ready record of a settings change, for the application's audit log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsChange {
    pub repository_id: RepositoryId,
    /// `owner/name`.
    pub repository: String,
    pub actor: ActorRecord,
    pub before: RepoSyncSettings,
    pub after: RepoSyncSettings,
    /// Agent branches/PRs left on the previous work branch (not retargeted).
    pub left_on_previous_branch: Vec<OpenAgentBranch>,
    /// Polling had stopped itself (e.g. repeated authentication failures)
    /// and this change resumed it.
    pub resumed_polling: bool,
    pub at: DateTime<Utc>,
}

/// Audit-ready record of the owner confirming PR retargets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetargetConfirmation {
    pub repository_id: RepositoryId,
    pub actor: ActorRecord,
    pub to: String,
    pub branches: Vec<OpenAgentBranch>,
    pub at: DateTime<Utc>,
}

/// Poller state for one repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollState {
    pub last_checked_at: Option<DateTime<Utc>>,
    pub last_seen_sha: Option<String>,
    pub last_synced_sha: Option<String>,
    pub last_synced_at: Option<DateTime<Utc>>,
    pub next_check_at: Option<DateTime<Utc>>,
    pub consecutive_failures: u32,
    pub auth_failures: u32,
    pub last_error: Option<String>,
    pub stopped_at: Option<DateTime<Utc>>,
    pub stopped_reason: Option<String>,
}

/// A row of the Repositories screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoSyncView {
    pub repository_id: RepositoryId,
    pub full_name: String,
    /// Where it is hosted; `None` for a repository on this computer only.
    /// Features that read GitHub's own APIs are offered for GitHub only.
    pub provider: Option<aai_git::ProviderKind>,
    /// The company that works in it; `None` until the owner chooses.
    pub company_id: Option<CompanyId>,
    pub project_id: Option<ProjectId>,
    pub default_branch: String,
    /// The effective work branch.
    pub work_branch: String,
    /// The repository has a local clone agents can work in.
    pub has_local_clone: bool,
    pub settings: RepoSyncSettings,
    pub state: PollState,
    /// Open rebase tasks handed to employees.
    pub pending_conflicts: u32,
    /// Agent branches whose PR was merged or closed, still present.
    pub stale_branches: u32,
}
