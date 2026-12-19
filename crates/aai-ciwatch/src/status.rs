//! Read side for the UI: one [`PrCiStatus`] per watched PR.

use crate::error::CiResult;
use crate::model::PrCiStatus;
use crate::store::PrRow;
use crate::watcher::CiWatcher;
use aai_git::RepositoryId;

impl CiWatcher {
    /// CI status of one PR, or `None` if it is not watched.
    pub async fn status(&self, repo: RepositoryId, pr: u64) -> CiResult<Option<PrCiStatus>> {
        match self.store.get(repo, pr).await? {
            Some(row) => Ok(Some(self.to_status(row).await?)),
            None => Ok(None),
        }
    }

    /// Every watched PR of a repository, newest PR first (open and closed).
    pub async fn status_for_repository(&self, repo: RepositoryId) -> CiResult<Vec<PrCiStatus>> {
        let mut out = Vec::new();
        for row in self.store.list(repo).await? {
            out.push(self.to_status(row).await?);
        }
        Ok(out)
    }

    async fn to_status(&self, row: PrRow) -> CiResult<PrCiStatus> {
        let settings = self.store.settings(row.repository_id).await?;
        let latest = self
            .store
            .latest_task(row.repository_id, row.pr_number)
            .await?;
        let flaky = self.store.flaky(row.repository_id, row.pr_number).await?;
        Ok(PrCiStatus {
            repository_id: row.repository_id,
            pr_number: row.pr_number,
            employee_id: row.employee_id,
            head_sha: row.head_sha,
            state: row.state,
            failing: row.failing,
            fix_task: latest.and_then(|f| f.task_id),
            attempts: row.fix_attempts,
            max_attempts: settings.max_fix_attempts,
            owner_notified_at: row.owner_notified_at,
            possibly_flaky: flaky,
            closed: row.closed_at.is_some(),
            last_checked_at: row.last_checked_at,
            next_check_at: row.next_check_at,
            last_error: row.last_error,
        })
    }
}
