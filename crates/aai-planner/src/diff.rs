//! The difference between two revisions of a plan, by key.

use crate::plan::{Plan, PlanTask};
use serde::{Deserialize, Serialize};

/// One task present in both revisions whose content differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskChange {
    pub key: String,
    /// Names of the fields that differ, in declaration order.
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanDiff {
    /// Keys of tasks only in the newer plan, in its order.
    pub tasks_added: Vec<String>,
    /// Keys of tasks only in the older plan, in its order.
    pub tasks_removed: Vec<String>,
    pub tasks_changed: Vec<TaskChange>,
    pub milestones_added: Vec<String>,
    pub milestones_removed: Vec<String>,
    /// Keys of milestones present in both whose title, description, exit
    /// criteria or position changed.
    pub milestones_changed: Vec<String>,
    pub questions_added: Vec<String>,
    pub questions_removed: Vec<String>,
    /// Questions that gained an answer.
    pub questions_answered: Vec<String>,
    /// Whether project name, summary, assumptions, risks or staffing gaps changed.
    pub overview_changed: bool,
}

impl PlanDiff {
    pub fn is_empty(&self) -> bool {
        self == &PlanDiff::default()
    }

    /// Whether the plan changed in a way a reviewer would need to look at
    /// again: anything except questions gaining an answer (answers come from
    /// the owner, not the plan's author).
    pub fn is_material(&self) -> bool {
        PlanDiff {
            questions_answered: Vec::new(),
            ..self.clone()
        } != PlanDiff::default()
    }
}

fn task_changes(a: &PlanTask, b: &PlanTask) -> Vec<String> {
    let mut fields = Vec::new();
    let mut check = |name: &str, differs: bool| {
        if differs {
            fields.push(name.to_string());
        }
    };
    check("title", a.title != b.title);
    check("description", a.description != b.description);
    check("kind", a.kind != b.kind);
    check(
        "acceptance_criteria",
        a.acceptance_criteria != b.acceptance_criteria,
    );
    check("required_skills", a.required_skills != b.required_skills);
    check("required_tools", a.required_tools != b.required_tools);
    check("priority", a.priority != b.priority);
    check("estimate", a.estimate != b.estimate);
    check("depends_on", a.depends_on != b.depends_on);
    check("milestone", a.milestone != b.milestone);
    check("suggested_owner", a.suggested_owner != b.suggested_owner);
    check(
        "needs_human_approval",
        a.needs_human_approval != b.needs_human_approval || a.approval_reason != b.approval_reason,
    );
    fields
}

/// What changed from `old` to `new`. Things are matched by key, so a task
/// whose key changed shows as one removal and one addition.
pub fn diff_plans(old: &Plan, new: &Plan) -> PlanDiff {
    let mut diff = PlanDiff::default();

    for t in &new.tasks {
        match old.task(&t.key) {
            None => diff.tasks_added.push(t.key.clone()),
            Some(before) => {
                let fields = task_changes(before, t);
                if !fields.is_empty() {
                    diff.tasks_changed.push(TaskChange {
                        key: t.key.clone(),
                        fields,
                    });
                }
            }
        }
    }
    for t in &old.tasks {
        if new.task(&t.key).is_none() {
            diff.tasks_removed.push(t.key.clone());
        }
    }

    for (i, m) in new.milestones.iter().enumerate() {
        match old.milestones.iter().position(|o| o.key == m.key) {
            None => diff.milestones_added.push(m.key.clone()),
            Some(j) => {
                if old.milestones[j] != *m || i != j {
                    diff.milestones_changed.push(m.key.clone());
                }
            }
        }
    }
    for m in &old.milestones {
        if !new.milestones.iter().any(|n| n.key == m.key) {
            diff.milestones_removed.push(m.key.clone());
        }
    }

    for q in &new.open_questions {
        match old.open_questions.iter().find(|o| o.key == q.key) {
            None => diff.questions_added.push(q.key.clone()),
            Some(before) => {
                if before.answer.is_none() && q.answer.is_some() {
                    diff.questions_answered.push(q.key.clone());
                }
            }
        }
    }
    for q in &old.open_questions {
        if !new.open_questions.iter().any(|n| n.key == q.key) {
            diff.questions_removed.push(q.key.clone());
        }
    }

    diff.overview_changed = old.project_name != new.project_name
        || old.summary != new.summary
        || old.assumptions != new.assumptions
        || old.risks != new.risks
        || old.staffing_gaps != new.staffing_gaps;
    diff
}
