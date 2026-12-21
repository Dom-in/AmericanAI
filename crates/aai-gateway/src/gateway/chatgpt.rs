//! "ChatGPT plan" accounts behind the gateway: connecting, signing out, and
//! the rules every request on such an account must pass.

use super::*;
use crate::chatgpt::{
    ChatGptEndpoints, ChatGptPlans, FinishPage, PlanAccount, PlanRecord, PlanState, PreparedSignIn,
    SignInError, SignOutReport, SignedIn,
};
use crate::profiles::chatgpt_plan::{LIMIT_REACHED, NOT_ELIGIBLE, REFUSED_HERE};

/// Refusal when an employee would use the plan without the owner present.
/// Shown to the user as is.
pub const BACKGROUND_USE_NOT_ALLOWED: &str = "Employees may not use your ChatGPT plan when they work on their own. You can allow it on the ChatGPT account, or choose another AI for this employee.";

/// Refusal when someone other than the owner clicked: a personal plan is the
/// owner's own subscription. Shown to the user as is.
pub const PLAN_IS_THE_OWNERS: &str = "Only the owner can use their own ChatGPT plan. You are signed in as someone else, so it can't be used for you. Ask the owner, or choose an AI connected with an API key or running on this computer.";

const ONLY_BY_SIGN_IN: &str = "a ChatGPT plan has no API key or server address; use Continue with ChatGPT to sign in or sign out";

impl From<SignInError> for GatewayError {
    fn from(e: SignInError) -> Self {
        Self::Invalid(e.to_string())
    }
}

/// The owner is there and clicked: their own chat, their conversation with
/// the main assistant, or a check they asked for. Anything done by an
/// employee counts as background work.
fn owner_is_present(ctx: &CallContext) -> bool {
    ctx.employee_id.is_none()
        && ctx.by_owner == Some(true)
        && matches!(
            ctx.purpose.as_deref(),
            Some("chat" | "assistant" | "tool_check")
        )
}

impl Gateway {
    pub(super) fn plans(&self) -> ChatGptPlans {
        self.inner.chatgpt.read().clone()
    }

    /// Use a test server on this computer instead of OpenAI. Any other
    /// address is refused, so this cannot send a token elsewhere.
    pub fn use_local_chatgpt_server(&self, base: &str) -> Result<(), GatewayError> {
        let endpoints = ChatGptEndpoints::on_loopback(base).ok_or_else(|| {
            GatewayError::Invalid("a test server must run on this computer".into())
        })?;
        *self.inner.chatgpt.write() = ChatGptPlans::new(
            self.inner.pool.clone(),
            self.inner.secrets.clone(),
            self.inner.direct_client.clone(),
            endpoints,
        );
        self.inner.providers.write().clear();
        Ok(())
    }

    async fn plan_record(&self, id: AccountId) -> Result<PlanRecord, GatewayError> {
        self.plans()
            .record(id)
            .await?
            .ok_or(GatewayError::AccountNotFound(id))
    }

    /// Start "Continue with ChatGPT". `returning` signs in again to a saved
    /// account. Nothing is sent: the caller opens the returned address in the
    /// user's browser and passes the value to
    /// [`Gateway::finish_chatgpt_sign_in`].
    pub async fn prepare_chatgpt_sign_in(
        &self,
        returning: Option<AccountId>,
    ) -> Result<PreparedSignIn, GatewayError> {
        let record = match returning {
            Some(id) => Some(self.plan_record(id).await?),
            None => None,
        };
        Ok(self.plans().prepare(record).await?)
    }

    /// End the attempt waiting for the browser. False when there was none.
    pub fn cancel_chatgpt_sign_in(&self) -> bool {
        self.plans().cancel()
    }

    /// Wait for the browser, verify the answer and save the account. It
    /// becomes the one ChatGPT account in use when the user allowed the plan.
    pub async fn finish_chatgpt_sign_in(
        &self,
        prepared: PreparedSignIn,
        page: &FinishPage,
    ) -> Result<ProviderAccount, GatewayError> {
        let plans = self.plans();
        let signed_in = plans.finish(prepared, page).await?;
        match self.save_sign_in(&plans, &signed_in).await {
            Ok(a) => Ok(a),
            Err(e) => {
                plans.discard(&signed_in).await;
                Err(e)
            }
        }
    }

