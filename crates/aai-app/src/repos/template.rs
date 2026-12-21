//! What a company template says about repositories and skills
//! (`aai_org::templates::repo_defaults`, e.g. `americasm_dev`): the work
//! branch agents start from and open PRs into, a new branch per change with
//! the template's pattern, and official marketplace skills for some roles,
//! when the owner has downloaded them.
//!
//! Applied after a company is created from the template (skills, plus any
//! matching repository already connected) and when a matching repository is
//! connected later.

use crate::AppCore;
use crate::extensions::skill_official::SkillTarget;
use aai_core::{CoreError, CoreResult};
use aai_git::ConnectedRepo;
use aai_org::InstantiatedCompany;
use aai_org::templates::americasm_dev::RepoDefaults;
use aai_reposync::SettingsPatch;
use aai_security::Actor;
use aai_skills::official_package_id;
use serde::Serialize;

/// What applying a template's extras did.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TemplateExtrasReport {
    /// `(employee name, skill)` pairs enabled.
    pub skills_assigned: Vec<(String, String)>,
    /// Official skills the template suggests that are not downloaded. Nobody
    /// gets them by default: the owner adds them from the Marketplace.
    pub skills_to_download: Vec<String>,
    /// Role titles the template names that the company has no employee for.
    pub roles_missing: Vec<String>,
    /// Repositories whose sync settings were set from the template.
    pub repositories_configured: Vec<String>,
    /// `(repository, reason)` for matching repositories that could not be
    /// configured (for example the work branch is not on the remote yet).
    pub repositories_failed: Vec<(String, String)>,
}

/// Every built-in template's repository defaults.
fn all_defaults() -> impl Iterator<Item = &'static RepoDefaults> {
    aai_org::templates::all()
        .into_iter()
        .filter_map(|t| aai_org::templates::repo_defaults(&t.id))
}

/// The defaults of a template whose repository is `owner/name`.
pub fn defaults_for_repository(owner: &str, name: &str) -> Option<&'static RepoDefaults> {
    let full = format!("{owner}/{name}");
    all_defaults().find(|d| d.repository.eq_ignore_ascii_case(&full))
}

/// The settings patch a template's defaults stand for.
pub fn settings_patch(d: &RepoDefaults) -> SettingsPatch {
    SettingsPatch {
        selected_for_agents: Some(true),
        work_branch: Some(Some(d.pull_request_base.to_string())),
        allow_new_branches: Some(d.new_branch_per_change),
        branch_pattern: Some(d.branch_pattern.to_string()),
        ..SettingsPatch::default()
    }
}

impl AppCore {
    /// Set a connected repository's sync settings from the template that
    /// names it, if any. Returns whether a template matched. The work branch
    /// must exist on the remote (the sync checks it after a fetch).
    pub async fn apply_repo_defaults(
        &self,
        actor: &Actor,
        repo: &ConnectedRepo,
    ) -> CoreResult<bool> {
        let Some(d) = defaults_for_repository(&repo.owner, &repo.name) else {
            return Ok(false);
        };
        debug_assert_eq!(d.work_branch, d.pull_request_base);
        self.repo_sync_set_settings(actor, repo.id, settings_patch(d))
            .await?;
        Ok(true)
    }

    /// After `create_company_from_template`: enable the template's skills
    /// for the employees in the named roles, and apply its repository
    /// defaults to a matching repository that is already connected.
    pub async fn apply_template_extras(
        &self,
        actor: &Actor,
        template_id: &str,
        created: &InstantiatedCompany,
    ) -> CoreResult<TemplateExtrasReport> {
        let mut report = TemplateExtrasReport::default();
        let Some(d) = aai_org::templates::repo_defaults(template_id) else {
            return Ok(report);
        };
        if !matches!(actor, Actor::Human(_)) {
            return Err(CoreError::PermissionDenied(
                "template defaults are applied for a signed-in person".into(),
            ));
        }
        for (title, skill) in d.skill_assignments {
            let holders: Vec<_> = created
                .employees
                .iter()
                .filter(|e| e.title.eq_ignore_ascii_case(title))
                .collect();
            if holders.is_empty() {
                report.roles_missing.push((*title).to_string());
            }
            if !self.official_skill_installed(skill).await? {
                if !report.skills_to_download.iter().any(|s| s == skill) {
                    report.skills_to_download.push((*skill).to_string());
                }
                continue;
            }
            for e in holders {
                self.skill_add_to(
                    actor,
                    &official_package_id(skill),
                    skill,
                    SkillTarget::Employee(e.id),
                )
                .await?;
                report
                    .skills_assigned
                    .push((e.name.clone(), (*skill).to_string()));
            }
        }
        for repo in self
            .git
            .list_repositories()
            .await
            .map_err(CoreError::from)?
        {
            // Another company's repository keeps its own settings.
            let theirs = repo.company_id.is_some_and(|c| c != created.company.id);
            if !theirs && repo.full_name().eq_ignore_ascii_case(d.repository) {
                match self.apply_repo_defaults(actor, &repo).await {
                    Ok(_) => report.repositories_configured.push(repo.full_name()),
                    Err(e) => report
                        .repositories_failed
                        .push((repo.full_name(), e.to_string())),
                }
            }
        }
        Ok(report)
    }
}
