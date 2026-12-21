//! What the screen shows. The address is never part of it.

use super::store::{ItemView, Post};
use super::{UpdateEvent, UpdatePosts};
use aai_core::CoreResult;
use aai_core::id::CompanyId;
use aai_git::RepositoryId;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::BTreeSet;
use uuid::Uuid;

const RECENT: u32 = 10;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UpdateRepositoryView {
    pub repository_id: RepositoryId,
    pub full_name: String,
    /// `None` until GitHub was asked.
    pub is_private: Option<bool>,
    pub private_ok: bool,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub rate_limited_until: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
}

/// Why nothing is being posted right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldBy {
    EmergencyStop,
    /// Discord refused the address, or it is missing here.
    Refused,
    /// Discord's rate limit, or a wait after a failure.
    Waiting,
    QuietHours,
}

/// One connection.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UpdatePostView {
    pub id: Uuid,
    pub name: String,
    pub enabled: bool,
    pub events: BTreeSet<UpdateEvent>,
    pub company_id: Option<CompanyId>,
    pub repositories: Vec<UpdateRepositoryView>,
    pub held_by: Option<HeldBy>,
    pub blocked_until: Option<DateTime<Utc>>,
    /// Updates that wait to be posted.
    pub waiting: i64,
    pub last_posted_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    /// Newest first.
    pub recent: Vec<ItemView>,
}

impl UpdatePosts<'_> {
    pub async fn list(&self) -> CoreResult<Vec<UpdatePostView>> {
        let mut out = Vec::new();
        for p in self.state.store.all().await? {
            out.push(self.view(p).await?);
        }
        Ok(out)
    }

    pub(super) async fn view(&self, p: Post) -> CoreResult<UpdatePostView> {
        let mut repositories = Vec::new();
        for r in self.state.store.repos(p.id).await? {
            let repo = self.state.repos.get(r.repository_id).await?;
            repositories.push(UpdateRepositoryView {
                repository_id: r.repository_id,
                full_name: repo.map(|r| r.full_name()).unwrap_or_default(),
                is_private: r.is_private,
                private_ok: r.private_ok,
                last_checked_at: r.last_checked_at,
                rate_limited_until: r.rate_limited_until,
                last_error: r.last_error,
            });
        }
        repositories.sort_by(|a, b| a.full_name.cmp(&b.full_name));
        let now = aai_core::now();
        let blocked_until = p.blocked_until.filter(|t| *t > now);
        let held_by = if !p.enabled {
            None
        } else if self.core.is_stopped() {
            Some(HeldBy::EmergencyStop)
        } else if p.refused {
            Some(HeldBy::Refused)
        } else if blocked_until.is_some() {
            Some(HeldBy::Waiting)
        } else if self.quiet(now).await {
            Some(HeldBy::QuietHours)
        } else {
            None
        };
        Ok(UpdatePostView {
            recent: self.state.store.recent(p.id, RECENT).await?,
            waiting: self.state.store.waiting(p.id).await?,
            id: p.id,
            name: p.name,
            enabled: p.enabled,
            events: p.events,
            company_id: p.company,
            repositories,
            held_by,
            blocked_until,
            last_posted_at: p.last_posted_at,
            last_error: p.last_error,
        })
    }
}
