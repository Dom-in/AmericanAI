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
use crate::change_audit::ChangeRecord;
use crate::extensions::skills::AssignScope;
use aai_bundle::OriginDef;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_jobs::{
    AgentMeta, HiringOptionRow as OptionRow, HiringOptions, HiringOrigin, JobProfile, JobSpec,
    JobsError, PACKAGE_SOURCE_PREFIX, PackageAgent, PackageSource, UNKNOWN_PACKAGE, WithheldTool,
    builtin_meta, builtin_profile, builtin_profiles, parse_package_agent, withhold_for_package,
};
use aai_security::{Action, Actor, Resource};
use aai_skills::{
    BUILTIN_PACKAGE_ID, ContentKind, MarketItem, MarketState, Permissions, SkillError,
    SkillService, VersionState,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;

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
    /// Why nobody can be hired from it now (its package was removed, switched
    /// off, quarantined or changed); `None` when it can be used.
    pub problem: Option<String>,
}

/// The package a library profile came from. An origin that names a package
/// but cannot be read is an error, never "not from a package".
fn package_source(profile: &JobProfile) -> CoreResult<Option<PackageSource>> {
    let Some(origin) = profile
        .cloned_from
        .as_deref()
        .filter(|o| o.starts_with(PACKAGE_SOURCE_PREFIX))
    else {
        return Ok(None);
    };
    PackageSource::parse(origin).map(Some).ok_or_else(|| {
        CoreError::Storage(format!(
            "job profile {}: its package origin cannot be read",
            profile.id
        ))
    })
}

/// Anyone signed in to the app with `company` in scope may read its options.
impl AppCore {
    /// A signed-in person who may view `company`. A refusal by role or
    /// company scope is audited and names neither.
    async fn viewing_human(&self, actor: &Actor, company: CompanyId) -> CoreResult<()> {
        actor
            .human()
            .ok_or_else(|| CoreError::PermissionDenied("sign in to see hiring options".into()))?;
        self.security
            .require(actor, Action::CompanyView, &Resource::Company(company))
            .await?;
        Ok(())
    }
}

fn package_key(package_id: &str, path: &str) -> String {
    format!("{PACKAGE_SOURCE_PREFIX}{package_id}:{path}")
}

