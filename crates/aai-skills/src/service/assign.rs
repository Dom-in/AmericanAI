//! Assignment: which skills are switched on for whom, and usage counters.
//!
//! A skill is *effective* for an employee when its package is installed,
//! approved and enabled, and the most specific assignment that applies to the
//! employee says "enabled". Specificity is employee > department > company >
//! global, so a company-wide skill can be switched off for one employee and a
//! globally disabled skill can be switched on for one department. If two
//! assignments at the same level disagree (an employee in two departments),
//! "disabled" wins. No assignment at any applicable scope means not effective:
//! installing a package does not by itself give any employee its skills.

use super::SkillService;
use crate::error::{SkillError, SkillResult};
use crate::model::{
    Assignment, EffectiveSkill, Scope, ScopeSet, SkillRef, SkillUsage, VersionState,
};
use serde_json::json;

pub(crate) fn validate_scope(scope: &Scope) -> SkillResult<()> {
    let id = scope.id();
    if !matches!(scope, Scope::Global)
        && (id.trim().is_empty() || id.len() > 200 || id.chars().any(char::is_control))
    {
        return Err(SkillError::Invalid(format!(
            "a {} scope needs a non-empty id",
            scope.kind()
        )));
    }
    Ok(())
}

impl SkillService {
    /// Check that a skill belongs to the approved, installed version of its package.
    pub(crate) async fn require_installed_skill(&self, skill: &SkillRef) -> SkillResult<()> {
        let package = self.package_row(&skill.package_id).await?;
        let Some(active) = package.active_version else {
            return Err(SkillError::NotAvailable(format!(
                "{} has not been approved; its skills cannot be assigned",
                skill.package_id
            )));
        };
        let row = self.version_row(&skill.package_id, &active).await?;
        if row.version.state != VersionState::Approved {
            return Err(SkillError::NotAvailable(format!(
                "{} {active} is {}",
                skill.package_id,
                row.version.state.as_str()
            )));
        }
        let exists = self
            .store
            .skills_of_version(&skill.package_id, &active)
            .await?
            .iter()
            .any(|s| s.skill.name == skill.name);
        if !exists {
            return Err(SkillError::not_found("skill", skill));
        }
        Ok(())
    }

    /// Switch a skill on (`enabled = true`) or explicitly off for a scope.
    ///
    /// An explicit "off" is different from having no assignment: it overrides
    /// an "on" from a broader scope. Only skills of an approved, installed
    /// package can be assigned.
    pub async fn assign(&self, skill: &SkillRef, scope: &Scope, enabled: bool) -> SkillResult<()> {
        validate_scope(scope)?;
        self.require_installed_skill(skill).await?;
        self.store.upsert_assignment(skill, scope, enabled).await?;
        self.record(
            "skill_assigned",
            Some(&skill.package_id),
            None,
            format!(
                "Skill {skill} {} for {} scope {}",
                if enabled { "enabled" } else { "disabled" },
                scope.kind(),
                scope.id()
            ),
            json!({ "skill": skill.name, "scope": scope, "enabled": enabled }),
        )
        .await
    }

    /// Remove an assignment, so the scope no longer has an opinion about the skill. Returns whether one existed.
    pub async fn unassign(&self, skill: &SkillRef, scope: &Scope) -> SkillResult<bool> {
        validate_scope(scope)?;
        let removed = self.store.delete_assignment(skill, scope).await?;
        if removed {
            self.record(
                "skill_unassigned",
                Some(&skill.package_id),
                None,
                format!(
                    "Skill {skill} unassigned from {} scope {}",
                    scope.kind(),
                    scope.id()
                ),
                json!({ "skill": skill.name, "scope": scope }),
            )
            .await?;
        }
        Ok(removed)
    }

    /// Stored assignments, for one package or all.
    pub async fn assignments(&self, package_id: Option<&str>) -> SkillResult<Vec<Assignment>> {
        Ok(self.store.assignments(package_id).await?)
    }

    /// The skills an employee in `scope` can use right now, sorted by name then package.
    pub async fn effective_skills(&self, scope: &ScopeSet) -> SkillResult<Vec<EffectiveSkill>> {
        let visible = self.store.visible_skills().await?;
        if visible.is_empty() {
            return Ok(Vec::new());
        }
        let assignments = self.store.assignments(None).await?;
        let mut out = Vec::new();
        for info in visible {
            let applicable: Vec<&Assignment> = assignments
                .iter()
                .filter(|a| a.skill == info.skill && scope.contains(&a.scope))
                .collect();
            let Some(top) = applicable.iter().map(|a| a.scope.specificity()).max() else {
                continue;
            };
            let at_top: Vec<&&Assignment> = applicable
                .iter()
                .filter(|a| a.scope.specificity() == top)
                .collect();
            if at_top.iter().any(|a| !a.enabled) {
                continue;
            }
            if let Some(decider) = at_top.first() {
                out.push(EffectiveSkill {
                    info,
                    decided_by: decider.scope.clone(),
                });
            }
        }
        Ok(out)
    }

    /// How often a skill has been loaded, in total and per caller.
    pub async fn usage(&self, skill: &SkillRef) -> SkillResult<SkillUsage> {
        Ok(self.store.usage(skill).await?)
    }
}
