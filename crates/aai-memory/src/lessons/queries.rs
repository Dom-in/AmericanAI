//! Reading, forgetting and capping lessons, and the learning switch.

use super::*;

impl MemoryService {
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

    pub(super) async fn with_occurrences(
        &self,
        memories: Vec<Memory>,
    ) -> MemoryResult<Vec<Lesson>> {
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
}