/// `(package id, path)` of a `package:<id>:<path>` key. Package ids never
/// contain `:`.
fn parse_package_key(key: &str) -> Option<(&str, &str)> {
    let rest = key.strip_prefix(PACKAGE_SOURCE_PREFIX)?;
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

impl LoadedAgent {
    fn source(&self) -> PackageSource {
        PackageSource {
            package_id: self.package_id.clone(),
            version: self.version.clone(),
            content_hash: self.content_hash.clone(),
            path: self.path.clone(),
        }
    }
}

/// Which package an employee was hired from, for their runs' network limit.
pub(crate) struct HiredPackages {
    hires: HiringOptions,
    skills: SkillService,
}

impl HiredPackages {
    pub(crate) fn new(db: &aai_storage::Db, skills: SkillService) -> Self {
        Self {
            hires: HiringOptions::new(db),
            skills,
        }
    }
}

#[async_trait::async_trait]
impl aai_workforce::EmployeePackages for HiredPackages {
    async fn packages_of(&self, employee: EmployeeId) -> CoreResult<BTreeMap<String, Vec<String>>> {
        let Some(id) = self
            .hires
            .employee_package(employee)
            .await
            .map_err(jobs_err)?
        else {
            return Ok(BTreeMap::new());
        };
        if id == UNKNOWN_PACKAGE {
            // Named like this in the message of a refused request.
            return Ok(BTreeMap::from([(
                "unknown (the employee was imported without it)".to_string(),
                Vec::new(),
            )]));
        }
        let hosts = match self.skills.package(&id).await {
            Ok(p) if p.enabled => match p.active_version {
                Some(v) => {
                    let v = self.skills.version(&id, &v).await?;
                    v.granted
                        .filter(|_| v.state == VersionState::Approved)
                        .map(|g| g.network_hosts.into_iter().collect())
                        .unwrap_or_default()
                }
                None => Vec::new(),
            },
            // Switched off, uninstalled or quarantined: its hosts are no longer granted.
            Ok(_) | Err(SkillError::NotFound { .. }) => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        Ok(BTreeMap::from([(id, hosts)]))
    }
}

/// A company setup file carries each employee's package along.
#[async_trait::async_trait]
impl aai_bundle::EmployeeOrigins for HiredPackages {
    async fn origin_of(&self, employee: EmployeeId) -> CoreResult<Option<OriginDef>> {
        let source = self.hires.employee_source(employee).await;
        Ok(match source.map_err(jobs_err)? {
            None => Some(OriginDef::NoPackage),
            Some(s) if s.package_id == UNKNOWN_PACKAGE => None,
            Some(s) => Some(OriginDef::Package {
                package_id: s.package_id,
                version: s.version,
                content_path: s.path,
                content_hash: s.content_hash,
            }),
        })
    }

    async fn record_origin(
        &self,
        employee: EmployeeId,
        origin: Option<&OriginDef>,
    ) -> CoreResult<()> {
        match origin {
            Some(OriginDef::NoPackage) => Ok(()),
            Some(OriginDef::Package {
                package_id,
                version,
                content_path,
                content_hash,
            }) => {
                let source = PackageSource {
                    package_id: package_id.clone(),
                    version: version.clone(),
                    path: content_path.clone(),
                    content_hash: content_hash.clone(),
                };
                self.hires.record_employee_source(employee, &source).await
            }
            None => self.hires.record_unknown_source(employee).await,
        }
        .map_err(jobs_err)
    }
}

impl AppCore {
    fn hiring_options(&self) -> HiringOptions {
        HiringOptions::new(&self.db)
    }

    /// Everything the Agents tab shows. Reads only. `added_to` names only
    /// companies the signed-in person has access to.
    pub async fn agent_marketplace(&self, actor: &Actor) -> CoreResult<AgentMarketplace> {
        let human = actor.human().ok_or_else(|| {
            CoreError::PermissionDenied("sign in to see the agents marketplace".into())
        })?;
        let mut rows = self.hiring_options().all().await.map_err(jobs_err)?;
        rows.retain(|r| human.scope().contains(r.company_id));
        // By agent key, so companies that added different versions of the
        // same package agent are all counted.
        let mut added: BTreeMap<String, (Vec<CompanyId>, String)> = BTreeMap::new();
        for r in &rows {
            let key = match &r.origin {
                HiringOrigin::BuiltIn => r.profile_id.clone(),
                HiringOrigin::Package {
                    package_id, path, ..
                } => package_key(package_id, path),
            };
            let entry = added.entry(key).or_default();
            entry.0.push(r.company_id);
            entry.1.clone_from(&r.profile_id);
        }
        let builtins = builtin_profiles()
            .into_iter()
            .filter_map(|p| {
                let meta = builtin_meta(&p.id)?;
                Some(BuiltinAgent {
                    key: p.id.clone(),
                    added_to: added.get(&p.id).map(|a| a.0.clone()).unwrap_or_default(),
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
                                let (added_to, profile_id) = match added.get(&key) {
                                    Some((companies, p)) => (companies.clone(), Some(p.clone())),
                                    None => (Vec::new(), None),
                                };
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
            .ok_or_else(|| {
                CoreError::Invalid(format!("{package_id} {version} has no recorded approval"))
            })?;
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
        self.org.get_company(company).await?;
        if let Some(profile) = builtin_profile(key) {
            let meta = builtin_meta(&profile.id).ok_or_else(|| {
                CoreError::Internal(format!("no marketplace details for {}", profile.id))
            })?;
            let row = OptionRow {
                company_id: company,
                profile_id: profile.id.clone(),
                origin: HiringOrigin::BuiltIn,
                content_hash: None,
                recommended_skills: meta.recommended_skills,
                tools_withheld: Vec::new(),
                added_at: aai_core::now(),
            };
            if let Some(o) = self.option_if_present(company, &profile.id).await? {
                return Ok(o);
            }
            self.authorise_option(
                actor,
                company,
                json!({ "hiring_option": "add", "key": key, "title": profile.title() }),
            )
            .await?;
            return self.store_option(actor, row).await;
        }
        let Some((package_id, path)) = parse_package_key(key) else {
            return Err(CoreError::NotFound {
                entity: "agent",
                id: key.to_string(),
            });
        };
        let loaded = self.load_package_agent(package_id, path).await?;
        let known = self.known_library_profile(&loaded).await?;
        if let Some(p) = &known
            && let Some(o) = self.option_if_present(company, &p.id).await?
        {
            return Ok(o);
        }
        // Decided and audited before anything is written.
        self.authorise_option(
            actor,
            company,
            json!({
                "hiring_option": "add",
                "key": key,
                "title": loaded.agent.spec.title,
                "package_version": loaded.version,
                "content_hash": loaded.content_hash,
                "tools": loaded.kept,
                "tools_withheld": loaded.withheld,
            }),
        )
        .await?;
        let profile = match known {
            Some(p) => p,
            None => self.new_library_profile(actor, &loaded).await?,
        };
        let row = OptionRow {
            company_id: company,
            profile_id: profile.id,
            origin: HiringOrigin::Package {
                package_id: loaded.package_id,
                version: loaded.version,
                path: loaded.path,
            },
            content_hash: Some(loaded.content_hash),
            recommended_skills: loaded.agent.meta.recommended_skills,
            tools_withheld: loaded.withheld,
            added_at: aai_core::now(),
        };
        self.store_option(actor, row).await
    }

    async fn authorise_option(
        &self,
        actor: &Actor,
        company: CompanyId,
        details: serde_json::Value,
    ) -> CoreResult<()> {
        self.security
            .require_and_record(
                actor,
                Action::CompanyUpdate,
                &Resource::Company(company),
                details,
            )
            .await?;
        Ok(())
    }

    async fn option_if_present(
        &self,
        company: CompanyId,
        profile_id: &str,
    ) -> CoreResult<Option<HiringOption>> {
        match self
            .hiring_options()
            .get(company, profile_id)
            .await
            .map_err(jobs_err)?
        {
            Some(row) => Ok(Some(self.hiring_option(row).await?)),
            None => Ok(None),
        }
    }

    async fn store_option(&self, actor: &Actor, row: OptionRow) -> CoreResult<HiringOption> {
        let human = actor
            .human()
            .ok_or_else(|| CoreError::PermissionDenied("sign in to add an agent".into()))?;
        self.hiring_options()
            .insert(
                &row,
                &human.user_id().to_string(),
                &human.session_id().to_string(),
            )
            .await
            .map_err(jobs_err)?;
        self.option_if_present(row.company_id, &row.profile_id)
            .await?
            .ok_or_else(|| CoreError::Internal("the hiring option was not stored".into()))
    }

    /// The library profile made earlier from exactly this approved content
    /// with exactly these tools, and not edited since. Anything else (other
    /// content under the same version, another grant, an edit) gets a new
    /// profile, so what is added is what the owner approved.
    async fn known_library_profile(&self, loaded: &LoadedAgent) -> CoreResult<Option<JobProfile>> {
        let origin = loaded.source().to_string();
        let mut kept = loaded.kept.clone();
        kept.sort();
        Ok(self
            .jobs
            .custom()
            .await
            .map_err(jobs_err)?
            .into_iter()
            .filter(|p| p.version == 1 && p.cloned_from.as_deref() == Some(origin.as_str()))
            .find(|p| {
                let mut tools = p.spec.tools.clone();
                tools.sort();
                tools == kept
            }))
    }

    /// Make the custom library profile for a package agent. When its title
    /// is taken (a built-in, another profile, an earlier version of this
    /// package) the package's name, then its version, then a number is added.
    async fn new_library_profile(
        &self,
        actor: &Actor,
        loaded: &LoadedAgent,
    ) -> CoreResult<JobProfile> {
        let origin = loaded.source().to_string();
        let mut spec = loaded.agent.spec.clone();
        spec.tools = loaded.kept.clone();
        let title = spec.title.clone();
        let (name, version) = (&loaded.package_name, &loaded.version);
        let suffixes = [
            String::new(),
            format!(" ({name})"),
            format!(" ({name} {version})"),
        ]
        .into_iter()
        .chain((2..=20).map(|n| format!(" ({name} {version}, {n})")));
        for suffix in suffixes {
            let room = aai_jobs::market::MAX_TITLE.saturating_sub(suffix.chars().count());
            spec.title = format!("{}{suffix}", title.chars().take(room).collect::<String>());
            match self
                .jobs
                .create_with_origin(actor, spec.clone(), &origin)
                .await
            {
                Err(JobsError::Conflict(_)) => {}
                Ok(profile) => {
                    self.record_change(
                        actor,
                        ChangeRecord::new("job_profile.create", "job_profile")
                            .id(&profile.id)
                            .details(json!({ "title": profile.title(), "from": origin })),
                    )
                    .await;
                    return Ok(profile);
                }
                Err(e) => return Err(jobs_err(e)),
            }
        }
        Err(CoreError::Conflict(format!(
            "too many job profiles are already called \"{title}\"; rename or delete one first"
        )))
    }

    /// Why nobody can be hired from `profile` now, when it came from a
    /// package (a copy of such a profile counts too): the package must be
    /// installed, enabled and unchanged, the content the profile was made
    /// from must still be an approved version, and, unless the owner edited
    /// the profile since, its tools must still be granted.
    async fn package_profile_problem(
        &self,
        profile: &JobProfile,
        source: &PackageSource,
    ) -> CoreResult<Option<String>> {
        let id = &source.package_id;
        // Verifies the installed files against the approved hash.
        match self.skills.list_contents(id).await {
            Ok(_) => {}
            Err(SkillError::NotFound { .. }) => {
                return Ok(Some(format!(
                    "the package {id} this agent came from is no longer installed"
                )));
            }
            Err(e @ (SkillError::NotAvailable(_) | SkillError::Quarantined { .. })) => {
                return Ok(Some(format!("the package this agent came from: {e}")));
            }
            Err(e) => return Err(e.into()),
        }
        let approved = match self.skills.version(id, &source.version).await {
            Ok(v) => {
                matches!(v.state, VersionState::Approved | VersionState::Superseded)
                    && v.approved_hash.as_deref() == Some(source.content_hash.as_str())
            }
            Err(SkillError::NotFound { .. }) => false,
            Err(e) => return Err(e.into()),
        };
        if !approved {
            return Ok(Some(format!(
                "the package {id} changed since this agent was added; add it to the company again"
            )));
        }
        if profile.version == 1 {
            let (granted, _) = self.installed_grant(id).await?;
            let lost: Vec<&str> = profile
                .spec
                .tools
                .iter()
                .filter(|t| !granted.tools.contains(*t))
                .map(String::as_str)
                .collect();
            if !lost.is_empty() {
                return Ok(Some(format!(
                    "the package {id} is no longer allowed to use {}; add the agent to the company again",
                    lost.join(", ")
                )));
            }
        }
        Ok(None)
    }

    /// Refuse a hire from a package agent's profile that has a
    /// [problem](Self::package_profile_problem). Returns the package it came
    /// from, if any.
    pub(super) async fn check_package_profile(
        &self,
        profile: &JobProfile,
    ) -> CoreResult<Option<PackageSource>> {
        let Some(source) = package_source(profile)? else {
            return Ok(None);
        };
        match self.package_profile_problem(profile, &source).await? {
            Some(problem) => Err(CoreError::Invalid(problem)),
            None => Ok(Some(source)),
        }
    }

    /// Remember the package an employee was hired from (see [`HiredPackages`]).
    pub(super) async fn record_package_hire(
        &self,
        employee: EmployeeId,
        source: &PackageSource,
    ) -> CoreResult<()> {
        self.hiring_options()
            .record_employee_source(employee, source)
            .await
            .map_err(jobs_err)
    }

    /// Take an agent out of a company's hiring options. Owner or admin, audited.
    /// Employees already hired from it are not changed. `key` is the agent's
    /// marketplace key (whatever version was added), or the option's profile id.
    pub async fn agent_remove_from_company(
        &self,
        actor: &Actor,
        company: CompanyId,
        key: &str,
    ) -> CoreResult<()> {
        hiring_human(actor, company)?;
        let profiles: Vec<String> = self
            .hiring_options()
            .for_company(company)
            .await
            .map_err(jobs_err)?
            .into_iter()
            .filter(|r| {
                r.profile_id == key
                    || matches!(&r.origin, HiringOrigin::Package { package_id, path, .. }
                        if package_key(package_id, path) == key)
            })
            .map(|r| r.profile_id)
            .collect();
        if profiles.is_empty() {
            return Err(CoreError::NotFound {
                entity: "hiring option",
                id: key.to_string(),
            });
        }
        self.authorise_option(
            actor,
            company,
            json!({ "hiring_option": "remove", "key": key, "profiles": profiles }),
        )
        .await?;
        for id in &profiles {
            self.hiring_options()
                .delete(company, id)
                .await
                .map_err(jobs_err)?;
        }
        Ok(())
    }

    /// A company's hiring options, oldest first.
    pub async fn company_hiring_options(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<Vec<HiringOption>> {
        self.viewing_human(actor, company).await?;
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
        let problem = match package_source(&profile)? {
            Some(source) => self.package_profile_problem(&profile, &source).await?,
            None => None,
        };
        Ok(HiringOption {
            problem,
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
        actor: &Actor,
        key: &str,
        company: CompanyId,
    ) -> CoreResult<Vec<HireModelOption>> {
        self.viewing_human(actor, company).await?;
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
    /// first, then from the built-in skills, then from official skills the
    /// owner has downloaded. Returns what was switched on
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
        let mut assigned = Vec::new();
        let mut skipped = Vec::new();
        for name in &row.recommended_skills {
            let mut packages = Vec::new();
            if let HiringOrigin::Package { package_id, .. } = &row.origin {
                packages.push(package_id.clone());
            }
            packages.push(BUILTIN_PACKAGE_ID.to_string());
            if self.official_skill_installed(name).await? {
                packages.push(aai_skills::official_package_id(name));
            }
            let mut last_err = None;
            let mut done = false;
            for package_id in packages {
                // The same authorised, audited step as assigning it by hand.
                let scope = AssignScope::Employee(employee);
                match self
                    .skill_assign(actor, &package_id, name, scope, true)
                    .await
                {
                    Ok(_) => {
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
