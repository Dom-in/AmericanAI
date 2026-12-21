//! "Continue with ChatGPT": connecting, signing out and consent, made by a
//! person, authorised and audited like every other account change. No token,
//! code or sign-in address is recorded or returned.

use crate::AppCore;
use aai_core::id::AccountId;
use aai_core::{CoreError, CoreResult};
use aai_gateway::chatgpt::{FinishPage, SignOutReport, USAGE_SETTINGS_URL};
use aai_security::{Action, Actor, Resource};
use serde::Serialize;
use serde_json::json;

fn open_page(url: &str) -> CoreResult<()> {
    aai_oauth::open_in_browser(url).map_err(|e| CoreError::Internal(e.to_string()))
}

/// A finished sign-in.
#[derive(Debug, Clone, Serialize)]
pub struct ChatGptSignInDone {
    pub account_id: AccountId,
    /// The account is saved, but OpenAI did not list its models: what it said.
    pub models_problem: Option<String>,
}

impl AppCore {
    /// Open OpenAI's sign-in in the user's browser and wait until it ends
    /// (up to 15 minutes, or [`aai_gateway::Gateway::cancel_chatgpt_sign_in`]).
    /// `returning` signs in again to a saved account.
    pub async fn admin_chatgpt_sign_in(
        &self,
        actor: &Actor,
        returning: Option<AccountId>,
        page: FinishPage,
    ) -> CoreResult<ChatGptSignInDone> {
        self.chatgpt_sign_in_with(actor, returning, page, |url| open_page(&url))
            .await
    }

    /// [`AppCore::admin_chatgpt_sign_in`] with the way to open the page given
    /// by the caller. The address holds one-time values: do not keep it.
    pub async fn chatgpt_sign_in_with(
        &self,
        actor: &Actor,
        returning: Option<AccountId>,
        page: FinishPage,
        open: impl FnOnce(String) -> CoreResult<()> + Send + 'static,
    ) -> CoreResult<ChatGptSignInDone> {
        let checks = [(
            Action::AccountManage,
            Resource::Account(returning),
            json!({ "change": "chatgpt_sign_in" }),
        )];
        let account = self
            .audited(actor, &checks, async {
                let attempt = self.gateway.prepare_chatgpt_sign_in(returning).await?;
                let url = attempt.url().to_string();
                tokio::task::spawn_blocking(move || open(url))
                    .await
                    .map_err(|e| CoreError::Internal(e.to_string()))??;
                Ok(self.gateway.finish_chatgpt_sign_in(attempt, &page).await?)
            })
            .await?;
        // Without the permission to use the plan there is nothing to list.
        let models_problem = if account.enabled {
            let listed = self.gateway.discover_models(account.id).await;
            listed.err().map(|e| e.to_string())
        } else {
            None
        };
        Ok(ChatGptSignInDone {
            account_id: account.id,
            models_problem,
        })
    }

    pub async fn admin_chatgpt_sign_out(
        &self,
        actor: &Actor,
        id: AccountId,
    ) -> CoreResult<SignOutReport> {
        let checks = [(
            Action::AccountManage,
            Resource::Account(Some(id)),
            json!({ "change": "chatgpt_sign_out" }),
        )];
        self.audited(actor, &checks, async {
            Ok(self.gateway.sign_out_chatgpt(id).await?)
        })
        .await
    }

    /// Allow or forbid employees to use the plan when the owner is not there.
    pub async fn admin_chatgpt_background_use(
        &self,
        actor: &Actor,
        id: AccountId,
        allowed: bool,
    ) -> CoreResult<()> {
        // Employees would then use the owner's own plan while they are away:
        // the owner's decision. Anyone with the right may switch it off.
        if allowed {
            crate::ext_agents::require_owner_of_plan(actor)?;
        }
        let checks = [(
            Action::AccountManage,
            Resource::Account(Some(id)),
            json!({ "change": "chatgpt_background_use", "allowed": allowed }),
        )];
        self.audited(actor, &checks, async {
            Ok(self.gateway.set_chatgpt_background_use(id, allowed).await?)
        })
        .await
    }

    /// "Manage usage": OpenAI's own page, always the same address.
    pub fn open_chatgpt_usage(&self) -> CoreResult<()> {
        open_page(USAGE_SETTINGS_URL)
    }
}