    async fn save_sign_in(
        &self,
        plans: &ChatGptPlans,
        signed_in: &SignedIn,
    ) -> Result<ProviderAccount, GatewayError> {
        let now = aai_core::now();
        let created = signed_in.returning.is_none();
        let id = signed_in.returning.unwrap_or_default();
        let record = signed_in.record(id);
        let mut account = if created {
            ProviderAccount {
                id,
                provider: ProviderKind::ChatGptPlan,
                display_name: match &record.email {
                    Some(email) => format!("ChatGPT plan ({email})"),
                    None => "ChatGPT plan".into(),
                },
                auth_method: AuthMethod::Oauth,
                base_url: None,
                has_secret: true,
                account_group: None,
                priority: 100,
                enabled: false,
                monthly_limit_usd: None,
                default_model: None,
                health: AccountHealth::default(),
                created_at: now,
                updated_at: now,
            }
        } else {
            self.account(id).await?
        };
        account.has_secret = true;
        account.health = AccountHealth::default();
        account.enabled = false;
        if created {
            self.inner.accounts.insert(&account).await?;
        } else {
            self.inner.accounts.update(&account).await?;
        }
        if let Err(e) = plans.save(id, signed_in).await {
            if created && let Err(undo) = self.inner.accounts.delete(id).await {
                tracing::error!(error = %undo, "an unfinished ChatGPT account could not be removed");
            }
            return Err(e);
        }
        if record.plan_allowed() {
            self.only_active_plan(id).await?;
            account.enabled = true;
            self.inner.accounts.update(&account).await?;
        }
        self.inner.providers.write().remove(&id);
        self.inner.bus.publish(Event::new(
            EventKind::AccountConnected,
            format!("Connected \"{}\"", account.display_name),
            json!({"account_id": id, "provider": account.provider}),
        ));
        Ok(account)
    }

    /// OpenAI's terms forbid splitting work over several ChatGPT accounts,
    /// so at most one is ever switched on.
    async fn only_active_plan(&self, keep: AccountId) -> Result<(), GatewayError> {
        for mut other in self.accounts().await? {
            if other.provider == ProviderKind::ChatGptPlan && other.enabled && other.id != keep {
                other.enabled = false;
                self.inner.accounts.update(&other).await?;
                self.inner.providers.write().remove(&other.id);
            }
        }
        Ok(())
    }

    /// Checks on a change to a ChatGPT plan account; switching one on
    /// switches the others off.
    pub(super) async fn check_plan_patch(
        &self,
        a: &ProviderAccount,
        patch: &AccountPatch,
    ) -> Result<(), GatewayError> {
        if !a.provider.is_personal_plan() {
            return Ok(());
        }
        if patch.base_url.is_some() || patch.api_key.is_some() {
            return Err(GatewayError::Invalid(ONLY_BY_SIGN_IN.into()));
        }
        if patch.enabled == Some(true) {
            let allowed = self.plan_record(a.id).await?.plan_allowed();
            if !allowed || !self.plans().signed_in(a.id).await? {
                return Err(GatewayError::Invalid(
                    "sign in to this ChatGPT account first, and allow AmericanAI to use your plan"
                        .into(),
                ));
            }
            self.only_active_plan(a.id).await?;
        }
        Ok(())
    }

    /// Sign out: switch the account off, revoke at OpenAI, forget the tokens.
    /// The account stays listed so the user can sign in to it again.
    pub async fn sign_out_chatgpt(&self, id: AccountId) -> Result<SignOutReport, GatewayError> {
        self.plan_record(id).await?;
        let mut a = self.account(id).await?;
        // Off first: no new request may start while the session is ending.
        a.enabled = false;
        a.has_secret = false;
        a.health = AccountHealth::default();
        self.inner.accounts.update(&a).await?;
        self.inner.providers.write().remove(&id);
        let confirmed_by_openai = self.plans().sign_out(id).await?;
        self.inner.bus.publish(Event::new(
            EventKind::AccountUpdated,
            format!("Signed out of \"{}\"", a.display_name),
            json!({"account_id": id}),
        ));
        Ok(SignOutReport {
            confirmed_by_openai,
        })
    }

