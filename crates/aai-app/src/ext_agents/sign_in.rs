//! "Use your own account": signing in to a vendor's own app, and what the
//! screen shows about it. One implementation for every vendor with a
//! [`SignInProfile`]; the rules of the sign-in itself are in
//! `aai_extagent::signin`.
//!
//! Only a verified person starts, cancels or signs out, and each is audited.
//! Neither the audit entry nor any log line holds output of the vendor's app.

use super::{require_human, require_owner, staffing};
use crate::AppCore;
use aai_core::event::{Event, EventKind};
use aai_core::{CoreError, CoreResult};
use aai_extagent::ExternalAgentSpec;
use aai_extagent::accounts::{create_folder, name_of, profile_of};
use aai_extagent::signin::{
    AccountState, PROFILES, SignInControl, SignInEnd, SignInOptions, SignInProfile, SignInVia,
    account_state, profile_for, sign_in, sign_out,
};
use aai_extagent::{AuthMode, detect};
use aai_security::Actor;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// The sign-in running now, if any, and how the last one ended.
#[derive(Default)]
struct Flow {
    running: Option<Running>,
    last: Option<SignInResult>,
    /// The account is being removed: no sign-in starts.
    held: bool,
}

struct Running {
    /// The app, shared by its accounts.
    app: &'static str,
    via: SignInVia,
    until: DateTime<Utc>,
    control: SignInControl,
}

/// How the last sign-in ended. `Failed` is a fault, not the owner's doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInResult {
    SignedIn,
    Cancelled,
    Stopped,
    TimedOut,
    Offline,
    NotFinished,
    Unconfirmed,
    Failed,
}

impl From<SignInEnd> for SignInResult {
    fn from(end: SignInEnd) -> Self {
        match end {
            SignInEnd::SignedIn => Self::SignedIn,
            SignInEnd::Cancelled => Self::Cancelled,
            SignInEnd::Stopped => Self::Stopped,
            SignInEnd::TimedOut => Self::TimedOut,
            SignInEnd::Offline => Self::Offline,
            SignInEnd::NotFinished => Self::NotFinished,
            SignInEnd::Unconfirmed => Self::Unconfirmed,
        }
    }
}

/// The sign-ins in flight, by agent id.
#[derive(Clone, Default)]
pub(super) struct SignIns(Arc<Mutex<HashMap<String, Flow>>>);

impl SignIns {
    fn lock(&self) -> CoreResult<MutexGuard<'_, HashMap<String, Flow>>> {
        self.0
            .lock()
            .map_err(|_| CoreError::Internal("sign-in list poisoned".into()))
    }

    /// Emergency stop: end every sign-in and the programs behind it.
    pub(super) fn halt_all(&self) {
        match self.lock() {
            Ok(flows) => flows
                .values()
                .filter_map(|f| f.running.as_ref())
                .for_each(|r| r.control.halt.cancel()),
            Err(e) => tracing::error!(error = %e, "sign-ins not stopped"),
        }
    }

    /// Whether the vendor's program is signing in or being signed out of a
    /// removed account. A list that cannot be read counts as running.
    pub(super) fn any_running(&self) -> bool {
        self.lock().map_or(true, |flows| {
            flows.values().any(|f| f.running.is_some() || f.held)
        })
    }

    /// Keep sign-ins of `id` from starting until the result is dropped.
    /// Refused while one runs.
    pub(super) fn hold(&self, id: &str) -> CoreResult<Hold> {
        let mut flows = self.lock()?;
        let flow = flows.entry(id.to_string()).or_default();
        if flow.running.is_some() || flow.held {
            return Err(CoreError::Conflict(
                "a sign-in to this account is running; cancel it first".into(),
            ));
        }
        flow.held = true;
        Ok(Hold {
            sign_ins: self.clone(),
            id: id.to_string(),
        })
    }

    fn finish(&self, id: &str, result: SignInResult) {
        match self.lock() {
            Ok(mut flows) => {
                let flow = flows.entry(id.to_string()).or_default();
                flow.running = None;
                flow.last = Some(result);
            }
            Err(e) => tracing::error!(error = %e, "the end of a sign-in was not recorded"),
        }
    }
}

