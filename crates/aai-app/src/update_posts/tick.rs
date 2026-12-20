//! The scheduled pass: read what is new and queue it, then post what waits.

use super::discord::SendError;
use super::github::{Cursor, List, Position, Update, check_updates, parse_page, updates};
use super::store::{ItemState, Post, QueuedItem, RepoRow, SkipReason};
use super::{LOOK_BACK_HOURS, UpdateEvent, UpdatePosts, is_private, text};
use aai_ciwatch::{CiError, Fetched, GitHubApi};
use aai_comms::{NewNotification, NotificationKind, Severity};
use aai_core::CoreResult;
use aai_digest::{AttentionItem, AttentionKind, AttentionOptions, Urgency};
use aai_security::{ActorRef, AuditEntry, AuditOutcome};
use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// How often one repository is read.
const INTERVAL_SECS: i64 = 180;
const MAX_BACKOFF_SECS: i64 = 3600;
/// Wait when GitHub limits us without saying until when.
const RATE_LIMIT_SECS: i64 = 900;
/// Repositories read in one pass.
const MAX_CHECKS_PER_TICK: usize = 20;
/// Pages read of one list when much happened since the last check.
const MAX_PAGES: usize = 3;
/// Messages to one channel in one pass (a pass runs once a minute).
const MAX_MESSAGES_PER_TICK: usize = 3;
/// Updates kept waiting for one channel; the oldest above it are dropped.
const MAX_WAITING: usize = 200;
/// An update that could not be posted for this long is given up.
const MAX_WAIT_HOURS: i64 = 48;

pub(super) const ADDRESS_MISSING: &str =
    "the webhook address is not in this computer's credential store; paste it again";

/// What one pass did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct UpdateTick {
    /// Another pass was still running; this one did nothing.
    pub busy: bool,
    pub stopped: bool,
    /// Repositories read.
    pub checked: usize,
    /// Messages Discord confirmed.
    pub messages: usize,
    pub errors: Vec<String>,
}

fn backoff(failures: u32, base: i64) -> Duration {
    Duration::seconds((base << failures.min(6)).min(MAX_BACKOFF_SECS))
}

