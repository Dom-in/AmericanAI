//! The scheduled check: read what is new on GitHub and start the automation.

use super::parse::{Item, PER_PAGE, parse_page, signal};
use super::store::{GitHubItemOutcome as Outcome, Watch};
use super::{GitHubWatches, LOOK_BACK_HOURS};
use crate::AppCore;
use crate::repos::ci_err;
use aai_automation::{SkipReason, TriggerOutcome, Workflow, WorkflowFilter, WorkflowId};
use aai_ciwatch::{CiError, Fetched, GitHubApi};
use aai_core::{CoreError, CoreResult};
use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;

/// How often one repository list is read.
const INTERVAL_SECS: i64 = 180;
const MAX_BACKOFF_SECS: i64 = 3600;
/// Wait when GitHub limits us without saying until when.
const RATE_LIMIT_SECS: i64 = 900;
/// Lists read in one pass over all automations.
const MAX_CHECKS_PER_TICK: usize = 20;
/// Pages read for one list when much happened since the last check.
const MAX_PAGES: usize = 3;
/// GitHub may show an item a little late: look again this far back.
const OVERLAP_MINUTES: i64 = 10;

/// What one pass did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct GitHubTick {
    /// Another pass was still running; this one did nothing.
    pub busy: bool,
    pub stopped: bool,
    pub checked: Vec<WorkflowId>,
    pub started: usize,
    pub errors: Vec<(WorkflowId, String)>,
}

enum PollError {
    GitHub(CiError),
    App(CoreError),
}

impl From<CiError> for PollError {
    fn from(e: CiError) -> Self {
        Self::GitHub(e)
    }
}

impl From<CoreError> for PollError {
    fn from(e: CoreError) -> Self {
        Self::App(e)
    }
}

/// What a check read.
#[derive(Default)]
struct Found {
    items: Vec<Item>,
    newest: Option<DateTime<Utc>>,
    etag: Option<String>,
    /// More happened than one check reads.
    cut: bool,
}

/// Read the list back to `floor` (one page when there is none yet). `None`
/// when GitHub says nothing changed.
async fn read(
    api: &dyn GitHubApi,
    base: &str,
    w: &Watch,
    floor: Option<DateTime<Utc>>,
) -> Result<Option<Found>, PollError> {
    let mut out = Found::default();
    for n in 1..=MAX_PAGES {
        let known = if n == 1 { w.etag.as_deref() } else { None };
        let json = match api.get_json(&w.event.path(base, n), known).await? {
            Fetched::NotModified => return Ok(None),
            Fetched::Fresh { json, etag } => {
                if n == 1 {
                    out.etag = etag;
                }
                json
            }
        };
        let page = parse_page(w.event, w.label.as_deref(), &json).map_err(CiError::Decode)?;
        out.items.extend(page.items);
        out.newest = out.newest.max(page.newest);
        let reached = match (floor, page.oldest) {
            (Some(floor), Some(oldest)) => oldest < floor,
            _ => true,
        };
        if reached || page.len < PER_PAGE {
            return Ok(Some(out));
        }
    }
    out.cut = true;
    Ok(Some(out))
}

/// Reasons that pass: the event is kept and tried again.
fn passes(reason: &SkipReason) -> bool {
    matches!(
        reason,
        SkipReason::RateLimited { .. }
            | SkipReason::EmergencyStop
            | SkipReason::Held { .. }
            | SkipReason::AlreadyRunning
            | SkipReason::Disabled
    )
}

impl AppCore {
    /// Check every due GitHub automation that is switched on, once. Bounded;
    /// called by the repository tick. The emergency stop ends it at once.
    pub async fn github_watch_tick(&self, now: DateTime<Utc>) -> CoreResult<GitHubTick> {
        let gh: &GitHubWatches = &self.repos.github;
        let mut report = GitHubTick::default();
        let Ok(_guard) = gh.running.try_lock() else {
            report.busy = true;
            return Ok(report);
        };
        if self.is_stopped() {
            report.stopped = true;
            return Ok(report);
        }
        let watches = gh.store.all().await?;
        if watches.is_empty() {
            return Ok(report);
        }
        gh.store
            .expire(now - Duration::hours(LOOK_BACK_HOURS), now)
            .await?;
        let workflows: HashMap<WorkflowId, Workflow> = self
            .automation
            .list(&WorkflowFilter::default())
            .await?
            .into_iter()
            .map(|w| (w.id, w))
            .collect();
        let links = self.automation.run_after_links().await?;
        for w in watches {
            let Some(wf) = workflows.get(&w.workflow_id) else {
                gh.store.delete(w.workflow_id).await?;
                continue;
            };
            // Off, or following another automation (its own trigger is set
            // aside): nothing is read, and on again it starts from then.
            if !wf.spec.enabled || links.contains_key(&w.workflow_id) {
                if w.baseline_at.is_some() || w.last_error.is_some() {
                    gh.store.reset(w.workflow_id).await?;
                }
                continue;
            }
            let later = |t: Option<DateTime<Utc>>| t.is_some_and(|t| t > now);
            if later(w.next_check_at)
                || later(w.rate_limited_until)
                || report.checked.len() >= MAX_CHECKS_PER_TICK
            {
                continue;
            }
            if self.is_stopped() {
                report.stopped = true;
                break;
            }
            report.checked.push(w.workflow_id);
            let mut state = w.clone();
            let Err(e) = self.github_check(&mut state, wf, now, &mut report).await else {
                state.consecutive_errors = 0;
                state.rate_limited_until = None;
                state.last_checked_at = Some(now);
                state.next_check_at = Some(now + Duration::seconds(INTERVAL_SECS));
                gh.store.save(&state).await?;
                continue;
            };
            let limited_until = match &e {
                PollError::GitHub(CiError::RateLimited { reset_at }) => Some(
                    reset_at
                        .filter(|t| *t > now)
                        .unwrap_or(now + Duration::seconds(RATE_LIMIT_SECS)),
                ),
                _ => None,
            };
            let message = match e {
                PollError::GitHub(e) => ci_err(e).to_string(),
                PollError::App(e) => e.to_string(),
            };
            tracing::warn!(workflow = %w.workflow_id, error = %message, "GitHub automation check failed");
            let repo = w.repository_id;
            report.errors.push((w.workflow_id, message.clone()));
            self.github_failed(w, &message, now).await?;
            if let Some(until) = limited_until {
                gh.store.hold_account(repo, until).await?;
                // The rest was read before the hold; the next pass sees it.
                break;
            }
        }
        Ok(report)
    }