/// See [`SignIns::hold`].
pub(super) struct Hold {
    sign_ins: SignIns,
    id: String,
}

impl Drop for Hold {
    fn drop(&mut self) {
        match self.sign_ins.lock() {
            Ok(mut flows) => {
                flows.remove(&self.id);
            }
            Err(e) => tracing::error!(error = %e, "an account stays held"),
        }
    }
}

/// A sign-in in progress, for the screen.
#[derive(Debug, Clone, Serialize)]
pub struct SignInRunning {
    pub via: SignInVia,
    /// When waiting ends by itself.
    pub until: DateTime<Utc>,
}

/// One vendor's "use your own account" card.
#[derive(Debug, Clone, Serialize)]
pub struct VendorSignInView {
    pub agent_id: String,
    pub vendor: &'static str,
    pub app: &'static str,
    /// Whose account it is, as plain text ("Claude").
    pub account_name: &'static str,
    /// False when the sign-in needs the vendor's own window from the start.
    pub opens_browser: bool,
    pub installed: bool,
    /// Not asked while a sign-in runs (`null`).
    pub account: Option<AccountState>,
    pub running: Option<SignInRunning>,
    pub last: Option<SignInResult>,
    /// Added to the app and turned on, so employees can be set to it.
    pub in_use: bool,
    pub can_sign_out: bool,
    pub has_api_key_page: bool,
    /// New employees work through it.
    pub default_for_new: bool,
    /// Some company lets employees run agent apps; otherwise the default
    /// would have no effect, and the screen says so.
    pub employees_allowed: bool,
    /// For a further account: the agent id of the app's first one.
    pub account_of: Option<String>,
    /// For a further account: what the owner called it.
    pub name: Option<String>,
    /// For a further account: the employees who work through it.
    pub used_by: Vec<String>,
}

/// A page of the vendor the screen may open. The address comes from the
/// profile, never from the webview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VendorPage {
    Install,
    Terms,
    ApiKey,
}

fn known(id: &str) -> CoreResult<&'static SignInProfile> {
    profile_for(id).ok_or_else(|| CoreError::not_found("vendor sign-in", id))
}

impl AppCore {
    /// The app behind an account, its saved spec (or preset) and whether it
    /// is on. `id` is the app's own id or that of a further account.
    pub(super) async fn vendor_app(
        &self,
        id: &str,
    ) -> CoreResult<(&'static SignInProfile, ExternalAgentSpec, bool)> {
        let Some(s) = self.ext_agents.store.get_spec(id).await? else {
            let profile = known(id)?;
            let (spec, _, _) = self.ext_agent_spec(id).await?;
            return Ok((profile, spec, false));
        };
        let profile =
            profile_of(&s.spec).ok_or_else(|| CoreError::not_found("vendor sign-in", id))?;
        Ok((profile, s.spec, s.enabled))
    }

    /// Every vendor the owner can use their own account of.
    pub async fn vendor_sign_ins(&self) -> CoreResult<Vec<VendorSignInView>> {
        futures::future::join_all(PROFILES.iter().map(|p| self.vendor_sign_in(p.agent_id)))
            .await
            .into_iter()
            .collect()
    }

    /// One vendor's card: installed, signed in, in progress, how it ended.
    pub async fn vendor_sign_in(&self, id: &str) -> CoreResult<VendorSignInView> {
        let (profile, spec, in_use) = self.vendor_app(id).await?;
        let (running, last) = {
            let flows = self.ext_agents.sign_ins.lock()?;
            let flow = flows.get(id);
            (
                flow.and_then(|f| f.running.as_ref())
                    .map(|r| SignInRunning {
                        via: r.via,
                        until: r.until,
                    }),
                flow.and_then(|f| f.last),
            )
        };
        let (installed, account) = if running.is_some() {
            (true, None)
        } else if !detect(&spec).await.installed {
            (false, Some(AccountState::NotInstalled))
        } else {
            let state = account_state(&spec, profile).await.unwrap_or_else(|e| {
                tracing::warn!(agent = %id, error = %e, "the sign-in status could not be read");
                AccountState::Unknown
            });
            (true, Some(state))
        };
        Ok(VendorSignInView {
            agent_id: id.to_string(),
            vendor: profile.vendor,
            app: profile.app,
            account_name: profile.account,
            opens_browser: profile.browser_login.is_some(),
            installed,
            account,
            running,
            last,
            in_use,
            can_sign_out: profile.logout.is_some(),
            has_api_key_page: profile.api_key_page.is_some(),
            default_for_new: staffing::default_agent(&self.db)
                .await?
                .is_some_and(|d| d.agent == id),
            employees_allowed: self.any_company_allows_agents().await?,
            name: name_of(&spec).map(str::to_string),
            used_by: match spec.account_of {
                Some(_) => self.employees_on(id).await?,
                None => Vec::new(),
            },
            account_of: spec.account_of,
        })
    }

