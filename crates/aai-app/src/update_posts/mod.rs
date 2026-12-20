//! Updates posted to a Discord channel: a Marketplace app that only posts.
//!
//! The owner pastes a channel's webhook address and chooses repositories and
//! events. Once a minute the app looks what is new, with the read-only GitHub
//! client CI watch uses ([`aai_ciwatch::GitHubApi`]), and posts short lines.
//! Nothing listens for requests from outside, and nothing is read from
//! Discord: there is no way back from the channel into the app, and no
//! employee can reach this.
//!
//! * **The address is a secret.** Whoever has it can post to the channel. It
//!   lives in the credential store only; no view, error, log or audit entry
//!   holds it (see [`discord`]).
//! * **Text is data.** Titles and names are redacted, taken apart so Discord
//!   formats and links nothing in them, and posted with every mention
//!   suppressed (see `text`).
//! * **Private repositories need their own yes**, asked of GitHub again before
//!   every check: one that becomes private is not posted about.
//! * **Never twice.** Each update is stored by key with the position of the
//!   check that found it, and marked before it is handed to Discord. When
//!   Discord's answer is lost, it is not sent again.
//! * **No backlog.** The first check only notes where to start; later ones
//!   look back at most [`LOOK_BACK_HOURS`].
//! * The emergency stop ends checks and posts; the owner's notification quiet
//!   hours hold posts back until they end.

pub mod discord;
mod github;
mod store;
mod text;
mod tick;
mod views;

pub use store::{ItemState, ItemView, SkipReason};
pub use tick::UpdateTick;
pub use views::{HeldBy, UpdatePostView, UpdateRepositoryView};

use crate::AppCore;
use crate::repos::ci_err;
use aai_ciwatch::{ClientFactory, Fetched, GitHubApi};
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_git::{RepoStore, RepositoryId};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use aai_storage::sqlx::SqlitePool;
use chrono::{DateTime, Duration, Utc};
use discord::{DiscordClient, SendError, WebhookAddress};
use github::Position;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;
use store::{Post, RepoRow, Store};
use uuid::Uuid;

/// An update older than this is not looked for.
pub const LOOK_BACK_HOURS: i64 = 24;
pub const MAX_CONNECTIONS: usize = 10;
pub const MAX_REPOSITORIES: usize = 20;
/// Names one connected channel.
pub type UpdatePostId = Uuid;
const MAX_NAME: usize = 80;
const TEST_TEXT: &str = "**AmericanAI**: this is a test. Updates will be posted in this channel.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateEvent {
    PrOpened,
    PrMerged,
    ChecksFailed,
    /// Checks that failed pass again.
    ChecksFixed,
    Release,
    IssueOpened,
    /// An employee finished a task.
    TaskFinished,
    /// Something waits for the owner's decision or review.
    NeedsYou,
}