    /// Keep the position of the last good check and wait longer each time.
    async fn github_failed(
        &self,
        mut w: Watch,
        message: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        w.consecutive_errors = w.consecutive_errors.saturating_add(1);
        let factor = 1i64 << w.consecutive_errors.min(6);
        let wait = (INTERVAL_SECS * factor).min(MAX_BACKOFF_SECS);
        w.next_check_at = Some(now + Duration::seconds(wait));
        w.last_checked_at = Some(now);
        w.last_error = Some(message.chars().take(500).collect());
        self.repos.github.store.save(&w).await
    }

    async fn github_check(
        &self,
        w: &mut Watch,
        wf: &Workflow,
        now: DateTime<Utc>,
        report: &mut GitHubTick,
    ) -> Result<(), PollError> {
        let gh = &self.repos.github;
        // Again on every check: the repository may have moved to a project
        // of another company since.
        let name = self
            .github_repo_for(w.repository_id, wf.spec.company)
            .await?
            .full_name();
        let (repo, api) = gh.clients.client_for(w.repository_id).await?;
        let base = aai_ciwatch::api::repo_path(&repo);

        if w.baseline_at.is_none() {
            w.etag = None;
            if let Some(found) = read(api.as_ref(), &base, w, None).await? {
                w.start_after = found.newest;
                w.newest_item_at = found.newest;
                w.etag = found.etag;
            }
            w.baseline_at = Some(now);
            w.last_error = None;
            return Ok(());
        }

        let mut floor = now - Duration::hours(LOOK_BACK_HOURS);
        if let Some(newest) = w.newest_item_at {
            floor = floor.max(newest - Duration::minutes(OVERLAP_MINUTES));
        }
        if let Some(start) = w.start_after {
            floor = floor.max(start);
        }
        let Some(mut found) = read(api.as_ref(), &base, w, Some(floor)).await? else {
            w.last_error = None;
            return Ok(());
        };
        let settled = gh.store.settled(w.workflow_id, floor).await?;
        found.items.retain(|i| {
            i.at >= floor && w.start_after.is_none_or(|s| i.at > s) && !settled.contains(&i.id)
        });
        found.items.sort_by_key(|i| (i.at, i.id));
        // The list can shift between two pages.
        found.items.dedup_by_key(|i| i.id);

        let waiting = self.github_deliver(w, &name, &found.items, report).await?;
        if !waiting {
            w.newest_item_at = found.newest.max(w.newest_item_at);
        }
        // With an ETag an unchanged list is not read again, and what waits
        // would never be tried.
        w.etag = if waiting { None } else { found.etag };
        w.last_error = found.cut.then(|| {
            format!(
                "More than {} entries since the last check; the oldest were not looked at.",
                MAX_PAGES * PER_PAGE
            )
        });
        Ok(())
    }

    /// Start the automation for each item, oldest first. Returns whether
    /// something has to wait for a later check.
    async fn github_deliver(
        &self,
        w: &Watch,
        repository: &str,
        items: &[Item],
        report: &mut GitHubTick,
    ) -> Result<bool, PollError> {
        let store = &self.repos.github.store;
        let id = w.workflow_id;
        let mut waiting: Option<String> = None;
        for item in items {
            let person = item
                .actor
                .as_ref()
                .and_then(|(_, uid)| w.people.iter().find(|p| p.id == *uid));
            let Some(person) = person else {
                store.record(id, item, Outcome::Ignored, None, None).await?;
                continue;
            };
            if let Some(reason) = &waiting {
                store
                    .record(id, item, Outcome::Waiting, Some(reason), None)
                    .await?;
                continue;
            }
            let signal = signal(w, repository, &person.login, item);
            match self.automation.on_signal_for(id, &signal).await {
                Ok(TriggerOutcome::Started(run)) => {
                    report.started += 1;
                    store
                        .record(id, item, Outcome::Started, None, Some(run.id))
                        .await?;
                }
                // Started before, but the app closed before noting it.
                Ok(TriggerOutcome::Skipped(SkipReason::Duplicate)) => {
                    store.record(id, item, Outcome::Started, None, None).await?;
                }
                Ok(TriggerOutcome::Skipped(reason)) => {
                    let text = crate::automations::skip_text(&reason);
                    let outcome = if passes(&reason) {
                        waiting = Some(text.clone());
                        Outcome::Waiting
                    } else {
                        Outcome::Skipped
                    };
                    store.record(id, item, outcome, Some(&text), None).await?;
                }
                Err(e) => return Err(CoreError::from(e).into()),
            }
        }
        Ok(waiting.is_some())
    }
}