    async fn any_company_allows_agents(&self) -> CoreResult<bool> {
        Ok(self.org.list_companies().await?.iter().any(|c| {
            c.policy
                .allowed_tools
                .iter()
                .any(|t| t == aai_extagent::PERM_EXTERNAL_AGENT)
        }))
    }

    /// Start signing in through the vendor's own app. Returns at once; the
    /// card shows how it goes. When it worked, the app is added and turned on.
    pub async fn vendor_sign_in_start(
        &self,
        actor: &Actor,
        id: &str,
        via: SignInVia,
    ) -> CoreResult<VendorSignInView> {
        let options = SignInOptions::new(self.vendor_app(id).await?.0, via);
        self.vendor_sign_in_start_with(actor, id, options).await
    }

    /// [`Self::vendor_sign_in_start`] with the times and the server to reach
    /// given (tests use short times and a local server).
    pub async fn vendor_sign_in_start_with(
        &self,
        actor: &Actor,
        id: &str,
        options: SignInOptions,
    ) -> CoreResult<VendorSignInView> {
        require_human(actor, "sign in to an agent app")?;
        // The app then works on this account and plan: the owner's own.
        require_owner(actor)?;
        if self.is_stopped() {
            return Err(CoreError::PermissionDenied(
                "the emergency stop is engaged".into(),
            ));
        }
        let (profile, spec, _) = self.vendor_app(id).await?;
        spec.auth
            .ensure_allowed(AuthMode::VendorLogin, &spec.display_name)?;
        self.ext_agent_audit(actor, json!({ "external_agent": id, "change": "sign_in" }))
            .await?;
        let control = SignInControl::default();
        {
            let mut flows = self.ext_agents.sign_ins.lock()?;
            // One at a time for all accounts of an app: the browser would
            // show two of the vendor's pages that look the same.
            let busy = flows
                .values()
                .filter_map(|f| f.running.as_ref())
                .any(|r| r.app == profile.app);
            let flow = flows.entry(id.to_string()).or_default();
            if flow.held {
                return Err(CoreError::Conflict("this account is being removed".into()));
            }
            if busy {
                return Err(CoreError::Conflict(format!(
                    "a sign-in to {} is already running",
                    profile.app
                )));
            }
            flow.last = None;
            flow.running = Some(Running {
                app: profile.app,
                via: options.via,
                until: Utc::now()
                    + chrono::Duration::from_std(options.time_limit)
                        .map_err(|e| CoreError::Internal(e.to_string()))?,
                control: control.clone(),
            });
        }
        // After it is on the list, so an update of the program sees it too.
        if let Err(e) = self.require_no_program_update() {
            if let Some(flow) = self.ext_agents.sign_ins.lock()?.get_mut(id) {
                flow.running = None;
            }
            return Err(e);
        }
        let core = self.clone();
        let actor = actor.clone();
        tokio::spawn(async move {
            let result = match core
                .run_sign_in(&actor, profile, &spec, &options, &control)
                .await
            {
                Ok(end) => end.into(),
                Err(e) => {
                    tracing::warn!(agent = %spec.id, error = %e, "the sign-in did not run");
                    SignInResult::Failed
                }
            };
            core.ext_agents.sign_ins.finish(&spec.id, result);
            core.sign_in_changed(profile, &spec.id);
        });
        self.vendor_sign_in(id).await
    }

