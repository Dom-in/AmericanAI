//! Repository happenings routed to owner event hooks (aai-automation
//! `OwnerEvent`): a pull request opened by an agent becomes the `pr.opened`
//! signal. Payloads carry ids and numbers only, never titles or content.

use crate::AppCore;
use aai_automation::Signal;
use aai_automation::hooks::OwnerEvent;
use aai_git::PullRequestOpened;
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

impl AppCore {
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
