//! The loop, on [`LessonRecorder`]: a failure becomes at most one
//! improvement, and later work measures it. What the owner can do with the
//! result is in [`super::owner`].

use super::cause::{Diagnosis, FailureFacts, FailureRule, Improvement, diagnose, plain_tool_name};
use super::measure::{Measure, SENT_BACK, Subject, TaskRecord, Verdict, measure};
use super::model::{
    CompanyLearning, LearnedAction, LearnedId, LearnedItem, LearnedKind, LearnedState,
};
use super::read::Pick;
use super::store::{InUse, NewFailure, NewItem, Step};
use crate::learning::{LearningResult, LessonRecorder, SkipReason};
use aai_core::CoreResult;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_memory::{
    LessonOccurrence, LessonOutcome, LessonRecord, LessonReviewer, LessonSignal, MemoryId,
    NewLesson,
};
use aai_runtime::Run;
use aai_tasks::{StatusHistoryEntry, Task};
use aai_tools::{AuditDecision, AuditOutcome};
use serde_json::json;
use std::collections::HashMap;

impl LessonRecorder {
    // ----- failures ------------------------------------------------------------

    /// Learn from work that failed or stopped before it was done.
    pub(crate) async fn learn_from_failure(
        &self,
        task: &Task,
        employee: EmployeeId,
        reviewer: LessonReviewer,
        decision: &StatusHistoryEntry,
    ) -> CoreResult<LearningResult> {
        let skip = |reason| Ok(LearningResult::Skipped { employee, reason });
        let Some(run) = self.last_run(task.id, employee).await? else {
            return skip(SkipReason::NoRun);
        };
        let facts = self.facts(&run).await?;
        let Some(diagnosis) = diagnose(run.status, run.state.stop_cause.as_ref(), &facts) else {
            return skip(SkipReason::NotAFailure);
        };
        let decision_ref = decision.seq.to_string();
        let recorded = self
            .improve
            .add_failure(&NewFailure {
                employee,
                task: task.id,
                run: Some(run.id),
                decision_ref: &decision_ref,
                diagnosis: &diagnosis,
                facts: &facts,
            })
            .await?;
        if recorded.is_none() {
            return skip(SkipReason::AlreadyRecorded);
        }

        let signature = diagnosis.signature();
        if let Some(known) = self.improve.find(employee, &signature).await? {
            self.improve
                .link_failure(task.id, &decision_ref, known)
                .await?;
            let again = LessonOccurrence {
                signal: LessonSignal::Failure,
                task: Some(task.id),
                decision_ref: Some(decision_ref),
                reviewer,
                note: None,
                recorded_at: aai_core::now(),
            };
            return self.came_up_again(employee, known, again).await;
        }

        let (kind, record) = match diagnosis.rule.improvement(diagnosis.tool.as_deref()) {
            Improvement::None => return skip(SkipReason::CauseUnknown),
            Improvement::Advice => (LearnedKind::Advice, None),
            Improvement::Lesson { title, text } => {
                let new = NewLesson {
                    employee,
                    signal: LessonSignal::Failure,
                    title,
                    content: text,
                    task: Some(task.id),
                    decision_ref: Some(decision_ref.clone()),
                    reviewer,
                    note: None,
                    importance: self.config().failure_importance,
                    tags: vec![format!("failure:{}", diagnosis.rule.cause().as_str())],
                };
                (LearnedKind::Lesson, Some(self.record(new).await?))
            }
        };
        let (item, _) = self
            .improve
            .add_item(&NewItem {
                employee,
                kind,
                rule: diagnosis.rule.as_str(),
                tool: diagnosis.tool.as_deref(),
                signature: Some(&signature),
                task: task.id,
                memory: record.as_ref().map(|r| r.lesson.memory.id),
                by_owner: false,
            })
            .await?;
        self.improve
            .link_failure(task.id, &decision_ref, item)
            .await?;
        match record {
            Some(record) => Ok(LearningResult::Recorded {
                employee,
                record: Box::new(record),
            }),
            None => skip(SkipReason::OwnerAdvised),
        }
    }

    /// The problem is known: count it. An item that is out of use stays so.
    async fn came_up_again(
        &self,
        employee: EmployeeId,
        known: LearnedId,
        again: LessonOccurrence,
    ) -> CoreResult<LearningResult> {
        self.improve
            .log(known, &Step::system(LearnedAction::CameUpAgain, json!({})))
            .await?;
        if let Some(memory) = self.improve.item(known).await?.memory_id {
            self.memory
                .reinforce_lesson(employee, memory, again)
                .await?;
            if let Some(lesson) = self.memory.lesson(memory).await? {
                return Ok(LearningResult::Recorded {
                    employee,
                    record: Box::new(LessonRecord {
                        outcome: LessonOutcome::Reinforced,
                        lesson,
                        evicted: Vec::new(),
                    }),
                });
            }
        }
        Ok(LearningResult::Skipped {
            employee,
            reason: SkipReason::NothingNew,
        })
    }

