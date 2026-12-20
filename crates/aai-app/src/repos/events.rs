//! Repository happenings routed to owner event hooks (aai-automation
//! `OwnerEvent`): a pull request opened by an agent becomes the `pr.opened`
//! signal, and a commit whose CI newly failed becomes a `CiStatusChanged`
//! event with `state: "failed"` (what the `ci.failed` hook matches).
//! Payloads carry ids and numbers only, never titles, logs or content.

use crate::AppCore;
use aai_automation::Signal;
use aai_automation::hooks::OwnerEvent;
use aai_ciwatch::{PrOutcome, TickReport};
use aai_core::{Event, EventKind};
use aai_git::{PullRequestOpened, RepositoryId};
use tokio::sync::broadcast::error::RecvError;

/// The `pr.opened` signal for an opened pull request. The id makes a repeat
/// of the same PR a duplicate for the automation service.
pub fn pr_opened_signal(n: &PullRequestOpened) -> Signal {
    let mut payload = serde_json::json!({
        "repository_id": n.repository_id.to_string(),
        "pr_number": n.number,
        "head": n.head,
        "base": n.base,
    });
    if let Some(e) = n.employee_id {
        payload["employee_id"] = e.to_string().into();
    }
    if let Some(t) = n.task_id {
        payload["task_id"] = t.to_string().into();
    }
    let topic = OwnerEvent::PrOpened.topic();
    Signal::new(topic, payload).with_id(format!("{topic}:{}:{}", n.repository_id, n.number))
}

/// The bus event for a pull request whose latest commit's CI failed.
pub fn ci_failed_event(repository: RepositoryId, pr: u64) -> Event {
    Event::new(
        EventKind::CiStatusChanged,
        format!("CI failed on pull request #{pr}"),
        serde_json::json!({
            "repository_id": repository.to_string(),
            "pr_number": pr,
            "state": "failed",
        }),
    )
}

/// The pull requests a CI watch tick found newly failing. The watcher
/// records each failing commit once, so these outcomes happen once per
/// commit; a commit seen again comes back as a plain state.
fn newly_failed(report: &TickReport) -> impl Iterator<Item = (RepositoryId, u64)> + '_ {
    report
        .prs
        .iter()
        .filter_map(|(repo, pr, outcome)| match outcome {
            Ok(
                PrOutcome::TaskCreated { .. } | PrOutcome::OwnerNotified | PrOutcome::Suppressed,
            ) => Some((*repo, *pr)),
            _ => None,
        })
}

impl AppCore {
    /// Publish a `CiStatusChanged` event for each newly failed PR in a tick.
    pub(crate) fn announce_ci_failures(&self, report: &TickReport) {
        for (repo, pr) in newly_failed(report) {
            self.bus.publish(ci_failed_event(repo, pr));
        }
    }

    /// Deliver one `pr.opened` signal to the automation service.
    pub async fn announce_pull_request_opened(&self, n: &PullRequestOpened) {
        if let Err(e) = self.automation.on_signal(&pr_opened_signal(n)).await {
            tracing::warn!(error = %e, pr = n.number, "the pr.opened hooks could not be started");
        }
    }

    /// Forward every pull request the git service opens to the hooks.
    pub(crate) fn spawn_pr_opened_forwarder(&self) {
        let core = self.clone();
        let mut opened = self.git.subscribe_pull_requests_opened();
        tokio::spawn(async move {
            loop {
                match opened.recv().await {
                    Ok(n) => core.announce_pull_request_opened(&n).await,
                    Err(RecvError::Lagged(missed)) => {
                        tracing::warn!(missed, "pr.opened notices were dropped (listener lagged)")
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_ciwatch::CiState;
    use aai_core::id::TaskId;

    #[test]
    fn only_a_newly_handled_failure_is_announced() {
        let r = RepositoryId::new();
        let report = TickReport {
            prs: vec![
                (
                    r,
                    1,
                    Ok(PrOutcome::TaskCreated {
                        task: TaskId::new(),
                        attempt: 1,
                    }),
                ),
                (r, 2, Ok(PrOutcome::OwnerNotified)),
                (r, 3, Ok(PrOutcome::Suppressed)),
                (r, 4, Ok(PrOutcome::State(CiState::Failed))),
                (r, 5, Ok(PrOutcome::Deferred("paused".into()))),
                (r, 6, Err("network".into())),
            ],
            ..TickReport::default()
        };
        let prs: Vec<u64> = newly_failed(&report).map(|(_, pr)| pr).collect();
        assert_eq!(prs, vec![1, 2, 3]);
        let e = ci_failed_event(r, 1);
        assert_eq!(e.kind, EventKind::CiStatusChanged);
        assert_eq!(e.payload["state"], "failed");
        assert_eq!(e.payload["repository_id"], r.to_string());
    }
}
