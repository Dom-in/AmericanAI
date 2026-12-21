//! The branch the owner chose to work on, per repository. The application
//! knows it (repository sync settings); without its answer a repository's
//! default branch is used.

use super::GitService;
use crate::accounts::ConnectedRepo;
use crate::error::GitResult;
use std::sync::Arc;

/// Implemented by the application over the owner's repository settings.
#[async_trait::async_trait]
pub trait WorkBranches: Send + Sync {
    async fn work_branch(&self, repo: &ConnectedRepo) -> GitResult<String>;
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
}