impl UpdateEvent {
    pub const ALL: [Self; 8] = [
        Self::PrOpened,
        Self::PrMerged,
        Self::ChecksFailed,
        Self::ChecksFixed,
        Self::Release,
        Self::IssueOpened,
        Self::TaskFinished,
        Self::NeedsYou,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::PrOpened => "pr_opened",
            Self::PrMerged => "pr_merged",
            Self::ChecksFailed => "checks_failed",
            Self::ChecksFixed => "checks_fixed",
            Self::Release => "release",
            Self::IssueOpened => "issue_opened",
            Self::TaskFinished => "task_finished",
            Self::NeedsYou => "needs_you",
        }
    }

    /// From the app itself, not from GitHub.
    pub fn is_work(self) -> bool {
        matches!(self, Self::TaskFinished | Self::NeedsYou)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepositoryChoice {
    pub repository_id: RepositoryId,
    /// The owner's separate yes for a private repository.
    #[serde(default)]
    pub private_ok: bool,
}

/// The owner's form. No `Debug`: `address` is a secret.
#[derive(Clone, Deserialize)]
pub struct UpdatePostInput {
    pub name: String,
    /// Required for a new connection. `None` keeps the stored one.
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub repositories: Vec<RepositoryChoice>,
    pub events: BTreeSet<UpdateEvent>,
    /// Whose work events are posted. Required for those.
    #[serde(default)]
    pub company_id: Option<CompanyId>,
}

impl UpdatePostInput {
    fn wants_work(&self) -> bool {
        self.events.iter().any(|e| e.is_work())
    }

    /// The company counts only for work events.
    fn company(&self) -> Option<CompanyId> {
        self.company_id.filter(|_| self.wants_work())
    }
}

/// Storage, GitHub clients and the "one pass at a time" lock.
#[derive(Clone)]
pub(crate) struct UpdatePostState {
    store: Store,
    repos: RepoStore,
    clients: Arc<dyn ClientFactory>,
    running: Arc<tokio::sync::Mutex<()>>,
}

impl UpdatePostState {
    pub(crate) fn new(pool: SqlitePool, clients: Arc<dyn ClientFactory>) -> Self {
        Self {
            store: Store::new(pool.clone()),
            repos: RepoStore::new(pool),
            clients,
            running: Arc::default(),
        }
    }
}

/// Everything about update posts, over a Discord client.
pub struct UpdatePosts<'a> {
    core: &'a AppCore,
    state: &'a UpdatePostState,
    discord: DiscordClient,
}

fn secret_ref(id: Uuid) -> String {
    format!("update_posts.{id}")
}

fn secret_failed(e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("the credential store could not be used: {e}"))
}

/// Whether the repository is private. Anything unclear counts as private.
async fn is_private(api: &dyn GitHubApi, base: &str) -> Result<bool, aai_ciwatch::CiError> {
    Ok(match api.get_json(base, None).await? {
        Fetched::Fresh { json, .. } => json["private"].as_bool().unwrap_or(true),
        Fetched::NotModified => true,
    })
}

impl AppCore {
    pub fn update_posts(&self) -> CoreResult<UpdatePosts<'_>> {
        Ok(self.update_posts_with(DiscordClient::official()?))
    }

    /// [`AppCore::update_posts`] with another client (tests).
    pub fn update_posts_with(&self, discord: DiscordClient) -> UpdatePosts<'_> {
        UpdatePosts {
            core: self,
            state: &self.repos.posts,
            discord,
        }
    }

    /// Check and post every `every`.
    pub(crate) fn spawn_update_posts(&self, every: std::time::Duration) {
        let core = self.clone();
        tokio::spawn(async move {
            let discord = match DiscordClient::official() {
                Ok(d) => d,
                Err(e) => {
                    tracing::error!(error = %e, "updates cannot be posted to Discord");
                    return;
                }
            };
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                let posts = core.update_posts_with(discord.clone());
                match posts.tick(aai_core::now()).await {
                    Ok(r) => tracing::debug!(?r, "update posts tick"),
                    Err(e) => tracing::warn!(error = %e, "update posts tick failed"),
                }
            }
        });
    }
}

