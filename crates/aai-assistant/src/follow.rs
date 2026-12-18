//! Following delegated work and reporting back.
//!
//! Delegations are stored, so following survives restarts: the follower
//! re-checks every open delegation when it starts, on a timer, and whenever
//! the task engine announces a change to a followed task. Each state is
//! reported once (the delegation remembers a key for the last state it
//! reported, written atomically with the report), so a timer tick and an
//! event racing each other cannot report twice.

use crate::Assistant;
use crate::action::clip;
use crate::model::*;
use crate::planning::PlanBrief;
use crate::service::task_link;
use crate::store::{NewMessage, ReportUpdate};
use aai_core::id::TaskId;
use aai_core::{CoreError, CoreResult, EventKind};
use aai_planner::SessionStatus;
use aai_storage::ts;
use aai_tasks::{ReasonSource, Task, TaskError, TaskStatus};
use chrono::Duration as TimeDelta;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinHandle;

/// What to report about a delegation, if anything.
struct Assessment {
    /// Dedupe key of the state.
    key: String,
    /// Close the delegation with this outcome.
    close: Option<DelegationOutcome>,
    body: String,
    links: Vec<Link>,
}

impl Assessment {
    fn report(key: impl Into<String>, body: String, links: Vec<Link>) -> Self {
        Self {
            key: key.into(),
            close: None,
            body,
            links,
        }
    }

    fn closing(mut self, outcome: DelegationOutcome) -> Self {
        self.close = Some(outcome);
        self
    }
}

