//! Notices the service sends when something happens on a host, for the app
//! to route to owner hooks. A broadcast channel: sending never blocks, and a
//! notice nobody listens for is dropped.

use super::GitService;
use crate::ids::RepositoryId;
use aai_core::id::{EmployeeId, TaskId};
use tokio::sync::broadcast;

/// How many unread notices a slow listener may fall behind by.
pub(super) const NOTICE_CAPACITY: usize = 64;

/// A pull request was opened on the host (not a prepared draft).
/// Ids and numbers only: no title, body or branch content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestOpened {
    pub repository_id: RepositoryId,
    pub number: u64,
    pub head: String,
    pub base: String,
    pub employee_id: Option<EmployeeId>,
    pub task_id: Option<TaskId>,
}

pub(super) fn channel() -> broadcast::Sender<PullRequestOpened> {
    broadcast::channel(NOTICE_CAPACITY).0
}

impl GitService {
    /// Pull requests this service opens from now on.
    pub fn subscribe_pull_requests_opened(&self) -> broadcast::Receiver<PullRequestOpened> {
        self.pr_opened.subscribe()
    }

    pub(super) fn notify_pull_request_opened(&self, notice: PullRequestOpened) {
        // An error only means nobody is listening.
        let _ = self.pr_opened.send(notice);
    }
}