impl UpdatePosts<'_> {
    /// Read, queue and post. Bounded; the emergency stop ends it at once.
    pub async fn tick(&self, now: DateTime<Utc>) -> CoreResult<UpdateTick> {
        let mut report = UpdateTick::default();
        let Ok(_guard) = self.state.running.try_lock() else {
            report.busy = true;
            return Ok(report);
        };
        let store = &self.state.store;
        let posts = store.all().await?;
        if posts.is_empty() || self.stopped(&mut report) {
            return Ok(report);
        }
        store
            .tidy(now - Duration::hours(MAX_WAIT_HOURS), now)
            .await?;
        for p in posts.iter().filter(|p| p.enabled) {
            self.read_repositories(p, now, &mut report).await?;
            if self.stopped(&mut report) {
                return Ok(report);
            }
            if let Err(e) = self.read_work(p, now).await {
                tracing::warn!(error = %e, "could not read the work to post about");
                report.errors.push(e.to_string());
            }
        }
        if self.quiet(now).await {
            return Ok(report);
        }
        // Read again: the owner may have changed something meanwhile.
        for p in store.all().await? {
            if p.enabled && !p.refused && p.blocked_until.is_none_or(|t| t <= now) {
                self.deliver(p, now, &mut report).await?;
            }
            if report.stopped {
                break;
            }
        }
        Ok(report)
    }

    fn stopped(&self, report: &mut UpdateTick) -> bool {
        report.stopped = self.core.is_stopped();
        report.stopped
    }

    /// The owner's quiet hours, of the notifications or of the desktop
    /// toasts. Unknown counts as quiet: updates wait, they are not lost.
    pub(super) async fn quiet(&self, now: DateTime<Utc>) -> bool {
        let notifications = match self.core.notifications.preferences().await {
            Ok(p) => p.quiet_hours.is_some_and(|q| q.contains(now)),
            Err(e) => {
                tracing::warn!(error = %e, "could not read quiet hours; updates wait");
                true
            }
        };
        let toasts = match aai_notify::load_prefs(&self.core.db).await {
            Ok(p) => p.is_quiet(now.with_timezone(&chrono::Local).naive_local()),
            Err(e) => {
                tracing::warn!(error = %e, "could not read quiet hours; updates wait");
                true
            }
        };
        notifications || toasts
    }

    // ---- GitHub -----------------------------------------------------------------

    async fn read_repositories(
        &self,
        p: &Post,
        now: DateTime<Utc>,
        report: &mut UpdateTick,
    ) -> CoreResult<()> {
        let store = &self.state.store;
        let later = |t: Option<DateTime<Utc>>| t.is_some_and(|t| t > now);
        for old in store.repos(p.id).await? {
            if later(old.next_check_at)
                || later(old.rate_limited_until)
                || report.checked >= MAX_CHECKS_PER_TICK
            {
                continue;
            }
            if self.stopped(report) {
                break;
            }
            report.checked += 1;
            let mut row = old.clone();
            row.last_checked_at = Some(now);
            let error = match self.check(p, &mut row, now).await {
                Ok(found) => {
                    row.consecutive_errors = 0;
                    row.rate_limited_until = None;
                    row.next_check_at = Some(now + Duration::seconds(INTERVAL_SECS));
                    store.save_check(p, &row, &found, now).await?;
                    continue;
                }
                Err(e) => e,
            };
            let message: String = error.to_string().chars().take(500).collect();
            tracing::warn!(repository = %row.repository_id, error = %message, "could not read a repository to post about");
            report.errors.push(message.clone());
            // Keep the place of the last good check.
            row.position = old.position;
            row.consecutive_errors = old.consecutive_errors.saturating_add(1);
            row.next_check_at = Some(now + backoff(row.consecutive_errors, INTERVAL_SECS));
            row.last_error = Some(message);
            store.save_check(p, &row, &[], now).await?;
            if let CiError::RateLimited { reset_at } = error {
                let until = reset_at
                    .filter(|t| *t > now)
                    .unwrap_or(now + Duration::seconds(RATE_LIMIT_SECS));
                store.hold_account(row.repository_id, until).await?;
                // The rest was read before the hold; the next pass sees it.
                break;
            }
        }
        Ok(())
    }

    async fn check(
        &self,
        p: &Post,
        row: &mut RepoRow,
        now: DateTime<Utc>,
    ) -> Result<Vec<Update>, CiError> {
        let (repo, api) = self.state.clients.client_for(row.repository_id).await?;
        let base = aai_ciwatch::api::repo_path(&repo);
        let private = is_private(api.as_ref(), &base).await?;
        row.is_private = Some(private);
        row.last_error = None;
        if private && !row.private_ok {
            // Nothing else is read, and a later yes starts from then.
            row.position = Position::default();
            return Ok(Vec::new());
        }
        let name = format!("{}/{}", repo.owner, repo.name);
        let mut out = Vec::new();
        for list in List::ALL {
            if !list.events().iter().any(|e| p.events.contains(e)) {
                continue;
            }
            let (found, cut) =
                read_list(api.as_ref(), list, &base, &name, &mut row.position, now).await?;
            if cut {
                row.last_error =
                    Some("Much happened at once; the oldest updates were not looked at.".into());
            }
            out.extend(found.into_iter().filter(|u| p.events.contains(&u.event)));
        }
        Ok(out)
    }

    // ---- the app's own work -------------------------------------------------------

    async fn read_work(&self, p: &Post, now: DateTime<Utc>) -> CoreResult<()> {
        let Some(company) = p.company else {
            return Ok(());
        };
        let after = p.work_since.max(now - Duration::hours(LOOK_BACK_HOURS));
        let place = self.core.org.get_company(company).await?.name;
        let mut found = Vec::new();
        if p.events.contains(&UpdateEvent::TaskFinished) {
            for t in self.state.store.finished_tasks(company, after).await? {
                let what = format!(
                    "task finished: {}{}",
                    text::title(&t.title),
                    who(t.employee.as_deref())
                );
                found.push(Update {
                    key: format!("task_finished:{}:{}", t.id, t.at.timestamp_micros()),
                    event: UpdateEvent::TaskFinished,
                    at: t.at,
                    label: place.clone(),
                    body: text::line(&place, &what, None),
                });
            }
        }
        if p.events.contains(&UpdateEvent::NeedsYou) {
            let options = AttentionOptions::default();
            let items = self
                .core
                .digest
                .needs_attention(aai_digest::OWNER, now, &options)
                .await?;
            let complete = items.len() < options.max_items;
            let company = company.to_string();
            let mut open = BTreeSet::new();
            for i in &items {
                let ours = i.company.as_ref().is_some_and(|c| c.id == company);
                if !ours || !matches!(i.urgency, Urgency::Decide | Urgency::Review) {
                    continue;
                }
                let key = need_key(i);
                open.insert(key.clone());
                if i.since <= after {
                    continue;
                }
                let employee = i.employee.as_ref().and_then(|e| e.name.as_deref());
                // No title: an approval's says what an employee wants to run.
                let what = format!("{}{}", need_text(i.kind), who(employee));
                found.push(Update {
                    key,
                    event: UpdateEvent::NeedsYou,
                    at: i.since,
                    label: place.clone(),
                    body: text::line(&place, &what, None),
                });
            }
            if complete {
                let waiting = self.state.store.queued(p.id).await?;
                let answered: Vec<&str> = waiting
                    .iter()
                    .filter(|q| q.event == UpdateEvent::NeedsYou && !open.contains(&q.key))
                    .map(|q| q.key.as_str())
                    .collect();
                self.skip(p, &answered, SkipReason::NoLongerWaiting, now)
                    .await?;
            }
        }
        self.state.store.queue_work(p, &found, now).await
    }

    async fn skip(
        &self,
        p: &Post,
        keys: &[&str],
        reason: SkipReason,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        if keys.is_empty() {
            return Ok(());
        }
        self.state
            .store
            .settle(p.id, keys, ItemState::Skipped, Some(reason), now)
            .await
    }

    // ---- Discord ------------------------------------------------------------------

    async fn deliver(
        &self,
        mut p: Post,
        now: DateTime<Utc>,
        report: &mut UpdateTick,
    ) -> CoreResult<()> {
        let store = &self.state.store;
        let mut send = self.sendable(&p, now).await?;
        for _ in 0..MAX_MESSAGES_PER_TICK {
            let n = text::fits(send.iter().map(|i| i.body.as_str()));
            if n == 0 || self.stopped(report) {
                return Ok(());
            }
            let batch: Vec<QueuedItem> = send.drain(..n).collect();
            let keys = keys(&batch);
            let address = match self.address(p.id) {
                Ok(Some(a)) => a,
                Ok(None) => {
                    self.refused(&mut p, ADDRESS_MISSING.into(), report).await;
                    return store.save_delivery(&p).await;
                }
                Err(e) => {
                    failed(&mut p, e.to_string(), now, report);
                    return store.save_delivery(&p).await;
                }
            };
            if !store.begin_send(&p, &keys, now).await? {
                return Ok(());
            }
            if self.stopped(report) {
                return store.requeue(p.id, &keys).await;
            }
            let lines: Vec<&str> = batch.iter().map(|i| i.body.as_str()).collect();
            let outcome = self.discord.send(&address, &lines.join("\n")).await;
            self.audit_post(&p, &batch, outcome.as_ref().err()).await;
            let error = match outcome {
                Ok(sent) => {
                    report.messages += 1;
                    store
                        .settle(p.id, &keys, ItemState::Posted, None, now)
                        .await?;
                    p.last_posted_at = Some(now);
                    p.last_error = None;
                    p.failures = 0;
                    p.blocked_until = sent.wait_secs.map(|s| now + Duration::seconds(s));
                    store.save_delivery(&p).await?;
                    if sent.wait_secs.is_some() {
                        return Ok(());
                    }
                    continue;
                }
                Err(e) => e,
            };
            match &error {
                SendError::RateLimited(_) | SendError::Refused(_) | SendError::NotSent(_) => {
                    store.requeue(p.id, &keys).await?;
                }
                SendError::Rejected(_) => {
                    self.skip(&p, &keys, SkipReason::Rejected, now).await?;
                }
                SendError::Unknown(_) => {
                    store
                        .settle(p.id, &keys, ItemState::Unknown, None, now)
                        .await?;
                }
            }
            match &error {
                SendError::RateLimited(secs) => {
                    p.blocked_until = Some(now + Duration::seconds(*secs));
                }
                SendError::Refused(_) => self.refused(&mut p, error.to_string(), report).await,
                _ => failed(&mut p, error.to_string(), now, report),
            }
            return store.save_delivery(&p).await;
        }
        Ok(())
    }

    /// What may be posted now, oldest first. Updates about a repository that
    /// is private without the owner's yes are dropped, and so is an overflow.
    async fn sendable(&self, p: &Post, now: DateTime<Utc>) -> CoreResult<Vec<QueuedItem>> {
        let repos = self.state.store.repos(p.id).await?;
        let allowed = |i: &QueuedItem| {
            i.repository_id.is_none_or(|id| {
                repos
                    .iter()
                    .any(|r| r.repository_id == id && (r.private_ok || r.is_private == Some(false)))
            })
        };
        let waiting = self.state.store.queued(p.id).await?;
        let (mut send, hidden): (Vec<_>, Vec<_>) = waiting.into_iter().partition(allowed);
        self.skip(p, &keys(&hidden), SkipReason::Private, now)
            .await?;
        let over = send.len().saturating_sub(MAX_WAITING);
        let dropped: Vec<QueuedItem> = send.drain(..over).collect();
        self.skip(p, &keys(&dropped), SkipReason::TooMany, now)
            .await?;
        Ok(send)
    }

    /// Posting ends until the owner acts: tell them.
    async fn refused(&self, p: &mut Post, error: String, report: &mut UpdateTick) {
        let n = NewNotification {
            kind: NotificationKind::SystemNotice,
            severity: Severity::Warning,
            title: format!("Updates to \"{}\" stopped", p.name),
            body: error.clone(),
            entities: Default::default(),
            dedupe_key: Some(format!("update_posts:{}", p.id)),
        };
        if let Err(e) = self.core.notifications.notify(n).await {
            tracing::warn!(error = %e, "could not tell the owner that updates are not posted");
        }
        p.refused = true;
        p.last_error = Some(error.clone());
        report.errors.push(error);
    }

    async fn audit_post(&self, p: &Post, batch: &[QueuedItem], error: Option<&SendError>) {
        let count = |name: fn(&QueuedItem) -> &str| {
            let mut m: BTreeMap<&str, usize> = BTreeMap::new();
            for i in batch {
                *m.entry(name(i)).or_default() += 1;
            }
            m
        };
        let outcome = match error {
            None => AuditOutcome::Allowed,
            Some(_) => AuditOutcome::Failed,
        };
        let mut entry = AuditEntry::custom(
            ActorRef::system(),
            "update_posts.sent",
            "update_posts",
            outcome,
        )
        .with_resource_id(p.id.to_string())
        .with_details(json!({
            "name": p.name,
            "updates": batch.len(),
            "events": count(|i| i.event.as_str()),
            "about": count(|i| i.label.as_str()),
        }));
        if let Some(e) = error {
            entry = entry.with_reason(e.to_string());
        }
        if let Err(e) = self.core.security.audit().record(entry).await {
            tracing::error!(error = %e, "a post to Discord could not be audited");
        }
    }
}

