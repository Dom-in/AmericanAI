//! Lessons: what an employee learned from the review of its work.
//!
//! A lesson is a memory of the reserved kind [`Kind::Lesson`] in the
//! employee's own scope. It is written only through
//! [`MemoryService::record_lesson`], which the application calls on behalf of
//! whoever reviewed the work (the owner, the responsible manager or the
//! system): the generic [`MemoryService::remember`] - the path behind the
//! employees' `memory.remember` tool - refuses the kind, so an employee can
//! never author its own lessons.
//!
//! Every review that teaches a lesson is kept as a [`LessonOccurrence`]
//! (task, reviewer, signal, the reviewer's words, time). Recording a lesson
//! goes through the same de-duplication as any memory: a near-identical lesson
//! is reinforced (one more occurrence, a little more importance) instead of
//! being stored twice. Each employee keeps at most a fixed number of lessons;
//! the weakest are dropped first.
//!
//! Schema: `aai-storage/migrations/0025_learning.sql`.

use crate::error::{MemoryError, MemoryResult};
use crate::model::{Kind, Memory, MemoryId, NewMemory, Scope, Source};
use crate::search::Query;
use crate::service::{MemoryService, RememberOutcome, check_unit, now};
use crate::store::Filter;
use aai_core::id::{EmployeeId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

mod queries;

/// What kind of review outcome taught a lesson.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LessonSignal {
    /// The work was sent back with feedback: what was wrong.
    SentBack,
    /// The work was accepted with its acceptance criteria verified: what worked.
    Accepted,
    /// Several tasks failed in the same way (recorded up to v0.1.2).
    RepeatedFailure,
    /// The work failed or stopped, and the records show the likely cause.
    Failure,
    /// The owner corrected finished work in the chat and had it remembered.
    Corrected,
}

impl LessonSignal {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SentBack => "sent_back",
            Self::Accepted => "accepted",
            Self::RepeatedFailure => "repeated_failure",
            Self::Failure => "failure",
            Self::Corrected => "corrected",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::SentBack,
            Self::Accepted,
            Self::RepeatedFailure,
            Self::Failure,
            Self::Corrected,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }

    /// Whether the lesson says what to avoid (as opposed to what worked).
    pub fn is_corrective(&self) -> bool {
        !matches!(self, Self::Accepted)
    }
}

impl fmt::Display for LessonSignal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Who reviewed the work a lesson came from. Never the employee who did it:
/// the caller (the workforce layer) checks that before recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum LessonReviewer {
    Owner,
    System,
    /// A reviewing employee (the task's responsible manager).
    Employee(EmployeeId),
}

impl LessonReviewer {
    fn label(&self) -> String {
        match self {
            Self::Owner => "owner".into(),
            Self::System => "system".into(),
            Self::Employee(e) => format!("employee {e}"),
        }
    }
}

/// One review that taught (or re-taught) a lesson.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LessonOccurrence {
    pub signal: LessonSignal,
    pub task: Option<TaskId>,
    /// Identifies the reviewed decision within the task (the workforce layer
    /// uses the status-history sequence number).
    pub decision_ref: Option<String>,
    pub reviewer: LessonReviewer,
    /// The reviewer's words, when there were any.
    pub note: Option<String>,
    pub recorded_at: DateTime<Utc>,
}

/// A lesson with its provenance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lesson {
    pub memory: Memory,
    pub employee: EmployeeId,
    /// How many reviews taught it (at least 1; lessons imported without
    /// their provenance count once).
    pub count: u32,
    /// The signal of the most recent review that taught it.
    pub signal: LessonSignal,
    /// Oldest first.
    pub occurrences: Vec<LessonOccurrence>,
    pub first_recorded_at: DateTime<Utc>,
    pub last_recorded_at: DateTime<Utc>,
}

impl Lesson {
    fn assemble(memory: Memory, occurrences: Vec<LessonOccurrence>) -> Option<Self> {
        let Scope::Employee(employee) = memory.scope else {
            return None;
        };
        let signal = occurrences
            .last()
            .map(|o| o.signal)
            .unwrap_or(LessonSignal::SentBack);
        let first = occurrences
            .first()
            .map_or(memory.created_at, |o| o.recorded_at);
        let last = occurrences
            .last()
            .map_or(memory.updated_at, |o| o.recorded_at);
        Some(Self {
            count: (occurrences.len() as u32).max(1),
            employee,
            signal,
            occurrences,
            first_recorded_at: first,
            last_recorded_at: last,
            memory,
        })
    }

    /// Ordering key for keeping lessons under the cap: more reviews, then
    /// corrective over accepted, then importance, then recency.
    fn strength(&self) -> (u32, bool, f32, DateTime<Utc>) {
        (
            self.count,
            self.signal.is_corrective(),
            self.memory.importance,
            self.last_recorded_at,
        )
    }
}

/// Input to [`MemoryService::record_lesson`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewLesson {
    /// Whose lesson it is: stored in this employee's scope only.
    pub employee: EmployeeId,
    pub signal: LessonSignal,
    /// May be empty: derived from the content.
    pub title: String,
    /// The lesson itself, self-contained.
    pub content: String,
    pub task: Option<TaskId>,
    pub decision_ref: Option<String>,
    pub reviewer: LessonReviewer,
    pub note: Option<String>,
    pub importance: f32,
    pub tags: Vec<String>,
}

