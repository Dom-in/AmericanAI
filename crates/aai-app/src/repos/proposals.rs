//! Prepared pull requests: showing them, and opening one, either on a
//! person's click or under the owner's standing permission (`finish`).

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_git::pr::{Proposal, ProposalState, TracePrState};
use aai_git::provider::RepoRef;
use aai_git::service::{PublishGuard, PublishTarget, Published};
use aai_git::{ConnectedRepo, GitError, GitResult, ProposalId, RepositoryId};
use aai_reposync::RemoteMode;
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource, redact};
use async_trait::async_trait;
use serde::Serialize;
use serde_json::json;

/// Prepared pull requests listed for one repository.
const MAX_LISTED: u32 = 50;

/// One pull request at a time: two clicks, or a click while a run ends,
/// must not open it twice.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A prepared or opened pull request, as the task and the repository show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PullRequestView {
    #[serde(flatten)]
    pub proposal: Proposal,
    /// `owner/name` of the connected repository.
    pub repository: String,
    pub employee: Option<String>,
    /// The app follows its state on the host (not for a fork's, which lives
    /// in another repository).
    pub tracked: bool,
    pub merged: bool,
    /// Closed on the host without merging.
    pub closed: bool,
}

/// Asked before every step that reaches the host.
struct Allowed<'a> {
    core: &'a AppCore,
    repository: RepositoryId,
    /// Opening it without a click: whose work it is. The owner's standing
    /// permission and the company's and employee's pauses are read again.
    by_itself: Option<(CompanyId, EmployeeId)>,
    /// The task it was made for: a Stop of its work also keeps it here.
    task: Option<TaskId>,
}

#[async_trait]
impl PublishGuard for Allowed<'_> {
    async fn still_allowed(&self) -> GitResult<()> {
        let refuse = |why: &str| Err(GitError::Forbidden(why.into()));
        if self.core.is_stopped() {
            return refuse("the emergency stop is on");
        }
        let Some((company, employee)) = self.by_itself else {
            return Ok(());
        };
        let asked = async {
            Ok::<_, CoreError>((
                self.core
                    .may_open_by_itself(self.repository, company)
                    .await?,
                self.core.company_work_paused(company).await?
                    || self.core.org.is_paused(employee).await?.is_some(),
            ))
        }
        .await
        .map_err(|e| GitError::Conflict(e.to_string()))?;
        // Last: a Stop may come while the rest is read.
        if self
            .task
            .is_some_and(|task| self.core.work.stop_asked(task))
        {
            return refuse("the work was stopped");
        }
        match asked {
            (false, _) => refuse("you no longer allow it to be opened by itself"),
            (_, true) => refuse("the work was paused"),
            _ => Ok(()),
        }
    }
}

/// `owner/name` of the repository a fork came from, from the address in the
/// owner's settings. It must be on the host the account belongs to.
fn upstream_of(url: Option<&str>, fork_url: &str) -> CoreResult<RepoRef> {
    let url = url.ok_or_else(|| {
        CoreError::Invalid(
            "the address of the original repository is missing in this fork's settings".into(),
        )
    })?;
    let split = |u: &str| -> Option<(String, String)> {
        let (scheme, rest) = u.split_once("://")?;
        let (host, path) = rest.split_once('/')?;
        let host = host.rsplit('@').next().unwrap_or(host);
        Some((
            format!("{scheme}://{host}").to_ascii_lowercase(),
            path.trim_end_matches('/')
                .trim_end_matches(".git")
                .to_string(),
        ))
    };
    let bad = || {
        CoreError::Invalid(format!(
            "'{url}' is not the address of a repository on the same host as this fork"
        ))
    };
    let (host, path) = split(url).ok_or_else(bad)?;
    if split(fork_url).is_none_or(|(fork_host, _)| fork_host != host) {
        return Err(bad());
    }
    RepoRef::parse(&path).map_err(|_| bad())
}