impl UpdatePosts<'_> {
    async fn post(&self, id: Uuid) -> CoreResult<Post> {
        self.state
            .store
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("update connection", id.to_string()))
    }

    fn not_stopped(&self) -> CoreResult<()> {
        if self.core.is_stopped() {
            return Err(CoreError::PermissionDenied(
                "emergency stop is engaged".into(),
            ));
        }
        Ok(())
    }

    async fn authorise(&self, actor: &Actor, change: &str, mut detail: Value) -> CoreResult<()> {
        detail["update_posts"] = json!(change);
        self.core
            .security
            .require_and_record(actor, Action::SettingsChange, &Resource::App, detail)
            .await?;
        Ok(())
    }

    async fn audit_failure<T>(&self, actor: &Actor, change: &str, outcome: &CoreResult<T>) {
        let Err(e) = outcome else { return };
        let entry = AuditEntry::new(
            actor,
            Action::SettingsChange,
            &Resource::App,
            AuditOutcome::Failed,
        )
        .with_reason(e.to_string())
        .with_details(json!({ "update_posts": change }));
        if let Err(audit) = self.core.security.audit().record(entry).await {
            tracing::error!(error = %audit, change, "could not record that an update connection was not changed");
        }
    }

    /// The stored address of a connection.
    fn address(&self, id: Uuid) -> CoreResult<Option<WebhookAddress>> {
        let stored = self
            .core
            .secrets
            .get(&secret_ref(id))
            .map_err(secret_failed)?;
        Ok(stored
            .as_deref()
            .and_then(|s| s.split_once('/'))
            .and_then(|(id, token)| WebhookAddress::from_parts(id, token)))
    }

    fn keep_address(&self, id: Uuid, a: &WebhookAddress) -> CoreResult<()> {
        self.core
            .secrets
            .set(&secret_ref(id), &format!("{}/{}", a.id(), a.token()))
            .map_err(secret_failed)
    }

    /// Whether GitHub says the repository is private, for the owner's form.
    pub async fn repository_is_private(&self, actor: &Actor, id: RepositoryId) -> CoreResult<bool> {
        self.core.require_repo_owner(actor).await?;
        let (repo, api) = self.state.clients.client_for(id).await.map_err(ci_err)?;
        let base = aai_ciwatch::api::repo_path(&repo);
        is_private(api.as_ref(), &base).await.map_err(ci_err)
    }

    async fn check_input(&self, input: &UpdatePostInput, id: Option<Uuid>) -> CoreResult<()> {
        let invalid = |m: String| Err(CoreError::Invalid(m));
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control)
        {
            return invalid(format!("give it a name of at most {MAX_NAME} characters"));
        }
        if input.events.is_empty() {
            return invalid("choose at least one kind of update".into());
        }
        let from_github = input.events.iter().any(|e| !e.is_work());
        if from_github && input.repositories.is_empty() {
            return invalid("choose at least one repository".into());
        }
        if !from_github && !input.repositories.is_empty() {
            return invalid("choose what to post about the repositories".into());
        }
        let distinct: BTreeSet<String> = input
            .repositories
            .iter()
            .map(|r| r.repository_id.to_string())
            .collect();
        if distinct.len() != input.repositories.len() || distinct.len() > MAX_REPOSITORIES {
            return invalid(format!(
                "choose each repository once, at most {MAX_REPOSITORIES}"
            ));
        }
        if input.wants_work() {
            let Some(company) = input.company_id else {
                return invalid("choose the company whose work is posted".into());
            };
            self.core.org.get_company(company).await?;
        }
        if id.is_none() && self.state.store.all().await?.len() >= MAX_CONNECTIONS {
            return Err(CoreError::Conflict(format!(
                "there are already {MAX_CONNECTIONS} channels"
            )));
        }
        Ok(())
    }

    /// A new address: parsed, and not in use by another connection.
    async fn new_address(&self, raw: &str, id: Option<Uuid>) -> CoreResult<WebhookAddress> {
        let a = WebhookAddress::parse(raw).map_err(|m| CoreError::Invalid(m.into()))?;
        let all = self.state.store.all().await?;
        let taken = all
            .iter()
            .find(|p| p.webhook_id == a.id() && Some(p.id) != id);
        match taken {
            Some(other) => Err(CoreError::Conflict(format!(
                "\"{}\" already posts through this webhook",
                other.name
            ))),
            None => Ok(a),
        }
    }

    /// Ask GitHub about every chosen repository; a private one needs its yes.
    async fn chosen(&self, choices: &[RepositoryChoice]) -> CoreResult<Vec<RepoRow>> {
        let mut out = Vec::with_capacity(choices.len());
        for c in choices {
            let (repo, api) = self
                .state
                .clients
                .client_for(c.repository_id)
                .await
                .map_err(ci_err)?;
            let base = aai_ciwatch::api::repo_path(&repo);
            let private = is_private(api.as_ref(), &base).await.map_err(ci_err)?;
            if private && !c.private_ok {
                return Err(CoreError::Invalid(format!(
                    "{}/{} is private: allow posting about it, or leave it out",
                    repo.owner, repo.name
                )));
            }
            out.push(RepoRow::new(c.repository_id, c.private_ok, private));
        }
        Ok(out)
    }

    /// For the audit trail.
    async fn describe(&self, input: &UpdatePostInput) -> CoreResult<Value> {
        let mut repositories = Vec::new();
        for c in &input.repositories {
            let repo = self.state.repos.get(c.repository_id).await?;
            let repo = repo
                .ok_or_else(|| CoreError::not_found("repository", c.repository_id.to_string()))?;
            repositories.push(json!({ "name": repo.full_name(), "private_ok": c.private_ok }));
        }
        Ok(json!({
            "name": input.name.trim(),
            "repositories": repositories,
            "events": input.events,
            "company": input.company(),
            "new_address": input.address.is_some(),
        }))
    }

    /// Connect a channel. Asks Discord whether the address works; posts
    /// nothing. Owner only, audited. It stays off until the owner switches it
    /// on; its first check then only notes where to begin.
    pub async fn create(
        &self,
        actor: &Actor,
        input: UpdatePostInput,
    ) -> CoreResult<UpdatePostView> {
        self.core.require_repo_owner(actor).await?;
        self.not_stopped()?;
        self.check_input(&input, None).await?;
        let raw = input.address.as_deref().unwrap_or_default();
        let address = self.new_address(raw, None).await?;
        self.authorise(actor, "create", self.describe(&input).await?)
            .await?;
        let id = Uuid::now_v7();
        let outcome = self.create_inner(id, &input, &address).await;
        self.audit_failure(actor, "create", &outcome).await;
        outcome?;
        self.view(self.post(id).await?).await
    }

    async fn create_inner(
        &self,
        id: Uuid,
        input: &UpdatePostInput,
        a: &WebhookAddress,
    ) -> CoreResult<()> {
        let repos = self.chosen(&input.repositories).await?;
        self.discord.verify(a).await?;
        self.keep_address(id, a)?;
        let now = aai_core::now();
        let post = Post {
            id,
            name: input.name.trim().to_string(),
            webhook_id: a.id().to_string(),
            enabled: false,
            events: input.events.clone(),
            company: input.company(),
            work_since: now,
            revision: 1,
            blocked_until: None,
            failures: 0,
            refused: false,
            last_error: None,
            last_posted_at: None,
        };
        let saved = self.state.store.insert(&post, &repos, now).await;
        if saved.is_err()
            && let Err(e) = self.core.secrets.delete(&secret_ref(id))
        {
            tracing::error!(error = %e, "the address of a channel that was not connected could not be deleted");
        }
        saved
    }

    /// Change a connection. Repositories that stay keep their place, unless
    /// the events change: then everything is watched from now on.
    pub async fn update(
        &self,
        actor: &Actor,
        id: Uuid,
        input: UpdatePostInput,
    ) -> CoreResult<UpdatePostView> {
        self.core.require_repo_owner(actor).await?;
        self.not_stopped()?;
        let post = self.post(id).await?;
        self.check_input(&input, Some(id)).await?;
        let address = match input.address.as_deref() {
            Some(raw) => Some(self.new_address(raw, Some(id)).await?),
            None => None,
        };
        self.authorise(actor, "update", self.describe(&input).await?)
            .await?;
        let outcome = self.update_inner(post, &input, address).await;
        self.audit_failure(actor, "update", &outcome).await;
        outcome?;
        self.view(self.post(id).await?).await
    }

    async fn update_inner(
        &self,
        mut post: Post,
        input: &UpdatePostInput,
        address: Option<WebhookAddress>,
    ) -> CoreResult<()> {
        let now = aai_core::now();
        let mut repos = self.chosen(&input.repositories).await?;
        if post.events == input.events {
            let old = self.state.store.repos(post.id).await?;
            for r in &mut repos {
                if let Some(o) = old.iter().find(|o| o.repository_id == r.repository_id) {
                    r.position = o.position.clone();
                    r.rate_limited_until = o.rate_limited_until;
                }
            }
        }
        if post.events != input.events || post.company != input.company() {
            post.work_since = now;
        }
        post.name = input.name.trim().to_string();
        post.events = input.events.clone();
        post.company = input.company();
        let Some(a) = address else {
            return self.state.store.change(&post, &repos, now).await;
        };
        self.discord.verify(&a).await?;
        let before = self.address(post.id)?;
        self.keep_address(post.id, &a)?;
        post.webhook_id = a.id().to_string();
        // Discord's limits are per webhook.
        post.blocked_until = None;
        let saved = self.state.store.change(&post, &repos, now).await;
        if saved.is_err()
            && let Some(old) = before
        {
            self.keep_address(post.id, &old)?;
        }
        saved
    }

    /// Switching off drops what waits; switching on starts from now.
    pub async fn set_enabled(
        &self,
        actor: &Actor,
        id: Uuid,
        enabled: bool,
    ) -> CoreResult<UpdatePostView> {
        self.core.require_repo_owner(actor).await?;
        let mut post = self.post(id).await?;
        let change = if enabled { "switch_on" } else { "switch_off" };
        self.authorise(actor, change, json!({ "name": post.name }))
            .await?;
        let now = aai_core::now();
        post.enabled = enabled;
        post.work_since = now;
        let mut repos = self.state.store.repos(id).await?;
        for r in &mut repos {
            r.position = Position::default();
            r.next_check_at = None;
            r.consecutive_errors = 0;
            r.last_error = None;
        }
        let outcome = self.state.store.change(&post, &repos, now).await;
        self.audit_failure(actor, change, &outcome).await;
        outcome?;
        self.view(self.post(id).await?).await
    }

    /// Delete the address from the credential store, then the connection.
    pub async fn remove(&self, actor: &Actor, id: Uuid) -> CoreResult<()> {
        self.core.require_repo_owner(actor).await?;
        let post = self.post(id).await?;
        self.authorise(actor, "remove", json!({ "name": post.name }))
            .await?;
        let outcome = match self.core.secrets.delete(&secret_ref(id)) {
            // Kept, so that removing it again deletes the address.
            Err(e) => Err(secret_failed(e)),
            Ok(()) => self.state.store.delete(id).await,
        };
        self.audit_failure(actor, "remove", &outcome).await;
        outcome
    }

    /// Post a test message now. Works during quiet hours: the owner asked.
    pub async fn test(&self, actor: &Actor, id: Uuid) -> CoreResult<UpdatePostView> {
        self.core.require_repo_owner(actor).await?;
        self.not_stopped()?;
        let mut post = self.post(id).await?;
        let now = aai_core::now();
        if let Some(until) = post.blocked_until.filter(|t| *t > now) {
            let secs = (until - now).num_seconds() + 1;
            return Err(CoreError::Provider(format!(
                "wait {secs} seconds, then try again"
            )));
        }
        self.authorise(actor, "test", json!({ "name": post.name }))
            .await?;
        let outcome = self.test_inner(&mut post, now).await;
        self.audit_failure(actor, "test", &outcome).await;
        self.state.store.save_delivery(&post).await?;
        outcome?;
        self.view(self.post(id).await?).await
    }

    async fn test_inner(&self, post: &mut Post, now: DateTime<Utc>) -> CoreResult<()> {
        let Some(address) = self.address(post.id)? else {
            return Err(CoreError::Invalid(tick::ADDRESS_MISSING.into()));
        };
        let e = match self.discord.send(&address, TEST_TEXT).await {
            Ok(sent) => {
                post.refused = false;
                post.failures = 0;
                post.last_error = None;
                post.blocked_until = sent.wait_secs.map(|s| now + Duration::seconds(s));
                return Ok(());
            }
            Err(e) => e,
        };
        match &e {
            SendError::RateLimited(s) => post.blocked_until = Some(now + Duration::seconds(*s)),
            SendError::Refused(_) => {
                post.refused = true;
                post.last_error = Some(e.to_string());
            }
            _ => {}
        }
        Err(e.into())
    }
}
