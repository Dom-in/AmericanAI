//! What the owner decides about what was learned: keep, change, forget, undo,
//! erase. The application's own layer authorises and audits each one; here
//! an employee is refused whoever calls.

use super::model::{LearnedAction, LearnedId, LearnedItem, LearnedKind, LearnedState, undoable};
use super::store::{InUse, Step};
use crate::learning::{LessonRecorder, require_owner};
use aai_core::id::EmployeeId;
use aai_core::{CoreError, CoreResult};
use aai_memory::{LessonOutcome, LessonReviewer, LessonSignal, MemoryId, MemoryPatch, NewLesson};
use aai_tasks::Actor;
use serde_json::json;

/// The longest text the owner can give a lesson: it goes into later runs.
pub const LESSON_MAX_CHARS: usize = 1_500;

impl LessonRecorder {
    /// Keep it whatever the numbers say. For advice: the owner did it, and
    /// work from here on shows whether it helped.
    pub async fn keep_learned(&self, by: Actor, item: LearnedId) -> CoreResult<()> {
        require_owner(by, "decide what is kept")?;
        let item = self.improve.item(item).await?;
        if !item.state.in_use() {
            return Err(CoreError::Conflict(
                "it is out of use; put it back first".into(),
            ));
        }
        let kept = InUse {
            state: LearnedState::Kept,
            decided_by_owner: true,
            memory: item.memory_id,
            restart_count: item.kind == LearnedKind::Advice,
        };
        let step = Step::owner(
            LearnedAction::Kept,
            json!({ "from": item.state, "by_owner": item.decided_by_owner }),
        );
        self.improve.set_in_use(&item, &kept, &step).await
    }

    /// Stop using it. It can be put back; deleting a lesson for good is on
    /// the employee's page.
    pub async fn forget_learned(&self, by: Actor, item: LearnedId) -> CoreResult<()> {
        require_owner(by, "decide what is forgotten")?;
        let item = self.improve.item(item).await?;
        if !item.state.in_use() {
            return Err(CoreError::Conflict("it is already out of use".into()));
        }
        self.improve
            .set_aside(
                &item,
                LearnedState::Forgotten,
                true,
                LearnedAction::Forgotten,
                None,
            )
            .await
    }

    /// Give a lesson the owner's own words. Later work counts from here.
    pub async fn change_learned(&self, by: Actor, item: LearnedId, text: &str) -> CoreResult<()> {
        require_owner(by, "change a lesson")?;
        let text = text.trim();
        if text.is_empty() || text.chars().count() > LESSON_MAX_CHARS {
            return Err(CoreError::Invalid(format!(
                "a lesson has 1 to {LESSON_MAX_CHARS} characters; use Forget to stop using it"
            )));
        }
        let item = self.improve.item(item).await?;
        let Some(memory) = item.memory_id else {
            return Err(CoreError::Conflict(
                "only a lesson in use can be changed".into(),
            ));
        };
        self.write_text(memory, text).await?;
        let step = Step::owner(
            LearnedAction::Changed,
            json!({ "text": item.text, "edited": item.edited }),
        );
        self.improve.text_changed(item.id, true, &step).await
    }

    /// Take the latest step back.
    pub async fn undo_learned(&self, by: Actor, item: LearnedId) -> CoreResult<()> {
        require_owner(by, "undo a change to what was learned")?;
        let item = self.improve.item(item).await?;
        let Some(last) = undoable(&item.history) else {
            return Err(CoreError::Conflict("there is nothing to undo".into()));
        };
        let step = Step::owner(LearnedAction::Undone, json!({ "undone": last.action }));
        let was = InUse {
            state: if last.detail["from"] == json!(LearnedState::Kept) {
                LearnedState::Kept
            } else {
                LearnedState::Trying
            },
            decided_by_owner: last.detail["by_owner"].as_bool().unwrap_or(false),
            memory: item.memory_id,
            restart_count: false,
        };
        match last.action {
            LearnedAction::Changed => {
                let (Some(memory), Some(text)) = (item.memory_id, last.detail["text"].as_str())
                else {
                    return Err(CoreError::Conflict("the earlier text is gone".into()));
                };
                self.write_text(memory, text).await?;
                let edited = last.detail["edited"].as_bool().unwrap_or(false);
                self.improve.text_changed(item.id, edited, &step).await
            }
            LearnedAction::Kept => self.improve.set_in_use(&item, &was, &step).await,
            LearnedAction::Forgotten => {
                let memory = self.write_again(&item).await?;
                let to = InUse { memory, ..was };
                self.improve.set_in_use(&item, &to, &step).await
            }
            // The application took it out of use; the owner wants it anyway.
            LearnedAction::DidNotHelp | LearnedAction::MadeRoom => {
                let to = InUse {
                    state: LearnedState::Kept,
                    decided_by_owner: true,
                    memory: self.write_again(&item).await?,
                    restart_count: true,
                };
                self.improve.set_in_use(&item, &to, &step).await
            }
            LearnedAction::Learned
            | LearnedAction::CameUpAgain
            | LearnedAction::Helped
            | LearnedAction::Shared
            | LearnedAction::Undone => Err(CoreError::Conflict("there is nothing to undo".into())),
        }
    }

    /// Erase everything learned about an employee, with its history.
    pub async fn erase_learned(&self, by: Actor, employee: EmployeeId) -> CoreResult<()> {
        require_owner(by, "erase what was learned")?;
        self.improve.erase(employee).await
    }

    async fn write_text(&self, memory: MemoryId, text: &str) -> CoreResult<()> {
        let patch = MemoryPatch {
            content: Some(text.to_string()),
            ..Default::default()
        };
        self.memory.update(memory, patch).await?;
        Ok(())
    }

    /// The lesson's memory again, from the text kept with the item. Advice
    /// has none.
    async fn write_again(&self, item: &LearnedItem) -> CoreResult<Option<MemoryId>> {
        if item.kind == LearnedKind::Advice {
            return Ok(None);
        }
        let new = NewLesson {
            employee: item.employee_id,
            signal: LessonSignal::parse(&item.rule).unwrap_or(LessonSignal::Failure),
            title: item.title.clone(),
            content: item.text.clone(),
            task: item.task_id,
            decision_ref: None,
            reviewer: LessonReviewer::Owner,
            note: None,
            importance: self.config().failure_importance,
            tags: Vec::new(),
        };
        let record = self.memory.record_lesson(new, usize::MAX).await?;
        if record.outcome != LessonOutcome::Created {
            return Err(CoreError::Conflict(format!(
                "{} already has a lesson that says the same",
                item.employee_name
            )));
        }
        Ok(Some(record.lesson.memory.id))
    }
}
