//! The application side of repository sync and CI watch: the emergency
//! stop, scoped pauses, "is a run using this worktree?", the company's
//! approval policy, the approval queue, owner notifications and PR
//! retargeting.

use super::approvals::{ApprovalStore, RepoApprovalKind, RepoApprovalStatus};
use aai_ciwatch::{CiError, CiResult, CommentAlert, OwnerAlert, OwnerNotifier, WorkGate};
use aai_comms::{EntityRefs, NewNotification, NotificationKind, NotificationService, Severity};
use aai_core::RiskLevel;
use aai_core::id::EmployeeId;
use aai_core::policy::{ApprovalDecision, ApprovalPolicy};
use aai_git::{GitService, ManagedWorktree};
use aai_org::OrgService;
use aai_reposync::{
    ApprovalTicket, CleanupApproval, OwnerNotice, PushRequest, RetargetRequest, RetargetResult,
    SyncError, SyncGuard, SyncResult,
};
use aai_runtime::RunStore;
use async_trait::async_trait;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Everything both guards read. Cheap to clone.
#[derive(Clone)]
pub(crate) struct AppGuards {
    pub emergency_stop: Arc<AtomicBool>,
    pub org: OrgService,
    pub runs: RunStore,
    pub notifications: NotificationService,
    pub approvals: ApprovalStore,
    pub git: GitService,
}

fn app_err(what: &str, e: impl std::fmt::Display) -> SyncError {
    SyncError::App(format!("{what}: {e}"))
}

/// The key two identical push requests share: an approval is for exactly
/// this branch, onto this base commit, with this kind of push.
pub(crate) fn push_key(p: &PushRequest) -> String {
    format!(
        "{}|{}|{}|{}",
        p.branch,
        p.base_branch,
        p.base_sha,
        if p.force_with_lease { "lease" } else { "plain" }
    )
}

impl AppGuards {
    async fn paused(&self, employee: EmployeeId) -> Result<Option<String>, String> {
        match self.org.is_paused(employee).await {
            Ok(p) => Ok(p.map(|p| format!("work is paused: {}", p.reason))),
            Err(e) => Err(e.to_string()),
        }
    }

    async fn policy_for(&self, employee: Option<EmployeeId>) -> SyncResult<ApprovalPolicy> {
        let Some(employee) = employee else {
            return Ok(ApprovalPolicy::default());
        };
        self.org
            .approval_policy_of(employee)
            .await
            .map_err(|e| app_err("employee", e))
    }

    async fn notify(&self, title: String, body: String, key: String) -> SyncResult<()> {
        let n = NewNotification::new(NotificationKind::ApprovalNeeded, Severity::Warning, title)
            .body(body)
            .dedupe_key(key);
        self.notifications
            .notify(n)
            .await
            .map_err(|e| app_err("notification", e))?;
        Ok(())
    }
}

#[async_trait]
impl SyncGuard for AppGuards {
    fn emergency_stopped(&self) -> bool {
        self.emergency_stop.load(Ordering::SeqCst)
    }

    async fn employee_paused(&self, employee: EmployeeId) -> SyncResult<Option<String>> {
        self.paused(employee)
            .await
            .map_err(|e| app_err("pause check", e))
    }

