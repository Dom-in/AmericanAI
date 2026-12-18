//! Curator lifecycle and requirement checks on the service.
//!
//! See [`crate::curator`] for the states and rules. Who may do what:
//! planning is read-only and open to anyone holding the service; applying a
//! plan may be done by a human or the system (a scheduled upkeep run);
//! archiving, restoring, pinning and locking are human decisions.

use super::{SkillService, actor_label};
use crate::curator::{
    self, CuratorConfig, CuratorOutcome, CuratorPlan, LifecycleState, SkillLifecycle, SkillUpkeep,
    store as lifecycle_store,
};
use crate::error::{SkillError, SkillResult};
use crate::model::{ScopeSet, SkillRef};
use crate::requirements::{HostProbe, RequirementReport, Requirements, check};
use aai_security::Actor;
use chrono::{DateTime, Utc};
use serde_json::json;

fn require_human(actor: &Actor, what: &str) -> SkillResult<String> {
    if !actor.is_human() {
        return Err(SkillError::NotPermitted(format!(
            "{what} is a decision for a person signed in to AmericanAI, not {}",
            actor_label(actor)
        )));
    }
    Ok(actor_label(actor))
}

impl SkillService {
    /// Every installed skill with its lifecycle state, flags and usage.
    pub async fn skill_upkeep(&self) -> SkillResult<Vec<SkillUpkeep>> {
        Ok(lifecycle_store::upkeep_all(self.db.pool()).await?)
    }

    /// The stored lifecycle of one skill (active, unpinned and unlocked when nothing is stored).
    pub async fn skill_lifecycle(&self, skill: &SkillRef) -> SkillResult<SkillLifecycle> {
        Ok(lifecycle_store::lifecycle(self.db.pool(), skill).await?)
    }

    /// The dry run: what [`apply_curator_plan`](Self::apply_curator_plan) would change at `now`.
    pub async fn curator_plan(
        &self,
        config: CuratorConfig,
        now: DateTime<Utc>,
    ) -> SkillResult<CuratorPlan> {
        config.validate().map_err(SkillError::Invalid)?;
        let upkeep = self.skill_upkeep().await?;
        Ok(curator::plan(&upkeep, config, now))
    }

    /// Apply a plan made by [`curator_plan`](Self::curator_plan). Each change
    /// is re-checked inside one write transaction and skipped (with the
    /// reason) if the skill changed, was pinned or locked, or was used after
    /// the plan was made. Nothing beyond the plan is ever changed.
    pub async fn apply_curator_plan(
        &self,
        by: &Actor,
        plan: &CuratorPlan,
    ) -> SkillResult<CuratorOutcome> {
        if !matches!(by, Actor::Human(_) | Actor::System) {
            return Err(SkillError::NotPermitted(format!(
                "skill upkeep is run by the owner or the system, not {}",
                actor_label(by)
            )));
        }
        if let Some(bad) = plan.changes.iter().find(|c| !c.is_curator_transition()) {
            return Err(SkillError::Invalid(format!(
                "{} {} -> {} is not a change the curator makes",
                bad.skill,
                bad.from.as_str(),
                bad.to.as_str()
            )));
        }
        let label = actor_label(by);
        let outcome =
            lifecycle_store::apply(self.db.pool(), &plan.changes, &label, aai_core::now()).await?;
        for c in &outcome.applied {
            self.record(
                "skill_lifecycle_changed",
                Some(&c.skill.package_id),
                None,
                format!(
                    "Skill {} is now {} ({})",
                    c.skill,
                    c.to.as_str(),
                    c.reason
                ),
                json!({ "skill": c.skill.name, "from": c.from, "to": c.to, "by": label, "curator": true }),
            )
            .await?;
        }
        Ok(outcome)
    }

    async fn change_lifecycle<F>(
        &self,
        by: &Actor,
        skill: &SkillRef,
        what: &str,
        decide: F,
    ) -> SkillResult<SkillLifecycle>
    where
        F: FnOnce(SkillLifecycle, &str) -> Result<SkillLifecycle, String>,
    {
        let label = require_human(by, what)?;
        let before = self.skill_lifecycle(skill).await?;
        let result = lifecycle_store::update(self.db.pool(), skill, |cur| decide(cur, &label))
            .await?
            .map_err(SkillError::Conflict)?;
        self.record(
            "skill_lifecycle_changed",
            Some(&skill.package_id),
            None,
            format!("Skill {skill}: {what} by {label}"),
            json!({
                "skill": skill.name, "by": label, "action": what,
                "from": before.state, "to": result.state,
                "pinned": result.pinned, "locked": result.locked,
            }),
        )
        .await?;
        Ok(result)
    }

