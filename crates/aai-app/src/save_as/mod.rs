//! "Save as…": a conversation or a task written out as a file.
//!
//! [`AppCore::conversation_transcript`] and [`AppCore::task_transcript`]
//! gather what the signed-in person may read, through the same checks the
//! screens use: a conversation is that person's own, read as
//! `employee.message` ([`AppCore::team_chat_page`]); a task is read as
//! `task.view` and the files its runs changed as `run.view`. A refusal is
//! an error, audited by the security service, and nothing is written.
//!
//! [`render`] turns a [`Transcript`] into Markdown or a self-contained HTML
//! page. Every text goes through [`aai_security::redact`] first, the same
//! secret scrubbing the audit trail uses. The HTML escapes all content and
//! loads nothing: no script, no remote resource.
//!
//! Cost is shown only where it is known. Requests with no known price make
//! it a lower bound ("at least"); answers from an agent app, or no recorded
//! request at all, make it "unknown". Nothing is estimated here.

mod render;

pub(crate) use render::md_inline;
pub use render::{SaveFile, render};

use crate::AppCore;
use crate::rewind::undo_err;
use crate::team_chat::{ReplyPath, ReplyView};
use aai_analytics::AnalyticsService;
use aai_comms::{Page, Participant};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

/// Messages or steps kept at most; older ones are left out and the file says so.
pub const MAX_ENTRIES: usize = 5_000;
/// Messages read per page while gathering a conversation.
const PAGE: u32 = 500;

/// Markdown or a web page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveFormat {
    Markdown,
    Html,
}

impl SaveFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Html => "html",
        }
    }
}

/// What was saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptKind {
    Conversation,
    Task,
}

/// One message or step, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub at: DateTime<Utc>,
    /// Who wrote it or did it, when the record says.
    pub who: Option<String>,
    pub text: String,
}

/// What it cost, only as far as it is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Cost {
    /// Nothing recorded, or answers whose price is not known.
    Unknown,
    /// Every request had a known price.
    Known { usd: f64 },
    /// Some requests had no known price: the real figure is higher.
    AtLeast { usd: f64 },
}

impl Cost {
    /// Both together. Anything unknown makes the total a lower bound at most.
    pub fn and(self, other: Cost) -> Cost {
        use Cost::*;
        match (self, other) {
            (Known { usd: a }, Known { usd: b }) => Known { usd: a + b },
            (Unknown, Unknown) => Unknown,
            (Known { usd: a } | AtLeast { usd: a }, Unknown)
            | (Unknown, Known { usd: a } | AtLeast { usd: a }) => {
                if a > 0.0 {
                    AtLeast { usd: a }
                } else {
                    Unknown
                }
            }
            (Known { usd: a } | AtLeast { usd: a }, Known { usd: b } | AtLeast { usd: b }) => {
                AtLeast { usd: a + b }
            }
        }
    }

    /// A task's recorded spend.
    pub fn of_spend(spend: &aai_analytics::task_cost::TaskSpend) -> Cost {
        if spend.requests == 0 {
            Cost::Unknown
        } else if spend.cost_complete() {
            Cost::Known {
                usd: spend.known_cost_usd,
            }
        } else if spend.known_cost_usd > 0.0 {
            Cost::AtLeast {
                usd: spend.known_cost_usd,
            }
        } else {
            Cost::Unknown
        }
    }
}

/// Everything a saved file holds, before redaction.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Transcript {
    pub kind: TranscriptKind,
    pub title: String,
    pub company_id: CompanyId,
    pub company: String,
    pub participants: Vec<String>,
    pub entries: Vec<Entry>,
    /// Older messages or steps beyond [`MAX_ENTRIES`] were left out.
    pub older_left_out: bool,
    pub result: Option<String>,
    /// Names only, sorted, without duplicates.
    pub files: Vec<String>,
    /// `false` when some of the work kept no record of its files (an agent
    /// app's answers): the list may then be incomplete.
    pub files_known: bool,
    pub cost: Cost,
}

/// The words of the file, in the app's language, from the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct SaveLabels {
    /// BCP 47 tag of the app language, for the page's `lang`.
    pub language: String,
    pub conversation: String,
    pub task: String,
    pub saved: String,
    pub company: String,
    pub participants: String,
    pub messages: String,
    pub steps: String,
    pub result: String,
    pub no_result: String,
    pub files: String,
    pub no_files: String,
    pub files_incomplete: String,
    pub cost: String,
    pub unknown: String,
    pub at_least: String,
    pub owner: String,
    pub system: String,
    pub older_left_out: String,
    pub redacted_note: String,
}