    /// Busy while any run of the worktree's task (or, without a task, of its
    /// employee) has not ended. A run waiting for approval or resources still
    /// owns its worktree.
    async fn worktree_busy(&self, w: &ManagedWorktree) -> SyncResult<Option<String>> {
        let runs = match (w.task_id, w.employee_id) {
            (Some(task), _) => self.runs.list_for_task(task).await,
            (None, Some(employee)) => self.runs.list_for_employee(employee, 50).await,
            (None, None) => return Ok(None),
        }
        .map_err(|e| app_err("run registry", e))?;
        Ok(runs.iter().find(|r| !r.status.is_terminal()).map(|r| {
            format!(
                "a run is using this worktree ({})",
                serde_json::to_value(r.status)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| "in progress".into())
            )
        }))
    }

    /// A plain push is medium risk, a leased force-push high; the policy
    /// of the employee decides. An approved, unused request for the same push lets it
    /// through once.
    async fn push_needs_approval(&self, push: &PushRequest) -> SyncResult<bool> {
        let risk = if push.force_with_lease {
            RiskLevel::High
        } else {
            RiskLevel::Medium
        };
        let policy = self.policy_for(push.employee_id).await?;
        match policy.decide(risk, self.emergency_stop.load(Ordering::SeqCst)) {
            ApprovalDecision::Allow => Ok(false),
            ApprovalDecision::Deny => Err(SyncError::EmergencyStop),
            ApprovalDecision::RequireApproval => {
                let used = self
                    .approvals
                    .take_approved(push.repository_id, &push_key(push))
                    .await
                    .map_err(|e| app_err("approvals", e))?;
                Ok(!used)
            }
        }
    }

    async fn request_push_approval(&self, push: &PushRequest) -> SyncResult<String> {
        let how = if push.force_with_lease {
            "force-push (with lease)"
        } else {
            "push"
        };
        let summary = format!(
            "Repository sync wants to {how} the updated branch '{}' of {} (onto {} at {}).",
            push.branch,
            push.repository,
            push.base_branch,
            push.base_sha.get(..12).unwrap_or(&push.base_sha)
        );
        let subject = serde_json::to_value(push).map_err(SyncError::from)?;
        let id = self
            .approvals
            .request(
                RepoApprovalKind::Push,
                push.repository_id,
                &push_key(push),
                &subject,
                &summary,
            )
            .await
            .map_err(|e| app_err("approvals", e))?;
        self.notify(
            "A repository sync push needs your approval".into(),
            format!("{summary} Approve it on the Repositories screen."),
            format!("repo-sync-approval:{id}"),
        )
        .await?;
        Ok(id)
    }

    async fn notify_owner(&self, notice: &OwnerNotice) -> SyncResult<()> {
        let n = NewNotification::new(
            NotificationKind::SystemNotice,
            Severity::Warning,
            format!("Repository sync stopped for {}", notice.repository),
        )
        .body(notice.message.clone())
        .entities(EntityRefs::default())
        .dedupe_key(format!("repo-sync-notice:{}", notice.repository_id));
        self.notifications
            .notify(n)
            .await
            .map_err(|e| app_err("notification", e))?;
        Ok(())
    }

    async fn retarget_pull_request(&self, r: &RetargetRequest) -> SyncResult<RetargetResult> {
        if self.emergency_stop.load(Ordering::SeqCst) {
            return Err(SyncError::EmergencyStop);
        }
        let repo = self.git.get_repository(r.repository_id).await?;
        match self
            .git
            .update_pull_request_base(&repo, r.pr_number, &r.to)
            .await
        {
            Ok(pr) if pr.base_ref == r.to => Ok(RetargetResult::Done),
            Ok(pr) => Ok(RetargetResult::Unsupported {
                reason: format!("the host still reports base '{}'", pr.base_ref),
            }),
            Err(aai_git::GitError::Unsupported(m)) => Ok(RetargetResult::Unsupported { reason: m }),
            Err(e) => Err(e.into()),
        }
    }

    async fn request_cleanup_approval(&self, c: &CleanupApproval) -> SyncResult<ApprovalTicket> {
        let summary = format!(
            "Delete {} stale agent branch(es) of {}: {}",
            c.branches.len(),
            c.repository,
            c.branches.join(", ")
        );
        let subject = serde_json::to_value(c).map_err(SyncError::from)?;
        let mut sorted = c.branches.clone();
        sorted.sort();
        let id = self
            .approvals
            .request(
                RepoApprovalKind::Cleanup,
                c.repository_id,
                &sorted.join("|"),
                &subject,
                &summary,
            )
            .await
            .map_err(|e| app_err("approvals", e))?;
        Ok(ApprovalTicket {
            id,
            approved: false,
        })
    }

    async fn approval_granted(&self, approval_id: &str) -> SyncResult<bool> {
        let s = self
            .approvals
            .status(approval_id)
            .await
            .map_err(|e| app_err("approvals", e))?;
        Ok(s == Some(RepoApprovalStatus::Approved))
    }
}