/// Wait longer after each failure in a row.
fn failed(p: &mut Post, error: String, now: DateTime<Utc>, report: &mut UpdateTick) {
    tracing::warn!(connection = %p.id, %error, "an update could not be posted");
    p.blocked_until = Some(now + backoff(p.failures, 60));
    p.failures = p.failures.saturating_add(1);
    p.last_error = Some(error.clone());
    report.errors.push(error);
}

fn keys(items: &[QueuedItem]) -> Vec<&str> {
    items.iter().map(|i| i.key.as_str()).collect()
}

fn who(employee: Option<&str>) -> String {
    employee
        .map(|e| format!(" ({})", text::name(e)))
        .unwrap_or_default()
}

fn need_key(i: &AttentionItem) -> String {
    let base = format!("needs_you:{:?}:{}", i.kind, i.link.id);
    match i.kind {
        // Its time moves with every edit of the plan.
        AttentionKind::PlanDecision => base,
        _ => format!("{base}:{}", i.since.timestamp_micros()),
    }
}

fn need_text(kind: AttentionKind) -> &'static str {
    match kind {
        AttentionKind::ToolApproval => "an approval is waiting for you",
        AttentionKind::PlanDecision => "a plan is waiting for your decision",
        AttentionKind::Review => "finished work is waiting for your review",
        AttentionKind::InboxMessage => "a question is waiting for you",
        _ => "something is waiting for you",
    }
}