    async fn run_sign_in(
        &self,
        actor: &Actor,
        profile: &SignInProfile,
        spec: &aai_extagent::ExternalAgentSpec,
        options: &SignInOptions,
        control: &SignInControl,
    ) -> CoreResult<SignInEnd> {
        let owner = actor.human().ok_or_else(|| {
            CoreError::PermissionDenied("only the signed-in owner can sign in".into())
        })?;
        if spec.account_of.is_some() {
            // Not there after a backup was restored: backups leave it out.
            create_folder(spec)?;
        }
        let end = sign_in(spec, profile, owner, self.is_stopped(), options, control).await?;
        if matches!(end, SignInEnd::SignedIn | SignInEnd::Unconfirmed) {
            let (spec, saved, enabled) = self.ext_agent_spec(&spec.id).await?;
            if !saved {
                self.ext_agent_save(actor, spec).await?;
            } else if !enabled {
                self.ext_agent_set_enabled(actor, &spec.id, true).await?;
            }
        }
        Ok(end)
    }

    fn sign_in_changed(&self, profile: &SignInProfile, id: &str) {
        self.bus.publish(Event::new(
            EventKind::ExternalAgentStatusChanged,
            format!("{}: sign-in status changed", profile.app),
            json!({ "external_agent": id }),
        ));
    }

    /// Stop waiting and close the vendor's program. Nothing to cancel is not an error.
    pub async fn vendor_sign_in_cancel(
        &self,
        actor: &Actor,
        id: &str,
    ) -> CoreResult<VendorSignInView> {
        require_human(actor, "cancel a sign-in")?;
        let (_, spec, _) = self.vendor_app(id).await?;
        self.require_sees_account(actor, &spec).await?;
        if let Some(r) = self
            .ext_agents
            .sign_ins
            .lock()?
            .get(id)
            .and_then(|f| f.running.as_ref())
        {
            r.control.cancel.cancel();
        }
        self.vendor_sign_in(id).await
    }

    /// Sign the vendor's app out: everywhere on this computer, or for a
    /// further account just that one. The screen has told the owner so and
    /// they confirmed.
    pub async fn vendor_sign_out(&self, actor: &Actor, id: &str) -> CoreResult<VendorSignInView> {
        let owner = actor.human().ok_or_else(|| {
            CoreError::PermissionDenied("only the signed-in owner can sign out".into())
        })?;
        self.require_no_program_update()?;
        let (profile, spec, _) = self.vendor_app(id).await?;
        self.require_sees_account(actor, &spec).await?;
        self.ext_agent_audit(actor, json!({ "external_agent": id, "change": "sign_out" }))
            .await?;
        sign_out(&spec, profile, owner).await?;
        if let Some(flow) = self.ext_agents.sign_ins.lock()?.get_mut(id) {
            flow.last = None;
        }
        self.sign_in_changed(profile, id);
        self.vendor_sign_in(id).await
    }

    /// Make new employees work through this app (`Some`), or through
    /// AmericanAI's own engine again (`None`). People already hired, and
    /// anyone set by hand, keep what they have.
    pub async fn vendor_set_default(&self, actor: &Actor, id: Option<&str>) -> CoreResult<()> {
        require_human(actor, "choose how new employees work")?;
        if let Some(id) = id {
            // New hires would then work on the owner's own account.
            require_owner(actor)?;
            if !self.vendor_app(id).await?.2 {
                return Err(CoreError::Invalid(format!(
                    "{id} is not in use yet; sign in first"
                )));
            }
        }
        self.ext_agent_audit(
            actor,
            json!({ "external_agent": id, "change": "default_for_new_employees" }),
        )
        .await?;
        staffing::set_default_agent(&self.db, id).await
    }

    /// The address of one of the vendor's own pages.
    pub fn vendor_page(&self, id: &str, page: VendorPage) -> CoreResult<&'static str> {
        let p = known(id)?;
        match page {
            VendorPage::Install => Ok(p.install_page),
            VendorPage::Terms => Ok(p.terms_page),
            VendorPage::ApiKey => p
                .api_key_page
                .ok_or_else(|| CoreError::not_found("API key page", id)),
        }
    }

    /// Open one of the vendor's pages in the default browser.
    pub fn vendor_open_page(&self, id: &str, page: VendorPage) -> CoreResult<()> {
        crate::project_setup::install::open_in_browser(self.vendor_page(id, page)?)
    }
}
