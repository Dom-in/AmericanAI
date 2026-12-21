//! What the owner chose per repository: whether employees may work in it, and
//! the branch to work on. The application knows it (repository sync
//! settings); without its answer the default branch is used.

use super::GitService;
use crate::accounts::ConnectedRepo;
use crate::error::GitResult;
use std::sync::Arc;

/// Implemented by the application over the owner's repository settings.
#[async_trait::async_trait]
pub trait WorkBranches: Send + Sync {
    async fn work_branch(&self, repo: &ConnectedRepo) -> GitResult<String>;
    /// "Let employees work here".
    async fn open_to_employees(&self, repo: &ConnectedRepo) -> GitResult<bool>;
}

impl GitService {
    /// Ask `branches` from now on, in every clone of this service. The first
    /// answerer stays.
    pub fn set_work_branches(&self, branches: Arc<dyn WorkBranches>) {
        if self.work_branches.set(branches).is_err() {
            tracing::error!("the work branches were already set; the first source is kept");
        }
    }

    /// Where work on `repo` starts, and what its pull requests go into.
    pub async fn work_branch(&self, repo: &ConnectedRepo) -> GitResult<String> {
        match self.work_branches.get() {
            Some(b) => b.work_branch(repo).await,
            None => Ok(repo.default_branch.clone()),
        }
    }

    /// May employees work in `repo`? The one answer for the app's own
    /// employees and for external agents.
    pub async fn open_to_employees(&self, repo: &ConnectedRepo) -> GitResult<bool> {
        match self.work_branches.get() {
            Some(b) => b.open_to_employees(repo).await,
            // Without the application there is no such setting.
            None => Ok(true),
        }
    }

    /// Of several repositories those open to employees; all of them when
    /// none is, so the caller can name what is closed.
    pub async fn prefer_open(&self, repos: Vec<ConnectedRepo>) -> GitResult<Vec<ConnectedRepo>> {
        let mut open = Vec::new();
        for repo in &repos {
            if self.open_to_employees(repo).await? {
                open.push(repo.clone());
            }
        }
        Ok(if open.is_empty() { repos } else { open })
    }
}