#[async_trait]
impl WorkGate for AppGuards {
    fn emergency_stopped(&self) -> bool {
        self.emergency_stop.load(Ordering::SeqCst)
    }

    async fn employee_paused(&self, employee: EmployeeId) -> CiResult<bool> {
        self.paused(employee)
            .await
            .map(|p| p.is_some())
            .map_err(|e| CiError::App(format!("pause check: {e}")))
    }
}

#[async_trait]
impl OwnerNotifier for AppGuards {
    async fn attempts_exhausted(&self, alert: &OwnerAlert) -> CiResult<()> {
        let mut body = alert.message();
        if !alert.failing.is_empty() {
            body.push_str("\nFailing: ");
            body.push_str(&alert.failing.join(", "));
        }
        let n = NewNotification::new(
            NotificationKind::AgentBlocked,
            Severity::Warning,
            format!("CI keeps failing on PR #{}", alert.pr_number),
        )
        .body(body)
        .entities(EntityRefs {
            task: alert.last_task,
            employee: Some(alert.employee_id),
            ..Default::default()
        })
        .dedupe_key(format!(
            "ci-watch:{}:{}:{}",
            alert.repository_id, alert.pr_number, alert.head_sha
        ));
        self.notifications
            .notify(n)
            .await
            .map_err(|e| CiError::App(format!("notification: {e}")))?;
        Ok(())
    }

    async fn comment_tasks_exhausted(&self, alert: &CommentAlert) -> CiResult<()> {
        let n = NewNotification::new(
            NotificationKind::AgentBlocked,
            Severity::Warning,
            format!("PR #{} keeps getting review comments", alert.pr_number),
        )
        .body(alert.message())
        .entities(EntityRefs {
            task: alert.last_task,
            employee: Some(alert.employee_id),
            ..Default::default()
        })
        .dedupe_key(format!(
            "pr-comments:{}:{}:{}",
            alert.repository_id, alert.pr_number, alert.newest_comment
        ));
        self.notifications
            .notify(n)
            .await
            .map_err(|e| CiError::App(format!("notification: {e}")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppCore;
    use aai_org::{NewCompany, NewEmployee, RoleKind};

    /// The company asks only before high-risk actions; a plain push is not one.
    #[tokio::test]
    async fn the_branch_of_an_employee_who_always_asks_is_not_pushed_unasked() {
        let core = AppCore::open_in_memory().await.unwrap();
        let company = NewCompany::named("Acme");
        let company = core.org.create_company(company).await.unwrap().id;
        let guards = AppGuards {
            emergency_stop: Arc::new(AtomicBool::new(false)),
            org: core.org.clone(),
            runs: core.engine.store().clone(),
            notifications: core.notifications.clone(),
            approvals: ApprovalStore::new(core.db.pool().clone()),
            git: core.git.clone(),
        };
        for (own, asks) in [(None, false), (Some(ApprovalPolicy::AlwaysAsk), true)] {
            let mut e = NewEmployee::new(company, "Ada", "Developer", RoleKind::Specialist);
            e.profile.approval_policy = own;
            let push = PushRequest {
                repository_id: aai_core::id::RepositoryId::new(),
                repository: "acme/shop".into(),
                branch: "ada/work".into(),
                employee_id: Some(core.org.hire_employee(e).await.unwrap().id),
                pr_number: None,
                force_with_lease: false,
                base_branch: "main".into(),
                base_sha: "0".repeat(40),
            };
            assert_eq!(guards.push_needs_approval(&push).await.unwrap(), asks);
        }
    }
}
