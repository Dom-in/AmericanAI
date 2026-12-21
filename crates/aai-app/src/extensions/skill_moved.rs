//! Built-in skills that moved to the marketplace, for people who use them.
//!
//! [`aai_skills::MOVED_BUILTINS`] are no longer part of the app. Where an
//! employee or company was given one, the copy already on this computer
//! becomes the downloaded marketplace skill and the same employees keep it:
//! the same grants and the same assignments under the skill's new name.
//! When there is no intact copy, the grants stay as they are and the owner is
//! told to download it; the move is then finished when they approve it.
//!
//! This widens nothing: a grant is renamed only for who already holds it.

use super::skill_official::grant_names;
use super::skills::skill_permission;
use crate::AppCore;
use aai_comms::{NewNotification, NotificationKind, Severity};
use aai_core::{CoreError, CoreResult};
use aai_org::CompanyPatch;
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use aai_skills::{
    Assignment, BUILTIN_PACKAGE_ID, MOVED_BUILTINS, Scope, SkillRef, official_package_id,
};
use serde::Serialize;
use serde_json::json;

/// What happened to one moved skill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum MovedSkill {
    /// Its users keep it.
    Kept { skill: String, employees: usize },
    /// Its users need the owner to download it.
    NeedsDownload { skill: String, employees: usize },
}

impl AppCore {
    /// Finish the move of every moved skill that somebody uses. Does nothing
    /// when there is nothing left to move, so it runs at every start.
    pub async fn keep_moved_skills(&self) -> CoreResult<Vec<MovedSkill>> {
        let mut out = Vec::new();
        for skill in MOVED_BUILTINS {
            if let Some(moved) = self.keep_moved_skill(skill).await? {
                out.push(moved);
            }
        }
        Ok(out)
    }

    pub(super) async fn keep_moved_skill(&self, name: &str) -> CoreResult<Option<MovedSkill>> {
        let old = SkillRef::new(BUILTIN_PACKAGE_ID, name);
        let rows: Vec<Assignment> = self
            .skills
            .assignments(Some(BUILTIN_PACKAGE_ID))
            .await?
            .into_iter()
            .filter(|a| a.skill == old)
            .collect();
        // No rows: never had it, or the move is finished.
        if rows.is_empty() {
            return Ok(None);
        }
        let old_grants = grant_names(BUILTIN_PACKAGE_ID, name);
        let new_grant = skill_permission(&official_package_id(name), name);
        let mut companies = Vec::new();
        let mut employees = Vec::new();
        for c in self.org.list_companies().await? {
            for e in self.org.list_employees(c.id, true).await? {
                if holds(&e.profile.tool_permissions, &old_grants) {
                    employees.push(e);
                }
            }
            if holds(&c.policy.allowed_tools, &old_grants) {
                companies.push(c);
            }
        }
        // The app itself switched it on for everyone; that alone gave it to nobody.
        let given = rows.iter().any(|a| a.scope != Scope::Global && a.enabled);
        let used = given || !companies.is_empty() || !employees.is_empty();
        let holders = employees.len();
        if used {
            if self.skills.keep_moved_builtin(name).await?.is_none() {
                self.tell_owner(name, holders, false).await;
                return Ok(Some(MovedSkill::NeedsDownload {
                    skill: name.to_string(),
                    employees: holders,
                }));
            }
            let new = SkillRef::new(official_package_id(name), name);
            for a in &rows {
                self.skills.assign(&new, &a.scope, a.enabled).await?;
            }
            // Only the full name is replaced; a short `skill.<name>` fits both.
            let old_grant = &old_grants[0];
            for c in companies {
                let mut policy = c.policy;
                if rename(&mut policy.allowed_tools, old_grant, &new_grant) {
                    let patch = CompanyPatch {
                        policy: Some(policy),
                        ..Default::default()
                    };
                    self.org.update_company(c.id, patch).await?;
                    self.audit_move(Action::CompanyUpdate, Resource::Company(c.id), &new_grant)
                        .await?;
                }
            }
            for e in employees {
                let mut profile = e.profile;
                if rename(&mut profile.tool_permissions, old_grant, &new_grant) {
                    self.org.update_profile(e.id, profile).await?;
                    let resource = Resource::Employee {
                        company: e.company_id,
                        employee: Some(e.id),
                    };
                    self.audit_move(Action::EmployeeUpdate, resource, &new_grant)
                        .await?;
                }
            }
        }
        // Last, so an interrupted move is taken up again at the next start.
        for a in &rows {
            self.skills.unassign(&old, &a.scope).await?;
        }
        if !used {
            return Ok(None);
        }
        self.tell_owner(name, holders, true).await;
        Ok(Some(MovedSkill::Kept {
            skill: name.to_string(),
            employees: holders,
        }))
    }

    async fn audit_move(&self, action: Action, resource: Resource, grant: &str) -> CoreResult<()> {
        let entry = AuditEntry::new(&Actor::System, action, &resource, AuditOutcome::Allowed)
            .with_reason("a built-in skill moved to the marketplace; its users keep it")
            .with_details(json!({ "grant_renamed_to": grant }));
        self.security
            .audit()
            .record(entry)
            .await
            .map_err(CoreError::from)?;
        Ok(())
    }

    async fn tell_owner(&self, name: &str, employees: usize, kept: bool) {
        let title = self
            .skills
            .official_index()
            .get(name)
            .map_or(name, |s| s.name.as_str());
        let who = match employees {
            0 => "Nobody has it right now".to_string(),
            1 => "1 employee has it".to_string(),
            n => format!("{n} employees have it"),
        };
        let (severity, headline, body) = if kept {
            (
                Severity::Info,
                format!("{title} is now a Marketplace skill"),
                format!(
                    "{who} and nothing changes for them. You can update or remove it in Marketplace > Skills."
                ),
            )
        } else {
            (
                Severity::Warning,
                format!("Download {title} to keep using it"),
                format!(
                    "This skill is no longer part of the app and no usable copy was found on this computer. {who}, but cannot use it until you download it in Marketplace > Skills. After that they have it again."
                ),
            )
        };
        let note = NewNotification::new(NotificationKind::SystemNotice, severity, headline)
            .body(body)
            .dedupe_key(format!("moved-skill:{name}:{kept}"));
        if let Err(e) = self.notifications.notify(note).await {
            tracing::error!(error = %e, skill = name, "could not tell the owner about a moved skill");
        }
    }
}

fn holds(list: &[String], grants: &[String; 2]) -> bool {
    list.iter().any(|t| grants.contains(t))
}

/// Replace `old` by `new` in a list of grants. Returns whether it was there.
fn rename(list: &mut Vec<String>, old: &str, new: &str) -> bool {
    let before = list.len();
    list.retain(|t| t != old);
    if list.len() == before {
        return false;
    }
    if !list.iter().any(|t| t == new) {
        list.push(new.to_string());
    }
    true
}