impl AppCore {
    /// Where finished work of a repository goes: the owner's work branch, on
    /// the original repository when the connected one is a fork.
    pub(crate) async fn publish_target(&self, repo: &ConnectedRepo) -> CoreResult<PublishTarget> {
        let settings = self
            .repos
            .sync
            .settings(repo.id)
            .await
            .map_err(super::sync_err)?;
        let upstream = match &settings.mode {
            RemoteMode::Direct => None,
            RemoteMode::Fork { upstream_url, .. } => {
                let account = repo.account_id.ok_or_else(|| {
                    CoreError::Invalid("this fork is connected without an account".into())
                })?;
                let web = self.git.web_address(account).await?;
                Some(upstream_of(upstream_url.as_deref(), &format!("{web}x"))?)
            }
        };
        Ok(PublishTarget {
            base_branch: settings.effective_work_branch(repo),
            upstream,
        })
    }

    async fn pull_request_view(&self, mut proposal: Proposal) -> CoreResult<PullRequestView> {
        let repo = self.git.get_repository(proposal.repository_id).await?;
        if proposal.state == ProposalState::Ready {
            // Where a click would open it now: the owner may have chosen
            // another work branch since it was prepared.
            let settings = self.repos.sync.settings(repo.id).await;
            proposal.base_branch = settings
                .map_err(super::sync_err)?
                .effective_work_branch(&repo);
        }
        let state = self
            .git
            .trace()
            .for_branch(proposal.repository_id, &proposal.branch)
            .await?
            .filter(|t| t.pr_number.is_some() && t.pr_number == proposal.pr_number)
            .and_then(|t| t.pr_state);
        let employee = match proposal.employee_id {
            // An employee who has left is simply not named.
            Some(e) => self.org.get_employee(e).await.ok().map(|e| e.name),
            None => None,
        };
        Ok(PullRequestView {
            repository: repo.full_name(),
            employee,
            tracked: state.is_some(),
            merged: state == Some(TracePrState::Merged),
            closed: state == Some(TracePrState::Closed),
            proposal,
        })
    }

    pub async fn task_pull_requests(&self, task: TaskId) -> CoreResult<Vec<PullRequestView>> {
        let mut out = Vec::new();
        for p in self.git.proposals().for_task(task).await? {
            out.push(self.pull_request_view(p).await?);
        }
        Ok(out)
    }

    pub async fn repo_pull_requests(&self, repo: &str) -> CoreResult<Vec<PullRequestView>> {
        let id = super::parse_repo(repo)?;
        let mut out = Vec::new();
        for p in self.git.proposals().for_repository(id, MAX_LISTED).await? {
            out.push(self.pull_request_view(p).await?);
        }
        Ok(out)
    }

    /// "Open pull request": a person publishes prepared work. `commit` is
    /// the one they were shown; newer work is refused until they saw it.
    pub async fn pull_request_open(
        &self,
        actor: &Actor,
        id: ProposalId,
        commit: &str,
    ) -> CoreResult<PullRequestView> {
        let proposal = self.proposal(id).await?;
        let repo = self.git.get_repository(proposal.repository_id).await?;
        let company = match proposal.task_id {
            Some(t) => Some(self.tasks.get_task(t).await?.company),
            None => repo.company_id,
        };
        if actor.human().is_none() {
            return Err(CoreError::PermissionDenied(
                "a signed-in person opens a prepared pull request".into(),
            ));
        }
        self.security
            .require_and_record(
                actor,
                Action::ApproveHigh,
                &Resource::Approval {
                    company,
                    id: Some(id.to_string()),
                },
                json!({
                    "open_pull_request": proposal.branch,
                    "repository": repo.full_name(),
                    "commit": commit,
                }),
            )
            .await?;
        self.ensure_running()?;
        let done = self.publish_proposal(id, commit, None).await?;
        let mut record = ChangeRecord::new("git.pull_request.open", "repository")
            .id(repo.id)
            .details(json!({
                "repository": repo.full_name(),
                "branch": proposal.branch,
                "commit": commit,
                "pull_request": done.number,
                "opened": done.opened,
            }));
        if let Some(c) = company {
            record = record.company(c);
        }
        self.record_change(actor, record).await;
        self.pull_request_view(self.proposal(id).await?).await
    }