/// Longest label accepted.
const MAX_LABEL: usize = 300;

impl SaveLabels {
    /// Short, single-line text and a plain language tag.
    pub fn check(&self) -> CoreResult<()> {
        let lang_ok = (2..=16).contains(&self.language.len())
            && self
                .language
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !lang_ok {
            return Err(CoreError::Invalid("not a language tag".into()));
        }
        let all = [
            &self.conversation,
            &self.task,
            &self.saved,
            &self.company,
            &self.participants,
            &self.messages,
            &self.steps,
            &self.result,
            &self.no_result,
            &self.files,
            &self.no_files,
            &self.files_incomplete,
            &self.cost,
            &self.unknown,
            &self.at_least,
            &self.owner,
            &self.system,
            &self.older_left_out,
            &self.redacted_note,
        ];
        if all
            .iter()
            .any(|l| l.chars().count() > MAX_LABEL || l.contains(['\n', '\r']))
        {
            return Err(CoreError::Invalid(
                "a label is too long or has a line break".into(),
            ));
        }
        Ok(())
    }
}

impl AppCore {
    /// The signed-in person's own conversation with `employee`, for saving.
    /// Refused, and audited, where they may not message that employee.
    pub async fn conversation_transcript(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        labels: &SaveLabels,
    ) -> CoreResult<Transcript> {
        let mut page = self
            .team_chat_page(actor, employee, Page::latest(PAGE))
            .await?;
        let mut messages = std::mem::take(&mut page.messages);
        let mut replies = std::mem::take(&mut page.replies);
        let mut has_more = page.has_more;
        while has_more && messages.len() < MAX_ENTRIES {
            let Some(oldest) = messages.first().map(|m| m.id) else {
                break;
            };
            let older = Page {
                before: Some(oldest),
                after: None,
                limit: PAGE,
            };
            let mut next = self.team_chat_page(actor, employee, older).await?;
            has_more = next.has_more;
            next.messages.append(&mut messages);
            messages = next.messages;
            replies.append(&mut next.replies);
        }
        // A reply still under way comes with every page.
        let mut seen = std::collections::HashSet::new();
        replies.retain(|r| seen.insert(r.id.clone()));
        let older_left_out = has_more || messages.len() > MAX_ENTRIES;
        if messages.len() > MAX_ENTRIES {
            messages.drain(..messages.len() - MAX_ENTRIES);
        }

        let other = self.org.get_employee(employee).await?;
        let company = self.org.get_company(other.company_id).await?;
        let me = match actor.human() {
            Some(person) => self.security.own_name(person).await?,
            None => labels.owner.clone(),
        };
        let them = format!("{} ({})", other.name, other.title);
        let mut names: HashMap<EmployeeId, String> = HashMap::from([(employee, them.clone())]);
        let mut participants = vec![me.clone(), them];
        let mut entries = Vec::with_capacity(messages.len());
        for m in messages {
            let who = match m.author {
                Participant::Owner | Participant::Person(_) => me.clone(),
                Participant::System => labels.system.clone(),
                Participant::Employee(id) => match names.get(&id) {
                    Some(n) => n.clone(),
                    None => {
                        let e = self.org.get_employee(id).await?;
                        let n = format!("{} ({})", e.name, e.title);
                        names.insert(id, n.clone());
                        n
                    }
                },
            };
            if !participants.contains(&who) {
                participants.push(who.clone());
            }
            entries.push(Entry {
                at: m.created_at,
                who: Some(who),
                text: m.body,
            });
        }

        let (files, files_known) = self.reply_files(actor, &replies).await?;
        Ok(Transcript {
            kind: TranscriptKind::Conversation,
            title: other.name,
            company_id: company.id,
            company: company.name,
            participants,
            entries,
            older_left_out,
            result: None,
            files,
            files_known,
            cost: self.replies_cost(&replies).await?,
        })
    }

