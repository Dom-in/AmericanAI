//! Further accounts of one vendor app ("Claude Code: Work" beside the one
//! that is there already): adding one, listing them, and removing one.
//!
//! Each is a saved agent of its own, so signing in, employees, approvals and
//! reported limits already work per account. The login is kept by the
//! vendor's app in a folder AmericanAI makes for it
//! (`aai_extagent::accounts`) and never opens.
//!
//! Accounts are for keeping things apart (work and private). Nothing here or
//! elsewhere moves an employee from one account to another: an employee whose
//! account has reached its limit waits, and only the owner changes who works
//! through which.

use super::sign_in::VendorSignInView;
use super::{require_human, require_owner, staffed_on, staffing};
use crate::{AppCore, Readable};
use aai_core::event::{Event, EventKind};
use aai_core::{CoreError, CoreResult};
use aai_extagent::accounts::{create_folder, further_account, name_of, remove_folder};
use aai_extagent::signin::{AccountState, account_state, sign_out};
use aai_extagent::{ExternalAgentSpec, StoredSpec};
use aai_security::{Action, Actor, Resource};
use serde_json::json;

/// More than anyone needs to keep apart; each one is asked for its status.
const MAX_FURTHER_ACCOUNTS: usize = 10;

/// The spec as a caller sent it, with the folder the store knows. A further
/// account is made by [`AppCore::vendor_account_add`] only.
pub(super) fn with_known_folder(
    mut spec: ExternalAgentSpec,
    existing: Option<&StoredSpec>,
) -> CoreResult<ExternalAgentSpec> {
    spec.account_dir = None;
    if spec.account_of.is_some() {
        match existing {
            Some(old) if old.spec.account_of == spec.account_of => {
                spec.account_dir.clone_from(&old.spec.account_dir);
            }
            _ => {
                return Err(CoreError::Invalid(
                    "add a further account under Connect an AI".into(),
                ));
            }
        }
    }
    Ok(spec)
}

impl AppCore {
    async fn further_accounts(&self, of: &str) -> CoreResult<Vec<StoredSpec>> {
        let mut found = self.ext_agents.store.list_specs().await?;
        found.retain(|s| s.spec.account_of.as_deref() == Some(of));
        Ok(found)
    }

    /// Every account of one vendor app: the app's first one, then the further
    /// ones in the order they were added.
    pub async fn vendor_accounts(&self, of: &str) -> CoreResult<Vec<VendorSignInView>> {
        let mut views = vec![self.vendor_sign_in(of).await?];
        let further = self.further_accounts(of).await?;
        let asked = further.iter().map(|s| self.vendor_sign_in(&s.spec.id));
        for view in futures::future::join_all(asked).await {
            views.push(view?);
        }
        Ok(views)
    }

    /// [`AppCore::vendor_accounts`] for `actor`. The names of further accounts
    /// and of the employees on them, of every company, are the owner's own:
    /// anyone but owner and admin is shown the app's first account only.
    pub async fn vendor_accounts_for(
        &self,
        actor: &Actor,
        of: &str,
    ) -> CoreResult<Vec<VendorSignInView>> {
        let may = self
            .security
            .authorize(actor, Action::OwnerDataView, &Resource::App)
            .await?;
        if may.is_allowed() {
            return self.vendor_accounts(of).await;
        }
        Ok(vec![self.vendor_sign_in_for(actor, of).await?])
    }

    /// [`AppCore::vendor_sign_in`] for `actor`.
    pub async fn vendor_sign_in_for(
        &self,
        actor: &Actor,
        id: &str,
    ) -> CoreResult<VendorSignInView> {
        let (_, spec, _) = self.vendor_app(id).await?;
        self.require_sees_account(actor, &spec).await?;
        self.vendor_sign_in(id).await
    }

    /// A further account is shown, and ended, by owner and admin only.
    pub(super) async fn require_sees_account(
        &self,
        actor: &Actor,
        spec: &ExternalAgentSpec,
    ) -> CoreResult<()> {
        if spec.account_of.is_some() {
            self.reading(actor, Readable::OwnerData).await?;
        }
        Ok(())
    }