    /// Hide a skill from every agent without deleting anything. Refused for pinned or locked skills.
    pub async fn archive_skill(
        &self,
        by: &Actor,
        skill: &SkillRef,
        reason: &str,
    ) -> SkillResult<SkillLifecycle> {
        let reason = reason.trim().to_string();
        self.change_lifecycle(by, skill, "archive", move |mut l, label| {
            if l.locked {
                return Err(format!("{skill} is locked; unlock it first"));
            }
            if l.pinned {
                return Err(format!("{skill} is pinned; unpin it first"));
            }
            if l.state == LifecycleState::Archived {
                return Err(format!("{skill} is already archived"));
            }
            l.state = LifecycleState::Archived;
            l.state_changed_at = Some(aai_core::now());
            l.reason = Some(if reason.is_empty() {
                "archived by hand".into()
            } else {
                reason
            });
            l.updated_by = Some(label.to_string());
            Ok(l)
        })
        .await
    }

    /// Make an archived or stale skill active again; its idle time starts over.
    pub async fn restore_skill(&self, by: &Actor, skill: &SkillRef) -> SkillResult<SkillLifecycle> {
        self.change_lifecycle(by, skill, "restore", |mut l, label| {
            if l.locked {
                return Err(format!("{skill} is locked; unlock it first"));
            }
            if l.state == LifecycleState::Active {
                return Err(format!("{skill} is already active"));
            }
            let now = aai_core::now();
            l.state = LifecycleState::Active;
            l.state_changed_at = Some(now);
            l.revived_at = Some(now);
            l.reason = Some("restored".into());
            l.updated_by = Some(label.to_string());
            Ok(l)
        })
        .await
    }

    /// Pin (the curator never changes its state) or unpin a skill.
    pub async fn set_skill_pinned(
        &self,
        by: &Actor,
        skill: &SkillRef,
        pinned: bool,
    ) -> SkillResult<SkillLifecycle> {
        let what = if pinned { "pin" } else { "unpin" };
        self.change_lifecycle(by, skill, what, |mut l, label| {
            l.pinned = pinned;
            l.updated_by = Some(label.to_string());
            Ok(l)
        })
        .await
    }

    /// Lock (nobody changes its state or replaces it) or unlock a skill.
    pub async fn set_skill_locked(
        &self,
        by: &Actor,
        skill: &SkillRef,
        locked: bool,
    ) -> SkillResult<SkillLifecycle> {
        let what = if locked { "lock" } else { "unlock" };
        self.change_lifecycle(by, skill, what, |mut l, label| {
            l.locked = locked;
            l.updated_by = Some(label.to_string());
            Ok(l)
        })
        .await
    }

    /// Fail with `NotAvailable` when a skill is archived. Used before serving it.
    pub(crate) async fn require_not_archived(&self, skill: &SkillRef) -> SkillResult<()> {
        if self.skill_lifecycle(skill).await?.state == LifecycleState::Archived {
            return Err(SkillError::NotAvailable(format!(
                "{skill} is archived; the owner can restore it"
            )));
        }
        Ok(())
    }

    // ---- requirements ---------------------------------------------------

    /// What an installed skill needs from this machine, and what is missing.
    pub async fn check_skill_requirements(
        &self,
        skill: &SkillRef,
        host: &dyn HostProbe,
    ) -> SkillResult<RequirementReport> {
        self.require_installed_skill(skill).await?;
        let package = self.package_row(&skill.package_id).await?;
        let active = package
            .active_version
            .ok_or_else(|| SkillError::NotAvailable(format!("{skill} is not installed")))?;
        let info = self
            .store
            .skills_of_version(&skill.package_id, &active)
            .await?
            .into_iter()
            .find(|s| s.skill.name == skill.name)
            .ok_or_else(|| SkillError::not_found("skill", skill))?;
        let (requirements, problems) = Requirements::from_metadata(&info.metadata);
        Ok(check(requirements, problems, host))
    }

    /// Requirement reports for every skill effective in `scope`, so the UI can grey out unusable ones.
    pub async fn check_requirements_for(
        &self,
        scope: &ScopeSet,
        host: &dyn HostProbe,
    ) -> SkillResult<Vec<(SkillRef, RequirementReport)>> {
        let mut out = Vec::new();
        for e in self.effective_skills(scope).await? {
            let (requirements, problems) = Requirements::from_metadata(&e.info.metadata);
            out.push((e.info.skill, check(requirements, problems, host)));
        }
        Ok(out)
    }
}