    /// A review sent the work back. Recorded whether or not it teaches a
    /// lesson, so the owner sees what went wrong.
    pub(crate) async fn note_send_back(
        &self,
        task: &Task,
        employee: EmployeeId,
        decision: &StatusHistoryEntry,
    ) -> CoreResult<()> {
        let run = self.last_run(task.id, employee).await?;
        let facts = match &run {
            Some(run) => self.facts(run).await?,
            None => FailureFacts::default(),
        };
        self.improve
            .add_failure(&NewFailure {
                employee,
                task: task.id,
                run: run.map(|r| r.id),
                decision_ref: &decision.seq.to_string(),
                diagnosis: &Diagnosis::new(FailureRule::SentBack),
                facts: &facts,
            })
            .await?;
        Ok(())
    }

    /// Record a lesson and make room: beyond the cap the weakest go out of
    /// use, never one the owner said to keep.
    pub(crate) async fn record(&self, new: NewLesson) -> CoreResult<LessonRecord> {
        let employee = new.employee;
        let mut record = self.memory.record_lesson(new, usize::MAX).await?;
        let lessons = self.memory.lessons(employee).await?;
        let cap = self.config().max_lessons_per_employee.max(1);
        let mut excess = lessons.len().saturating_sub(cap);
        if excess == 0 {
            return Ok(record);
        }
        let company = self.improve.company_of(employee).await?;
        self.improve.adopt(company).await?;
        let items: HashMap<MemoryId, LearnedItem> = self
            .improve
            .items(Pick::Employee(employee))
            .await?
            .into_iter()
            .filter_map(|i| Some((i.memory_id?, i)))
            .collect();
        // Strongest first: take from the end.
        for l in lessons.iter().rev() {
            if excess == 0 {
                break;
            }
            let id = l.memory.id;
            let Some(item) = items.get(&id).filter(|i| !i.decided_by_owner) else {
                continue;
            };
            if id == record.lesson.memory.id {
                continue;
            }
            self.improve
                .set_aside(
                    item,
                    LearnedState::Retired,
                    false,
                    LearnedAction::MadeRoom,
                    None,
                )
                .await?;
            record.evicted.push(id);
            excess -= 1;
        }
        Ok(record)
    }

    /// Give a lesson from a review its place in the loop.
    pub(crate) async fn track(
        &self,
        task: &Task,
        employee: EmployeeId,
        decision: &StatusHistoryEntry,
        record: &LessonRecord,
    ) -> CoreResult<()> {
        if record.outcome == LessonOutcome::AlreadyRecorded {
            return Ok(());
        }
        let sent_back = record.lesson.signal == LessonSignal::SentBack;
        let (item, new) = self
            .improve
            .add_item(&NewItem {
                employee,
                kind: LearnedKind::Lesson,
                rule: record.lesson.signal.as_str(),
                tool: None,
                signature: sent_back.then_some(SENT_BACK),
                task: task.id,
                memory: Some(record.lesson.memory.id),
                by_owner: false,
            })
            .await?;
        if !sent_back {
            return Ok(());
        }
        if !new {
            self.improve
                .log(item, &Step::system(LearnedAction::CameUpAgain, json!({})))
                .await?;
        }
        self.improve
            .link_failure(task.id, &decision.seq.to_string(), item)
            .await
    }

    async fn last_run(&self, task: TaskId, employee: EmployeeId) -> CoreResult<Option<Run>> {
        Ok(self
            .runs
            .list_for_task(task)
            .await?
            .into_iter()
            .rfind(|r| r.employee_id == employee))
    }