    /// Add a further account of the app `of`, called `name`. It is not signed
    /// in yet and stays off until the owner has signed in.
    pub async fn vendor_account_add(
        &self,
        actor: &Actor,
        of: &str,
        name: &str,
    ) -> CoreResult<VendorSignInView> {
        require_human(actor, "add an account of an agent app")?;
        require_owner(actor)?;
        self.ensure_running()?;
        let (base, _, _) = self.ext_agent_spec(of).await?;
        let mut spec = further_account(&base, name)?;
        let others = self.further_accounts(of).await?;
        if others.len() >= MAX_FURTHER_ACCOUNTS {
            return Err(CoreError::Invalid(format!(
                "at most {MAX_FURTHER_ACCOUNTS} further accounts"
            )));
        }
        let lower = |s: &ExternalAgentSpec| name_of(s).unwrap_or_default().to_lowercase();
        if others.iter().any(|o| lower(&o.spec) == lower(&spec)) {
            return Err(CoreError::Conflict(
                "there is an account with this name already".into(),
            ));
        }
        spec.account_dir = self.ext_agents.store.account_dir(&spec.id);
        self.ext_agent_audit(
            actor,
            json!({ "external_agent": spec.id, "change": "account_add", "of": of }),
        )
        .await?;
        create_folder(&spec)?;
        let saved = async {
            self.ext_agents.store.save_spec(&spec).await?;
            self.ext_agents.store.set_enabled(&spec.id, false).await
        };
        if let Err(e) = saved.await {
            if let Err(left) = remove_folder(&spec).await {
                tracing::warn!(agent = %spec.id, error = %left, "the empty folder of an account that was not saved stays");
            }
            return Err(e.into());
        }
        self.account_changed(&spec);
        self.vendor_sign_in(&spec.id).await
    }

    /// Remove a further account: sign it out with the vendor's own command,
    /// then remove the folder AmericanAI made for it. The screen has asked.
    ///
    /// Refused while employees are set to it: they are never moved to another
    /// account, or to an AI that bills per use, without the owner choosing it.
    pub async fn vendor_account_remove(&self, actor: &Actor, id: &str) -> CoreResult<()> {
        let owner = actor.human().ok_or_else(|| {
            CoreError::PermissionDenied("only the signed-in owner can remove an account".into())
        })?;
        require_owner(actor)?;
        let (profile, spec, enabled) = self.vendor_app(id).await?;
        if spec.account_of.is_none() {
            return Err(CoreError::Invalid(format!(
                "this is the account {} itself uses on this computer; sign out of it instead",
                profile.app
            )));
        }
        let using = self.employees_on(id).await?;
        if !using.is_empty() {
            return Err(CoreError::Conflict(format!(
                "still used by {}; choose something else for them first",
                using.join(", ")
            )));
        }
        // No sign-in starts, and with it off no work starts, from here on.
        let _hold = self.ext_agents.sign_ins.hold(id)?;
        self.require_no_program_update()?;
        self.ext_agent_audit(
            actor,
            json!({ "external_agent": id, "change": "account_remove" }),
        )
        .await?;
        self.ext_agents.store.set_enabled(id, false).await?;
        let gone = async {
            if self.ext_agents.is_working(id) {
                return Err(CoreError::Conflict(
                    "this account is working right now; try again when it is done".into(),
                ));
            }
            match account_state(&spec, profile).await? {
                AccountState::SignedOut => {}
                AccountState::NotInstalled => {
                    return Err(CoreError::Invalid(format!(
                        "{} is not on this computer, so this account cannot be signed out; install it again first",
                        profile.app
                    )));
                }
                AccountState::SignedIn { .. } | AccountState::Unknown => {
                    let after = sign_out(&spec, profile, owner).await?;
                    if matches!(after, AccountState::SignedIn { .. }) {
                        return Err(CoreError::Conflict(format!(
                            "{} still says this account is signed in; nothing was removed",
                            profile.app
                        )));
                    }
                }
            }
            Ok(())
        };
        if let Err(e) = gone.await {
            // Nothing was removed: it is as usable as before.
            self.ext_agents.store.set_enabled(id, enabled).await?;
            return Err(e);
        }
        remove_folder(&spec).await?;
        if staffing::default_agent(&self.db)
            .await?
            .is_some_and(|d| d.agent == id)
        {
            staffing::set_default_agent(&self.db, None).await?;
        }
        self.ext_agents.store.delete_spec(id).await?;
        self.account_changed(&spec);
        Ok(())
    }

    /// The names of everyone employed who works through `agent`.
    pub(super) async fn employees_on(&self, agent: &str) -> CoreResult<Vec<String>> {
        let mut names = Vec::new();
        for company in self.org.list_companies().await? {
            for e in self.org.list_employees(company.id, false).await? {
                if staffed_on(&self.db, e.id).await?.as_deref() == Some(agent) {
                    names.push(e.name);
                }
            }
        }
        Ok(names)
    }

    fn account_changed(&self, spec: &ExternalAgentSpec) {
        self.bus.publish(Event::new(
            EventKind::ExternalAgentStatusChanged,
            "an account of an agent app was added or removed",
            json!({ "external_agent": spec.id }),
        ));
    }
}
