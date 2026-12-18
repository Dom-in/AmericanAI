//! Deterministic completion of a parsed plan, before validation: stamp the
//! version and objective, resolve role/skill-based owner suggestions against
//! the roster, list the staffing gaps the roster implies, and carry recorded
//! answers onto their questions. Nothing here invents work; it only fills in
//! what follows from the company's own data.

use crate::plan::{OwnerSource, PLAN_VERSION, Plan, PlanTask, StaffingGap, SuggestedOwner};
use crate::view::{CompanySnapshot, RosterMember, member_has_skill, skills_match};
use std::collections::BTreeMap;

/// Pick the employed roster member who best fits a role/skill description.
///
/// Candidates must be employed, have the requested role (if one was
/// requested), be permitted every required tool and, when any skill was asked
/// for, have at least one of them. The best candidate has the highest summed
/// level over the matching skills; ties go to the lighter workload, then the
/// lower id, so the choice is stable.
pub fn resolve_owner<'a>(
    owner: &SuggestedOwner,
    required_skills: &[String],
    required_tools: &[String],
    company: &'a CompanySnapshot,
) -> Option<&'a RosterMember> {
    let mut wanted: Vec<&str> = owner.skills.iter().map(String::as_str).collect();
    for s in required_skills {
        if !wanted.iter().any(|w| skills_match(w, s)) {
            wanted.push(s.as_str());
        }
    }
    if owner.role.is_none() && wanted.is_empty() {
        return None;
    }
    company
        .employed()
        .filter(|m| owner.role.is_none_or(|r| r == m.role))
        .filter(|m| {
            required_tools
                .iter()
                .all(|t| m.tools.iter().any(|x| x == t))
        })
        .map(|m| {
            let score: u32 = wanted
                .iter()
                .map(|w| {
                    m.skills
                        .iter()
                        .filter(|s| skills_match(&s.name, w))
                        .map(|s| u32::from(s.level.max(1)))
                        .max()
                        .unwrap_or(0)
                })
                .sum();
            (m, score)
        })
        .filter(|(_, score)| wanted.is_empty() || *score > 0)
        .min_by(|(a, sa), (b, sb)| {
            sb.cmp(sa)
                .then(a.open_tasks.cmp(&b.open_tasks))
                .then(a.id.cmp(&b.id))
        })
        .map(|(m, _)| m)
}

pub(crate) fn resolve_task_owner(task: &mut PlanTask, company: &CompanySnapshot) {
    let Some(owner) = task.suggested_owner.as_mut() else {
        return;
    };
    if owner.employee_id.is_some() {
        owner.resolved_by = Some(OwnerSource::Model);
        return;
    }
    owner.resolved_by = None;
    if let Some(member) = resolve_owner(owner, &task.required_skills, &task.required_tools, company)
    {
        owner.employee_id = Some(member.id);
        owner.resolved_by = Some(OwnerSource::Resolver);
    }
}

/// Complete a plan in place. `answers` maps open-question keys to the
/// owner's recorded answers.
pub fn resolve_plan(
    plan: &mut Plan,
    objective: &str,
    company: &CompanySnapshot,
    answers: &BTreeMap<String, String>,
) {
    plan.version = PLAN_VERSION;
    plan.objective = objective.to_string();

    for task in &mut plan.tasks {
        resolve_task_owner(task, company);
    }

    for q in &mut plan.open_questions {
        // Only the owner answers questions: an answer in model output is dropped.
        q.answer = answers.get(&q.key).cloned();
    }

    // Skills required by tasks that nobody employed has.
    for task in &plan.tasks {
        for skill in &task.required_skills {
            if company.employed().any(|m| member_has_skill(m, skill)) {
                continue;
            }
            match plan
                .staffing_gaps
                .iter_mut()
                .find(|g| skills_match(&g.skill, skill))
            {
                Some(gap) => {
                    if !gap.needed_by.contains(&task.key) {
                        gap.needed_by.push(task.key.clone());
                    }
                }
                None => plan.staffing_gaps.push(StaffingGap {
                    skill: skill.clone(),
                    needed_by: vec![task.key.clone()],
                    suggestion: format!(
                        "Nobody employed has the skill '{skill}'. Recruit or train for it before the tasks that need it start; this is a suggestion for the owner, not a hire."
                    ),
                }),
            }
        }
    }
}
