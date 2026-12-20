//! Steer a running employee: the owner sends a note to a run in progress,
//! and the run reads it at its next step boundary as an owner message
//! (aai-runtime `deliver_notes`). A note sent while no run of the task is
//! working waits for the next run of that task.
//!
//! Sending a note is authorised as `run.note` (a signed-in person, role and
//! company scope; refusals are audited by the security service) and every
//! note sent is audited as `run.note` with its text. From a paired phone
//! the permission check refuses it for now: phone notes are a follow-up.
//!
//! A note is guidance only. It never changes the employee's grants, budget,
//! approvals or plan gate: those are decided by the tool layer and the
//! budget gate outside the model, from stored settings, never from the
//! conversation.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::id::{CompanyId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_runtime::{NewNote, NoteChannel, NoteStatus, OwnerNote, Run};
use aai_security::{Action, Actor, Resource};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, Deserialize)]
pub struct NoteRequest {
    /// The run the note is for. With a task, any later run of the task may
    /// take the note if this one ends first.
    #[serde(default)]
    pub run_id: Option<RunId>,
    /// The task the note is for, when no run is named.
    #[serde(default)]
    pub task_id: Option<TaskId>,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteState {
    /// Waiting for a step boundary, or for the next run of the task.
    Queued,
    /// In a run's transcript.
    Delivered,
    /// It will not be read: its run ended and there is no task to carry it.
    NotDelivered,
}

/// When a note will be read, as far as can be said when it is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteReach {
    /// A run is working: at its next step.
    NextStep,
    /// No run is working now: when the next run of the task starts.
    NextRun,
    /// The employee works through an external agent CLI, which takes no
    /// input mid-run: at the next run.
    CliNextRun,
}

#[derive(Debug, Clone, Serialize)]
pub struct NoteView {
    #[serde(flatten)]
    pub note: OwnerNote,
    pub state: NoteState,
    /// Where the note stands in the transcript of the run being viewed.
    pub transcript_index: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SentNote {
    pub note: NoteView,
    pub reach: NoteReach,
}

impl AppCore {
    /// Send a note as `actor`, a person allowed `run.note` in the company of
    /// the run or task. Audited as `run.note`.
    pub async fn send_note(&self, actor: &Actor, req: NoteRequest) -> CoreResult<SentNote> {
        let (run, task_id) = match req.run_id {
            Some(id) => {
                let run = self.engine.store().get(id).await?;
                if let Some(t) = req.task_id
                    && run.task_id != Some(t)
                {
                    return Err(CoreError::Invalid(
                        "the run does not belong to that task".into(),
                    ));
                }
                let task = run.task_id;
                (Some(run), task)
            }
            None => (None, req.task_id),
        };
        let company = self.note_company(run.as_ref(), task_id).await?;
        let resource = Resource::Run {
            company,
            run: run.as_ref().map(|r| r.id),
        };
        self.security
            .require(actor, Action::RunNote, &resource)
            .await?;
        let Some(person) = actor.human() else {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can send a note".into(),
            ));
        };
        if run.is_none() && task_id.is_none() {
            return Err(CoreError::Invalid("a note needs a task or a run".into()));
        }
        if let Some(r) = &run
            && r.task_id.is_none()
            && r.status.is_terminal()
        {
            return Err(CoreError::Conflict(
                "this run has ended and has no task to carry the note to a next run".into(),
            ));
        }
        if let Some(t) = task_id
            && let Ok(task) = self.tasks.get_task(t).await
            && task.status.is_terminal()
        {
            return Err(CoreError::Conflict(format!(
                "the task is already {}; reopen it to send a note",
                task.status
            )));
        }

        let note = self
            .engine
            .store()
            .add_note(&NewNote {
                task_id,
                run_id: run.as_ref().map(|r| r.id),
                body: req.body,
                sent_by: format!("user {}", person.user_id()),
                sender: self.person_label(actor).await?,
                channel: NoteChannel::Desk,
            })
            .await?;
        let reach = self.note_reach(run.as_ref(), task_id).await?;
        let mut change = ChangeRecord::new(Action::RunNote.as_str(), "run")
            .id(note.run_id.map(|r| r.to_string()).unwrap_or_default())
            .details(json!({
                "note_id": note.id,
                "task_id": note.task_id,
                "run_id": note.run_id,
                "channel": note.channel,
                "body": note.body,
                "reach": reach,
            }));
        if let Some(c) = company {
            change = change.company(c);
        }
        self.record_change(actor, change).await;
        Ok(SentNote {
            note: NoteView {
                note,
                state: NoteState::Queued,
                transcript_index: None,
            },
            reach,
        })
    }

    /// The notes a run read and those still waiting that it may take.
    pub async fn run_notes(&self, actor: &Actor, run_id: RunId) -> CoreResult<Vec<NoteView>> {
        self.require_run_view(actor, run_id).await?;
        let store = self.engine.store();
        let run = store.get(run_id).await?;
        let mut out = Vec::new();
        for note in store.run_notes(&run).await? {
            let transcript_index = match (note.delivered_run_id, note.delivered_seq) {
                (Some(r), Some(seq)) if r == run.id => store.transcript_index(r, seq).await?,
                _ => None,
            };
            let state = note_state(&note, Some(&run));
            out.push(NoteView {
                note,
                state,
                transcript_index,
            });
        }
        Ok(out)
    }

    /// Every note of a task, oldest first.
    pub async fn task_notes(&self, actor: &Actor, task_id: TaskId) -> CoreResult<Vec<NoteView>> {
        self.require_task_view(actor, task_id).await?;
        Ok(self
            .engine
            .store()
            .task_notes(task_id)
            .await?
            .into_iter()
            .map(|note| NoteView {
                state: note_state(&note, None),
                note,
                transcript_index: None,
            })
            .collect())
    }

    async fn note_company(
        &self,
        run: Option<&Run>,
        task: Option<TaskId>,
    ) -> CoreResult<Option<CompanyId>> {
        if let Some(r) = run {
            return self.run_company(r.id, r.employee_id).await;
        }
        match task {
            Some(t) => Ok(Some(self.tasks.get_task(t).await?.company)),
            None => Ok(None),
        }
    }

    async fn note_reach(&self, run: Option<&Run>, task: Option<TaskId>) -> CoreResult<NoteReach> {
        let employee = match (run, task) {
            (Some(r), _) => Some(r.employee_id),
            (None, Some(t)) => self.tasks.get_task(t).await?.assignee,
            (None, None) => None,
        };
        if let Some(e) = employee
            && crate::ext_agents::staffed_on(&self.db, e).await?.is_some()
        {
            return Ok(NoteReach::CliNextRun);
        }
        let working = match (run, task) {
            (_, Some(t)) => self.is_task_running(t),
            (Some(r), None) => self.engine.is_executing(r.id),
            (None, None) => false,
        };
        Ok(if working {
            NoteReach::NextStep
        } else {
            NoteReach::NextRun
        })
    }
}

fn note_state(note: &OwnerNote, run: Option<&Run>) -> NoteState {
    match note.status {
        NoteStatus::Delivered => NoteState::Delivered,
        NoteStatus::Queued
            if note.task_id.is_none() && run.is_some_and(|r| r.status.is_terminal()) =>
        {
            NoteState::NotDelivered
        }
        NoteStatus::Queued => NoteState::Queued,
    }
}