    async fn proposal(&self, id: ProposalId) -> CoreResult<Proposal> {
        self.git
            .proposals()
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("prepared pull request", id))
    }

    /// Open it without a click, under the owner's standing permission.
    /// Every use is audited as the employee's.
    pub(crate) async fn open_by_itself(
        &self,
        proposal: &Proposal,
        company: CompanyId,
        employee: EmployeeId,
    ) -> CoreResult<Published> {
        let result = self
            .publish_proposal(
                proposal.id,
                &proposal.head_commit,
                Some((company, employee)),
            )
            .await;
        let (outcome, detail) = match &result {
            Ok(p) => (AuditOutcome::Allowed, json!({ "pull_request": p.number })),
            Err(e) => (AuditOutcome::Denied, json!({ "error": e.to_string() })),
        };
        let mut entry = AuditEntry::custom(
            &Actor::Employee(employee),
            "git.pull_request.open_by_itself",
            "repository",
            outcome,
        )
        .with_resource_id(proposal.repository_id.to_string())
        .with_company(company)
        .with_details(json!({
            "standing_permission": "open_pull_requests",
            "branch": proposal.branch,
            "into": proposal.base_branch,
            "commit": proposal.head_commit,
            "result": detail,
        }));
        entry.task_id = proposal.task_id;
        if let Err(e) = self.security.audit().record(entry).await {
            tracing::error!(error = %e, "an opened pull request could not be recorded in the audit trail");
        }
        result
    }

    /// Publish exactly `commit`; refused when newer work took its place.
    async fn publish_proposal(
        &self,
        id: ProposalId,
        commit: &str,
        by_itself: Option<(CompanyId, EmployeeId)>,
    ) -> CoreResult<Published> {
        let _turn = ONE_AT_A_TIME.lock().await;
        // Read here: it may have been opened while this waited.
        let mut proposal = self.proposal(id).await?;
        if proposal.head_commit != commit {
            return Err(CoreError::Conflict(
                "there is newer work than the one you looked at; look at the changes and open it again"
                    .into(),
            ));
        }
        // An employee's own summary was not cleaned when it was prepared.
        proposal.title = redact(&proposal.title);
        proposal.body = redact(&proposal.body);
        match proposal.state {
            ProposalState::Blocked => {
                return Err(CoreError::PermissionDenied(
                    "the repository's rules refused this change, so it cannot be opened".into(),
                ));
            }
            ProposalState::Open => {
                if let (Some(number), Some(url)) = (proposal.pr_number, proposal.pr_url) {
                    return Ok(Published {
                        number,
                        url,
                        opened: false,
                    });
                }
                return Err(CoreError::Internal(
                    "an opened pull request has no number".into(),
                ));
            }
            ProposalState::Ready => {}
        }
        let repo = self.git.get_repository(proposal.repository_id).await?;
        let guard = Allowed {
            core: self,
            repository: repo.id,
            by_itself,
            task: proposal.task_id,
        };
        let published = async {
            let target = self.publish_target(&repo).await?;
            Ok::<_, CoreError>(
                self.git
                    .publish(&repo, &proposal, &target, &guard, by_itself.is_none())
                    .await?,
            )
        }
        .await;
        if let Err(e) = &published {
            self.git.proposals().set_problem(id, &e.to_string()).await?;
        }
        published
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forks_origin_is_read_from_the_settings_and_stays_on_the_same_host() {
        let of = |u| upstream_of(Some(u), "https://github.com/x");
        assert_eq!(
            of("https://github.com/up/app.git").unwrap(),
            RepoRef::new("up", "app")
        );
        assert!(of("https://evil.example/up/app.git").is_err());
        assert!(of("C:/repos/app").is_err());
        assert!(of("https://github.com/up").is_err());
        assert!(upstream_of(None, "https://github.com/x").is_err());
    }
}
