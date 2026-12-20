//! The Marketplace's Agents tab: ready-made agent profiles a company can add
//! to its hiring options.
//!
//! * **Official** agents are the built-in job profiles (aai-jobs), with
//!   their marketplace metadata. Only these are official or featured.
//! * **Agent packages** are ordinary skill packages (aai-skills) whose
//!   manifest lists agent profile files under `contents.role_templates`.
//!   They are fetched, scanned, reviewed and approved exactly like skill
//!   packages; the requested tools and network hosts are shown and granted
//!   per package in that review. Nothing here approves anything.
//! * **Add to company** records a hiring option. For a package agent it first
//!   reads the approved file (integrity-checked by aai-skills), validates and
//!   hardens it (aai-jobs), drops every tool the package was not granted and
//!   the network tools, and stores the result as a custom job profile that
//!   remembers its origin. A package names a model class only; which model a
//!   hire runs on is chosen from the owner's own connected models
//!   ([`AppCore::agent_model_fit`], the same rules as hiring).
//! * Hiring itself stays [`AppCore::job_hire_confirm`] on the owner's click;
//!   it switches on the option's recommended skills for the new employee.

use super::hire::{HireModelOption, hire_models, hiring_human};
use super::jobs_err;
use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_jobs::{
    AgentMeta, HiringOptionRow as OptionRow, HiringOptions, HiringOrigin, JobProfile, JobSpec,
    JobsError, PackageAgent, WithheldTool, builtin_meta, builtin_profile, builtin_profiles,
    parse_package_agent, withhold_for_package,
};
use aai_security::{Action, Actor, Resource};
use aai_skills::{
    BUILTIN_PACKAGE_ID, ContentKind, MarketItem, MarketState, Permissions, Scope, SkillRef,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;

const PACKAGE_KEY_PREFIX: &str = "package:";

/// An official agent: a built-in job profile.
#[derive(Debug, Clone, Serialize)]
pub struct BuiltinAgent {
    /// `builtin:<slug>`, the profile id.
    pub key: String,
    pub profile: JobProfile,
    pub meta: AgentMeta,
    pub added_to: Vec<CompanyId>,
}

/// One agent profile file of an installed package.
#[derive(Debug, Clone, Serialize)]
pub struct PackageAgentView {
    /// `package:<package id>:<path>`.
    pub key: String,
    pub path: String,
    /// The spec as a hire would get it; `None` when the file is not a valid agent.
    pub spec: Option<JobSpec>,
    pub meta: AgentMeta,
    pub problem: Option<String>,
    /// What a hire from it does not get, and why.
    pub tools_withheld: Vec<WithheldTool>,
    pub added_to: Vec<CompanyId>,
    /// The library profile made when it was first added to a company.
    pub profile_id: Option<String>,
}

/// A source package that ships agent profiles.
#[derive(Debug, Clone, Serialize)]
pub struct AgentPackage {
    /// The Skills marketplace card: trust, state, permissions, update.
    pub market: MarketItem,
    /// The owner's grant, when installed.
    pub granted: Option<Permissions>,
    /// Its agents, read from the installed, approved version; empty otherwise.
    pub profiles: Vec<PackageAgentView>,
    /// Why its agents could not be read (for example, quarantined).
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentMarketplace {
    pub builtins: Vec<BuiltinAgent>,
    pub packages: Vec<AgentPackage>,
}

/// One of a company's hiring options.
#[derive(Debug, Clone, Serialize)]
pub struct HiringOption {
    pub company_id: CompanyId,
    pub profile: JobProfile,
    pub origin: HiringOrigin,
    pub recommended_skills: Vec<String>,
    pub tools_withheld: Vec<WithheldTool>,
    pub added_at: DateTime<Utc>,
}

/// The `cloned_from` a package agent's library profile records.
fn package_origin(package_id: &str, version: &str, path: &str) -> String {
    format!("{PACKAGE_KEY_PREFIX}{package_id}@{version}:{path}")
}

fn package_key(package_id: &str, path: &str) -> String {
    format!("{PACKAGE_KEY_PREFIX}{package_id}:{path}")
}

/// `(package id, path)` of a `package:<id>:<path>` key. Package ids never
/// contain `:`.
fn parse_package_key(key: &str) -> Option<(&str, &str)> {
    let rest = key.strip_prefix(PACKAGE_KEY_PREFIX)?;
    let (id, path) = rest.split_once(':')?;
    (!id.is_empty() && !path.is_empty()).then_some((id, path))
}

/// An installed package agent, read and checked.
struct LoadedAgent {
    package_id: String,
    package_name: String,
    version: String,
    content_hash: String,
    path: String,
    agent: PackageAgent,
    kept: Vec<String>,
    withheld: Vec<WithheldTool>,
}

impl AppCore {
    fn hiring_options(&self) -> HiringOptions {
        HiringOptions::new(&self.db)
    }

    /// Everything the Agents tab shows. Reads only.
    pub async fn agent_marketplace(&self) -> CoreResult<AgentMarketplace> {
        let rows = self.hiring_options().all().await.map_err(jobs_err)?;
        let mut by_profile: BTreeMap<String, Vec<CompanyId>> = BTreeMap::new();
        let mut by_file: BTreeMap<(String, String), String> = BTreeMap::new();
        for r in &rows {
            by_profile
                .entry(r.profile_id.clone())
                .or_default()
                .push(r.company_id);
            if let HiringOrigin::Package {
                package_id, path, ..
            } = &r.origin
            {
                by_file.insert((package_id.clone(), path.clone()), r.profile_id.clone());
            }
        }
        let builtins = builtin_profiles()
            .into_iter()
            .filter_map(|p| {
                let meta = builtin_meta(&p.id)?;
                Some(BuiltinAgent {
                    key: p.id.clone(),
                    added_to: by_profile.get(&p.id).cloned().unwrap_or_default(),
                    profile: p,
                    meta,
                })
            })
            .collect();
        let mut packages = Vec::new();
        for item in self.skills.marketplace().await?.items {
            if item.official || item.agents.is_empty() {
                continue;
            }
            let mut pkg = AgentPackage {
                market: item,
                granted: None,
                profiles: Vec::new(),
                problem: None,
            };
            if pkg.market.state == MarketState::Added {
                match self.package_agents(&pkg.market.package_id).await {
                    Ok((granted, agents)) => {
                        pkg.granted = Some(granted);
                        pkg.profiles = agents
                            .into_iter()
                            .map(|a| {
                                let key = package_key(&pkg.market.package_id, &a.0);
                                let profile_id = by_file
                                    .get(&(pkg.market.package_id.clone(), a.0.clone()))
                                    .cloned();
                                let added_to = profile_id
                                    .as_ref()
                                    .and_then(|p| by_profile.get(p))
                                    .cloned()
                                    .unwrap_or_default();
                                view(key, a.0, a.1, added_to, profile_id)
                            })
                            .collect();
                    }
                    Err(e) => pkg.problem = Some(e.to_string()),
                }
            }
            packages.push(pkg);
        }
        Ok(AgentMarketplace { builtins, packages })
    }

    /// The installed package's grant and each of its agent files, parsed.
    async fn package_agents(
        &self,
        package_id: &str,
    ) -> CoreResult<(Permissions, Vec<(String, Result<LoadedAgent, String>)>)> {
        let (granted, _) = self.installed_grant(package_id).await?;
        let mut out = Vec::new();
        for (kind, path) in self.skills.list_contents(package_id).await? {
            if kind != ContentKind::RoleTemplate {
                continue;
            }
            let loaded = self
                .load_package_agent(package_id, &path)
                .await
                .map_err(|e| e.to_string());
            out.push((path, loaded));
        }
        Ok((granted, out))
    }

    /// What the owner granted the installed, enabled version, and that version.
    async fn installed_grant(&self, package_id: &str) -> CoreResult<(Permissions, String)> {
        let pkg = self.skills.package(package_id).await?;
        if pkg.first_party {
            return Err(CoreError::Invalid(
                "built-in packages ship no agent files".into(),
            ));
        }
        let Some(active) = pkg.active_version.filter(|_| pkg.enabled) else {
            return Err(CoreError::Invalid(format!(
                "{} is not installed and enabled; approve it in review first",
                pkg.name
            )));
        };
        let v = self.skills.version(package_id, &active).await?;
        Ok((v.granted.unwrap_or_default(), active))
    }

    async fn load_package_agent(&self, package_id: &str, path: &str) -> CoreResult<LoadedAgent> {
        let pkg = self.skills.package(package_id).await?;
        let (granted, version) = self.installed_grant(package_id).await?;
        let declared = self
            .skills
            .list_contents(package_id)
            .await?
            .into_iter()
            .any(|(k, p)| k == ContentKind::RoleTemplate && p == path);
        if !declared {
            return Err(CoreError::NotFound {
                entity: "agent file",
                id: format!("{package_id}:{path}"),
            });
        }
        // Integrity-checked: exactly the approved bytes, or the package is quarantined.
        let bytes = self.skills.read_content(package_id, path).await?;
        let content_hash = self
            .skills
            .version(package_id, &version)
            .await?
            .approved_hash
            .unwrap_or_default();
        let agent =
            parse_package_agent(&bytes, &format!("{package_id} {version}")).map_err(jobs_err)?;
        let (kept, withheld) = withhold_for_package(&agent, &granted.tools);
        Ok(LoadedAgent {
            package_id: package_id.to_string(),
            package_name: pkg.name,
            version,
            content_hash,
            path: path.to_string(),
            agent,
            kept,
            withheld,
        })
    }

    /// Add an agent to a company's hiring options. Owner or admin, audited.
    /// Adding the same agent again returns the existing option.
    pub async fn agent_add_to_company(
        &self,
        actor: &Actor,
        key: &str,
        company: CompanyId,
    ) -> CoreResult<HiringOption> {
        hiring_human(actor, company)?;
        let human = actor
            .human()
            .ok_or_else(|| CoreError::PermissionDenied("sign in to add an agent".into()))?;
        self.org.get_company(company).await?;
        let (row, details) = if let Some(profile) = builtin_profile(key) {
            let meta = builtin_meta(&profile.id).unwrap_or(AgentMeta {
                category: aai_jobs::market::OTHER_CATEGORY.into(),
                featured: false,
                recommended_skills: Vec::new(),
                never: None,
            });
            (
                OptionRow {
                    company_id: company,
                    profile_id: profile.id.clone(),
                    origin: HiringOrigin::BuiltIn,
                    content_hash: None,
                    recommended_skills: meta.recommended_skills,
                    tools_withheld: Vec::new(),
                    added_at: aai_core::now(),
                },
                json!({ "hiring_option": "add", "key": key, "title": profile.title() }),
            )
        } else if let Some((package_id, path)) = parse_package_key(key) {
            let loaded = self.load_package_agent(package_id, path).await?;
            let profile = self.library_profile_for(actor, &loaded).await?;
            (
                OptionRow {
                    company_id: company,
                    profile_id: profile.id.clone(),
                    origin: HiringOrigin::Package {
                        package_id: loaded.package_id.clone(),
                        version: loaded.version.clone(),
                        path: loaded.path.clone(),
                    },
                    content_hash: Some(loaded.content_hash.clone()),
                    recommended_skills: loaded.agent.meta.recommended_skills.clone(),
                    tools_withheld: loaded.withheld.clone(),
                    added_at: aai_core::now(),
                },
                json!({
                    "hiring_option": "add",
                    "key": key,
                    "title": profile.title(),
                    "package_version": loaded.version,
                    "content_hash": loaded.content_hash,
                    "tools": profile.spec.tools,
                    "tools_withheld": loaded.withheld,
                }),
            )
        } else {
            return Err(CoreError::NotFound {
                entity: "agent",
                id: key.to_string(),
            });
        };
        if self
            .hiring_options()
            .get(company, &row.profile_id)
            .await
            .map_err(jobs_err)?
            .is_none()
        {
            self.security
                .require_and_record(
                    actor,
                    Action::CompanyUpdate,
                    &Resource::Company(company),
                    details,
                )
                .await?;
            self.hiring_options()
                .insert(
                    &row,
                    &human.user_id().to_string(),
                    &human.session_id().to_string(),
                )
                .await
                .map_err(jobs_err)?;
        }
        let stored = self
            .hiring_options()
            .get(company, &row.profile_id)
            .await
            .map_err(jobs_err)?
            .ok_or_else(|| CoreError::Internal("the hiring option was not stored".into()))?;
        self.hiring_option(stored).await
    }

    /// The library profile for a package agent: the one made earlier from
    /// the same approved file, or a new custom profile.
    async fn library_profile_for(
        &self,
        actor: &Actor,
        loaded: &LoadedAgent,
    ) -> CoreResult<JobProfile> {
        let origin = package_origin(&loaded.package_id, &loaded.version, &loaded.path);
        if let Some(p) = self
            .jobs
            .custom()
            .await
            .map_err(jobs_err)?
            .into_iter()
            .find(|p| p.cloned_from.as_deref() == Some(origin.as_str()))
        {
            return Ok(p);
        }
        let mut spec = loaded.agent.spec.clone();
        spec.tools = loaded.kept.clone();
        match self
            .jobs
            .create_with_origin(actor, spec.clone(), &origin)
            .await
        {
            Err(JobsError::Conflict(_)) => {
                // The title is taken (a built-in or another profile): name the package.
                let suffix = format!(" ({})", loaded.package_name);
                let room = aai_jobs::market::MAX_TITLE.saturating_sub(suffix.chars().count());
                spec.title = format!(
                    "{}{suffix}",
                    spec.title.chars().take(room).collect::<String>()
                );
                self.jobs
                    .create_with_origin(actor, spec, &origin)
                    .await
                    .map_err(jobs_err)
            }
            other => other.map_err(jobs_err),
        }
    }

    /// Take an agent out of a company's hiring options. Owner or admin, audited.
    /// Employees already hired from it are not changed.
    pub async fn agent_remove_from_company(
        &self,
        actor: &Actor,
        company: CompanyId,
        profile_id: &str,
    ) -> CoreResult<()> {
        hiring_human(actor, company)?;
        if self
            .hiring_options()
            .get(company, profile_id)
            .await
            .map_err(jobs_err)?
            .is_none()
        {
            return Err(CoreError::NotFound {
                entity: "hiring option",
                id: profile_id.to_string(),
            });
        }
        self.security
            .require_and_record(
                actor,
                Action::CompanyUpdate,
                &Resource::Company(company),
                json!({ "hiring_option": "remove", "profile_id": profile_id }),
            )
            .await?;
        self.hiring_options()
            .delete(company, profile_id)
            .await
            .map_err(jobs_err)?;
        Ok(())
    }

    /// A company's hiring options, oldest first.
    pub async fn company_hiring_options(
        &self,
        company: CompanyId,
    ) -> CoreResult<Vec<HiringOption>> {
        let mut out = Vec::new();
        for row in self
            .hiring_options()
            .for_company(company)
            .await
            .map_err(jobs_err)?
        {
            match self.hiring_option(row.clone()).await {
                Ok(o) => out.push(o),
                // The owner deleted the library profile: the option has nothing to hire.
                Err(CoreError::NotFound { .. }) => tracing::warn!(
                    profile = %row.profile_id,
                    "a hiring option names a job profile that no longer exists; it is not listed"
                ),
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    async fn hiring_option(&self, row: OptionRow) -> CoreResult<HiringOption> {
        let profile = self.jobs.get(&row.profile_id).await.map_err(jobs_err)?;
        Ok(HiringOption {
            company_id: row.company_id,
            profile,
            origin: row.origin,
            recommended_skills: row.recommended_skills,
            tools_withheld: row.tools_withheld,
            added_at: row.added_at,
        })
    }

    /// The owner's connected models for an agent's recommended model class
    /// and vision need, with the staffing rules' verdict on each (the same
    /// list the Hire dialog offers). Empty when nothing is connected.
    pub async fn agent_model_fit(
        &self,
        key: &str,
        company: CompanyId,
    ) -> CoreResult<Vec<HireModelOption>> {
        let spec = if let Some(p) = builtin_profile(key) {
            p.spec
        } else if let Some((package_id, path)) = parse_package_key(key) {
            let loaded = self.load_package_agent(package_id, path).await?;
            let mut spec = loaded.agent.spec;
            spec.tools = loaded.kept;
            spec
        } else {
            return Err(CoreError::NotFound {
                entity: "agent",
                id: key.to_string(),
            });
        };
        let pool = self.connected_pool().await?;
        hire_models(self, &spec, company, &pool).await
    }

    /// After a hire: switch on the hiring option's recommended skills for the
    /// new employee. A package agent's skills come from its own package
    /// first, then from the built-in skills. Returns what was switched on
    /// and what was not (with why); a skill that cannot be switched on does
    /// not undo the hire.
    pub(super) async fn assign_recommended_skills(
        &self,
        actor: &Actor,
        company: CompanyId,
        profile_id: &str,
        employee: EmployeeId,
    ) -> CoreResult<(Vec<String>, Vec<String>)> {
        let Some(row) = self
            .hiring_options()
            .get(company, profile_id)
            .await
            .map_err(jobs_err)?
        else {
            return Ok((Vec::new(), Vec::new()));
        };
        let scope = Scope::Employee(employee.to_string());
        let mut assigned = Vec::new();
        let mut skipped = Vec::new();
        for name in &row.recommended_skills {
            let mut packages = Vec::new();
            if let HiringOrigin::Package { package_id, .. } = &row.origin {
                packages.push(package_id.clone());
            }
            packages.push(BUILTIN_PACKAGE_ID.to_string());
            let mut last_err = None;
            let mut done = false;
            for package_id in packages {
                let skill = SkillRef {
                    package_id: package_id.clone(),
                    name: name.clone(),
                };
                match self.skills.assign(&skill, &scope, true).await {
                    Ok(()) => {
                        assigned.push(format!("{package_id}/{name}"));
                        done = true;
                        break;
                    }
                    Err(e) => last_err = Some(e.to_string()),
                }
            }
            if !done {
                let why = last_err.unwrap_or_default();
                tracing::warn!(skill = %name, reason = %why, "a recommended skill was not switched on for a new hire");
                skipped.push(format!("{name}: {why}"));
            }
        }
        if !assigned.is_empty() {
            self.record_change(
                actor,
                crate::change_audit::ChangeRecord::new("hiring_option.skills_assigned", "employee")
                    .id(employee)
                    .company(company)
                    .details(json!({ "profile_id": profile_id, "skills": assigned })),
            )
            .await;
        }
        Ok((assigned, skipped))
    }
}

fn view(
    key: String,
    path: String,
    loaded: Result<LoadedAgent, String>,
    added_to: Vec<CompanyId>,
    profile_id: Option<String>,
) -> PackageAgentView {
    match loaded {
        Ok(l) => {
            let mut spec = l.agent.spec;
            spec.tools = l.kept;
            PackageAgentView {
                key,
                path,
                spec: Some(spec),
                meta: l.agent.meta,
                problem: None,
                tools_withheld: l.withheld,
                added_to,
                profile_id,
            }
        }
        Err(problem) => PackageAgentView {
            key,
            path,
            spec: None,
            meta: AgentMeta {
                category: aai_jobs::market::OTHER_CATEGORY.into(),
                featured: false,
                recommended_skills: Vec::new(),
                never: None,
            },
            problem: Some(problem),
            tools_withheld: Vec::new(),
            added_to,
            profile_id,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_keys_round_trip() {
        let k = package_key("acme.agents", "agents/reviewer.json");
        assert_eq!(
            parse_package_key(&k),
            Some(("acme.agents", "agents/reviewer.json"))
        );
        assert_eq!(parse_package_key("builtin:qa_tester"), None);
        assert_eq!(parse_package_key("package::x"), None);
    }
}