    /// Revoke and forget before the account is deleted.
    pub(super) async fn end_plan_session(&self, a: &ProviderAccount) -> Result<(), GatewayError> {
        if a.provider == ProviderKind::ChatGptPlan && !self.plans().sign_out(a.id).await? {
            tracing::warn!(
                "OpenAI did not confirm the end of a ChatGPT sign-in; it can be disconnected in ChatGPT's settings"
            );
        }
        Ok(())
    }

    /// The owner's express consent for employees to use the plan on their own.
    pub async fn set_chatgpt_background_use(
        &self,
        id: AccountId,
        allowed: bool,
    ) -> Result<(), GatewayError> {
        if !self.plans().set_background_use(id, allowed).await? {
            return Err(GatewayError::AccountNotFound(id));
        }
        Ok(())
    }

    /// The "You're using your ChatGPT plan" message was dismissed.
    pub async fn set_chatgpt_welcome_seen(&self, id: AccountId) -> Result<(), GatewayError> {
        if !self.plans().set_welcome_seen(id).await? {
            return Err(GatewayError::AccountNotFound(id));
        }
        Ok(())
    }

    pub async fn chatgpt_accounts(&self) -> Result<Vec<PlanAccount>, GatewayError> {
        let plans = self.plans();
        let mut out = Vec::new();
        for a in self.accounts().await? {
            if a.provider != ProviderKind::ChatGptPlan {
                continue;
            }
            let r = self.plan_record(a.id).await?;
            let state = plan_state(&a, &r, plans.signed_in(a.id).await?);
            out.push(PlanAccount {
                account_id: a.id,
                email: r.email.clone(),
                active: a.enabled,
                state,
                background_use: r.background_use,
                show_welcome: a.enabled && !r.welcome_seen,
                connected_at: r.connected_at,
            });
        }
        Ok(out)
    }

    /// Rules for every request, checked before anything is sent. A refusal
    /// here is not the account's failure and does not touch its health.
    pub(super) async fn check_plan_use(
        &self,
        a: &ProviderAccount,
        ctx: &CallContext,
    ) -> Result<(), GatewayError> {
        if a.provider != ProviderKind::ChatGptPlan {
            return Ok(());
        }
        // A paired computer's work is another person's or another app's.
        if ctx.purpose.as_deref() == Some("bridge_peer") {
            return Err(GatewayError::Invalid(
                "a ChatGPT plan is only for its owner on this computer; a paired computer cannot use it"
                    .into(),
            ));
        }
        // Someone else at the keyboard: not even allowed background use helps.
        if ctx.by_owner == Some(false) {
            return Err(GatewayError::Invalid(PLAN_IS_THE_OWNERS.into()));
        }
        let r = self.plan_record(a.id).await?;
        if !a.enabled || !r.plan_allowed() {
            return Err(GatewayError::Invalid(
                "this ChatGPT account is not the one in use, or you did not allow AmericanAI to use its plan"
                    .into(),
            ));
        }
        if !r.background_use && !owner_is_present(ctx) {
            return Err(GatewayError::Invalid(BACKGROUND_USE_NOT_ALLOWED.into()));
        }
        Ok(())
    }
}

fn plan_state(a: &ProviderAccount, r: &PlanRecord, signed_in: bool) -> PlanState {
    let last = a.health.last_error.as_deref().unwrap_or_default();
    if !signed_in {
        PlanState::SignedOut
    } else if !r.plan_allowed() {
        PlanState::PlanNotAllowed
    } else if matches!(
        a.health.status,
        HealthStatus::Healthy | HealthStatus::Unknown
    ) {
        PlanState::Ready
    } else if last.contains(NOT_ELIGIBLE) {
        PlanState::NotEligible
    } else if last.contains(REFUSED_HERE) {
        PlanState::RefusedHere
    } else if last.contains(LIMIT_REACHED) {
        PlanState::LimitReached
    } else {
        PlanState::Problem
    }
}