/// Read what is new on one list. The first read only notes where to start.
/// The flag says that more happened than was read.
async fn read_list(
    api: &dyn GitHubApi,
    list: List,
    base: &str,
    repo: &str,
    position: &mut Position,
    now: DateTime<Utc>,
) -> Result<(Vec<Update>, bool), CiError> {
    let known = position.lists.get(&list).cloned();
    let oldest_wanted = now - Duration::hours(LOOK_BACK_HOURS);
    let floor = known.as_ref().map(|c| {
        let seen = c.newest.map_or(oldest_wanted, |t| t - list.look_behind());
        seen.max(oldest_wanted)
    });
    let mut etag = None;
    let mut newest = known.as_ref().and_then(|c| c.newest);
    let mut entries = Vec::new();
    let mut cut = false;
    for n in 1..=MAX_PAGES {
        let tag = known
            .as_ref()
            .filter(|_| n == 1)
            .and_then(|c| c.etag.as_deref());
        let json = match api.get_json(&list.path(base, n), tag).await? {
            Fetched::NotModified => return Ok((Vec::new(), false)),
            Fetched::Fresh { json, etag: new } => {
                if n == 1 {
                    etag = new;
                }
                json
            }
        };
        let page = parse_page(list, json).map_err(CiError::Decode)?;
        let full = page.entries.len() >= list.per_page();
        newest = newest.max(page.newest);
        entries.extend(page.entries);
        let reached = match (floor, page.oldest) {
            (Some(floor), Some(oldest)) => oldest < floor,
            _ => true,
        };
        if reached || !full {
            break;
        }
        // Check runs are read this far back only to find slow ones.
        cut = n == MAX_PAGES && list != List::Runs;
    }
    let mut found = match list {
        List::Runs => check_updates(repo, &entries, &mut position.checks),
        _ => updates(list, repo, &entries),
    };
    let start_after = match &known {
        Some(c) => c.start_after,
        None => found.iter().map(|u| u.at).max(),
    };
    position.lists.insert(
        list,
        Cursor {
            etag,
            start_after,
            newest,
        },
    );
    if known.is_none() {
        return Ok((Vec::new(), false));
    }
    found.retain(|u| {
        u.at >= oldest_wanted && (list == List::Runs || start_after.is_none_or(|s| u.at > s))
    });
    Ok((found, cut))
}