    /// A task with its history, result, changed files and recorded cost, for
    /// saving. Refused, and audited, where `actor` may not view the task or
    /// its runs.
    pub async fn task_transcript(
        &self,
        actor: &Actor,
        task_id: TaskId,
        labels: &SaveLabels,
    ) -> CoreResult<Transcript> {
        let view = self.task_view_for(actor, task_id).await?;
        let task = &view.detail.task;
        let mut names: HashMap<EmployeeId, String> = HashMap::new();
        let mut participants = Vec::new();
        let mut add = |id: EmployeeId, name: &str, title: &str| {
            let label = format!("{name} ({title})");
            names.entry(id).or_insert_with(|| label.clone());
            if !participants.contains(&label) {
                participants.push(label);
            }
        };
        if let Some(a) = &view.assignee {
            add(a.id, &a.name, &a.title);
        }
        for run in &view.runs {
            add(run.employee_id, &run.employee_name, &run.employee_title);
        }

        let mut entries = Vec::with_capacity(view.timeline.len());
        for step in &view.timeline {
            let who = match step.actor {
                None => None,
                Some(aai_tasks::Actor::Owner) => Some(labels.owner.clone()),
                Some(aai_tasks::Actor::System) => Some(labels.system.clone()),
                Some(aai_tasks::Actor::Employee(id)) => match names.get(&id) {
                    Some(n) => Some(n.clone()),
                    None => {
                        let e = self.org.get_employee(id).await?;
                        let n = format!("{} ({})", e.name, e.title);
                        names.insert(id, n.clone());
                        Some(n)
                    }
                },
            };
            entries.push(Entry {
                at: step.at,
                who,
                text: step.summary.clone(),
            });
        }
        let older_left_out = entries.len() > MAX_ENTRIES;
        if older_left_out {
            entries.drain(..entries.len() - MAX_ENTRIES);
        }

        let result = task.result.as_ref().map(|r| {
            let mut text = r.summary.trim().to_string();
            if let Some(f) = &r.failure {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(f.message.trim());
            }
            text
        });
        let runs: Vec<(RunId, EmployeeId)> =
            view.runs.iter().map(|r| (r.id, r.employee_id)).collect();
        let files = self.run_files(actor, &runs).await?;
        let spend = AnalyticsService::new(self.db.clone())
            .task_spend(task_id)
            .await?;
        Ok(Transcript {
            kind: TranscriptKind::Task,
            title: task.title.clone(),
            company_id: task.company,
            company: view.company_name.clone(),
            participants,
            entries,
            older_left_out,
            result: result.filter(|r| !r.is_empty()),
            files,
            files_known: true,
            cost: Cost::of_spend(&spend),
        })
    }

    /// Names of the files the runs changed, each run read as `run.view`.
    async fn run_files(
        &self,
        actor: &Actor,
        runs: &[(RunId, EmployeeId)],
    ) -> CoreResult<Vec<String>> {
        let mut files = BTreeSet::new();
        for &(run, employee) in runs {
            self.require_run(actor, Action::RunView, run, employee)
                .await?;
            for f in self.undo.files(run).await.map_err(undo_err)? {
                files.insert(f.rel_path);
            }
        }
        Ok(files.into_iter().collect())
    }

    /// The files an answer's runs changed. An agent app's answers keep no
    /// such record, so the list is then not known to be complete.
    async fn reply_files(
        &self,
        actor: &Actor,
        replies: &[ReplyView],
    ) -> CoreResult<(Vec<String>, bool)> {
        let mut runs = Vec::new();
        let mut known = true;
        for r in replies {
            match (r.path, r.run_id) {
                (ReplyPath::Engine, Some(run)) => {
                    let employee = self.engine.store().get(run).await?.employee_id;
                    if !runs.iter().any(|(id, _)| *id == run) {
                        runs.push((run, employee));
                    }
                }
                (ReplyPath::Engine, None) => {}
                (ReplyPath::Cli, _) => known = false,
            }
        }
        Ok((self.run_files(actor, &runs).await?, known))
    }

    /// What the answers cost, as recorded for their tasks. An agent app's
    /// answer has no billed cost on record, so it makes the total unknown
    /// or a lower bound.
    async fn replies_cost(&self, replies: &[ReplyView]) -> CoreResult<Cost> {
        let analytics = AnalyticsService::new(self.db.clone());
        let mut tasks = BTreeSet::new();
        let mut cost: Option<Cost> = None;
        let mut combine = |c: Cost| cost = Some(cost.map_or(c, |all| all.and(c)));
        for r in replies {
            match (r.path, r.task_id) {
                (ReplyPath::Engine, Some(task)) => {
                    if tasks.insert(task) {
                        combine(Cost::of_spend(&analytics.task_spend(task).await?));
                    }
                }
                _ => combine(Cost::Unknown),
            }
        }
        Ok(cost.unwrap_or(Cost::Unknown))
    }
}

#[cfg(test)]
mod tests;