impl Assistant {
    /// Check every open delegation once and post the reports that are due.
    /// Returns the number of reports posted.
    pub async fn follow_up_once(&self) -> CoreResult<usize> {
        let _pass = self.inner.follow_lock.lock().await;
        let mut posted = 0;
        for d in self.inner.store.delegations(true).await? {
            match self.check(&d).await {
                Ok(true) => posted += 1,
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(delegation = %d.id, error = %e, "assistant: follow-up check failed")
                }
            }
        }
        Ok(posted)
    }

    /// Check the open delegations that follow `task`.
    pub async fn follow_task(&self, task: TaskId) -> CoreResult<usize> {
        let _pass = self.inner.follow_lock.lock().await;
        let mut posted = 0;
        for d in self.inner.store.open_delegations_for_task(task).await? {
            if self.check(&d).await? {
                posted += 1;
            }
        }
        Ok(posted)
    }

    pub(crate) async fn follow_delegation(&self, id: DelegationId) -> CoreResult<bool> {
        let _pass = self.inner.follow_lock.lock().await;
        match self.inner.store.delegation(id).await? {
            Some(d) if d.is_open() => self.check(&d).await,
            _ => Ok(false),
        }
    }

    /// Run the follower until the returned handle is aborted: one pass now,
    /// then on every task change of a followed task, on every
    /// `follow_interval`, and after the bus reports missed events.
    pub fn spawn_follower(&self) -> JoinHandle<()> {
        let this = self.clone();
        let mut events = self.inner.bus.subscribe();
        let period = self.inner.config.follow_interval;
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(period);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = tick.tick() => {
                        if let Err(e) = this.follow_up_once().await {
                            tracing::warn!(error = %e, "assistant: follow-up pass failed");
                        }
                    }
                    event = events.recv() => match event {
                        Ok(e) if matches!(e.kind, EventKind::TaskStatusChanged | EventKind::TaskUpdated) => {
                            let task = e.payload.get("task_id")
                                .and_then(|v| v.as_str())
                                .and_then(|s| s.parse::<TaskId>().ok());
                            if let Some(task) = task
                                && let Err(e) = this.follow_task(task).await
                            {
                                tracing::warn!(error = %e, "assistant: follow-up on task change failed");
                            }
                        }
                        Ok(_) => {}
                        Err(RecvError::Lagged(_)) => {
                            if let Err(e) = this.follow_up_once().await {
                                tracing::warn!(error = %e, "assistant: follow-up pass failed");
                            }
                        }
                        Err(RecvError::Closed) => break,
                    },
                }
            }
        })
    }

    /// Report the delegation's state if it changed since the last report.
    async fn check(&self, d: &Delegation) -> CoreResult<bool> {
        let Some(a) = self.assess(d).await? else {
            return Ok(false);
        };
        self.write_report(d, a).await
    }

    async fn write_report(&self, d: &Delegation, a: Assessment) -> CoreResult<bool> {
        let message = NewMessage::assistant(MessageKind::Report, a.body)
            .links(a.links)
            .company(d.company_id)
            .delegation(d.id);
        let written = self
            .inner
            .store
            .report(
                ReportUpdate {
                    delegation: d.id,
                    key: &a.key,
                    close: a.close,
                },
                d.conversation_id,
                message,
                self.now(),
            )
            .await?;
        match written {
            Some(m) => {
                self.emit(&m);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    pub(crate) async fn report_planning_not_started(
        &self,
        d: &Delegation,
        error: &CoreError,
    ) -> CoreResult<bool> {
        let company = self.company_name(d).await;
        let a = Assessment::report(
            "not_started",
            format!(
                "{company} couldn't start planning \u{201c}{}\u{201d}: {error}",
                clip(&d.title, 120)
            ),
            Vec::new(),
        )
        .closing(DelegationOutcome::Failed);
        self.write_report(d, a).await
    }

    async fn company_name(&self, d: &Delegation) -> String {
        match self.inner.org.get_company(d.company_id).await {
            Ok(c) => c.name,
            Err(_) => "The company".into(),
        }
    }

    async fn assess(&self, d: &Delegation) -> CoreResult<Option<Assessment>> {
        let company = self.company_name(d).await;
        match d.kind {
            DelegationKind::Task | DelegationKind::Question => self.assess_task(d, &company).await,
            DelegationKind::Planning => self.assess_planning(d, &company).await,
        }
    }

    async fn assess_task(&self, d: &Delegation, company: &str) -> CoreResult<Option<Assessment>> {
        let removed = || {
            Some(
                Assessment::report(
                    "removed",
                    format!(
                        "The task for \u{201c}{}\u{201d} at {company} was removed, so I've stopped following it.",
                        clip(&d.title, 120)
                    ),
                    Vec::new(),
                )
                .closing(DelegationOutcome::Removed),
            )
        };
        let Some(task_id) = d.task_id else {
            return Ok(removed());
        };
        let task = match self.inner.tasks.get_task(task_id).await {
            Ok(t) => t,
            Err(TaskError::NotFound { .. }) => return Ok(removed()),
            Err(e) => return Err(e.into()),
        };
        let title = clip(&d.title, 120);
        let link = task_link(task.id, &task.title);
        let changed = task
            .status_changed_at
            .map(ts)
            .unwrap_or_else(|| ts(task.updated_at));
        let reason = |fallback: &str| {
            task.status_reason
                .as_ref()
                .map(|r| r.message.trim().to_string())
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| fallback.to_string())
        };
        Ok(match task.status {
            TaskStatus::Completed => {
                let mut links = vec![link];
                links.extend(self.task_links(task.id).await);
                Some(
                    Assessment::report("completed", completed_body(d, company, &task), links)
                        .closing(DelegationOutcome::Completed),
                )
            }
            TaskStatus::Cancelled => Some(
                Assessment::report(
                    "cancelled",
                    format!(
                        "\u{201c}{title}\u{201d} at {company} was cancelled ({}), so I've stopped following it.",
                        reason("no reason given")
                    ),
                    vec![link],
                )
                .closing(DelegationOutcome::Cancelled),
            ),
            TaskStatus::Failed => {
                let why = task
                    .result
                    .as_ref()
                    .and_then(|r| r.failure.as_ref())
                    .map(|f| f.message.trim().to_string())
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| reason("no reason was recorded"));
                Some(Assessment::report(
                    format!("failed:{changed}"),
                    format!(
                        "\u{201c}{title}\u{201d} at {company} failed: {}. You can retry it from the task.",
                        clip(&why, 600)
                    ),
                    vec![link],
                ))
            }
            TaskStatus::Waiting => Some(Assessment::report(
                format!("waiting:{changed}"),
                format!(
                    "\u{201c}{title}\u{201d} at {company} is waiting: {}. It may need you.",
                    clip(&reason("no reason given"), 600)
                ),
                vec![link],
            )),
            TaskStatus::Blocked
                if task
                    .status_reason
                    .as_ref()
                    .is_none_or(|r| r.source == ReasonSource::Manual) =>
            {
                Some(Assessment::report(
                    format!("blocked:{changed}"),
                    format!(
                        "\u{201c}{title}\u{201d} at {company} is blocked: {}. It may need you.",
                        clip(&reason("no reason given"), 600)
                    ),
                    vec![link],
                ))
            }
            _ => None,
        })
    }

    async fn task_links(&self, task: TaskId) -> Vec<Link> {
        let Ok(links) = self.inner.tasks.list_links(task).await else {
            return Vec::new();
        };
        links
            .into_iter()
            .take(8)
            .map(|l| {
                let kind = match l.kind {
                    aai_tasks::LinkKind::File => LinkKind::File,
                    aai_tasks::LinkKind::Commit => LinkKind::Commit,
                    aai_tasks::LinkKind::PullRequest => LinkKind::PullRequest,
                    aai_tasks::LinkKind::Url => LinkKind::Url,
                    aai_tasks::LinkKind::Run => LinkKind::Run,
                };
                let label = if l.title.trim().is_empty() {
                    clip(&l.reference, 120)
                } else {
                    clip(&l.title, 120)
                };
                Link::new(kind, l.reference, label)
            })
            .collect()
    }

    async fn assess_planning(
        &self,
        d: &Delegation,
        company: &str,
    ) -> CoreResult<Option<Assessment>> {
        let objective = clip(&d.title, 120);
        let Some(desk) = self.inner.planning.clone() else {
            return Ok(Some(
                Assessment::report(
                    "unavailable",
                    format!(
                        "Planning isn't available any more, so I've stopped following the plan for \u{201c}{objective}\u{201d} at {company}."
                    ),
                    Vec::new(),
                )
                .closing(DelegationOutcome::Failed),
            ));
        };
        let brief: Option<PlanBrief> = match d.plan_session_id {
            Some(id) => desk.session(id).await?,
            None => {
                // Started in the background; the id is written when the
                // first draft returns. After the grace period (or a
                // restart that lost the background start), look for it.
                let grace = TimeDelta::from_std(self.inner.config.planning_start_grace)
                    .unwrap_or(TimeDelta::minutes(30));
                if self.now() - d.created_at < grace {
                    return Ok(None);
                }
                let found = desk.sessions(d.company_id).await?.into_iter().find(|s| {
                    s.objective.trim() == d.title.trim()
                        && s.created_at >= d.created_at - TimeDelta::minutes(1)
                });
                match found {
                    Some(s) => {
                        self.inner
                            .store
                            .set_plan_session(d.id, s.id, self.now())
                            .await?;
                        Some(s)
                    }
                    None => {
                        return Ok(Some(
                            Assessment::report(
                                "not_started",
                                format!(
                                    "Planning \u{201c}{objective}\u{201d} at {company} never started. Ask me again if you still want it."
                                ),
                                Vec::new(),
                            )
                            .closing(DelegationOutcome::Failed),
                        ));
                    }
                }
            }
        };
        let Some(s) = brief else {
            return Ok(Some(
                Assessment::report(
                    "removed",
                    format!(
                        "The planning session for \u{201c}{objective}\u{201d} at {company} was removed, so I've stopped following it."
                    ),
                    Vec::new(),
                )
                .closing(DelegationOutcome::Removed),
            ));
        };
        let plan_link = Link::new(
            LinkKind::PlanSession,
            s.id,
            format!("Plan: {}", clip(&s.objective, 100)),
        );
        Ok(match s.status {
            SessionStatus::AwaitingApproval => Some(Assessment::report(
                format!("approval:{}", s.revisions),
                format!(
                    "{company}'s plan for \u{201c}{objective}\u{201d} is ready for your approval."
                ),
                vec![plan_link],
            )),
            SessionStatus::NeedsAnswers => Some(Assessment::report(
                format!("answers:{}", s.revisions),
                format!(
                    "{company}'s CEO has {} question{} before the plan for \u{201c}{objective}\u{201d} can be finished.",
                    s.open_questions,
                    if s.open_questions == 1 { "" } else { "s" }
                ),
                vec![plan_link],
            )),
            SessionStatus::Applied => {
                let mut links = vec![plan_link];
                if let Some(p) = s.project {
                    links.push(Link::new(LinkKind::Project, p, "Project"));
                }
                Some(
                    Assessment::report(
                        "applied",
                        format!(
                            "The plan for \u{201c}{objective}\u{201d} at {company} is approved and set up; the work has started."
                        ),
                        links,
                    )
                    .closing(DelegationOutcome::Applied),
                )
            }
            SessionStatus::Rejected => Some(
                Assessment::report(
                    "rejected",
                    format!(
                        "The plan for \u{201c}{objective}\u{201d} at {company} was rejected, so I've stopped following it."
                    ),
                    vec![plan_link],
                )
                .closing(DelegationOutcome::Rejected),
            ),
            SessionStatus::Failed => Some(Assessment::report(
                format!("failed:{}", ts(s.updated_at)),
                format!(
                    "Planning \u{201c}{objective}\u{201d} at {company} failed: {}. You can try again from the plan.",
                    clip(
                        s.failure_reason.as_deref().unwrap_or("no reason was recorded"),
                        600
                    )
                ),
                vec![plan_link],
            )),
            SessionStatus::Drafting | SessionStatus::Approved => None,
        })
    }
}