/// What [`MemoryService::record_lesson`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LessonOutcome {
    /// A new lesson was stored.
    Created,
    /// A near-identical lesson existed: it gained an occurrence (and, if the
    /// new words added information, was extended).
    Reinforced,
    /// This review decision had already been recorded; nothing changed.
    AlreadyRecorded,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LessonRecord {
    pub outcome: LessonOutcome,
    pub lesson: Lesson,
    /// Lessons dropped to stay within the per-employee cap.
    pub evicted: Vec<MemoryId>,
}

/// One lesson found for a piece of work, with its retrieval score (`None`
/// when it was added as one of the employee's strongest lessons rather than
/// found relevant to the query).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankedLesson {
    pub lesson: Lesson,
    pub score: Option<f32>,
}

/// Learning is on unless switched off.
const DEFAULT_LEARNING_ENABLED: bool = true;

impl MemoryService {
    /// Record a lesson for `new.employee` from a reviewed piece of work.
    ///
    /// Refused content (secrets, chatter, oversized text) is refused exactly
    /// as by [`MemoryService::remember`]. A near-identical lesson of the same
    /// employee is reinforced instead of duplicated. Afterwards the employee
    /// keeps at most `max_per_employee` lessons (minimum 1): the weakest
    /// others are deleted and listed in [`LessonRecord::evicted`].
    pub async fn record_lesson(
        &self,
        new: NewLesson,
        max_per_employee: usize,
    ) -> MemoryResult<LessonRecord> {
        check_unit("importance", new.importance)?;
        if let (Some(task), Some(decision)) = (new.task, new.decision_ref.as_deref())
            && let Some(id) = self
                .store
                .lesson_for_decision(new.employee, task, decision, new.signal)
                .await?
            && let Some(lesson) = self.lesson(id).await?
        {
            return Ok(LessonRecord {
                outcome: LessonOutcome::AlreadyRecorded,
                lesson,
                evicted: Vec::new(),
            });
        }

        let source = match new.task {
            Some(t) => Source::task(t),
            None => Source::user(format!("review by the {}", new.reviewer.label())),
        };
        let source = match new.note.as_deref().map(str::trim) {
            Some(n) if !n.is_empty() => source.with_quote(n),
            _ => source,
        };
        let mut tags = new.tags.clone();
        tags.push("lesson".into());
        tags.push(new.signal.as_str().into());
        let mut memory = NewMemory::new(
            Scope::Employee(new.employee),
            Kind::Lesson,
            new.content.clone(),
            source,
        )
        .title(new.title.clone())
        .tags(tags)
        .importance(new.importance)
        .confidence(0.9);
        if let LessonReviewer::Employee(e) = new.reviewer {
            memory = memory.created_by(e);
        }
        let stored = self.remember_unchecked(memory).await?;
        let outcome = if matches!(stored, RememberOutcome::Created { .. }) {
            LessonOutcome::Created
        } else {
            LessonOutcome::Reinforced
        };
        let id = stored.memory().id;
        let occurrence = LessonOccurrence {
            signal: new.signal,
            task: new.task,
            decision_ref: new.decision_ref.clone(),
            reviewer: new.reviewer,
            note: new
                .note
                .as_deref()
                .filter(|n| !n.trim().is_empty())
                .map(crate::policy::redact_probable),
            recorded_at: now(),
        };
        self.store
            .insert_lesson_occurrence(id, new.employee, &occurrence)
            .await?;

        let evicted = self
            .enforce_lesson_cap(new.employee, id, max_per_employee.max(1))
            .await?;
        let lesson = self
            .lesson(id)
            .await?
            .ok_or_else(|| MemoryError::NotFound(id.to_string()))?;
        Ok(LessonRecord {
            outcome,
            lesson,
            evicted,
        })
    }

    /// Add an occurrence to a lesson the employee already has: the same
    /// problem came up again. Returns false when `id` is not one of the
    /// employee's lessons or the decision was already counted.
    pub async fn reinforce_lesson(
        &self,
        employee: EmployeeId,
        id: MemoryId,
        occurrence: LessonOccurrence,
    ) -> MemoryResult<bool> {
        match self.store.get(id).await? {
            Some(m) if m.kind == Kind::Lesson && m.scope == Scope::Employee(employee) => Ok(self
                .store
                .insert_lesson_occurrence(id, employee, &occurrence)
                .await?),
            _ => Ok(false),
        }
    }

    async fn enforce_lesson_cap(
        &self,
        employee: EmployeeId,
        keep: MemoryId,
        cap: usize,
    ) -> MemoryResult<Vec<MemoryId>> {
        let lessons = self.lessons(employee).await?;
        if lessons.len() <= cap {
            return Ok(Vec::new());
        }
        let excess = lessons.len() - cap;
        // `lessons` is strongest first: drop from the end, sparing `keep`.
        let victims: Vec<MemoryId> = lessons
            .iter()
            .rev()
            .map(|l| l.memory.id)
            .filter(|id| *id != keep)
            .take(excess)
            .collect();
        for id in &victims {
            self.forget(*id).await?;
        }
        Ok(victims)
    }
}
