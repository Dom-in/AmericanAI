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

/// What kind of review outcome taught a lesson.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LessonSignal {
    /// The work was sent back with feedback: what was wrong.
    SentBack,
    /// The work was accepted with its acceptance criteria verified: what worked.
    Accepted,
    /// Several tasks failed in the same way.
    RepeatedFailure,
}

impl LessonSignal {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SentBack => "sent_back",
            Self::Accepted => "accepted",
            Self::RepeatedFailure => "repeated_failure",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::SentBack, Self::Accepted, Self::RepeatedFailure]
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
            note: new.note.clone().filter(|n| !n.trim().is_empty()),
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

    /// One lesson with its provenance; `None` if it does not exist or the
    /// memory is not a lesson.
    pub async fn lesson(&self, id: MemoryId) -> MemoryResult<Option<Lesson>> {
        let Some(m) = self.store.get(id).await? else {
            return Ok(None);
        };
        if m.kind != Kind::Lesson {
            return Ok(None);
        }
        Ok(self.with_occurrences(vec![m]).await?.pop())
    }

    /// Every live lesson of an employee, strongest first (most reviews, then
    /// corrective before accepted, then importance, then most recent).
    /// Does not record access.
    pub async fn lessons(&self, employee: EmployeeId) -> MemoryResult<Vec<Lesson>> {
        let scopes = [Scope::Employee(employee)];
        let kinds = [Kind::Lesson];
        let filter = Filter {
            scopes: &scopes,
            kinds: &kinds,
            tags: &[],
            include_superseded: false,
            include_expired: false,
            now: now(),
        };
        let memories = self.store.all(&filter).await?;
        let mut lessons = self.with_occurrences(memories).await?;
        lessons.sort_by(|a, b| {
            b.strength()
                .partial_cmp(&a.strength())
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.memory.id.cmp(&b.memory.id))
        });
        Ok(lessons)
    }

    /// The employee's lessons ranked for a piece of work: the ones relevant to
    /// `query` first (hybrid search over the employee's lessons only, with the
    /// context weights), then the employee's strongest other lessons, up to
    /// `limit` in all. Records an access for each lesson returned.
    pub async fn lessons_for(
        &self,
        employee: EmployeeId,
        query: &str,
        limit: usize,
    ) -> MemoryResult<Vec<RankedLesson>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let now = now();
        let q = Query::new(query, [Scope::Employee(employee)])
            .kinds([Kind::Lesson])
            .limit(limit.min(200));
        let hits = self
            .search_at(&q, self.config.context_weights, now)
            .await?
            .hits;
        let all = self.lessons(employee).await?;
        let by_id: HashMap<MemoryId, &Lesson> = all.iter().map(|l| (l.memory.id, l)).collect();
        let mut out: Vec<RankedLesson> = Vec::new();
        for hit in hits {
            if let Some(l) = by_id.get(&hit.memory.id) {
                out.push(RankedLesson {
                    lesson: (*l).clone(),
                    score: Some(hit.score),
                });
            }
        }
        for l in &all {
            if out.len() >= limit {
                break;
            }
            if !out.iter().any(|r| r.lesson.memory.id == l.memory.id) {
                out.push(RankedLesson {
                    lesson: l.clone(),
                    score: None,
                });
            }
        }
        out.truncate(limit);
        let ids: Vec<MemoryId> = out.iter().map(|r| r.lesson.memory.id).collect();
        self.store.record_access(&ids, now).await?;
        Ok(out)
    }

    /// Delete one of an employee's lessons (and its provenance). Returns
    /// false when `id` is not a lesson of that employee.
    pub async fn forget_lesson(&self, employee: EmployeeId, id: MemoryId) -> MemoryResult<bool> {
        match self.store.get(id).await? {
            Some(m) if m.kind == Kind::Lesson && m.scope == Scope::Employee(employee) => {
                self.forget(id).await
            }
            _ => Ok(false),
        }
    }

    /// Whether lessons are recorded for, and given to, this employee. On by default.
    pub async fn learning_enabled(&self, employee: EmployeeId) -> MemoryResult<bool> {
        Ok(self
            .store
            .learning_setting(employee)
            .await?
            .unwrap_or(DEFAULT_LEARNING_ENABLED))
    }

    /// Switch learning on or off for an employee. `changed_by` describes who
    /// did it (kept with the setting). Existing lessons are kept either way.
    pub async fn set_learning_enabled(
        &self,
        employee: EmployeeId,
        enabled: bool,
        changed_by: &str,
    ) -> MemoryResult<()> {
        if changed_by.trim().is_empty() {
            return Err(MemoryError::Invalid(
                "say who changed the learning setting".into(),
            ));
        }
        self.store
            .set_learning_setting(employee, enabled, changed_by.trim(), now())
            .await?;
        Ok(())
    }

    async fn with_occurrences(&self, memories: Vec<Memory>) -> MemoryResult<Vec<Lesson>> {
        let ids: Vec<MemoryId> = memories.iter().map(|m| m.id).collect();
        let mut by_memory: HashMap<MemoryId, Vec<LessonOccurrence>> = HashMap::new();
        for (id, o) in self.store.lesson_occurrences(&ids).await? {
            by_memory.entry(id).or_default().push(o);
        }
        Ok(memories
            .into_iter()
            .filter_map(|m| {
                let occ = by_memory.remove(&m.id).unwrap_or_default();
                Lesson::assemble(m, occ)
            })
            .collect())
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