/// The plain-language report of finished work.
fn completed_body(d: &Delegation, company: &str, task: &Task) -> String {
    let result = task.result.as_ref();
    let report = result.and_then(|r| r.completion_report.as_ref());
    let summary = report
        .map(|c| c.summary.trim())
        .filter(|s| !s.is_empty())
        .or_else(|| result.map(|r| r.summary.trim()).filter(|s| !s.is_empty()))
        .map(|s| clip(s, 2_000));
    let mut body = match d.kind {
        DelegationKind::Question => format!(
            "{company} answered your question \u{201c}{}\u{201d}:\n\n{}",
            clip(&d.title, 120),
            summary.unwrap_or_else(|| {
                "They marked it done without writing an answer; open the task for details.".into()
            })
        ),
        _ => {
            let mut b = format!(
                "{company} finished \u{201c}{}\u{201d}.",
                clip(&d.title, 120)
            );
            if let Some(s) = summary {
                b.push_str(&format!("\n\n{s}"));
            }
            b
        }
    };
    if let Some(r) = report {
        if !r.what_changed.is_empty() {
            body.push_str("\n\nWhat changed:");
            for c in r.what_changed.iter().take(5) {
                body.push_str(&format!("\n- {}", clip(c, 200)));
            }
        }
        if !r.follow_ups.is_empty() {
            body.push_str("\n\nThey suggest following up on:");
            for f in r.follow_ups.iter().take(5) {
                body.push_str(&format!("\n- {}", clip(f, 200)));
            }
        }
    }
    if let Some(r) = result
        && !r.deliverables.is_empty()
    {
        let names: Vec<String> = r
            .deliverables
            .iter()
            .take(5)
            .map(|x| clip(&x.name, 80))
            .collect();
        body.push_str(&format!("\n\nDelivered: {}.", names.join(", ")));
    }
    body
}