    /// Counts from the run's own record and the tool audit.
    async fn facts(&self, run: &Run) -> CoreResult<FailureFacts> {
        let mut failed: HashMap<String, u32> = HashMap::new();
        let mut tool_calls = 0;
        for c in self.audit.for_run(run.id).await? {
            let bad_input = c.decision == AuditDecision::InvalidArguments;
            // A call that was refused or waits says nothing about the tool.
            if !bad_input && !matches!(c.decision, AuditDecision::Allowed | AuditDecision::Approved)
            {
                continue;
            }
            tool_calls += 1;
            if bad_input || matches!(c.outcome, AuditOutcome::Error | AuditOutcome::Timeout) {
                *failed.entry(c.tool).or_default() += 1;
            }
        }
        let tool_failures = failed.values().sum();
        let worst = failed
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)));
        Ok(FailureFacts {
            steps: run.state.steps,
            tool_calls,
            tool_failures,
            worst_tool_failures: worst.as_ref().map_or(0, |w| w.1),
            worst_tool: worst.and_then(|w| plain_tool_name(&w.0)),
            cut_offs: u32::try_from(run.state.cut_offs.len()).unwrap_or(u32::MAX),
            model: run.state.current_model.as_ref().map(|m| m.model_id.clone()),
            // Work in a coding app takes no steps and no model of ours serves it.
            external: run.state.steps == 0 && run.state.current_model.is_none(),
        })
    }

    // ----- giving and measuring ----------------------------------------------

    /// Record that a run was given these lessons.
    pub async fn note_given(
        &self,
        run: RunId,
        task: TaskId,
        lessons: &[MemoryId],
    ) -> CoreResult<()> {
        self.improve.note_given(run, task, lessons).await
    }

    /// Work on `task` came to a point where its lessons can be judged: keep
    /// the ones that helped, take the ones that did not out of use. What the
    /// owner decided is left alone.
    pub async fn remeasure(&self, task: TaskId) -> CoreResult<()> {
        let mut records: HashMap<EmployeeId, HashMap<TaskId, TaskRecord>> = HashMap::new();
        for item in self.improve.items(Pick::GivenTo(task)).await? {
            if item.decided_by_owner
                || !item.state.in_use()
                || !self.memory.learning_enabled(item.employee_id).await?
            {
                continue;
            }
            if !records.contains_key(&item.employee_id) {
                let theirs = self
                    .improve
                    .task_records(item.company_id, Some(item.employee_id))
                    .await?;
                records.extend(theirs);
            }
            let Some(tasks) = records.get(&item.employee_id) else {
                continue;
            };
            let Some(m) = self.measured(&item, tasks).await? else {
                continue;
            };
            match m.verdict {
                Verdict::Helped if item.state == LearnedState::Trying => {
                    let kept = InUse {
                        state: LearnedState::Kept,
                        decided_by_owner: false,
                        memory: item.memory_id,
                        restart_count: false,
                    };
                    let step = Step::system(LearnedAction::Helped, json!({ "measure": m }));
                    self.improve.set_in_use(&item, &kept, &step).await?;
                }
                Verdict::DidNotHelp => {
                    self.improve
                        .set_aside(
                            &item,
                            LearnedState::Retired,
                            false,
                            LearnedAction::DidNotHelp,
                            Some(m),
                        )
                        .await?;
                    tracing::info!(employee = %item.employee_id, lesson = %item.id, "a lesson that did not help is out of use");
                }
                Verdict::Helped | Verdict::NotEnoughData => {}
            }
        }
        Ok(())
    }

    async fn measured(
        &self,
        item: &LearnedItem,
        tasks: &HashMap<TaskId, TaskRecord>,
    ) -> CoreResult<Option<Measure>> {
        let Some(signature) = item.signature.as_deref() else {
            return Ok(None);
        };
        let given = match item.kind {
            LearnedKind::Lesson => self.improve.given(item.id, item.in_use_since).await?,
            // Advice is not given to anyone: once the owner followed it, all
            // later work counts.
            LearnedKind::Advice if item.state == LearnedState::Kept => {
                tasks.keys().map(|t| (*t, item.in_use_since)).collect()
            }
            LearnedKind::Advice => HashMap::new(),
        };
        Ok(Some(measure(
            &Subject {
                signature,
                work_kind: &item.work_kind,
                origin: item.task_id,
                learned_at: item.created_at,
                given: &given,
            },
            tasks,
        )))
    }

    // ----- reading -------------------------------------------------------------

    /// What one company's employees have learned.
    pub async fn company_learning(&self, company: CompanyId) -> CoreResult<CompanyLearning> {
        self.improve.adopt(company).await?;
        let mut items = self.improve.items(Pick::Company(company)).await?;
        let records = self.improve.task_records(company, None).await?;
        let mut share = self.improve.share_targets(company).await?;
        let nothing = HashMap::new();
        for item in &mut items {
            item.share_with = share.remove(&item.id).unwrap_or_default();
            let tasks = records.get(&item.employee_id).unwrap_or(&nothing);
            item.measure = self.measured(item, tasks).await?;
        }
        Ok(CompanyLearning {
            company_id: company,
            items,
            failures: self.improve.failures(company).await?,
            repeated: self.improve.repeated(company).await?,
            best: self.who_does_best(company).await?,
            switched_off: self.improve.switched_off(company).await?,
        })
    }

    /// What was learned from one task, for the note on its page.
    pub async fn learned_from(&self, task: TaskId) -> CoreResult<Vec<LearnedItem>> {
        self.improve.items(Pick::LearnedFrom(task)).await
    }

    pub async fn learned_item(&self, item: LearnedId) -> CoreResult<LearnedItem> {
        self.improve.item(item).await
    }
}
