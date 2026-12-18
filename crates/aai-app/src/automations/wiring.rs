//! How the automation engine is connected to the rest of the application.

use crate::AppCore;
use aai_automation::SecretLookup;
use aai_core::id::TaskId;
use aai_gateway::SecretStore;
use aai_workforce::WorkStarter;
use async_trait::async_trait;
use std::sync::{Arc, OnceLock};

/// Starts work through [`AppCore::start_task_work`], so an automation's
/// "start work" obeys the same rules as the owner's: one task per employee,
/// the emergency stop, and the work layer's bookkeeping.
///
/// The engine is built inside [`AppCore::assemble`], before the `AppCore` it
/// needs exists, so the core is bound afterwards. The binding is a strong
/// reference: the core and its automation engine live as long as the process.
#[derive(Clone, Default)]
pub(crate) struct LateWorkStarter {
    core: Arc<OnceLock<AppCore>>,
}

impl LateWorkStarter {
    pub(crate) fn bind(&self, core: AppCore) {
        if self.core.set(core).is_err() {
            tracing::warn!("automation work starter bound twice; the first binding is kept");
        }
    }
}

#[async_trait]
impl WorkStarter for LateWorkStarter {
    async fn start_work(&self, task: TaskId) -> Result<(), String> {
        let Some(core) = self.core.get() else {
            return Err("the application is still starting; work was not started".into());
        };
        core.start_task_work(task)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Namespace of the secrets an automation may name (webhook signing keys).
/// Anything else in the credential store, such as provider API keys, is not
/// reachable from a workflow definition.
pub(crate) const AUTOMATION_SECRET_PREFIX: &str = "automation.";

/// Webhook signing secrets from the application's credential store.
pub(crate) struct AutomationSecrets(pub(crate) Arc<dyn SecretStore>);

#[async_trait]
impl SecretLookup for AutomationSecrets {
    async fn lookup(&self, reference: &str) -> Result<Option<String>, String> {
        if !reference.starts_with(AUTOMATION_SECRET_PREFIX) {
            return Err(format!(
                "automations may only use secrets named \"{AUTOMATION_SECRET_PREFIX}...\""
            ));
        }
        let store = self.0.clone();
        let reference = reference.to_string();
        tokio::task::spawn_blocking(move || store.get(&reference))
            .await
            .map_err(|e| format!("the credential store did not answer: {e}"))?
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::MemorySecretStore;

    #[tokio::test]
    async fn only_automation_secrets_can_be_looked_up() {
        let store = Arc::new(MemorySecretStore::default());
        store.set("automation.webhook.github", "s3cret").unwrap();
        store.set("account.openai", "sk-live").unwrap();
        let secrets = AutomationSecrets(store);
        assert_eq!(
            secrets.lookup("automation.webhook.github").await.unwrap(),
            Some("s3cret".into())
        );
        assert_eq!(secrets.lookup("automation.missing").await.unwrap(), None);
        assert!(secrets.lookup("account.openai").await.is_err());
    }

    #[tokio::test]
    async fn starting_work_before_the_core_is_bound_is_refused() {
        let starter = LateWorkStarter::default();
        assert!(starter.start_work(TaskId::new()).await.is_err());
    }
}
