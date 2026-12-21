//! Which held tool calls the phone was told about, and the approvals that
//! were already held when the app started.
//!
//! New held calls are queued as they appear. Calls held at start are not
//! queued on the first look: they wait in `backlog` until the app is
//! unlocked (the locked app refuses phone decisions, so buttons would only
//! be refused) and quiet hours are over, then each is offered once through
//! [`OwnerLink::resend_approval`], which skips any that still have a queued
//! message or live buttons on the phone. Decided calls leave the backlog.
//! Tool-call approvals have no expiry of their own; buttons that ran out
//! while the app was closed are replaced, once.
//!
//! An approval that goes on waiting is handed to
//! [`OwnerLink::remind_approval`], which tells the phone again after the hours
//! the owner chose. Waiting never decides anything.

use super::{ChannelActors, destructive, queue};
use crate::AppCore;
use crate::views::ApprovalView;
use aai_ownerlink::{ApprovalNotice, Notice, OwnerLink, Reminder, Resend};
use aai_security::Clock;
use std::collections::BTreeSet;
use std::sync::Arc;

/// The shortest wait the owner can choose; younger calls need no look.
const SHORTEST_REMINDER: chrono::Duration = chrono::Duration::hours(1);

pub(crate) struct Feed {
    actors: Arc<dyn ChannelActors>,
    clock: Arc<dyn Clock>,
    told: BTreeSet<String>,
    /// The first sync only records what is pending at start, so a restart
    /// does not queue every held call as if it were new.
    primed: bool,
    /// Held at start and not yet offered to the phone again.
    backlog: BTreeSet<String>,
}

impl Feed {
    pub(crate) fn new(actors: Arc<dyn ChannelActors>, clock: Arc<dyn Clock>) -> Self {
        Self {
            actors,
            clock,
            told: BTreeSet::new(),
            primed: false,
            backlog: BTreeSet::new(),
        }
    }

    pub(crate) async fn sync(&mut self, core: &AppCore, link: &OwnerLink) {
        let pending = match core.approvals_pending(None).await {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %e, "could not list held tool calls for the phone");
                return;
            }
        };
        let ids: BTreeSet<String> = pending.iter().map(|v| v.request.id.to_string()).collect();
        for gone in self.told.difference(&ids) {
            if let Err(e) = link.approval_closed(gone).await {
                tracing::warn!(error = %e, "could not void the phone buttons of a decided call");
            }
        }
        if self.primed {
            for v in pending
                .iter()
                .filter(|v| !self.told.contains(&v.request.id.to_string()))
            {
                queue(link, &Notice::Approval(notice(v))).await;
            }
        } else {
            self.backlog = ids.clone();
        }
        self.primed = true;
        self.told = ids;
        self.offer_backlog(core, link, &pending).await;
        self.remind(core, link, &pending).await;
    }

    /// Offer the calls held at start, once, when the owner could act on them.
    async fn offer_backlog(&mut self, core: &AppCore, link: &OwnerLink, pending: &[ApprovalView]) {
        let held = &self.told;
        self.backlog.retain(|id| held.contains(id));
        if self.backlog.is_empty() || self.actors.is_locked() || self.quiet(core).await {
            return;
        }
        for v in pending {
            let id = v.request.id.to_string();
            if !self.backlog.contains(&id) {
                continue;
            }
            match link.resend_approval(&notice(v)).await {
                Ok(Resend::Queued | Resend::AlreadyOnPhone) => {
                    self.backlog.remove(&id);
                }
                // Paused or in error: keep them for when the owner resumes.
                Ok(Resend::NotNow) => return,
                // No paired phone: nobody to tell. A phone paired later gets
                // new held calls as they appear.
                Ok(Resend::NoPhone) => {
                    self.backlog.clear();
                    return;
                }
                Err(e) => {
                    tracing::warn!(error = %e, "could not offer a held call to the phone again");
                    return;
                }
            }
        }
    }

    /// Tell the phone again about calls that have waited long, when the owner
    /// could act on them. Nothing would go on under the emergency stop, so
    /// reminders wait for its release.
    async fn remind(&self, core: &AppCore, link: &OwnerLink, pending: &[ApprovalView]) {
        let now = self.clock.now();
        let old: Vec<&ApprovalView> = pending
            .iter()
            .filter(|v| now - v.request.created_at >= SHORTEST_REMINDER)
            .filter(|v| !self.backlog.contains(&v.request.id.to_string()))
            .collect();
        if old.is_empty() || self.actors.is_locked() || core.is_stopped() || self.quiet(core).await
        {
            return;
        }
        // The same setting as the desktop reminder, with its quiet hours.
        let prefs = match aai_notify::load_prefs(&core.db).await {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %e, "could not read the reminder setting; the phone is not reminded");
                return;
            }
        };
        let Some(hours) = prefs.remind_after_hours else {
            return;
        };
        if prefs.is_quiet(now.with_timezone(&chrono::Local).naive_local()) {
            return;
        }
        let after = chrono::Duration::hours(i64::from(hours));
        for v in old {
            match link
                .remind_approval(&notice(v), v.request.created_at, after)
                .await
            {
                Ok(Reminder::Queued | Reminder::NotDue) => {}
                Ok(Reminder::NotNow | Reminder::NoPhone) => return,
                Err(e) => {
                    tracing::warn!(error = %e, "could not remind the phone of a held call");
                    return;
                }
            }
        }
    }

    /// The owner's notification quiet hours are on now. Unknown counts as
    /// quiet: the backlog waits, it is not dropped.
    async fn quiet(&self, core: &AppCore) -> bool {
        match core.notifications.preferences().await {
            Ok(p) => p.quiet_hours.is_some_and(|q| q.contains(self.clock.now())),
            Err(e) => {
                tracing::warn!(error = %e, "could not read quiet hours; held calls wait");
                true
            }
        }
    }
}

fn notice(v: &ApprovalView) -> ApprovalNotice {
    let r = &v.request;
    ApprovalNotice {
        approval_id: r.id.to_string(),
        approval_kind: "tool_call".into(),
        title: v.task_title.clone().unwrap_or_else(|| r.tool.clone()),
        employee: v.employee_name.clone().unwrap_or_default(),
        action_summary: r.summary.clone(),
        risk: r.risk,
        destructive: destructive(r.risk, r.effect),
    }
}
